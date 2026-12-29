//! What `[Parameter()]`, `[Alias()]` and the `[Validate*()]` attributes of a
//! function parameter ask for.

use super::command_arguments::binding_error;
use super::{Engine, EngineError, ScriptException, capture_sink, cast_to, error_record, ops};
use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{Attribute, Expr, ExprKind, Parameter};

fn refused(feature: &'static str) -> EngineError {
    EngineError::Runtime(RuntimeError::NotImplemented { feature })
}

/// `Parameter` or `ParameterAttribute`, with or without its namespace.
fn is(attribute: &Attribute, wanted: &str) -> bool {
    let name = attribute.name.rsplit('.').next().unwrap_or(&attribute.name);
    let name = name
        .len()
        .checked_sub("Attribute".len())
        .filter(|&end| {
            name.get(end..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case("Attribute"))
        })
        .map_or(name, |end| &name[..end]);
    name.eq_ignore_ascii_case(wanted)
}

/// The text of a constant argument.
fn constant(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::String(text) | ExprKind::Bareword(text) => Some(text.clone()),
        ExprKind::Int32(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Whether `Mandatory` or `Mandatory=$true` is written.
fn truth(value: Option<&Expr>) -> Result<bool, EngineError> {
    match value.map(|expr| &expr.kind) {
        None => Ok(true),
        Some(ExprKind::Variable(name)) if name.eq_ignore_ascii_case("true") => Ok(true),
        Some(ExprKind::Variable(name)) if name.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(refused("this value of a parameter attribute argument")),
    }
}

/// What the `[Parameter()]` attribute of one parameter says.
#[derive(Default)]
pub(super) struct Settings {
    pub mandatory: bool,
    pub position: Option<i64>,
    pub from_pipeline: bool,
    pub remaining: bool,
}

pub(super) fn settings(parameter: &Parameter) -> Result<Settings, EngineError> {
    let mut settings = Settings::default();
    let mut seen = false;
    for attribute in &parameter.attributes {
        if !is(attribute, "Parameter") {
            continue;
        }
        if std::mem::replace(&mut seen, true) {
            return Err(refused("parameter sets"));
        }
        for (name, value) in &attribute.arguments {
            let Some(name) = name else {
                return Err(refused("this parameter attribute argument"));
            };
            let value = value.as_ref();
            match name.to_ascii_lowercase().as_str() {
                "mandatory" => settings.mandatory = truth(value)?,
                "valuefrompipeline" => settings.from_pipeline = truth(value)?,
                "valuefromremainingarguments" => settings.remaining = truth(value)?,
                "position" => {
                    settings.position = Some(
                        value
                            .and_then(constant)
                            .and_then(|text| text.parse().ok())
                            .ok_or_else(|| refused("this parameter position"))?,
                    );
                }
                "helpmessage" | "dontshow" => {}
                _ => return Err(refused("this parameter attribute argument")),
            }
        }
    }
    Ok(settings)
}

/// The names `[Alias()]` adds.
pub(super) fn aliases(parameter: &Parameter) -> impl Iterator<Item = String> + '_ {
    parameter
        .attributes
        .iter()
        .filter(|attribute| is(attribute, "Alias"))
        .flat_map(|attribute| &attribute.arguments)
        .filter_map(|(name, value)| name.clone().or_else(|| value.as_ref().and_then(constant)))
}

/// A function with `[CmdletBinding()]` or a `[Parameter()]` binds strictly and
/// takes the common parameters.
pub(super) fn is_advanced(cmdlet_binding: bool, parameters: &[Parameter]) -> bool {
    cmdlet_binding
        || parameters
            .iter()
            .flat_map(|parameter| &parameter.attributes)
            .any(|attribute| is(attribute, "Parameter"))
}

/// Refuses a function whose parameters carry an attribute rpsh does not act on.
pub(super) fn check_supported(parameters: &[Parameter]) -> Result<(), EngineError> {
    const KNOWN: &[&str] = &[
        "Parameter",
        "Alias",
        "AllowNull",
        "AllowEmptyString",
        "AllowEmptyCollection",
        "ValidateNotNull",
        "ValidateNotNullOrEmpty",
        "ValidateSet",
        "ValidateRange",
        "ValidateLength",
        "ValidatePattern",
        "ValidateCount",
        "ValidateScript",
    ];
    let mut from_pipeline = 0;
    for parameter in parameters {
        for attribute in &parameter.attributes {
            if !KNOWN.iter().any(|known| is(attribute, known)) {
                return Err(refused("this parameter attribute"));
            }
        }
        from_pipeline += usize::from(settings(parameter)?.from_pipeline);
    }
    if from_pipeline > 1 {
        return Err(refused("pipeline input for more than one parameter"));
    }
    Ok(())
}

fn validation_error(command: &str, id: &str, message: &str) -> EngineError {
    let (id, activity) = if command.is_empty() {
        (id.to_owned(), "")
    } else {
        (format!("{id},{command}"), command)
    };
    EngineError::Script(ScriptException::new(error_record(
        &id,
        &format!("InvalidData: (:) [{activity}], ParameterBindingValidationException"),
        "System.Management.Automation.ParameterBindingValidationException",
        message,
        message,
    )))
}

/// The error for a mandatory parameter that nothing bound.
pub(super) fn missing_mandatory(command: &str, names: &[&str]) -> EngineError {
    binding_error(
        command,
        "MissingMandatoryParameter",
        "ParameterBinderStrings/MissingMandatoryParameter",
        &["", &format!(" {}", names.join(" "))],
    )
}

/// Fails for the mandatory parameters nothing will bind.
pub(super) fn check_mandatory(
    parameters: &[Parameter],
    named: &[(String, Value)],
    has_input: bool,
    command: &str,
) -> Result<(), EngineError> {
    let mut missing = Vec::new();
    for parameter in parameters {
        let settings = settings(parameter)?;
        if settings.mandatory
            && !(settings.from_pipeline && has_input)
            && !named
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&parameter.name))
        {
            missing.push(parameter.name.as_str());
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing_mandatory(command, &missing))
    }
}

