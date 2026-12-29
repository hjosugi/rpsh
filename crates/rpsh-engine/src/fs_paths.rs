//! -Path and -LiteralPath for the FileSystem provider: provider qualifiers,
//! the Temp: drive, lexical normalization and wildcard expansion. Upstream:
//! `LocationGlobber`.

use std::cmp::Ordering;

use rpsh_runtime::{PsString, RuntimeError, Value, culture, wildcard};

use super::{EngineError, ScriptException, errors, hidden_type};

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// A non-terminating cmdlet error with a .NET exception and a target object.
pub(super) fn cmdlet_error(
    command: (&str, &str),
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let (cmdlet, class) = command;
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    let short = exception_type.rsplit('.').next().unwrap_or(exception_type);
    let target_text = target.to_string();
    let target_type = if matches!(target, Value::Null) {
        ""
    } else {
        "String"
    };
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},{class}"),
        &format!("{category}: ({target_text}:{target_type}) [{cmdlet}], {short}"),
        exception,
        message,
        target,
    )))
}

pub(super) fn path_not_found(command: (&str, &str), full: &str) -> EngineError {
    cmdlet_error(
        command,
        "PathNotFound",
        "ObjectNotFound",
        "System.Management.Automation.ItemNotFoundException",
        &format!("Cannot find path '{full}' because it does not exist."),
        Value::String(full.into()),
    )
}

/// One element of a -Path argument or one pipeline object: its text, and
/// whether the object itself demands literal interpretation.
pub(super) fn path_text(value: &Value) -> Result<(String, bool), EngineError> {
    match value.base_value() {
        Value::String(text) => Ok((text.to_string(), false)),
        Value::Int32(number) => Ok((number.to_string(), false)),
        Value::Int64(number) => Ok((number.to_string(), false)),
        Value::Object(entries) => {
            let entries = entries.entries();
            let member = |name: &str| {
                entries
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.to_string())
            };
            if let Some(path) = member("PSPath").or_else(|| member("LiteralPath")) {
                return Ok((path, true));
            }
            let item = matches!(
                hidden_type(value.base_value()).as_deref(),
                Some("System.IO.FileInfo" | "System.IO.DirectoryInfo")
            );
            if item {
                return match member("FullName") {
                    Some(full) if full.starts_with('/') => Ok((full, true)),
                    _ => Err(refuse("an item object without a full path")),
                };
            }
            member("Path")
                .map(|path| (path, false))
                .ok_or_else(|| refuse("a path from this object"))
        }
        _ => Err(refuse("a path from this value")),
    }
}

/// The FileSystem provider path of `input`, before wildcard expansion.
pub(super) fn provider_path(command: (&str, &str), input: &str) -> Result<String, EngineError> {
    let mut path = input;
    if let Some((provider, rest)) = input.split_once("::") {
        let short = ["Microsoft.PowerShell.Core\\", "Microsoft.PowerShell.Core/"]
            .iter()
            .find_map(|module| {
                provider
                    .get(..module.len())
                    .filter(|start| start.eq_ignore_ascii_case(module))
                    .map(|_| &provider[module.len()..])
            })
            .unwrap_or(provider);
        if short.eq_ignore_ascii_case("FileSystem") {
            path = rest;
        } else if ["Alias", "Environment", "Function", "Variable"]
            .iter()
            .any(|known| short.eq_ignore_ascii_case(known))
        {
            return Err(refuse("paths of this provider"));
        } else {
            return Err(cmdlet_error(
                command,
                "ProviderNotFound",
                "ObjectNotFound",
                "System.Management.Automation.ProviderNotFoundException",
                &format!("Cannot find a provider with the name '{provider}'."),
                Value::String(provider.into()),
            ));
        }
    }
    let mut path = path.replace('\\', "/");
    if let Some((drive, rest)) = path.split_once(':')
        && !drive.is_empty()
        && !drive.contains('/')
    {
        if drive.eq_ignore_ascii_case("Temp") {
            // Path.GetTempPath: TMPDIR, or /tmp.
            let root = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
            let root = root.trim_end_matches('/');
            path = normalize(&format!("{root}/{}", rest.trim_start_matches('/')));
            // The drive root keeps its separator.
            if path.trim_end_matches('/') == root {
                path = format!("{root}/");
            }
            return Ok(path);
        } else if ["Alias", "Env", "Function", "Variable"]
            .iter()
            .any(|known| drive.eq_ignore_ascii_case(known))
        {
            return Err(refuse("paths of this provider"));
        } else {
            return Err(cmdlet_error(
                command,
                "DriveNotFound",
                "ObjectNotFound",
                "System.Management.Automation.DriveNotFoundException",
                &format!("Cannot find drive. A drive with the name '{drive}' does not exist."),
                Value::String(drive.into()),
            ));
        }
    }
    let (base, rest) = if let Some(rest) = path.strip_prefix('~') {
        if !rest.is_empty() && !rest.starts_with('/') {
            return Ok(absolute(&path));
        }
        let Ok(home) = std::env::var("HOME") else {
            return Err(refuse("~ without HOME"));
        };
        (home, rest.trim_start_matches('/').to_owned())
    } else {
        if path.starts_with('/') {
            return Ok(normalize(&path));
        }
        let mut rest = path.as_str();
        while let Some(stripped) = rest.strip_prefix("./") {
            rest = stripped;
        }
        let Ok(current) = std::env::current_dir() else {
            return Err(refuse("a relative path without a current directory"));
        };
        let Some(current) = current.to_str() else {
            return Err(refuse("a current directory that is not UTF-8"));
        };
        (current.to_owned(), rest.to_owned())
    };
    if rest.is_empty() {
        return Ok(normalize(&base));
    }
    Ok(normalize(&format!("{}/{rest}", base.trim_end_matches('/'))))
}

