//! Import-LocalizedData. Upstream: `ImportLocalizedData`
//! (`Microsoft.PowerShell.Commands.Utility`). The data file is run only after
//! every statement in it is known to be constant data or a
//! `ConvertFrom-StringData` call on constants.

use std::path::{Component, Path, PathBuf};

use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{CommandArgument, PipelineCommand, Statement};

use super::data_file::{Data, classify};
use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, ScriptException, encoding, errors,
    functions, parse,
};

const COMMAND: &str = "Microsoft.PowerShell.Commands.ImportLocalizedData";

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn error(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Option<&str>,
) -> EngineError {
    let reason = exception_type.rsplit('.').next().unwrap_or(exception_type);
    let subject = target.map_or_else(|| "(:)".to_owned(), |target| format!("({target}:String)"));
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},{COMMAND}"),
        &format!("{category}: {subject} [Import-LocalizedData], {reason}"),
        exception,
        message,
        target.map_or(Value::Null, |target| Value::String(target.into())),
    )))
}

/// The spelling `CultureInfo.GetCultureInfo` gives a well-formed name. The
/// empty name is the invariant culture.
fn culture_name(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some(String::new());
    }
    let mut parts = Vec::new();
    for (index, part) in name.split('-').enumerate() {
        let alphabetic = part.bytes().all(|byte| byte.is_ascii_alphabetic());
        parts.push(match (index, part.len()) {
            (0, 2 | 3) if alphabetic => part.to_ascii_lowercase(),
            (1, 2) if alphabetic => part.to_ascii_uppercase(),
            (1, 3) if part.bytes().all(|byte| byte.is_ascii_digit()) => part.to_owned(),
            _ => return None,
        });
    }
    // Chinese cultures have script parents that the name does not spell.
    (parts.len() <= 2 && parts[0] != "zh").then(|| parts.join("-"))
}

/// `Path.GetFullPath`: absolute, with `.` and `..` folded away.
pub(super) fn full_path(path: &Path) -> PathBuf {
    // A relative path goes from the location as PowerShell spells it, which
    // keeps the name of a symbolic link it was reached through.
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        let base = super::location::path();
        if base.is_empty() {
            std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
        } else {
            std::path::Path::new(&base).join(path)
        }
    };
    let mut full = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                full.pop();
            }
            other => full.push(other),
        }
    }
    full
}

/// Refuse anything a data section might treat differently from a script.
fn check_data(statement: &Statement) -> Result<(), EngineError> {
    let refusal = || refuse("this localized data file statement");
    let constant = |expr| matches!(classify(expr), Some(Data::Constant));
    let (name, arguments) = match statement {
        Statement::Expression(expr) if constant(expr) => return Ok(()),
        Statement::Command {
            name, arguments, ..
        } => (name, arguments),
        Statement::Pipeline { commands, .. } => match commands.as_slice() {
            [PipelineCommand::Command { name, arguments }] => (name, arguments),
            _ => return Err(refusal()),
        },
        _ => return Err(refusal()),
    };
    if !name.eq_ignore_ascii_case("ConvertFrom-StringData") {
        return Err(refusal());
    }
    for argument in arguments {
        let ok = match argument {
            CommandArgument::Value(expr) => constant(expr),
            CommandArgument::Parameter { name, value, .. } => {
                name.eq_ignore_ascii_case("StringData") && value.as_ref().is_none_or(constant)
            }
            CommandArgument::Bareword(_) => true,
            CommandArgument::Splat(_) => false,
        };
        if !ok {
            return Err(refusal());
        }
    }
    Ok(())
}

