//! `System.IO.Path`, `File` and `Directory`, with .NET's Unix path rules.
//!
//! A relative path is taken from the process directory, which `Set-Location`
//! does not change in PowerShell.
use super::{
    encoding::{Encoding, UTF8, decode_with_bom},
    flatten_value, guid_random_bytes, item_value, method_error,
};
use rpsh_runtime::{PsString, RuntimeError, Value, wildcard};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static START: OnceLock<PathBuf> = OnceLock::new();

/// Records the process directory before the first change of location.
pub(super) fn remember_start() {
    if let Ok(directory) = std::env::current_dir() {
        let _ = START.set(directory);
    }
}

fn start() -> PathBuf {
    START
        .get()
        .cloned()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn refused() -> RuntimeError {
    RuntimeError::NotImplemented {
        feature: "this System.IO call",
    }
}

fn thrown(id: &'static str, method: &str, count: usize, detail: &str) -> RuntimeError {
    method_error::invocation(id, method, count, detail)
}

/// A string parameter, to which `$null` converts as the empty string.
fn text(value: &Value) -> Result<String, RuntimeError> {
    match value {
        Value::Object(_) => match value.to_string() {
            text if text.starts_with('/') => Ok(text),
            _ => Err(refused()),
        },
        value => Ok(value.to_ps_string().to_string_lossy()),
    }
}

fn string(text: impl Into<PsString>) -> Value {
    Value::String(text.into())
}

/// Removes `.` and `..` and doubled separators from a rooted path.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let mut result = format!("/{}", parts.join("/"));
    if path.ends_with('/') && !parts.is_empty() {
        result.push('/');
    }
    result
}

fn combine(parts: &[String]) -> String {
    let mut result = String::new();
    for part in parts.iter().filter(|part| !part.is_empty()) {
        if part.starts_with('/') {
            result.clear();
        } else if !result.is_empty() && !result.ends_with('/') {
            result.push('/');
        }
        result.push_str(part);
    }
    result
}

fn join(parts: &[String]) -> String {
    let mut result = String::new();
    for part in parts.iter().filter(|part| !part.is_empty()) {
        if !result.is_empty() && !result.ends_with('/') && !part.starts_with('/') {
            result.push('/');
        }
        result.push_str(part);
    }
    result
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn extension(path: &str) -> &str {
    let name = file_name(path);
    match name.rfind('.') {
        Some(at) if at + 1 < name.len() => &name[at..],
        _ => "",
    }
}

fn directory_name(path: &str) -> Value {
    if path.is_empty() {
        return Value::Null;
    }
    let Some(at) = path.rfind('/') else {
        return string("");
    };
    let mut parent = path[..at].trim_end_matches('/').to_owned();
    if parent.is_empty() {
        if path.bytes().all(|b| b == b'/') {
            return Value::Null;
        }
        return string("/");
    }
    while parent.contains("//") {
        parent = parent.replace("//", "/");
    }
    string(parent.as_str())
}

fn temp_directory() -> String {
    let mut path = std::env::var("TMPDIR")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/tmp".to_owned());
    if !path.ends_with('/') {
        path.push('/');
    }
    path
}

fn temp_file() -> Result<Value, RuntimeError> {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    for _ in 0..32 {
        let name: String = guid_random_bytes()
            .iter()
            .take(6)
            .map(|byte| char::from(LETTERS[usize::from(*byte) % LETTERS.len()]))
            .collect();
        let path = format!("{}tmp{name}.tmp", temp_directory());
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(_) => return Ok(string(path.as_str())),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => break,
        }
    }
    Err(refused())
}

/// `System.IO.Path`.
pub(super) fn path(method: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let method = method.to_ascii_lowercase();
    Some(path_call(&method, arguments)?)
}

