//! Join-Path. Upstream: `CombinePathCommand` and
//! `NavigationCmdletProvider.MakePath`.

use std::path::MAIN_SEPARATOR;

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, cmdlet_params::Param, convert_path::mandatory_strings,
    flatten_value, fs_paths,
};

const COMMAND: (&str, &str) = ("Join-Path", "Microsoft.PowerShell.Commands.JoinPathCommand");

const PARAMETERS: &[Param] = &[
    Param::value("Path", Some(0)).alias(&["PSPath"]),
    Param::value("ChildPath", Some(1)),
    Param::rest("AdditionalChildPath"),
    Param::value("Extension", None),
    Param::switch("Resolve"),
    Param::unsupported("Credential"),
];

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &Value) -> Result<String, EngineError> {
    match value.base_value() {
        Value::Null | Value::AutomationNull => Ok(String::new()),
        Value::String(_)
        | Value::Bool(_)
        | Value::Char(_)
        | Value::Int32(_)
        | Value::Int64(_)
        | Value::Double(_)
        | Value::Decimal(_) => Ok(value.to_string()),
        Value::Object(entries)
            if entries.entries().iter().any(|(key, value)| {
                key == "__TypeName"
                    && matches!(
                        value.to_string().as_str(),
                        "System.IO.FileInfo"
                            | "System.IO.DirectoryInfo"
                            | "System.Management.Automation.PathInfo"
                    )
            }) =>
        {
            let full = value.to_string();
            if full.starts_with('/') {
                Ok(full)
            } else {
                Err(refuse("this Join-Path argument"))
            }
        }
        _ => Err(refuse("this Join-Path argument")),
    }
}

/// Join two parts the way the providers do, with either separator accepted.
fn make_path(parent: &str, child: &str) -> String {
    let other = if MAIN_SEPARATOR == '/' { '\\' } else { '/' };
    let unify = |part: &str| part.replace(other, std::path::MAIN_SEPARATOR_STR);
    if parent.is_empty() {
        return unify(child);
    }
    if child.is_empty() || child == std::path::MAIN_SEPARATOR_STR {
        let mut joined = parent.to_owned();
        if !joined.ends_with(MAIN_SEPARATOR) {
            joined.push(MAIN_SEPARATOR);
        }
        return joined;
    }
    let mut joined = unify(parent);
    let child = unify(child);
    if !joined.ends_with(MAIN_SEPARATOR) {
        joined.push(MAIN_SEPARATOR);
    }
    joined.push_str(child.strip_prefix(MAIN_SEPARATOR).unwrap_or(&child));
    joined
}

/// `Path.ChangeExtension`, where an empty extension removes the old one.
fn change_extension(path: &str, extension: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let end = match path.rfind(['.', MAIN_SEPARATOR]) {
        Some(at) if path[at..].starts_with('.') => at,
        _ => path.len(),
    };
    let stem = &path[..end];
    match extension {
        "" => stem.to_owned(),
        dotted if dotted.starts_with('.') => format!("{stem}{dotted}"),
        bare => format!("{stem}.{bare}"),
    }
}

/// Only drives that join like a file system path are handled.
fn check_drive(path: &str) -> Result<(), EngineError> {
    if path.contains("::") {
        return Err(refuse("Join-Path with a provider-qualified path"));
    }
    if cfg!(windows) {
        return Ok(());
    }
    let first = path.split(['/', '\\']).next().unwrap_or_default();
    match first.split_once(':') {
        Some((drive, _))
            if !["env", "variable", "function", "alias", "temp"]
                .contains(&drive.to_ascii_lowercase().as_str()) =>
        {
            Err(refuse("Join-Path with this drive"))
        }
        _ => Ok(()),
    }
}

/// The -Path a piped object supplies.
fn piped_path(value: &Value) -> Result<Value, EngineError> {
    let Value::Object(entries) = value.base_value() else {
        return Ok(value.clone());
    };
    let entries = entries.entries();
    let named = |name: &str| {
        entries
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    };
    // Other properties would bind other parameters.
    match named("Path") {
        Some(path @ Value::String(_))
            if ["PSPath", "ChildPath", "AdditionalChildPath"]
                .iter()
                .all(|name| named(name).is_none()) =>
        {
            Ok(path.clone())
        }
        _ => Err(refuse("this Join-Path pipeline object")),
    }
}

impl Engine {
    pub(super) fn join_path(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, PARAMETERS)?;
        let mut paths = Vec::new();
        match (bound.value("Path"), has_upstream) {
            (Some(path), false) => paths = mandatory_strings(COMMAND, "Path", path)?,
            (None, true) => {
                for value in input {
                    let path = piped_path(value)?;
                    paths.extend(mandatory_strings(COMMAND, "Path", &path)?);
                }
            }
            _ => return Err(refuse("Join-Path without one path source")),
        }
        let Some(child) = bound.value("ChildPath") else {
            return Err(refuse("Join-Path without a child path"));
        };
        let mut rest = String::new();
        let children = [Some(child), bound.value("AdditionalChildPath")];
        for value in children.into_iter().flatten() {
            for part in flatten_value(value.clone()) {
                rest = make_path(&rest, &text(&part)?);
            }
        }
        let extension = bound.value("Extension").map(text).transpose()?;

        let mut output = Vec::new();
        for path in paths {
            let path = text(&path)?;
            check_drive(&path)?;
            let mut joined = make_path(&path, &rest);
            if let Some(extension) = &extension {
                joined = change_extension(&joined, extension);
            }
            if !bound.switch("Resolve") {
                output.push(Value::String(joined.into()));
                continue;
            }
            let resolved = fs_paths::resolve(COMMAND, &joined, false, false);
            if let Some(found) = self.cmdlet_result(resolved, &bound.named)? {
                output.extend(found.into_iter().map(|path| Value::String(path.into())));
            }
        }
        Ok(output)
    }
}