/// The parameter pipeline input binds to, and the command's name.
pub(super) fn pipeline_parameter(
    parameters: &[Parameter],
    named: &[(String, Value)],
    command: &str,
) -> Result<Option<(String, Parameter)>, EngineError> {
    for parameter in parameters {
        if settings(parameter)?.from_pipeline {
            if named
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&parameter.name))
            {
                return Err(refused("pipeline input to a parameter already bound"));
            }
            return Ok(Some((command.to_owned(), parameter.clone())));
        }
    }
    Ok(None)
}

impl Engine {
    /// Binds one pipeline record to its parameter.
    pub(super) fn bind_pipeline_value(
        &mut self,
        command: &str,
        parameter: &Parameter,
        value: Value,
    ) -> Result<(), EngineError> {
        let value = self.convert_argument(command, parameter, value)?;
        self.validate_argument(command, parameter, &value)?;
        self.variables.insert(parameter.name.clone(), value);
        Ok(())
    }

    /// Converts an argument to the parameter's type.
    pub(super) fn convert_argument(
        &mut self,
        command: &str,
        parameter: &Parameter,
        value: Value,
    ) -> Result<Value, EngineError> {
        let Some(type_name) = &parameter.type_name else {
            return Ok(value);
        };
        // `$null` stays `$null` in an array parameter.
        if value == Value::Null && type_name.ends_with("[]") {
            return Ok(value);
        }
        cast_to(type_name, value).map_err(|error| match error {
            RuntimeError::Script { message, .. } => {
                let message = format!(
                    "Cannot process argument transformation on parameter '{}'. {message}",
                    parameter.name
                );
                let (id, activity) = if command.is_empty() {
                    ("ParameterArgumentTransformationError".to_owned(), "")
                } else {
                    (format!("ParameterArgumentTransformationError,{command}"), command)
                };
                EngineError::Script(ScriptException::new(error_record(
                    &id,
                    &format!("InvalidData: (:) [{activity}], ParameterBindingArgumentTransformationException"),
                    "System.Management.Automation.ParameterBindingArgumentTransformationException",
                    &message,
                    &message,
                )))
            }
            other => other.into(),
        })
    }

