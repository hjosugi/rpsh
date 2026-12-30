//! The process table behind Get-Process. Upstream: System.Diagnostics.Process
//! walks the OS process table, which on Linux is /proc; where /proc does not
//! exist (macOS) this falls back to the `ps` command.
//!
//! pwsh on Linux reports the memory counters it cannot source as zero
//! (`NPM`, `PM`), so this mirrors that instead of inventing values.

use std::fs;
use std::path::Path;
use std::process::Command;

use super::{
    Engine, EngineError, PreparedArguments, RuntimeError, errors::error_record, flatten_value,
    string_parameter,
};
use rpsh_runtime::{Value, ops};

/// One row of the process table. Counters the platform does not report stay
/// `None` and become null properties.
pub(super) struct ProcessInfo {
    pub(super) id: i32,
    pub(super) session: Option<i32>,
    /// Upstream's `ProcessName`: the image name without its extension.
    pub(super) name: String,
    pub(super) path: Option<String>,
    pub(super) command_line: Option<String>,
    pub(super) handles: Option<i64>,
    /// VirtualMemorySize64 and WorkingSet64, in bytes. pwsh on Linux reports
    /// `PagedMemorySize64` and `NonpagedSystemMemorySize64` as zero.
    pub(super) vm: Option<u64>,
    pub(super) ws: Option<u64>,
    /// TotalProcessorTime in seconds.
    pub(super) cpu: Option<f64>,
}

impl ProcessInfo {
    /// The properties upstream's process object exposes, in the order its
    /// Linux build lists them. Unimplemented surfaces stay null properties so
    /// that property-name checks match the reference.
    pub(super) fn value(&self) -> Value {
        self.value_with_user(false)
    }

    /// Like `value`, but optionally adds `UserName` when `-IncludeUserName`
    /// was passed.
    pub(super) fn value_with_user(&self, include_user: bool) -> Value {
        let mut fields = vec![
            (
                "__TypeName".into(),
                Value::String("System.Diagnostics.Process".into()),
            ),
            ("Name".into(), self.name_value()),
            ("SI".into(), self.session_value()),
            ("Handles".into(), self.handles_value()),
            ("VM".into(), bytes(self.vm)),
            ("WS".into(), bytes(self.ws)),
            ("PM".into(), Value::Int64(0)),
            ("NPM".into(), Value::Int64(0)),
            ("Path".into(), text(&self.path)),
            ("CommandLine".into(), text(&self.command_line)),
            ("Parent".into(), Value::Null),
            ("Company".into(), Value::Null),
            (
                "CPU".into(),
                match self.cpu {
                    Some(seconds) => Value::Double(seconds),
                    None => Value::Null,
                },
            ),
            ("FileVersion".into(), Value::Null),
            ("ProductVersion".into(), Value::Null),
            ("Description".into(), Value::Null),
            ("Product".into(), Value::Null),
            ("__NounName".into(), Value::String("Process".into())),
            ("__ProcessName".into(), self.name_value()),
            ("Id".into(), Value::Int32(self.id)),
            ("MachineName".into(), Value::String(".".into())),
            ("ProcessName".into(), self.name_value()),
            ("StartTime".into(), Value::Null),
            ("SessionId".into(), self.session_value()),
            ("HandleCount".into(), self.handles_value()),
            ("VirtualMemorySize64".into(), bytes(self.vm)),
            ("WorkingSet64".into(), bytes(self.ws)),
        ];
        if include_user {
            fields.push(("UserName".into(), text(&self.user_name())));
        }
        Value::object(fields)
    }

    /// A process that ended before the table could be read.
    pub(super) fn unknown(id: i32, name: &str) -> Self {
        Self {
            id,
            session: None,
            name: name.to_owned(),
            path: None,
            command_line: None,
            handles: None,
            vm: None,
            ws: None,
            cpu: None,
        }
    }

    fn name_value(&self) -> Value {
        Value::String(self.name.clone().into())
    }

    fn session_value(&self) -> Value {
        match self.session {
            Some(session) => Value::Int32(session),
            None => Value::Null,
        }
    }

