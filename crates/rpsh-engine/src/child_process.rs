//! Start-Process and the live members of the process objects it returns.
//! Upstream: `StartProcessCommand` and System.Diagnostics.Process.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException,
    cmdlet_params::{Bound, Param},
    encoding, environment, errors, flatten_value, fs_paths, hidden_type, process,
};

const START: (&str, &str) = (
    "Start-Process",
    "Microsoft.PowerShell.Commands.StartProcessCommand",
);

const PARAMETERS: &[Param] = &[
    Param::value("FilePath", Some(0)).alias(&["PSPath", "Path"]),
    Param::value("ArgumentList", Some(1)).alias(&["Args"]),
    Param::value("WorkingDirectory", None),
    Param::switch("NoNewWindow").alias(&["nnw"]),
    Param::switch("PassThru"),
    Param::value("RedirectStandardError", None).alias(&["RSE"]),
    Param::value("RedirectStandardInput", None).alias(&["RSI"]),
    Param::value("RedirectStandardOutput", None).alias(&["RSO"]),
    Param::switch("Wait"),
    Param::value("Environment", None),
    Param::value("Verb", None),
    Param::value("WindowStyle", None),
    Param::unsupported("Credential").alias(&["RunAs"]),
    Param::unsupported_switch("LoadUserProfile").alias(&["Lup"]),
    Param::unsupported_switch("UseNewEnvironment"),
    Param::unsupported_switch("WhatIf").alias(&["wi"]),
    Param::unsupported_switch("Confirm").alias(&["cf"]),
];

/// A process this shell started. A thread reaps it, so that it never stays a
/// zombie and its exit code is kept.
struct Started {
    pid: i32,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    exit: Option<i32>,
    /// The redirected streams have reached their files.
    drained: bool,
}

static STARTED: Mutex<Vec<Arc<Started>>> = Mutex::new(Vec::new());

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn started(index: i64) -> Option<Arc<Started>> {
    let registry = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    registry.get(usize::try_from(index).ok()?).cloned()
}

/// True while a process this shell started has no recorded exit. It can be a
/// zombie for a moment before then, and `HasExited` is still false.
pub(super) fn unreaped(pid: i32) -> bool {
    let registry = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    registry
        .iter()
        .rev()
        .find(|started| started.pid == pid)
        .is_some_and(|started| started.exit_code().is_none())
}

fn register(started: Arc<Started>) -> i64 {
    let mut registry = STARTED.lock().unwrap_or_else(PoisonError::into_inner);
    registry.push(started);
    registry.len() as i64 - 1
}