    /// Applies what a parameter's attributes say to a value bound to it.
    pub(super) fn validate_argument(
        &mut self,
        command: &str,
        parameter: &Parameter,
        value: &Value,
    ) -> Result<(), EngineError> {
        let has = |wanted: &str| parameter.attributes.iter().any(|a| is(a, wanted));
        let name = &parameter.name;
        if settings(parameter)?.mandatory {
            let null = matches!(value, Value::Null | Value::AutomationNull);
            if null && !has("AllowNull") {
                return Err(validation_error(
                    command,
                    "ParameterArgumentValidationErrorNullNotAllowed",
                    &format!("Cannot bind argument to parameter '{name}' because it is null."),
                ));
            }
            if matches!(value, Value::String(text) if text.is_empty()) && !has("AllowEmptyString") {
                return Err(validation_error(
                    command,
                    "ParameterArgumentValidationErrorEmptyStringNotAllowed",
                    &format!(
                        "Cannot bind argument to parameter '{name}' because it is an empty string."
                    ),
                ));
            }
        }
        for attribute in &parameter.attributes {
            if let Some(reason) = self.invalid(attribute, value)? {
                return Err(validation_error(
                    command,
                    "ParameterArgumentValidationError",
                    &format!("Cannot validate argument on parameter '{name}'. {reason}"),
                ));
            }
        }
        Ok(())
    }