    fn handles_value(&self) -> Value {
        match self.handles {
            Some(handles) => Value::Int32(handles as i32),
            None => Value::Int32(0),
        }
    }

    /// The owner of the process, read from /proc. Null when unavailable.
    fn user_name(&self) -> Option<String> {
        #[cfg(unix)]
        {
            let text = fs::read_to_string(format!("/proc/{}/loginuid", self.id)).ok()?;
            let uid = text.trim().parse::<u32>().ok()?;
            if uid == 4294967295 {
                // unset loginuid (kernel threads)
                return None;
            }
            // Look up the user name from /etc/passwd.
            let passwd = fs::read_to_string("/etc/passwd").ok()?;
            for line in passwd.lines() {
                let mut fields = line.split(':');
                if fields.next()?.is_empty() {
                    continue;
                }
                fields.next(); // password
                let found_uid: u32 = fields.next()?.parse().ok()?;
                if found_uid == uid {
                    return Some(fields.next()?.to_owned());
                }
            }
        }
        #[cfg(not(unix))]
        let _ = self;
        None
    }
}

/// The text of an optional string field, or null.
fn text(field: &Option<String>) -> Value {
    match field {
        Some(text) => Value::String(text.clone().into()),
        None => Value::Null,
    }
}

/// The bytes of an optional u64 field, or zero.
fn bytes(field: Option<u64>) -> Value {
    Value::Int64(field.unwrap_or(0) as i64)
}

/// The whole process table, ordered by id as upstream's snapshot is.
pub(super) fn processes() -> Result<Vec<ProcessInfo>, String> {
    let mut processes = if Path::new("/proc/self/stat").exists() {
        proc_table()?
    } else {
        ps_table()?
    };
    processes.sort_by_key(|process| process.id);
    Ok(processes)
}

// /proc's jiffy counters tick at USER_HZ, which is fixed at 100.
const CLOCK_TICKS: f64 = 100.0;
const PAGE_SIZE: u64 = 4096;

/// One process of the table, where /proc exists.
pub(super) fn snapshot(id: i32) -> Option<ProcessInfo> {
    let stat = fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
    parse_stat(id, &stat, CLOCK_TICKS, PAGE_SIZE)
}

/// False once a process has exited, including while it awaits reaping.
pub(super) fn is_running(id: i32) -> bool {
    if !rpsh_native::process_exists(id) {
        return false;
    }
    fs::read_to_string(format!("/proc/{id}/stat")).map_or(true, |stat| {
        stat.rfind(')')
            .is_none_or(|close| !stat[close + 1..].trim_start().starts_with('Z'))
    })
}

fn proc_table() -> Result<Vec<ProcessInfo>, String> {
    let mut processes = Vec::new();
    let entries = fs::read_dir("/proc").map_err(|error| format!("cannot read /proc: {error}"))?;
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(id) = name.parse::<i32>() else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue; // The process exited between listing and reading.
        };
        let Some(info) = parse_stat(id, &stat, CLOCK_TICKS, PAGE_SIZE) else {
            continue;
        };
        processes.push(info);
    }
    Ok(processes)
}

/// The comm field is parenthesised and may itself contain parentheses, so the
/// parse starts after the first '(' and ends at the last ')'. Field N of stat
/// is then `fields[N - 3]`.
fn parse_stat(id: i32, stat: &str, clock_ticks: f64, page_size: u64) -> Option<ProcessInfo> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = &stat[open + 1..close];
    let fields: Vec<&str> = stat[close + 2..].split_whitespace().collect();
    let field = |stat_field: usize| fields.get(stat_field - 3).copied();
    let session: i32 = field(6)?.parse().ok()?;
    let utime: f64 = field(14)?.parse().ok()?;
    let stime: f64 = field(15)?.parse().ok()?;
    let vsize: u64 = field(23)?.parse().ok()?;
    let rss_pages: u64 = field(24)?.parse().ok()?;
    let path = fs::read_link(format!("/proc/{id}/exe"))
        .ok()
        .map(|path| path.to_string_lossy().into_owned());
    let raw_command_line = fs::read_to_string(format!("/proc/{id}/cmdline")).ok();
    let command_line = raw_command_line
        .as_deref()
        .map(|line| line.replace('\0', " ").trim_end().to_owned());
    let handles = fs::read_dir(format!("/proc/{id}/fd"))
        .map(|entries| entries.flatten().count() as i64)
        .ok();
    Some(ProcessInfo {
        id,
        session: Some(session),
        name: invoked_name(comm, raw_command_line.as_deref().unwrap_or_default()),
        path,
        command_line,
        handles,
        vm: Some(vsize),
        ws: Some(rss_pages * page_size),
        cpu: Some((utime + stime) / clock_ticks),
    })
}