fn path_call(method: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let texts = || -> Result<Vec<String>, RuntimeError> {
        match arguments {
            [Value::Array(_) | Value::StringArray(_)] => flatten_value(arguments[0].clone())
                .iter()
                .map(text)
                .collect(),
            arguments => arguments.iter().map(text).collect(),
        }
    };
    let result = match (method, arguments.len()) {
        ("combine", _) => texts().map(|parts| string(combine(&parts).as_str())),
        ("join", _) => texts().map(|parts| string(join(&parts).as_str())),
        ("getfilename", 1) => text(&arguments[0]).map(|p| string(file_name(&p))),
        ("getextension", 1) => text(&arguments[0]).map(|p| string(extension(&p))),
        ("getfilenamewithoutextension", 1) => text(&arguments[0]).map(|p| {
            let name = file_name(&p);
            string(name.rfind('.').map_or(name, |at| &name[..at]))
        }),
        ("getdirectoryname", 1) => text(&arguments[0]).map(|p| directory_name(&p)),
        ("hasextension", 1) => text(&arguments[0]).map(|p| Value::Bool(!extension(&p).is_empty())),
        ("ispathrooted", 1) => text(&arguments[0]).map(|p| Value::Bool(p.starts_with('/'))),
        ("changeextension", 2) => text(&arguments[0]).and_then(|p| {
            let new = text(&arguments[1])?;
            if p.is_empty() {
                return Ok(string(""));
            }
            let name = file_name(&p);
            let stem = name
                .rfind('.')
                .map_or(p.len(), |at| p.len() - name.len() + at);
            let dot = if new.starts_with('.') { "" } else { "." };
            Ok(string(format!("{}{dot}{new}", &p[..stem]).as_str()))
        }),
        ("getfullpath", 1 | 2) => text(&arguments[0]).and_then(|p| {
            let base = match arguments.get(1) {
                Some(base) => {
                    let base = text(base)?;
                    if !base.starts_with('/') {
                        return Err(refused());
                    }
                    base
                }
                None => start().to_string_lossy().into_owned(),
            };
            if p.is_empty() {
                return Err(refused());
            }
            let full = combine(&[base, p]);
            Ok(string(normalize(&full).as_str()))
        }),
        ("gettemppath", 0) => Ok(string(temp_directory().as_str())),
        ("gettempfilename", 0) => temp_file(),
        _ => return None,
    };
    Some(result)
}

/// The full form of a path, as .NET shows it in its errors.
fn full(path: &str) -> String {
    let base = start().to_string_lossy().into_owned();
    normalize(&combine(&[base, path.to_owned()]))
}

/// The .NET exception for a failed file operation on `path`.
fn failed(error: &std::io::Error, method: &str, count: usize, path: &str) -> RuntimeError {
    let shown = full(path);
    match error.kind() {
        ErrorKind::NotFound if Path::new(&shown).parent().is_some_and(Path::is_dir) => thrown(
            "FileNotFoundException",
            method,
            count,
            &format!("Could not find file '{shown}'."),
        ),
        ErrorKind::NotFound => thrown(
            "DirectoryNotFoundException",
            method,
            count,
            &format!("Could not find a part of the path '{shown}'."),
        ),
        ErrorKind::PermissionDenied | ErrorKind::IsADirectory => thrown(
            "UnauthorizedAccessException",
            method,
            count,
            &format!("Access to the path '{shown}' is denied."),
        ),
        _ => refused(),
    }
}

fn resolved(value: &Value) -> Result<(String, PathBuf), RuntimeError> {
    let path = text(value)?;
    if path.is_empty() {
        return Err(refused());
    }
    let full = start().join(&path);
    Ok((path, full))
}

fn encoding(argument: Option<&Value>) -> Result<Encoding, RuntimeError> {
    argument.map_or(Ok(UTF8), |value| {
        Encoding::from_value(value).ok_or_else(refused)
    })
}

/// Splits text into lines at CR LF, CR or LF, as `StreamReader` does.
fn lines(text: &str) -> Vec<Value> {
    let mut result = Vec::new();
    let mut line = String::new();
    let mut characters = text.chars().peekable();
    let mut pending = false;
    while let Some(character) = characters.next() {
        if matches!(character, '\r' | '\n') {
            if character == '\r' && characters.peek() == Some(&'\n') {
                characters.next();
            }
            result.push(string(std::mem::take(&mut line).as_str()));
            pending = false;
        } else {
            line.push(character);
            pending = true;
        }
    }
    if pending {
        result.push(string(line.as_str()));
    }
    result
}

fn bytes_of(value: &Value) -> Result<Vec<u8>, RuntimeError> {
    flatten_value(value.clone())
        .iter()
        .map(|item| match item {
            Value::Byte(byte) => Ok(*byte),
            Value::Int32(number) => u8::try_from(*number).map_err(|_| refused()),
            _ => Err(refused()),
        })
        .collect()
}