impl Started {
    fn exit_code(&self) -> Option<i32> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .exit
    }

    /// Wait for the process and its redirected streams. False on time-out.
    fn wait(&self, limit: Option<Duration>) -> bool {
        let deadline = limit.map(|limit| Instant::now() + limit);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while !(state.drained && state.exit.is_some()) {
            state = match deadline {
                None => self
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(deadline) => {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                        return false;
                    };
                    self.changed
                        .wait_timeout(state, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        true
    }
}

fn exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        // Process.ExitCode reports 128 + N for a signal.
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(-1)
}

/// Copy a redirected stream to its file the way upstream's data-received
/// handlers do: decoded as UTF-8, one line at a time, empty lines dropped.
fn copy_lines(mut from: impl Read, mut to: File) {
    let mut line = Vec::new();
    let mut after_return = false;
    let mut first = true;
    let mut buffer = [0_u8; 8192];
    let mut emit = |line: &mut Vec<u8>| {
        let mut bytes = line.as_slice();
        if std::mem::take(&mut first) {
            bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        }
        if !bytes.is_empty() {
            let mut text = String::from_utf8_lossy(bytes).into_owned();
            text.push('\n');
            let _ = to.write_all(text.as_bytes());
        }
        line.clear();
    };
    loop {
        let read = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &byte in &buffer[..read] {
            match byte {
                b'\n' if after_return => {}
                b'\n' | b'\r' => emit(&mut line),
                byte => line.push(byte),
            }
            after_return = byte == b'\r';
        }
    }
    emit(&mut line);
}

/// Reap `child` on its own thread and record how it ended.
fn watch(mut child: Child, copiers: Vec<std::thread::JoinHandle<()>>) -> i64 {
    let started = Arc::new(Started {
        pid: i32::try_from(child.id()).unwrap_or(-1),
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
    });
    let index = register(Arc::clone(&started));
    std::thread::spawn(move || {
        let status = child.wait();
        let update = |change: &dyn Fn(&mut State)| {
            change(&mut started.state.lock().unwrap_or_else(PoisonError::into_inner));
            started.changed.notify_all();
        };
        update(&|state| state.exit = Some(status.as_ref().map_or(-1, |s| exit_code(*s))));
        for copier in copiers {
            let _ = copier.join();
        }
        update(&|state| state.drained = true);
    });
    index
}

/// .NET splits ProcessStartInfo.Arguments into argv with the Windows rules.
fn split_arguments(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut arguments = Vec::new();
    let mut at = 0;
    loop {
        while matches!(chars.get(at), Some(' ' | '\t')) {
            at += 1;
        }
        if at == chars.len() {
            return arguments;
        }
        let mut argument = String::new();
        let mut quoted = false;
        while at < chars.len() {
            let slashes = chars[at..].iter().take_while(|c| **c == '\\').count();
            if slashes > 0 {
                at += slashes;
                if chars.get(at) == Some(&'"') {
                    argument.extend(std::iter::repeat_n('\\', slashes / 2));
                    if slashes % 2 != 0 {
                        argument.push('"');
                        at += 1;
                    }
                } else {
                    argument.extend(std::iter::repeat_n('\\', slashes));
                }
                continue;
            }
            match chars[at] {
                '"' if quoted && chars.get(at + 1) == Some(&'"') => {
                    argument.push('"');
                    at += 2;
                }
                '"' => {
                    quoted = !quoted;
                    at += 1;
                }
                ' ' | '\t' if !quoted => break,
                c => {
                    argument.push(c);
                    at += 1;
                }
            }
        }
        arguments.push(argument);
    }
}

/// An error record of Start-Process, whose id is not always the exception name.
fn start_error(id: &str, category: &str, exception_type: &str, message: &str) -> EngineError {
    let (cmdlet, class) = START;
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    let short = exception_type.rsplit('.').next().unwrap_or(exception_type);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},{class}"),
        &format!("{category}: (:) [{cmdlet}], {short}"),
        exception,
        message,
        Value::Null,
    )))
}

fn invalid_operation(id: &str, exception_type: &str, message: &str) -> EngineError {
    start_error(id, "InvalidOperation", exception_type, message)
}

fn launch_error(file: &str, directory: &str, error: &std::io::Error) -> EngineError {
    let reason = match error.raw_os_error() {
        Some(2) => "No such file or directory",
        Some(8) => "Exec format error",
        Some(13) => "Permission denied",
        _ => return refuse("this process launch failure"),
    };
    let kind = "System.ComponentModel.Win32Exception";
    start_error(
        kind,
        "NotSpecified",
        kind,
        &format!(
            "An error occurred trying to start process '{file}' with working directory '{directory}'. {reason}"
        ),
    )
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn argument_text(value: &Value) -> Result<String, EngineError> {
    match value.base_value() {
        Value::Null | Value::AutomationNull => Ok(String::new()),
        Value::String(_)
        | Value::Bool(_)
        | Value::Char(_)
        | Value::Int32(_)
        | Value::Int64(_)
        | Value::Double(_)
        | Value::Decimal(_) => Ok(value.to_string()),
        _ => Err(refuse("this Start-Process argument type")),
    }
}

/// The object -PassThru returns.
fn process_object(index: i64, pid: i32, name: &str) -> Value {
    let info = process::snapshot(pid);
    let known = info.is_some();
    let info = info.unwrap_or_else(|| process::ProcessInfo::unknown(pid, name));
    let Value::Object(entries) = info.value() else {
        return Value::Null;
    };
    let entries = entries.entries();
    let mut entries: Vec<(String, Value)> = entries
        .iter()
        .filter(|(key, _)| {
            known
                || key.starts_with("__")
                || ["Id", "MachineName", "Name", "ProcessName"].contains(&key.as_str())
        })
        .cloned()
        .collect();
    for (key, value) in &mut entries {
        if ["Name", "ProcessName", "__ProcessName"].contains(&key.as_str()) {
            *value = Value::String(name.into());
        }
    }
    entries.push(("__Started".into(), Value::Int64(index)));
    Value::object(entries)
}

fn entry<'a>(entries: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    entries
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

fn is_process(entries: &[(String, Value)]) -> bool {
    matches!(
        entry(entries, "__TypeName"),
        Some(Value::String(kind)) if kind.to_string_lossy() == "System.Diagnostics.Process"
    )
}

/// The ID of a process object, and whether that process has already ended.
pub(super) fn object_state(value: &Value) -> Option<(i32, bool)> {
    let Value::Object(entries) = value.base_value() else {
        return None;
    };
    let entries = entries.entries();
    if !is_process(&entries) {
        return None;
    }
    let Some(Value::Int32(pid)) = entry(&entries, "Id") else {
        return None;
    };
    let exited = match entry(&entries, "__Started") {
        Some(Value::Int64(index)) => started(*index)?.exit_code().is_some(),
        _ => !process::is_running(*pid),
    };
    Some((*pid, exited))
}

/// Members of a process object that can change after it was made.
pub(super) fn member(
    value: &Value,
    entries: &[(String, Value)],
    name: &str,
) -> Option<Result<Value, RuntimeError>> {
    if !is_process(entries) {
        return None;
    }
    let child = match entry(entries, "__Started") {
        Some(Value::Int64(index)) => started(*index),
        _ => None,
    };
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "hasexited" => object_state(value).map(|(_, exited)| Ok(Value::Bool(exited))),
        // Only the shell that started a process learns its exit code.
        "exitcode" => Some(Ok(child
            .and_then(|child| child.exit_code())
            .map_or(Value::Null, Value::Int32))),
        "name" | "processname" => child
            .filter(|child| child.exit_code().is_some())
            .map(|_| Ok(Value::Null)),
        "id" | "machinename" | "count" | "length" | "psobject" | "pstypenames" | "gettype" => None,
        _ if child.is_some()
            && entry(entries, name).is_none_or(|value| matches!(value, Value::Null)) =>
        {
            Some(Err(RuntimeError::NotImplemented {
                feature: "this property of a started process",
            }))
        }
        _ => None,
    }
}