fn ps_table() -> Result<Vec<ProcessInfo>, String> {
    // BSD ps has no per-process session column rpsh can parse, so SI stays
    // null there. VSZ and RSS are kibibytes; TIME is "[DD-]HH:MM:SS.cc".
    let output = Command::new("ps")
        .args([
            "-ax", "-o", "pid=", "-o", "vsz=", "-o", "rss=", "-o", "time=", "-o", "comm=",
        ])
        .output()
        .map_err(|error| format!("cannot run ps: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "ps failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_row)
        .collect())
}

fn parse_ps_row(mut line: &str) -> Option<ProcessInfo> {
    // BSD ps right-aligns numeric columns and leaves the command unquoted.
    let mut column = || {
        let (field, rest) = line.trim_start().split_once(char::is_whitespace)?;
        line = rest;
        Some(field)
    };
    let id = column()?.parse().ok()?;
    let vsz_kb: u64 = column()?.parse().ok()?;
    let rss_kb: u64 = column()?.parse().ok()?;
    let cpu = cpu_seconds(column()?);
    let command = line.trim_start();
    Some(ProcessInfo {
        id,
        session: None,
        name: process_name(command.rsplit('/').next().unwrap_or(command), None),
        path: (!command.is_empty()).then(|| command.to_owned()),
        command_line: None,
        handles: None,
        vm: vsz_kb.checked_mul(1024),
        ws: rss_kb.checked_mul(1024),
        cpu,
    })
}

/// `ps`'s TIME column: "[DD-]HH:MM:SS.cc".
fn cpu_seconds(text: &str) -> Option<f64> {
    let (clock, centis) = text.split_once('.')?;
    let centis: f64 = centis.parse().ok()?;
    let (days_text, clock) = match clock.split_once('-') {
        Some((days, rest)) => (days, rest),
        None => ("0", clock),
    };
    let days: f64 = days_text.parse().ok()?;
    let mut parts = clock.split(':').rev();
    let seconds: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let hours: f64 = match parts.next() {
        Some(hours) => hours.parse().ok()?,
        None => 0.0,
    };
    Some(days * 86_400.0 + hours * 3_600.0 + minutes * 60.0 + seconds + centis / 100.0)
}

/// Upstream's ProcessName on Linux: the kernel's command name, which holds 15
/// bytes. A truncated one is completed from the program, or the script of a
/// shebang line, in the command line.
fn invoked_name(comm: &str, command_line: &str) -> String {
    const LIMIT: usize = 15;
    if comm.len() >= LIMIT {
        for argument in command_line.split('\0').take(2) {
            let file = argument.rsplit('/').next().unwrap_or(argument);
            if file.starts_with(comm) {
                return file.to_owned();
            }
        }
    }
    comm.to_owned()
}

/// Where only `ps` is available: the image file name without its extension.
fn process_name(comm: &str, path: Option<&str>) -> String {
    if let Some(path) = path {
        let file = path.rsplit('/').next().unwrap_or(path);
        if let Some((stem, extension)) = file.rsplit_once('.')
            && !stem.is_empty()
            && extension.len() <= 4
            && extension.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return stem.to_owned();
        }
        return file.to_owned();
    }
    comm.to_owned()
}

