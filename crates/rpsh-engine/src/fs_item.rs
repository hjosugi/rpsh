//! Members of FileInfo and DirectoryInfo objects that are read when asked for,
//! so that they do not change how the objects are listed.

use std::path::Path;

use rpsh_runtime::{RuntimeError, Value};

use super::item_value;

const FILE: &str = "System.IO.FileInfo";
const DIRECTORY: &str = "System.IO.DirectoryInfo";
const PROVIDER: &str = "Microsoft.PowerShell.Core\\FileSystem::";

/// Properties of these objects that are not produced yet. Reading one must not
/// look like reading an empty value.
const MISSING: &[&str] = &[
    "creationtime",
    "creationtimeutc",
    "lastaccesstime",
    "lastaccesstimeutc",
    "lastwritetime",
    "lastwritetimeutc",
    "linktarget",
    "psdrive",
    "psprovider",
    "resolvedtarget",
    "versioninfo",
    "unixfilemode",
    "user",
    "group",
    "size",
];

fn entry<'a>(entries: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    entries
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

/// .NET's split of a file name: everything from the last dot is the extension,
/// also when the dot comes first.
pub(super) fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot + 1 < name.len() => name.split_at(dot),
        _ => (name, ""),
    }
}

/// The full path of a file system object, and whether it is a directory.
fn full_name(entries: &[(String, Value)]) -> Option<(String, bool)> {
    let Some(Value::String(kind)) = entry(entries, "__TypeName") else {
        return None;
    };
    let directory = match kind.as_ascii() {
        Some(FILE) => false,
        Some(DIRECTORY) => true,
        _ => return None,
    };
    let Some(Value::String(full)) = entry(entries, "FullName") else {
        return None;
    };
    let full = full.to_string();
    full.starts_with('/').then_some((full, directory))
}

/// ToString of a file system object.
pub(super) fn method(
    entries: &[(String, Value)],
    name: &str,
    arguments: &[Value],
) -> Option<Value> {
    if !arguments.is_empty() || !name.eq_ignore_ascii_case("ToString") {
        return None;
    }
    full_name(entries).map(|(full, _)| Value::String(full.as_str().into()))
}

pub(super) fn member(
    entries: &[(String, Value)],
    name: &str,
) -> Option<Result<Value, RuntimeError>> {
    let (full, directory) = full_name(entries)?;
    if entry(entries, name).is_some() {
        return None;
    }
    let path = Path::new(&full);
    let leaf = path
        .file_name()
        .map_or_else(|| full.clone(), |leaf| leaf.to_string_lossy().into_owned());
    let parent = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned());
    let text = |text: &str| Value::String(text.into());
    let value = match name.to_ascii_lowercase().as_str() {
        "name" | "pschildname" => text(&leaf),
        "basename" if directory => text(&leaf),
        "basename" => text(split_name(&leaf).0),
        "extension" => text(split_name(&leaf).1),
        "psiscontainer" => Value::Bool(directory),
        // Upstream caches this when the object is made, from a path that exists.
        "exists" => Value::Bool(true),
        "pspath" => text(&format!("{PROVIDER}{full}")),
        "psparentpath" => text(
            &parent
                .map(|parent| format!("{PROVIDER}{parent}"))
                .unwrap_or_default(),
        ),
        "directoryname" if !directory => parent.map_or(Value::Null, |parent| text(&parent)),
        "directory" if !directory => parent.map_or(Value::Null, |parent| item_value(&parent)),
        "parent" if directory => parent.map_or(Value::Null, |parent| item_value(&parent)),
        "length" if !directory => match std::fs::metadata(path) {
            Ok(data) => Value::Int64(data.len() as i64),
            Err(_) => {
                return Some(Err(RuntimeError::NotImplemented {
                    feature: "the length of a file that cannot be read",
                }));
            }
        },
        lower if MISSING.contains(&lower) => {
            return Some(Err(RuntimeError::NotImplemented {
                feature: "this file system item property",
            }));
        }
        _ => return None,
    };
    Some(Ok(value))
}