impl Engine {
    pub(super) fn import_localized_data(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            functions::common_binding(&key.to_ascii_lowercase()).unwrap_or(ArgumentBinding::Named)
        })?;
        if positional.len() > 2 {
            return Err(refuse("this Import-LocalizedData argument"));
        }
        let mut positional = positional.into_iter();
        let (mut variable, mut culture) = (positional.next(), positional.next());
        let (mut base, mut file) = (None, None);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "bindingvariable" | "variable" => variable = Some(value.clone()),
                "uiculture" => culture = Some(value.clone()),
                "basedirectory" => base = Some(value.to_string()),
                "filename" => file = Some(value.to_string()),
                "erroraction" | "ea" => {}
                _ => return Err(refuse("this Import-LocalizedData parameter")),
            }
        }
        let variable = variable
            .filter(|value| !value.is_null_like())
            .map(|value| value.to_string())
            .filter(|name| !name.is_empty());
        if let Some(name) = &variable
            && name.contains(':')
        {
            let valid = name.split_once(':').is_some_and(|(scope, rest)| {
                !rest.is_empty()
                    && ["global", "local", "script", "private"]
                        .iter()
                        .any(|known| scope.eq_ignore_ascii_case(known))
            });
            if !valid {
                return Err(error(
                    "ImportLocalizedData",
                    "InvalidArgument",
                    "System.Management.Automation.PSInvalidOperationException",
                    &format!("The BindingVariable name '{name}' is invalid."),
                    None,
                ));
            }
        }

        let script = self.source_file.as_ref().map(ToString::to_string);
        let file = file.filter(|name| !name.is_empty());
        if file.as_ref().is_some_and(|name| name.contains('/')) {
            let failure = error(
                "InvalidOperation",
                "InvalidOperation",
                "System.Management.Automation.PSInvalidOperationException",
                "The argument for the FileName parameter should not contain a path.",
                None,
            );
            self.cmdlet_result::<()>(Err(failure), &named)?;
            return Ok(Vec::new());
        }
        let Some(file) = file.or_else(|| script.clone()) else {
            return Err(error(
                "InvalidOperation",
                "InvalidOperation",
                "System.Management.Automation.PSInvalidOperationException",
                "The FileName parameter was not specified. The FileName parameter is required when Import-LocalizedData is not called from a script file.",
                None,
            ));
        };
        let Some(stem) = Path::new(&file).file_stem() else {
            return Err(refuse("this Import-LocalizedData file name"));
        };
        let file = format!("{}.psd1", stem.to_string_lossy());

        let script_directory = script
            .as_deref()
            .and_then(|script| Path::new(script).parent());
        let base = match base.filter(|base| !base.is_empty()) {
            Some(base) => full_path(Path::new(&base)),
            None => full_path(script_directory.unwrap_or_else(|| Path::new("."))),
        };
        let culture = match culture.filter(|value| !value.is_null_like()) {
            Some(value) => value.to_string(),
            None => self
                .variables
                .get("PSUICulture")
                .map_or_else(|| "en-US".to_owned(), |value| value.to_string()),
        };
        let Some(culture) = culture_name(&culture) else {
            return Err(refuse("this Import-LocalizedData culture name"));
        };
        let directory = if culture.is_empty() {
            base.clone()
        } else {
            base.join(&culture)
        };
        let parent = culture.split_once('-').map(|(language, _)| language);
        let candidates = [
            Some(culture.as_str()).filter(|name| !name.is_empty()),
            parent,
            Some(""),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .map(|name| {
                if name.is_empty() {
                    base.join(&file)
                } else {
                    base.join(name).join(&file)
                }
            })
            .find(|path| path.is_file());
        let Some(found) = found else {
            let target = directory.join(&file);
            let failure = error(
                "ImportLocalizedData",
                "ObjectNotFound",
                "System.Management.Automation.PSInvalidOperationException",
                &format!(
                    "Cannot find the PowerShell data file '{file}' in directory '{}', or in any parent culture directories.",
                    directory.display()
                ),
                Some(&target.to_string_lossy()),
            );
            self.cmdlet_result::<()>(Err(failure), &named)?;
            return Ok(Vec::new());
        };

        let bytes = std::fs::read(&found)
            .map_err(|_| refuse("Import-LocalizedData cannot read this file"))?;
        let source = encoding::decode_with_bom(&bytes).into_owned();
        let parsed = parse(&source).map_err(|_| refuse("this localized data file"))?;
        let Some(statements) = parsed.single_clause() else {
            return Err(refuse("this localized data file"));
        };
        for statement in statements {
            check_data(statement)?;
        }
        let mut outputs = self.collect_statements(statements, false)?;
        let data = match outputs.len() {
            0 => Value::Null,
            1 => outputs.pop().unwrap_or(Value::Null),
            _ => Value::array(outputs),
        };
        match variable {
            Some(name) => {
                self.assign_variable(&name, data)?;
                Ok(Vec::new())
            }
            None if data.is_null_like() => Ok(Vec::new()),
            None => Ok(vec![data]),
        }
    }
}
