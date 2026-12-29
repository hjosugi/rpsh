//! `Split-Path` and `Resolve-Path`.

use super::command_arguments::PreparedArguments;
use super::function_drive::option;
use super::{
    ArgumentBinding, Engine, EngineError, errors, expand_glob, flatten_value, fs_paths, ops,
};
use rpsh_runtime::{RuntimeError, Value};
use std::path::Path;

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The paths a cmdlet was given, by name, position or pipeline.
fn given_paths(
    positional: &[Value],
    named: &[(String, Value)],
    pipeline: Option<&[Value]>,
    command: &'static str,
) -> Result<Vec<String>, EngineError> {
    let given = option(named, &["path", "literalpath"]).or_else(|| positional.first());
    let values: Vec<Value> = match (given, pipeline) {
        (Some(value), None) if positional.len() <= 1 => flatten_value(value.clone()),
        (None, Some(input)) => input.to_vec(),
        _ => return Err(refused(command)),
    };
    let paths: Vec<String> = values.iter().map(ToString::to_string).collect();
    if paths.iter().any(String::is_empty) {
        return Err(refused(command));
    }
    Ok(paths)
}

/// The `name:` in front of a path, if it has one.
fn qualifier(path: &str) -> Option<&str> {
    let end = path.find(['/', '\\']).unwrap_or(path.len());
    let colon = path[..end].find(':')?;
    (colon > 0).then(|| &path[..=colon])
}

/// The parts before and after the last separator of an unqualified path.
fn parent_and_leaf(path: &str) -> Result<(String, String), EngineError> {
    let path = path.replace('\\', "/");
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(refused("Split-Path of a root"));
    }
    Ok(match trimmed.rsplit_once('/') {
        Some((parent, leaf)) => (parent.to_owned(), leaf.to_owned()),
        None => (String::new(), trimmed.to_owned()),
    })
}

/// `Path.GetFileNameWithoutExtension` and `Path.GetExtension`.
fn base_and_extension(leaf: &str) -> (&str, &str) {
    match leaf.rfind('.') {
        Some(at) if at + 1 < leaf.len() => (&leaf[..at], &leaf[at..]),
        Some(at) => (&leaf[..at], ""),
        None => (leaf, ""),
    }
}

/// A path as seen from the current directory.
fn relative_to(here: &Path, target: &Path) -> String {
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .skip(1)
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    let (here, target) = (parts(here), parts(target));
    let mut common = here
        .iter()
        .zip(&target)
        .take_while(|(left, right)| left == right)
        .count();
    if target.len() == here.len() && common == here.len() {
        common = common.saturating_sub(1);
    }
    let up = here.len() - common;
    let rest = target[common..].join("/");
    if up == 0 {
        format!("./{rest}")
    } else {
        format!("{}{rest}", "../".repeat(up))
    }
}

impl Engine {
    pub(super) fn split_path(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        const SWITCHES: [&str; 8] = [
            "leaf",
            "leafbase",
            "parent",
            "qualifier",
            "noqualifier",
            "extension",
            "isabsolute",
            "resolve",
        ];
        let (positional, named) = self.evaluate_arguments_matching(arguments, |name| {
            if SWITCHES.contains(&name.to_ascii_lowercase().as_str()) {
                ArgumentBinding::Switch
            } else {
                ArgumentBinding::Named
            }
        })?;
        let on = |wanted: &str| option(&named, &[wanted]).is_some_and(ops::is_true);
        if SWITCHES[..7].iter().filter(|name| on(name)).count() > 1 {
            return Err(refused("Split-Path with these switches together"));
        }
        let mut paths = given_paths(&positional, &named, pipeline, "Split-Path with these paths")?;
        if on("resolve") {
            let mut found = Vec::new();
            for path in paths {
                if qualifier(&path).is_some() {
                    return Err(refused("Split-Path -Resolve of a drive"));
                }
                if path.contains(['*', '?']) {
                    found.extend(expand_glob(&path));
                } else if Path::new(&path).exists() {
                    found.push(path);
                } else {
                    self.report_missing_path("Split-Path", &path)?;
                }
            }
            paths = found;
        }
        let mut outputs = Vec::new();
        for path in paths {
            let drive = qualifier(&path);
            if on("qualifier") {
                match drive {
                    Some(drive) => outputs.push(text(drive)),
                    None => {
                        let message = format!(
                            "Cannot parse path because path '{path}' does not have a qualifier specified."
                        );
                        let record = errors::error_record(
                            "ParsePathFormatError,Microsoft.PowerShell.Commands.SplitPathCommand",
                            &format!(
                                "InvalidArgument: ({path}:String) [Split-Path], FormatException"
                            ),
                            "System.FormatException",
                            &message,
                            &message,
                        );
                        self.report_record(record)?;
                    }
                }
                continue;
            }
            if on("noqualifier") {
                let rest = drive.map_or("", |drive| &path[drive.len()..]);
                outputs.push(text(if rest.is_empty() { &path } else { rest }));
                continue;
            }
            if on("isabsolute") {
                outputs.push(Value::Bool(path.starts_with('/') || drive.is_some()));
                continue;
            }
            // Only `drive:name` is known among qualified paths.
            let (parent, leaf) = match drive {
                Some(drive) => {
                    let rest = &path[drive.len()..];
                    if rest.contains([':', '/', '\\']) {
                        return Err(refused("Split-Path of a path under a drive"));
                    }
                    (String::new(), rest.to_owned())
                }
                None => parent_and_leaf(&path)?,
            };
            let wants_leaf = on("leaf") || on("leafbase") || on("extension");
            if wants_leaf && matches!(leaf.as_str(), "." | "..") {
                return Err(refused("Split-Path of the name a `.` or `..` stands for"));
            }
            let (base, extension) = base_and_extension(&leaf);
            outputs.push(text(if on("leaf") {
                &leaf
            } else if on("leafbase") {
                base
            } else if on("extension") {
                extension
            } else {
                &parent
            }));
        }
        Ok(outputs)
    }

    pub(super) fn resolve_path(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |name| {
            if name.eq_ignore_ascii_case("relative") {
                ArgumentBinding::Switch
            } else {
                ArgumentBinding::Named
            }
        })?;
        let relative = option(&named, &["relative"]).is_some_and(ops::is_true);
        let paths = given_paths(
            &positional,
            &named,
            pipeline,
            "Resolve-Path with these paths",
        )?;
        let here = super::location::path();
        if here.is_empty() {
            return Err(refused("Resolve-Path without a location"));
        }
        let mut outputs = Vec::new();
        for path in paths {
            let mut found = if path.contains(['*', '?']) {
                expand_glob(&path)
            } else {
                vec![path.clone()]
            };
            found.sort();
            for path in found {
                // The path stays as written through links; only `.` and `..`
                // are removed. The canonical lookup only tells that it exists.
                if std::fs::canonicalize(&path).is_err() {
                    self.report_missing_path("Resolve-Path", &path)?;
                    continue;
                }
                let resolved = fs_paths::full_path(&path);
                let resolved = Path::new(&resolved);
                outputs.push(if relative {
                    text(&relative_to(Path::new(&here), resolved))
                } else {
                    Value::object(vec![(
                        "Path".to_owned(),
                        text(resolved.to_string_lossy().as_ref()),
                    )])
                });
            }
        }
        Ok(outputs)
    }
}