/// `path` as an absolute path, without `.` and `..`.
pub(super) fn full_path(path: &str) -> String {
    if path.starts_with('/') {
        normalize(path)
    } else {
        absolute(path)
    }
}

fn absolute(relative: &str) -> String {
    let base = std::env::current_dir()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    normalize(&format!("{}/{relative}", base.trim_end_matches('/')))
}

/// Resolve `.`, `..` and repeated separators as text. A trailing separator
/// and a leading `//` survive.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let root = if path.starts_with("//") && !path.starts_with("///") {
        "//"
    } else {
        "/"
    };
    let mut normalized = format!("{root}{}", parts.join("/"));
    if path.ends_with('/') && !parts.is_empty() {
        normalized.push('/');
    }
    normalized
}

/// PowerShell treats `]` as a wildcard character too.
pub(super) fn has_wildcard(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '*' | '?' | '[' | ']' => return true,
            '`' => {
                chars.next();
            }
            _ => {}
        }
    }
    false
}

/// Remove the backticks of a pattern in which every wildcard is escaped.
fn unescape(text: &str) -> Result<String, EngineError> {
    let mut output = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '`' {
            match chars.next() {
                Some(next @ ('*' | '?' | '[' | ']')) => output.push(next),
                _ => return Err(refuse("this escaped path")),
            }
        } else {
            output.push(ch);
        }
    }
    Ok(output)
}

/// The order the FileSystem provider lists names in.
pub(super) fn compare_names(left: &str, right: &str) -> Result<Ordering, RuntimeError> {
    culture::compare(
        &PsString::from(left),
        &PsString::from(right),
        &culture::current_locale(),
        false,
    )
    .map(|order| order.then_with(|| left.cmp(right)))
}

/// Directories first, then files, each in name order.
fn children(
    directory: &str,
    pattern: &str,
    force: bool,
) -> Result<Vec<(String, bool)>, EngineError> {
    let mut directories = Vec::new();
    let mut files = Vec::new();
    let Ok(matcher) = wildcard::Matcher::new(&PsString::from(pattern), 2) else {
        return Err(refuse("this wildcard pattern"));
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Err(refuse("a wildcard over an unreadable directory"));
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return Err(refuse("a wildcard over an unreadable directory"));
        };
        let Ok(name) = entry.file_name().into_string() else {
            return Err(refuse("a file name that is not UTF-8"));
        };
        if !force && name.starts_with('.') {
            continue;
        }
        if !matcher.is_match(Some(&PsString::from(name.as_str())))? {
            continue;
        }
        if entry.path().is_dir() {
            directories.push(name);
        } else {
            files.push(name);
        }
    }
    let mut failure = None;
    for names in [&mut directories, &mut files] {
        names.sort_by(|left, right| {
            compare_names(left, right).unwrap_or_else(|error| {
                failure = Some(error);
                Ordering::Equal
            })
        });
    }
    if let Some(error) = failure {
        return Err(error.into());
    }
    Ok(directories
        .into_iter()
        .map(|name| (name, true))
        .chain(files.into_iter().map(|name| (name, false)))
        .collect())
}

fn exists(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    let trimmed = if trimmed.is_empty() { "/" } else { trimmed };
    std::fs::symlink_metadata(trimmed).is_ok()
}

/// The existing items `input` names, as full provider paths. A wildcard that
/// matches nothing yields none; a missing literal path is an error.
pub(super) fn resolve(
    command: (&str, &str),
    input: &str,
    literal: bool,
    force: bool,
) -> Result<Vec<String>, EngineError> {
    let full = provider_path(command, input)?;
    if literal {
        // A missing literal path is reported as it was written.
        return if exists(&full) {
            Ok(vec![full])
        } else {
            Err(path_not_found(command, input))
        };
    }
    if !has_wildcard(&full) && !full.contains('`') {
        return if exists(&full) {
            Ok(vec![full])
        } else {
            Err(path_not_found(command, &full))
        };
    }
    if !has_wildcard(&full) {
        let full = unescape(&full)?;
        return if exists(&full) {
            Ok(vec![full])
        } else {
            Err(path_not_found(command, &full))
        };
    }
    if full.contains('`') {
        return Err(refuse("a wildcard path with escapes"));
    }
    let directory_only = full.len() > 1 && full.ends_with('/');
    let segments: Vec<&str> = full.split('/').filter(|part| !part.is_empty()).collect();
    let first = segments
        .iter()
        .position(|segment| has_wildcard(segment))
        .unwrap_or(segments.len());
    let prefix = format!("/{}", segments[..first].join("/"));
    if !exists(&prefix) {
        return Err(path_not_found(command, &prefix));
    }
    let mut matches = vec![prefix];
    for (index, segment) in segments.iter().enumerate().skip(first) {
        let leaf = index + 1 == segments.len();
        let mut next = Vec::new();
        for parent in matches {
            let parent_slash = if parent.ends_with('/') {
                parent.clone()
            } else {
                format!("{parent}/")
            };
            if has_wildcard(segment) {
                if !std::path::Path::new(&parent).is_dir() {
                    continue;
                }
                for (name, is_directory) in children(&parent, segment, force)? {
                    if is_directory || (leaf && !directory_only) {
                        next.push(format!("{parent_slash}{name}"));
                    }
                }
            } else {
                let child = format!("{parent_slash}{segment}");
                if exists(&child) {
                    next.push(child);
                }
            }
        }
        matches = next;
    }
    Ok(matches)
}