fn not_found_id_message(id: i32) -> String {
    format!("Cannot find a process with the process identifier {id}.")
}

fn not_found_name_message(name: &str) -> String {
    format!(
        "Cannot find a process with the name \"{name}\". Verify the process name and call the cmdlet again."
    )
}

/// The non-terminating error record upstream writes for a missing process.
fn not_found_record(target: String, message: &str) -> Value {
    error_record(
        "NoProcessFound,Microsoft.PowerShell.Commands.GetProcessCommand",
        &format!("ObjectNotFound: ({target}) [Get-Process], ProcessCommandException"),
        "System.Management.Automation.ProcessCommandException",
        message,
        message,
    )
}

/// What -ErrorAction (or $ErrorActionPreference) does with a missing process.
enum Action {
    /// Display the error and continue.
    Continue,
    /// Record it in $Error but do not display it.
    SilentlyContinue,
    /// Neither display it nor remember it.
    Ignore,
    /// A terminating error.
    Stop,
}

fn error_action(named: &[(String, Value)], preference: Option<&Value>) -> Action {
    let action = named
        .iter()
        .find(|(name, _)| {
            name.eq_ignore_ascii_case("ErrorAction") || name.eq_ignore_ascii_case("ea")
        })
        .map(|(_, value)| value)
        .or(preference);
    match action.map(Value::to_string).as_deref() {
        Some(text) if text.eq_ignore_ascii_case("silentlycontinue") => Action::SilentlyContinue,
        Some(text) if text.eq_ignore_ascii_case("ignore") => Action::Ignore,
        Some(text) if text.eq_ignore_ascii_case("stop") => Action::Stop,
        _ => Action::Continue,
    }
}