/// WaitForExit, Kill and ToString of a process object.
pub(super) fn method(
    entries: &[(String, Value)],
    name: &str,
    arguments: &[Value],
) -> Option<Result<Value, RuntimeError>> {
    if !is_process(entries) {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if lower == "tostring" && arguments.is_empty() {
        let value = Value::object(entries.to_vec());
        return Some(Ok(Value::String(value.to_string().into())));
    }
    let refused = |feature| Some(Err(RuntimeError::NotImplemented { feature }));
    if lower != "waitforexit" && lower != "kill" {
        return None;
    }
    let Some(Value::Int64(index)) = entry(entries, "__Started") else {
        return refused("this method of a process the shell did not start");
    };
    let child = started(*index)?;
    match (lower.as_str(), arguments) {
        ("waitforexit", []) => {
            child.wait(None);
            Some(Ok(Value::AutomationNull))
        }
        ("waitforexit", [Value::Int32(limit)]) if *limit >= 0 => {
            let limit = Duration::from_millis(u64::from(limit.unsigned_abs()));
            Some(Ok(Value::Bool(child.wait(Some(limit)))))
        }
        ("kill", []) => {
            // An exited process is left alone: its ID may have been reused.
            if child.exit_code().is_none()
                && rpsh_native::kill_process(child.pid).is_err()
                && rpsh_native::process_exists(child.pid)
            {
                return refused("this process kill failure");
            }
            Some(Ok(Value::AutomationNull))
        }
        _ => refused("this process method call"),
    }
}

struct Redirects {
    input: Option<String>,
    output: Option<String>,
    error: Option<String>,
}

impl Engine {
    /// The program -FilePath names, and the text a launch failure quotes.
    fn program(
        &mut self,
        file: &str,
        directory: &str,
        shell_execute: bool,
    ) -> Result<(PathBuf, String), EngineError> {
        let expanded = super::expand_home(file);
        let found = if expanded.contains('/') {
            let full = PathBuf::from(fs_paths::provider_path(START, &expanded)?);
            full.is_file().then_some(full)
        } else {
            self.application_paths(&expanded, false).into_iter().next()
        };
        let found = found.or_else(|| {
            // ShellExecute also looks in the new working directory.
            let candidate = Path::new(directory).join(&expanded);
            (shell_execute && candidate.is_file()).then_some(candidate)
        });
        let Some(path) = found else {
            if shell_execute {
                return Err(refuse(
                    "opening this with the desktop's default application",
                ));
            }
            return Err(launch_error(
                file,
                directory,
                &std::io::Error::from_raw_os_error(2),
            ));
        };
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("ps1"))
        {
            return Err(refuse("Start-Process of a PowerShell script"));
        }
        if shell_execute && !is_executable(&path) {
            return Err(refuse(
                "opening this with the desktop's default application",
            ));
        }
        let shown = path.to_string_lossy().into_owned();
        Ok((path, shown))
    }

    pub(super) fn start_process(
        &mut self,
        arguments: &PreparedArguments<'_>,
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound: Bound = self.bind_cmdlet(arguments, PARAMETERS)?;
        if has_upstream {
            return Err(refuse("Start-Process pipeline input"));
        }
        let Some(file) = bound.value("FilePath") else {
            return Err(refuse("Start-Process without a file path"));
        };
        let file = match file.base_value() {
            Value::Null | Value::AutomationNull => String::new(),
            Value::String(text) => text.to_string(),
            _ => return Err(refuse("this Start-Process file path type")),
        };
        if file.is_empty() {
            let message = "Cannot validate argument on parameter 'FilePath'. The argument is null or empty. Provide an argument that is not null or empty, and then try the command again.";
            return Err(start_error(
                "ParameterArgumentValidationError",
                "InvalidData",
                "System.Management.Automation.ParameterBindingValidationException",
                message,
            ));
        }
        for unsupported in ["Verb", "WindowStyle"] {
            if bound.value(unsupported).is_some() {
                return Err(start_error(
                    "NotSupportedException",
                    "NotImplemented",
                    "System.NotSupportedException",
                    &format!(
                        "The parameter '-{unsupported}' is not supported for the cmdlet 'Start-Process' on this edition of PowerShell."
                    ),
                ));
            }
        }
        let mut argv = Vec::new();
        if let Some(list) = bound.value("ArgumentList") {
            let mut joined = String::new();
            for value in flatten_value(list.clone()) {
                joined.push_str(&argument_text(&value)?);
                joined.push(' ');
            }
            argv = split_arguments(&joined);
        }

        let text = |name: &str| -> Result<Option<String>, EngineError> {
            match bound.value(name).map(Value::base_value) {
                None => Ok(None),
                Some(Value::String(path)) if !path.to_string().is_empty() => {
                    Ok(Some(path.to_string()))
                }
                Some(_) => Err(refuse("this Start-Process path argument")),
            }
        };
        let directory = match text("WorkingDirectory")? {
            Some(path) => {
                let path = fs_paths::provider_path(START, &path)?;
                if !Path::new(&path).is_dir() {
                    let error = invalid_operation(
                        "DirectoryNotFoundException",
                        "System.IO.DirectoryNotFoundException",
                        "This command cannot be run because either the parameter \"WorkingDirectory\" has a value that is not valid or cannot be used with this command. Give a valid input and Run your command again.",
                    );
                    self.cmdlet_result::<()>(Err(error), &bound.named)?;
                    return Ok(Vec::new());
                }
                path
            }
            None => {
                let path = super::location::path();
                if path.is_empty() {
                    return Err(refuse("a current directory that is not UTF-8"));
                }
                path
            }
        };
        let full = |name: &str| -> Result<Option<String>, EngineError> {
            text(name)?
                .map(|path| fs_paths::provider_path(START, &path))
                .transpose()
        };
        let redirects = Redirects {
            input: full("RedirectStandardInput")?,
            output: full("RedirectStandardOutput")?,
            error: full("RedirectStandardError")?,
        };
        if let Some(input) = &redirects.input
            && !Path::new(input).is_file()
        {
            let error = invalid_operation(
                "FileNotFoundException",
                "System.IO.FileNotFoundException",
                &format!(
                    "This command cannot be run because either the parameter \"RedirectStandardInput '{input}'\" has a value that is not valid or cannot be used with this command. Give a valid input and Run your command again."
                ),
            );
            self.cmdlet_result::<()>(Err(error), &bound.named)?;
            return Ok(Vec::new());
        }
        let pairs = [
            (
                "RedirectStandardInput",
                &redirects.input,
                "RedirectStandardOutput",
                &redirects.output,
            ),
            (
                "RedirectStandardInput",
                &redirects.input,
                "RedirectStandardError",
                &redirects.error,
            ),
            (
                "RedirectStandardOutput",
                &redirects.output,
                "RedirectStandardError",
                &redirects.error,
            ),
        ];
        for (first, one, second, other) in pairs {
            if let (Some(one), Some(other)) = (one, other)
                && one.eq_ignore_ascii_case(other)
            {
                let error = invalid_operation(
                    "InvalidOperationException",
                    "System.InvalidOperationException",
                    &format!(
                        "This command cannot be run because \"{first}\" and \"{second}\" are same. Give different inputs and Run your command again."
                    ),
                );
                self.cmdlet_result::<()>(Err(error), &bound.named)?;
                return Ok(Vec::new());
            }
        }

        let mut overrides = Vec::new();
        if let Some(value) = bound.value("Environment") {
            let table = match value.base_value() {
                Value::Object(entries)
                    if hidden_type(value.base_value()).is_some_and(|kind| {
                        kind.contains("Hashtable") || kind.contains("Dictionary")
                    }) =>
                {
                    entries.clone()
                }
                _ => return Err(refuse("this Start-Process -Environment value")),
            };
            for (key, value) in table
                .entries()
                .iter()
                .filter(|(key, _)| !key.starts_with("__"))
            {
                if key == "PATH" {
                    return Err(refuse("Start-Process -Environment with PATH"));
                }
                let value = if value.is_null_like() {
                    None
                } else {
                    Some(argument_text(value)?)
                };
                overrides.push((key.clone(), value));
            }
        }

        let redirected =
            redirects.input.is_some() || redirects.output.is_some() || redirects.error.is_some();
        let shell_execute = !redirected && !bound.switch("NoNewWindow");
        let (program, shown) = self.program(&file, &directory, shell_execute)?;
        // macOS captures the environment when the command is constructed, so
        // -Environment has to be part of that call.
        let requested = overrides.iter().map(|(key, value)| {
            (
                key.as_str(),
                value.as_deref().map(std::borrow::Cow::Borrowed),
            )
        });
        let mut command = rpsh_native::application_command(
            &program,
            &argv,
            environment::child_overrides(&self.variables).chain(requested),
        )
        .map_err(|error| launch_error(&shown, &directory, &error))?;
        command.current_dir(&directory);

        let input = match &redirects.input {
            Some(path) => {
                let bytes =
                    std::fs::read(path).map_err(|_| refuse("an unreadable standard input file"))?;
                let mut text = encoding::decode_with_bom(&bytes).into_owned();
                text.push('\n');
                command.stdin(Stdio::piped());
                Some(text)
            }
            None => None,
        };
        let create = |path: &str| -> Result<File, EngineError> {
            File::create(path).map_err(|error| {
                if error.kind() != std::io::ErrorKind::NotFound {
                    return refuse("this redirection file failure");
                }
                let kind = "System.IO.DirectoryNotFoundException";
                start_error(
                    kind,
                    "NotSpecified",
                    kind,
                    &format!("Could not find a part of the path '{path}'."),
                )
            })
        };
        let output = redirects.output.as_deref().map(create).transpose()?;
        let error = redirects.error.as_deref().map(create).transpose()?;
        if output.is_some() {
            command.stdout(Stdio::piped());
        }
        if error.is_some() {
            command.stderr(Stdio::piped());
        }

        // The child writes to the shell's streams directly.
        let mut console = std::io::stdout();
        self.flush_host(&mut console)?;
        console.flush()?;
        let mut child = command
            .spawn()
            .map_err(|error| launch_error(&shown, &directory, &error))?;
        if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
            std::thread::spawn(move || {
                let _ = pipe.write_all(text.as_bytes());
            });
        }
        let mut copiers = Vec::new();
        if let (Some(file), Some(pipe)) = (output, child.stdout.take()) {
            copiers.push(std::thread::spawn(move || copy_lines(pipe, file)));
        }
        if let (Some(file), Some(pipe)) = (error, child.stderr.take()) {
            copiers.push(std::thread::spawn(move || copy_lines(pipe, file)));
        }
        let pid = i32::try_from(child.id()).map_err(|_| refuse("this process ID"))?;
        let name = program
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let passthru = bound.switch("PassThru");
        let index = watch(child, copiers);
        // The snapshot is taken before a wait lets the process disappear.
        let mut object = passthru.then(|| process_object(index, pid, &name));
        if bound.switch("Wait") {
            let Some(child) = started(index) else {
                return Err(refuse("waiting for this process"));
            };
            child.wait(None);
            if let (Some(Value::Object(entries)), Some(code)) = (&object, child.exit_code()) {
                let mut entries = entries.entries().to_vec();
                // Nothing read the name before the process ended.
                for (key, value) in &mut entries {
                    if ["Name", "ProcessName", "__ProcessName"].contains(&key.as_str()) {
                        *value = Value::Null;
                    }
                }
                entries.push(("HasExited".into(), Value::Bool(true)));
                entries.push(("ExitCode".into(), Value::Int32(code)));
                object = Some(Value::object(entries));
            }
        }
        Ok(object.into_iter().collect())
    }
}
