//! ConvertTo-SecureString and ConvertFrom-SecureString. Outside Windows the
//! "encrypted" form is the UTF-16LE bytes in hexadecimal. Keys (AES) are not
//! implemented. Upstream: `SecureStringCommands` and `SecureStringHelper`.

use std::sync::{Mutex, PoisonError};

use rpsh_runtime::{PsString, RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException,
    cmdlet_params::{Bound, Param},
    errors,
};

const TYPE: &str = "System.Security.SecureString";
const TO: (&str, &str) = (
    "ConvertTo-SecureString",
    "Microsoft.PowerShell.Commands.ConvertToSecureStringCommand",
);
const FROM: (&str, &str) = (
    "ConvertFrom-SecureString",
    "Microsoft.PowerShell.Commands.ConvertFromSecureStringCommand",
);

const TO_PARAMETERS: &[Param] = &[
    Param::value("String", Some(0)),
    Param::switch("AsPlainText"),
    Param::switch("Force"),
    Param::unsupported("SecureKey"),
    Param::unsupported("Key"),
];

const FROM_PARAMETERS: &[Param] = &[
    Param::value("SecureString", Some(0)),
    Param::switch("AsPlainText"),
    Param::unsupported("SecureKey"),
    Param::unsupported("Key"),
];

/// The texts of the secure strings. An object only carries an index into this,
/// so that no formatting or serialization of it can reach the text.
static SECRETS: Mutex<Vec<Vec<u16>>> = Mutex::new(Vec::new());

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn secure_string(text: Vec<u16>) -> Value {
    let length = i32::try_from(text.len()).unwrap_or(i32::MAX);
    let mut secrets = SECRETS.lock().unwrap_or_else(PoisonError::into_inner);
    secrets.push(text);
    let index = secrets.len() as i64 - 1;
    Value::object(vec![
        ("__TypeName".into(), Value::String(TYPE.into())),
        ("__Text".into(), Value::String(TYPE.into())),
        ("__Secret".into(), Value::Int64(index)),
        ("Length".into(), Value::Int32(length)),
    ])
}

fn secret(value: &Value) -> Option<Vec<u16>> {
    let Value::Object(entries) = value.base_value() else {
        return None;
    };
    let entries = entries.entries();
    let (_, Value::Int64(index)) = entries.iter().find(|(key, _)| key == "__Secret")? else {
        return None;
    };
    let secrets = SECRETS.lock().unwrap_or_else(PoisonError::into_inner);
    secrets.get(usize::try_from(*index).ok()?).cloned()
}

fn script_error(
    command: (&str, &str),
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
) -> EngineError {
    let (cmdlet, class) = command;
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    let short = exception_type.rsplit('.').next().unwrap_or(exception_type);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},{class}"),
        &format!("{category}: (:) [{cmdlet}], {short}"),
        exception,
        message,
        Value::Null,
    )))
}

fn bad_input(message: &str) -> EngineError {
    script_error(
        TO,
        "ImportSecureString_InvalidArgument",
        "InvalidArgument",
        "System.Management.Automation.PSArgumentException",
        message,
    )
}

/// A null or empty value for a mandatory parameter.
fn unbindable(command: (&str, &str), parameter: &str, empty_string: bool) -> EngineError {
    let (suffix, reason) = if empty_string {
        ("EmptyStringNotAllowed", "it is an empty string")
    } else {
        ("NullNotAllowed", "it is null")
    };
    script_error(
        command,
        &format!("ParameterArgumentValidationError{suffix}"),
        "InvalidData",
        "System.Management.Automation.ParameterBindingValidationException",
        &format!("Cannot bind argument to parameter '{parameter}' because {reason}."),
    )
}

