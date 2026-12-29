//! Convert-Path over the FileSystem provider. Upstream: `ConvertPathCommand`.

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, cmdlet_params::Param, flatten_value, fs_paths,
};

const COMMAND: (&str, &str) = (
    "Convert-Path",
    "Microsoft.PowerShell.Commands.ConvertPathCommand",
);

const PARAMETERS: &[Param] = &[
    Param::value("Path", Some(0)),
    Param::value("LiteralPath", None).alias(&["PSPath", "LP"]),
    Param::switch("Force"),
];

/// Parameter validation of a mandatory string[] argument.
pub(super) fn mandatory_strings(
    command: (&str, &str),
    parameter: &str,
    value: &Value,
) -> Result<Vec<Value>, EngineError> {
    let (cmdlet, class) = command;
    let invalid = |suffix: &str, reason: &str| {
        let id = format!("ParameterArgumentValidationError{suffix},{class}");
        Err(EngineError::Script(super::ScriptException::new(
            super::errors::record_with_exception(
                &id,
                &format!("InvalidData: (:) [{cmdlet}], ParameterBindingValidationException"),
                Value::object(vec![
                    (
                        "__TypeName".into(),
                        Value::String(
                            "System.Management.Automation.ParameterBindingValidationException"
                                .into(),
                        ),
                    ),
                    (
                        "Message".into(),
                        Value::String(
                            format!(
                                "Cannot bind argument to parameter '{parameter}' because {reason}."
                            )
                            .into(),
                        ),
                    ),
                    ("InnerException".into(), Value::Null),
                ]),
                &format!("Cannot bind argument to parameter '{parameter}' because {reason}."),
                Value::Null,
            ),
        )))
    };
    if value.is_null_like() {
        return invalid("NullNotAllowed", "it is null");
    }
    let values = flatten_value(value.clone());
    if values.is_empty() {
        return invalid("EmptyArrayNotAllowed", "it is an empty array");
    }
    for value in &values {
        if value.is_null_like() {
            return invalid("NullNotAllowed", "it is null");
        }
        if matches!(value.base_value(), Value::String(text) if text.to_string().is_empty()) {
            return invalid("EmptyStringNotAllowed", "it is an empty string");
        }
    }
    Ok(values)
}

impl Engine {
    pub(super) fn convert_path(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, PARAMETERS)?;
        let force = bound.switch("Force");
        let path = bound.value("Path");
        let literal_path = bound.value("LiteralPath");
        let mut paths = Vec::new();
        match (path, literal_path) {
            (Some(path), None) if !has_upstream => {
                for value in mandatory_strings(COMMAND, "Path", path)? {
                    paths.push(fs_paths::path_text(&value)?);
                }
            }
            (None, Some(path)) if !has_upstream => {
                for value in mandatory_strings(COMMAND, "LiteralPath", path)? {
                    paths.push((fs_paths::path_text(&value)?.0, true));
                }
            }
            (None, None) if has_upstream => {
                for value in input {
                    if value.is_null_like() {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Convert-Path of a null pipeline object",
                        }
                        .into());
                    }
                    paths.push(fs_paths::path_text(value)?);
                }
            }
            _ => {
                return Err(RuntimeError::NotImplemented {
                    feature: "Convert-Path without exactly one path source",
                }
                .into());
            }
        }
        let mut outputs = Vec::new();
        for (path, literal) in paths {
            let result = fs_paths::resolve(COMMAND, &path, literal, force);
            if let Some(found) = self.cmdlet_result(result, &bound.named)? {
                outputs.extend(found.into_iter().map(|path| Value::String(path.into())));
            }
        }
        Ok(outputs)
    }
}
