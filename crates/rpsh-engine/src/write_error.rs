//! `Write-Error`: a record built from a message and a category.

use super::command_arguments::PreparedArguments;
use super::errors::{self, ScriptException};
use super::{Engine, EngineError, flatten_value};
use rpsh_runtime::{RuntimeError, Value};

const WRITE_EXCEPTION: &str = "Microsoft.PowerShell.Commands.WriteErrorException";

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The .NET type of a value, as an error's category names it.
fn type_name(value: &Value) -> String {
    if let Value::Object(object) = value
        && let Some(name) = object
            .entries()
            .iter()
            .find_map(|(key, name)| (key == "__TypeName").then(|| name.to_string()))
    {
        return name;
    }
    value.type_name().to_owned()
}

fn short_name(full: &str) -> &str {
    full.rsplit('.').next().unwrap_or(full)
}

impl Engine {
    pub(super) fn write_error(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let option = |wanted: &str| super::function_drive::option(&named, &[wanted]);
        let text = |wanted: &str| option(wanted).map(ToString::to_string);
        if positional.len() > 1 || (option("message").is_some() && !positional.is_empty()) {
            return Err(refused("Write-Error with these positional arguments"));
        }
        let message = option("message").or_else(|| positional.first()).cloned();
        let messages: Vec<Value> = match message {
            Some(message) => vec![message],
            None => input
                .iter()
                .flat_map(|value| flatten_value(value.clone()))
                // An object binds to another parameter than the message.
                .map(|value| match value {
                    Value::Object(_) => Err(refused("Write-Error of this input object")),
                    value => Ok(value),
                })
                .collect::<Result<_, _>>()?,
        };
        if messages.is_empty() {
            return Err(refused("Write-Error without a message"));
        }
        let category = match option("category") {
            None => "NotSpecified",
            Some(value) => {
                let wanted = value.to_string();
                errors::category_name(&wanted).ok_or_else(|| refused("this error category"))?
            }
        };
        let target = option("targetobject").cloned().unwrap_or(Value::Null);
        let (target_name, target_type) = if target.is_null_like() {
            (String::new(), String::new())
        } else {
            (
                target.to_string(),
                short_name(&type_name(&target)).to_owned(),
            )
        };
        let exception_type = WRITE_EXCEPTION.to_owned();
        let mut id = text("errorid").unwrap_or_else(|| exception_type.clone());
        // The id names the function or script that wrote the error.
        let caller = self.caller_name.clone().or_else(|| {
            let file = self.source_file.as_ref()?.to_string_lossy();
            let file = std::path::Path::new(&file).file_name()?;
            Some(file.to_string_lossy().into_owned())
        });
        if let Some(caller) = caller.filter(|name| !name.is_empty()) {
            id.push(',');
            id.push_str(&caller);
        }
        let activity = text("categoryactivity").unwrap_or_else(|| "Write-Error".to_owned());
        let reason =
            text("categoryreason").unwrap_or_else(|| short_name(&exception_type).to_owned());
        let target_name = text("categorytargetname").unwrap_or(target_name);
        let target_type = text("categorytargettype").unwrap_or(target_type);
        if [&activity, &reason, &target_name, &target_type]
            .iter()
            .any(|part| part.contains(['(', ')', '[', ']']))
        {
            return Err(refused("brackets in an error category"));
        }
        let category_text =
            format!("{category}: ({target_name}:{target_type}) [{activity}], {reason}");
        let mut records = Vec::with_capacity(messages.len());
        for message in messages {
            let message = message.to_string();
            let exception = Value::object(vec![
                (
                    "__TypeName".to_owned(),
                    Value::String(WRITE_EXCEPTION.into()),
                ),
                ("Message".to_owned(), Value::String(message.as_str().into())),
            ]);
            records.push(errors::record_with_exception(
                &id,
                &category_text,
                exception,
                &message,
                target.clone(),
            ));
        }
        let preference = self
            .command_error_action
            .clone()
            .or_else(|| {
                self.variables
                    .get("ErrorActionPreference")
                    .map(|value| value.to_string())
            })
            .unwrap_or_default()
            .to_ascii_lowercase();
        match preference.as_str() {
            "ignore" => records.clear(),
            "silentlycontinue" => {
                for record in records.drain(..) {
                    self.emit_error(record, false)?;
                }
            }
            "stop" => {
                if let Some(record) = records.into_iter().next() {
                    return Err(EngineError::Script(
                        ScriptException::new(record).terminating(),
                    ));
                }
                return Ok(Vec::new());
            }
            // The error stream does not feed the pipeline: each record is
            // shown, or redirected, by the plain-output path.
            _ => {
                for list in &self.error_captures {
                    list.items_mut().extend(records.iter().cloned());
                }
            }
        }
        Ok(records)
    }
}
