//! Write-Progress without a console to draw on. Upstream:
//! `WriteProgressCommand` (`Microsoft.PowerShell.Commands.Utility`).

use std::io::IsTerminal as _;

use rpsh_runtime::{RuntimeError, Value};

use super::ArgumentBinding;
use super::{
    Engine, EngineError, PreparedArguments, ScriptException, convert_int32, errors, functions,
};

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "completed" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The `ValidateRange` failure of one integer parameter.
fn out_of_range(name: &str, value: i32, limit: i32, too_large: bool) -> EngineError {
    let (side, relation) = if too_large {
        ("greater than the maximum", "less than")
    } else {
        ("less than the minimum", "greater than")
    };
    let message = format!(
        "Cannot validate argument on parameter '{name}'. The {value} argument is {side} allowed range of {limit}. Supply an argument that is {relation} or equal to {limit} and then try the command again."
    );
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String(
                "System.Management.Automation.ParameterBindingValidationException".into(),
            ),
        ),
        ("Message".into(), Value::String(message.as_str().into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        "ParameterArgumentValidationError,Microsoft.PowerShell.Commands.WriteProgressCommand",
        "InvalidData: (:) [Write-Progress], ParameterBindingValidationException",
        exception,
        &message,
        Value::Null,
    )))
}

impl Engine {
    pub(super) fn write_progress(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        let mut activity = !positional.is_empty();
        for (key, value) in &named {
            let key = key.to_ascii_lowercase();
            let (name, minimum, maximum) = match key.as_str() {
                "activity" => {
                    activity = true;
                    continue;
                }
                "status" | "currentoperation" | "completed" | "erroraction" => continue,
                "percentcomplete" => ("PercentComplete", -1, 100),
                "id" => ("Id", 0, i32::MAX),
                "parentid" => ("ParentId", -1, i32::MAX),
                "secondsremaining" => ("SecondsRemaining", i32::MIN, i32::MAX),
                "sourceid" => ("SourceId", i32::MIN, i32::MAX),
                _ => return Err(refuse("this Write-Progress parameter")),
            };
            let number = convert_int32(value)?;
            if number < minimum {
                return Err(out_of_range(name, number, minimum, false));
            }
            if number > maximum {
                return Err(out_of_range(name, number, maximum, true));
            }
        }
        if !activity {
            return Err(refuse("Write-Progress without an activity"));
        }
        let silenced = self
            .variables
            .get("ProgressPreference")
            .is_some_and(|value| value.to_string().eq_ignore_ascii_case("SilentlyContinue"));
        // Nothing is drawn when the host has no console, as upstream does.
        if !silenced && std::io::stdout().is_terminal() {
            return Err(refuse("drawing a progress bar"));
        }
        Ok(Vec::new())
    }
}