impl Engine {
    /// Get-Process resolves processes by -Name (wildcards, silent when a
    /// pattern matches nothing) or by -Id (an error per missing id, results
    /// deduplicated like upstream's).
    pub(super) fn get_process(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        const FLAGS: &[(&str, &str)] = &[
            ("Module", "Get-Process -Module"),
            ("FileVersionInfo", "Get-Process -FileVersionInfo"),
        ];
        for (flag, feature) in FLAGS {
            if named
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(flag))
            {
                return Err(RuntimeError::NotImplemented { feature }.into());
            }
        }
        let include_user = named
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("IncludeUserName"));
        let input_objects: Vec<Value> = match named
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("InputObject"))
        {
            None if !input.is_empty() => input.to_vec(),
            Some((_, value)) => flatten_value(value.clone()),
            _ => Vec::new(),
        };
        let names = string_parameter(&positional, &named, &["Name"]);
        let ids: Vec<i32> = named
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("Id"))
            .map(|(_, value)| process_ids(value))
            .unwrap_or_default();
        let sources = usize::from(!ids.is_empty())
            + usize::from(!names.is_empty())
            + usize::from(!input_objects.is_empty());
        if sources == 0 {
            // No selector: return the whole table.
            let table = processes().map_err(|_| RuntimeError::NotImplemented {
                feature: "reading the process table",
            })?;
            return Ok(table
                .iter()
                .map(|process| process.value_with_user(include_user))
                .collect());
        }
        if sources > 1 {
            return Err(RuntimeError::NotImplemented {
                feature: "Get-Process with multiple selectors",
            }
            .into());
        }
        let table = processes().map_err(|_| RuntimeError::NotImplemented {
            feature: "reading the process table",
        })?;
        let preference = self.variables.get("ErrorActionPreference");
        let action = error_action(&named, preference.as_ref());
        let mut outputs = Vec::new();
        if !ids.is_empty() {
            let mut seen = Vec::new();
            for id in &ids {
                if seen.contains(id) {
                    continue;
                }
                seen.push(*id);
                match table.iter().find(|process| process.id == *id) {
                    Some(process) => outputs.push(process.value_with_user(include_user)),
                    None => self.missing(
                        &action,
                        &format!("{id}:System.Int32"),
                        &not_found_id_message(*id),
                    )?,
                }
            }
            return Ok(outputs);
        }
        if !names.is_empty() {
            for name in &names {
                let literal = !name.contains(['*', '?', '[']);
                let matches: Vec<&ProcessInfo> = table
                    .iter()
                    .filter(|process| {
                        if literal {
                            process.name.eq_ignore_ascii_case(name)
                        } else {
                            ops::wildcard_match(&process.name, name, false)
                        }
                    })
                    .collect();
                if matches.is_empty() && literal {
                    self.missing(
                        &action,
                        &format!("\"{name}\":String"),
                        &not_found_name_message(name),
                    )?;
                    continue;
                }
                outputs.extend(
                    matches
                        .iter()
                        .map(|process| process.value_with_user(include_user)),
                );
            }
            return Ok(outputs);
        }
        // InputObject: find each process object by Id.
        for object in input_objects {
            let id = Self::process_id_from_object(&object);
            match id {
                Some(id) => match table.iter().find(|process| process.id == id) {
                    Some(process) => outputs.push(process.value_with_user(include_user)),
                    None => {
                        let message =
                            format!("Cannot find a process with the process identifier {id}.");
                        self.missing(&action, &format!("{id}:System.Int32"), &message)?;
                    }
                },
                None => {
                    let message = "InputObject does not identify a process by Id.".to_owned();
                    self.missing(&action, "InputObject", &message)?;
                }
            }
        }
        Ok(outputs)
    }

    /// The Id of a process object produced by Get-Process.
    fn process_id_from_object(object: &Value) -> Option<i32> {
        let Value::Object(entries) = object.base_value() else {
            return None;
        };
        let entries = entries.entries();
        entries
            .iter()
            .find(|(key, _)| key == "Id")
            .and_then(|(_, value)| match value {
                Value::Int32(id) => Some(*id),
                Value::Int64(id) if (i32::MIN as i64..=i32::MAX as i64).contains(id) => {
                    Some(*id as i32)
                }
                value => value.to_string().trim().parse::<i32>().ok(),
            })
    }

    /// What a missing process does: an error per miss, then the run goes on.
    fn missing(&mut self, action: &Action, target: &str, message: &str) -> Result<(), EngineError> {
        match action {
            Action::Continue => self.emit_error(not_found_record(target.to_owned(), message), true),
            Action::SilentlyContinue => {
                self.emit_error(not_found_record(target.to_owned(), message), false)
            }
            Action::Ignore => Ok(()),
            Action::Stop => Err(not_found_error(target, message).into()),
        }
    }
}

fn not_found_error(target: &str, message: &str) -> RuntimeError {
    RuntimeError::Script {
        id: "NoProcessFound,Microsoft.PowerShell.Commands.GetProcessCommand",
        category: format!("ObjectNotFound: ({target}) [Get-Process], ProcessCommandException"),
        exception_type: "System.Management.Automation.ProcessCommandException",
        message: message.to_owned(),
    }
}

/// -Id binds one integer or a collection of them; upstream converts each
/// element with the int converter.
fn process_ids(value: &Value) -> Vec<i32> {
    flatten_value(value.clone())
        .into_iter()
        .filter_map(|item| match &item {
            Value::Int32(id) => Some(*id),
            Value::Int64(id) if (i32::MIN as i64..=i32::MAX as i64).contains(id) => {
                Some(*id as i32)
            }
            value => value.to_string().trim().parse::<i32>().ok(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_bsd_ps_columns_keep_the_full_command() {
        let row = parse_ps_row("    1  427608512   23600  0:09.50 /sbin/launchd").unwrap();
        assert_eq!(row.id, 1);
        assert_eq!(row.name, "launchd");
        assert_eq!(row.cpu, Some(9.5));
        assert_eq!(row.ws, Some(23600 * 1024));
        let row = parse_ps_row("  24  512  100  0:00.12 /Applications/A B/C D").unwrap();
        assert_eq!(row.name, "C D");
        assert_eq!(row.path.as_deref(), Some("/Applications/A B/C D"));
        assert!(parse_ps_row("  1 100").is_none());
    }
}