fn write(path: &Path, encoding: Encoding, text: &str, append: bool) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true);
    if append {
        options.append(true);
    } else {
        options.write(true).truncate(true);
    }
    let mut file = options.open(path)?;
    let mut bytes = Vec::new();
    if !append || file.metadata()?.len() == 0 {
        bytes.extend_from_slice(encoding.preamble());
    }
    encoding.encode(text, &mut bytes);
    file.write_all(&bytes)
}

/// `System.IO.File`.
pub(super) fn file(method: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let (name, counts): (&str, &[usize]) = match method.to_ascii_lowercase().as_str() {
        "exists" => ("Exists", &[1]),
        "readalltext" => ("ReadAllText", &[1, 2]),
        "readalllines" => ("ReadAllLines", &[1, 2]),
        "readallbytes" => ("ReadAllBytes", &[1]),
        "writealltext" => ("WriteAllText", &[2, 3]),
        "appendalltext" => ("AppendAllText", &[2, 3]),
        "writealllines" => ("WriteAllLines", &[2, 3]),
        "appendalllines" => ("AppendAllLines", &[2, 3]),
        "writeallbytes" => ("WriteAllBytes", &[2]),
        "delete" => ("Delete", &[1]),
        "copy" => ("Copy", &[2, 3]),
        "move" => ("Move", &[2, 3]),
        _ => return None,
    };
    if !counts.contains(&arguments.len()) {
        return Some(Err(method_error::overload_error(name, arguments.len())));
    }
    Some(file_call(name, arguments))
}

fn file_call(name: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let count = arguments.len();
    if name == "Exists" {
        let path = text(&arguments[0])?;
        return Ok(Value::Bool(
            !path.is_empty() && std::fs::metadata(start().join(path)).is_ok_and(|m| !m.is_dir()),
        ));
    }
    let (path, target) = resolved(&arguments[0])?;
    let error = |e: std::io::Error| failed(&e, name, count, &path);
    Ok(match name {
        "ReadAllText" | "ReadAllLines" => {
            let bytes = std::fs::read(&target).map_err(error)?;
            let decoded = match arguments.get(1) {
                Some(value) => {
                    // Only UTF-8, which is also what no encoding means.
                    if !encoding(Some(value))?.is_utf8() {
                        return Err(refused());
                    }
                    decode_with_bom(&bytes).into_owned()
                }
                None => decode_with_bom(&bytes).into_owned(),
            };
            if name == "ReadAllText" {
                string(decoded.as_str())
            } else {
                Value::string_array(lines(&decoded).into_iter().map(|line| match line {
                    Value::String(line) => Some(line),
                    _ => None,
                }))
            }
        }
        "ReadAllBytes" => Value::array(
            std::fs::read(&target)
                .map_err(error)?
                .into_iter()
                .map(Value::Byte)
                .collect(),
        ),
        "WriteAllText" | "AppendAllText" => {
            let content = arguments[1].to_ps_string().to_string_lossy();
            let encoding = encoding(arguments.get(2))?;
            write(&target, encoding, &content, name == "AppendAllText").map_err(error)?;
            Value::AutomationNull
        }
        "WriteAllLines" | "AppendAllLines" => {
            let mut content = String::new();
            for line in flatten_value(arguments[1].clone()) {
                content.push_str(&line.to_ps_string().to_string_lossy());
                content.push('\n');
            }
            let encoding = encoding(arguments.get(2))?;
            write(&target, encoding, &content, name == "AppendAllLines").map_err(error)?;
            Value::AutomationNull
        }
        "WriteAllBytes" => {
            std::fs::write(&target, bytes_of(&arguments[1])?).map_err(error)?;
            Value::AutomationNull
        }
        "Delete" => {
            match std::fs::remove_file(&target) {
                Err(e)
                    if e.kind() == ErrorKind::NotFound
                        && target.parent().is_some_and(Path::is_dir) => {}
                result => result.map_err(error)?,
            }
            Value::AutomationNull
        }
        _ => {
            let (to, destination) = resolved(&arguments[1])?;
            let overwrite = arguments.get(2).is_some_and(rpsh_runtime::ops::is_true);
            let source = std::fs::metadata(&target).map_err(error)?;
            if source.is_dir() || destination.is_dir() {
                return Err(refused());
            }
            if !overwrite && destination.symlink_metadata().is_ok() {
                return Err(thrown(
                    "IOException",
                    name,
                    count,
                    &format!("The file '{}' already exists.", full(&to)),
                ));
            }
            let to_error = |e: std::io::Error| failed(&e, name, count, &to);
            if name == "Copy" {
                std::fs::copy(&target, &destination).map_err(to_error)?;
            } else {
                match std::fs::rename(&target, &destination) {
                    Err(e) if e.kind() == ErrorKind::CrossesDevices => {
                        std::fs::copy(&target, &destination).map_err(to_error)?;
                        std::fs::remove_file(&target).map_err(error)?;
                    }
                    result => result.map_err(to_error)?,
                }
            }
            Value::AutomationNull
        }
    })
}