    /// Why `value` fails a `Validate` attribute, in PowerShell's words.
    fn invalid(
        &mut self,
        attribute: &Attribute,
        value: &Value,
    ) -> Result<Option<String>, EngineError> {
        let items: Vec<Value> = value
            .sequence()
            .map_or_else(|| vec![value.clone()], |items| items.to_vec());
        let null = matches!(value, Value::Null | Value::AutomationNull);
        let arguments = || {
            attribute
                .arguments
                .iter()
                .map(|(name, value)| match (name, value) {
                    (None, Some(expr)) => Ok(expr),
                    _ => Err(refused("this validation attribute argument")),
                })
                .collect::<Result<Vec<_>, _>>()
        };
        let number = |expr: &Expr| {
            constant(expr)
                .and_then(|text| text.parse::<i64>().ok())
                .ok_or_else(|| refused("this validation bound"))
        };
        let bounds = || match arguments()?[..] {
            [low, high] => Ok((number(low)?, number(high)?)),
            _ => Err(refused("this validation attribute argument")),
        };
        if is(attribute, "ValidateSet") {
            let set = arguments()?
                .into_iter()
                .map(|expr| constant(expr).ok_or_else(|| refused("this value in a set")))
                .collect::<Result<Vec<_>, _>>()?;
            for item in &items {
                let text = item.to_string();
                if !set.iter().any(|known| known.eq_ignore_ascii_case(&text)) {
                    return Ok(Some(format!(
                        "The argument \"{text}\" does not belong to the set \"{}\" specified by the ValidateSet attribute. Supply an argument that is in the set and then try the command again.",
                        set.join(",")
                    )));
                }
            }
        } else if is(attribute, "ValidateRange") {
            let (low, high) = bounds()?;
            for item in &items {
                let actual = match item.base_value() {
                    Value::Int32(n) => f64::from(*n),
                    Value::Int64(n) => *n as f64,
                    Value::Double(n) => *n,
                    _ => return Err(refused("a range check of this value")),
                };
                if actual < low as f64 {
                    return Ok(Some(format!(
                        "The {item} argument is less than the minimum allowed range of {low}. Supply an argument that is greater than or equal to {low} and then try the command again."
                    )));
                }
                if actual > high as f64 {
                    return Ok(Some(format!(
                        "The {item} argument is greater than the maximum allowed range of {high}. Supply an argument that is less than or equal to {high} and then try the command again."
                    )));
                }
            }
        } else if is(attribute, "ValidateLength") {
            let (low, high) = bounds()?;
            for item in &items {
                let length = item.to_string().encode_utf16().count() as i64;
                if length < low {
                    return Ok(Some(format!(
                        "The character length ({length}) of the argument is too short. Specify an argument with a length that is greater than or equal to \"{low}\", and then try the command again."
                    )));
                }
                if length > high {
                    return Ok(Some(format!(
                        "The character length ({length}) of the argument is too long. Specify an argument with a length that is shorter than or equal to \"{high}\", and then try the command again."
                    )));
                }
            }
        } else if is(attribute, "ValidateCount") {
            let (low, high) = bounds()?;
            let count = items.len() as i64;
            if count < low || count > high {
                return Ok(Some(format!(
                    "The parameter requires at least {low} value(s) and no more than {high} value(s) - {count} value(s) were provided."
                )));
            }
        } else if is(attribute, "ValidatePattern") {
            let [pattern] = arguments()?[..] else {
                return Err(refused("this validation attribute argument"));
            };
            let pattern = constant(pattern).ok_or_else(|| refused("this pattern"))?;
            let regex = rpsh_runtime::regex::Regex::new(&pattern, false).map_err(refused)?;
            for item in &items {
                let text: Vec<char> = item.to_string().chars().collect();
                if regex.matches(&text).is_empty() {
                    return Ok(Some(format!(
                        "The argument \"{item}\" does not match the \"{pattern}\" pattern. Supply an argument that matches \"{pattern}\" and try the command again."
                    )));
                }
            }
        } else if is(attribute, "ValidateNotNull") {
            if null {
                return Ok(Some("The argument is null. Provide a valid value for the argument, and then try running the command again.".into()));
            }
        } else if is(attribute, "ValidateNotNullOrEmpty") {
            if null || matches!(value, Value::String(text) if text.is_empty()) {
                return Ok(Some("The argument is null or empty. Provide an argument that is not null or empty, and then try the command again.".into()));
            }
            if value.sequence().is_some()
                && (items.is_empty()
                    || items.iter().any(|item| {
                        item.is_null_like()
                            || matches!(item, Value::String(text) if text.is_empty())
                    }))
            {
                return Ok(Some("The argument is null, empty, or an element of the argument collection contains a null value. Supply a collection that does not contain any null values and then try the command again.".into()));
            }
        } else if is(attribute, "ValidateScript") {
            let [script] = arguments()?[..] else {
                return Err(refused("this validation attribute argument"));
            };
            let ExprKind::ScriptBlock { block, .. } = &script.kind else {
                return Err(refused("this validation script"));
            };
            let body = block
                .single_clause()
                .ok_or_else(|| refused("this validation script"))?;
            for item in &items {
                let previous = self.variables.insert("_".to_owned(), item.clone());
                let saved = self.capture.replace(Vec::new());
                let flow = self.exec_block(body, &mut capture_sink());
                let output = std::mem::replace(&mut self.capture, saved).unwrap_or_default();
                self.variables.restore_local("_", previous);
                flow?;
                if !output.first().is_some_and(ops::is_true) {
                    let written = attribute.text.trim();
                    let written = written
                        .strip_prefix('{')
                        .and_then(|rest| rest.strip_suffix('}'))
                        .unwrap_or(written);
                    return Ok(Some(format!(
                        "The \"{written}\" validation script for the argument with value \"{item}\" did not return a result of True. Determine why the validation script failed, and then try the command again."
                    )));
                }
            }
        }
        Ok(None)
    }
}