/// The text behind the hexadecimal form. The outer error ends the statement,
/// the inner one only fails this input.
fn decode(text: &str) -> Result<Result<Vec<u16>, EngineError>, EngineError> {
    if !text.is_ascii() {
        return Err(refuse("this encrypted string"));
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Ok(Err(bad_input(&format!(
            "The parameter value \"{text}\" is not a valid encrypted string."
        ))));
    }
    let mut data = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        match u8::from_str_radix(&String::from_utf8_lossy(pair), 16) {
            Ok(byte) if pair.iter().all(u8::is_ascii_hexdigit) => data.push(byte),
            _ => {
                // .NET also reads signs, spaces and a 0x prefix here.
                if pair.iter().any(|c| b" \t\r\n+-xX".contains(c)) {
                    return Err(refuse("this encrypted string"));
                }
                let kind = "System.FormatException";
                return Err(script_error(
                    TO,
                    kind,
                    "NotSpecified",
                    kind,
                    &format!(
                        "The input string '{}' was not in a correct format.",
                        String::from_utf8_lossy(pair)
                    ),
                ));
            }
        }
    }
    if !data.len().is_multiple_of(2) {
        return Ok(Err(bad_input(
            "Could not decrypt data. The data was not encrypted with this key.",
        )));
    }
    let units = data.as_chunks::<2>().0;
    Ok(Ok(units
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .collect()))
}

/// The inputs of one call: the pipeline, or the single argument.
fn inputs<'a>(
    bound: &'a Bound,
    parameter: &str,
    input: &'a [Value],
    has_upstream: bool,
) -> Result<Vec<&'a Value>, EngineError> {
    match (bound.value(parameter), has_upstream) {
        (Some(value), false) => Ok(vec![value]),
        (None, true) => Ok(input.iter().collect()),
        _ => Err(refuse("this secure string cmdlet without one input source")),
    }
}

impl Engine {
    /// A value that cannot be bound ends the statement when it is an argument,
    /// and only fails its own input when it comes from the pipeline.
    fn binding_failure(
        &mut self,
        error: EngineError,
        has_upstream: bool,
        bound: &Bound,
    ) -> Result<(), EngineError> {
        if !has_upstream {
            return Err(error);
        }
        self.cmdlet_result::<()>(Err(error), &bound.named)?;
        Ok(())
    }

    pub(super) fn convert_to_secure_string(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, TO_PARAMETERS)?;
        let plain = bound.switch("AsPlainText");
        let mut output = Vec::new();
        for value in inputs(&bound, "String", input, has_upstream)? {
            let text: PsString = match value.base_value() {
                Value::Null | Value::AutomationNull => {
                    let error = unbindable(TO, "String", false);
                    self.binding_failure(error, has_upstream, &bound)?;
                    continue;
                }
                Value::String(text) => text.clone(),
                Value::Int32(_) | Value::Int64(_) | Value::Char(_) | Value::Bool(_) => {
                    value.to_ps_string()
                }
                _ => return Err(refuse("this ConvertTo-SecureString input type")),
            };
            if text.is_empty() {
                // The record of a piped string would also name its type.
                if has_upstream {
                    return Err(refuse("an empty string from the pipeline"));
                }
                return Err(unbindable(TO, "String", true));
            }
            let units = if plain {
                text.units().collect()
            } else {
                match decode(&text.to_string_lossy())? {
                    Ok(units) => units,
                    Err(error) => {
                        self.cmdlet_result::<()>(Err(error), &bound.named)?;
                        continue;
                    }
                }
            };
            output.push(secure_string(units));
        }
        Ok(output)
    }

    pub(super) fn convert_from_secure_string(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, FROM_PARAMETERS)?;
        let plain = bound.switch("AsPlainText");
        let mut output = Vec::new();
        for value in inputs(&bound, "SecureString", input, has_upstream)? {
            let Some(units) = secret(value) else {
                let error = match value.base_value() {
                    Value::Null | Value::AutomationNull => unbindable(FROM, "SecureString", false),
                    Value::String(_) if !has_upstream => script_error(
                        FROM,
                        "CannotConvertArgumentNoMessage",
                        "InvalidArgument",
                        "System.Management.Automation.ParameterBindingException",
                        "Cannot bind parameter 'SecureString'. Cannot convert the value of type \"System.String\" to type \"System.Security.SecureString\".",
                    ),
                    _ => return Err(refuse("this ConvertFrom-SecureString input type")),
                };
                self.binding_failure(error, has_upstream, &bound)?;
                continue;
            };
            let text = if plain {
                PsString::from_units(units)
            } else {
                let hex: String = units
                    .iter()
                    .flat_map(|unit| unit.to_le_bytes())
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                hex.as_str().into()
            };
            output.push(Value::String(text));
        }
        Ok(output)
    }
}