fn listing(
    directory: &str,
    target: &Path,
    pattern: Option<&wildcard::Matcher>,
    directories: bool,
    deep: bool,
    found: &mut Vec<Value>,
) -> std::io::Result<()> {
    let mut below = Vec::new();
    for entry in std::fs::read_dir(target)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_directory = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
        let shown = join(&[directory.to_owned(), name.clone()]);
        if is_directory == directories
            && pattern.is_none_or(|pattern| {
                pattern
                    .is_match(Some(&name.as_str().into()))
                    .unwrap_or(false)
            })
        {
            found.push(string(shown.as_str()));
        }
        if deep && is_directory && !entry.file_type()?.is_symlink() {
            below.push((shown, entry.path()));
        }
    }
    for (shown, path) in below {
        listing(&shown, &path, pattern, directories, deep, found)?;
    }
    Ok(())
}

/// `System.IO.Directory`.
pub(super) fn directory(method: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let (name, counts): (&str, &[usize]) = match method.to_ascii_lowercase().as_str() {
        "exists" => ("Exists", &[1]),
        "createdirectory" => ("CreateDirectory", &[1]),
        "delete" => ("Delete", &[1, 2]),
        "getfiles" => ("GetFiles", &[1, 2, 3]),
        "getdirectories" => ("GetDirectories", &[1, 2, 3]),
        _ => return None,
    };
    if !counts.contains(&arguments.len()) {
        return Some(Err(method_error::overload_error(name, arguments.len())));
    }
    Some(directory_call(name, arguments))
}

fn directory_call(name: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let count = arguments.len();
    if name == "Exists" {
        let path = text(&arguments[0])?;
        return Ok(Value::Bool(!path.is_empty() && start().join(path).is_dir()));
    }
    let (path, target) = resolved(&arguments[0])?;
    let missing = || {
        thrown(
            "DirectoryNotFoundException",
            name,
            count,
            &format!("Could not find a part of the path '{}'.", full(&path)),
        )
    };
    Ok(match name {
        "CreateDirectory" => {
            std::fs::create_dir_all(&target).map_err(|e| failed(&e, name, count, &path))?;
            item_value(full(&path).trim_end_matches('/'))
        }
        "Delete" => {
            let Ok(found) = target.symlink_metadata() else {
                return Err(missing());
            };
            if !found.is_dir() {
                return Err(refused());
            }
            let result = if arguments.get(1).is_some_and(rpsh_runtime::ops::is_true) {
                std::fs::remove_dir_all(&target)
            } else {
                std::fs::remove_dir(&target)
            };
            result.map_err(|e| {
                if e.kind() == ErrorKind::DirectoryNotEmpty {
                    thrown(
                        "IOException",
                        name,
                        count,
                        &format!("Directory not empty : '{}'", full(&path)),
                    )
                } else {
                    failed(&e, name, count, &path)
                }
            })?;
            Value::AutomationNull
        }
        _ => {
            let pattern = match arguments.get(1) {
                Some(value) => {
                    let pattern = text(value)?;
                    // Only `*` and `?` are special in a .NET search pattern.
                    if pattern.contains(['[', ']', '`', '/']) {
                        return Err(refused());
                    }
                    Some(wildcard::operator_pattern(&pattern.as_str().into(), 0)?)
                }
                None => None,
            };
            let deep = match arguments.get(2) {
                None => false,
                Some(value) => match value.to_string().to_ascii_lowercase().as_str() {
                    "alldirectories" => true,
                    "topdirectoryonly" => false,
                    _ => return Err(refused()),
                },
            };
            if !target.is_dir() {
                return Err(missing());
            }
            let mut found = Vec::new();
            listing(
                &path,
                &target,
                pattern.as_ref(),
                name == "GetDirectories",
                deep,
                &mut found,
            )
            .map_err(|e| failed(&e, name, count, &path))?;
            Value::string_array(found.into_iter().map(|item| match item {
                Value::String(item) => Some(item),
                _ => None,
            }))
        }
    })
}
