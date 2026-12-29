//! Wait-Process and Stop-Process. Upstream: `WaitProcessCommand` and
//! `StopProcessCommand` over `ProcessBaseCommand.MatchingProcesses`.

use std::time::{Duration, Instant};

use rpsh_runtime::{RuntimeError, Value, ops};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, child_process,
    cmdlet_params::{Bound, Param},
    convert_int32,
    convert_path::mandatory_strings,
    errors, flatten_value, fs_paths, process,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Control {
    Wait,
    Stop,
}

const WAIT: &[Param] = &[
    Param::value("Name", None).alias(&["ProcessName"]),
    Param::value("Id", None).alias(&["PID", "ProcessId"]),
    Param::value("InputObject", None),
    Param::value("Timeout", None).alias(&["TimeoutSec"]),
    Param::switch("Any"),
    Param::switch("PassThru"),
    // Positional arguments are sorted into Id or Name below.
    Param::value("Positional", Some(0)),
];

const STOP: &[Param] = &[
    Param::value("Name", None).alias(&["ProcessName"]),
    Param::value("Id", Some(0)),
    Param::value("InputObject", None),
    Param::switch("Force"),
    Param::switch("PassThru"),
    Param::unsupported_switch("WhatIf").alias(&["wi"]),
    Param::unsupported_switch("Confirm").alias(&["cf"]),
];

/// Upstream sorts what it matched by name, ignoring case ordinally, then ID.
fn sort_targets(targets: &mut Vec<Target>) {
    targets.sort_by_cached_key(|target| (target.name.to_uppercase(), target.pid));
    targets.dedup_by_key(|target| target.pid);
}

/// A process a command acts on.
struct Target {
    pid: i32,
    name: String,
    object: Value,
    exited: bool,
}

impl Control {
    fn command(self) -> (&'static str, &'static str) {
        match self {
            Self::Wait => (
                "Wait-Process",
                "Microsoft.PowerShell.Commands.WaitProcessCommand",
            ),
            Self::Stop => (
                "Stop-Process",
                "Microsoft.PowerShell.Commands.StopProcessCommand",
            ),
        }
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn process_error(
    control: Control,
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let (_, class) = control.command();
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},{class}"),
        category,
        exception,
        message,
        target,
    )))
}

fn not_found(control: Control, id: &str, key: &str, message: &str, target: Value) -> EngineError {
    let (cmdlet, _) = control.command();
    let kind = match &target {
        Value::Int32(_) => "Int32",
        _ => "String",
    };
    process_error(
        control,
        id,
        &format!("ObjectNotFound: ({key}:{kind}) [{cmdlet}], ProcessCommandException"),
        "Microsoft.PowerShell.Commands.ProcessCommandException",
        message,
        target,
    )
}

fn object_name(value: &Value) -> String {
    let Value::Object(entries) = value.base_value() else {
        return String::new();
    };
    let entries = entries.entries();
    entries
        .iter()
        .find(|(key, _)| key == "__ProcessName")
        .map_or_else(String::new, |(_, name)| name.to_string())
}

fn input_target(value: &Value) -> Result<Target, EngineError> {
    let Some((pid, exited)) = child_process::object_state(value) else {
        return Err(refuse("a process cmdlet input that is not a process"));
    };
    Ok(Target {
        pid,
        name: object_name(value),
        object: value.clone(),
        exited,
    })
}

impl Engine {
    /// The processes -Id, -Name or -InputObject name, reporting the misses.
    fn matching_processes(
        &mut self,
        control: Control,
        bound: &Bound,
        ids: Option<&Value>,
        names: Option<&Value>,
    ) -> Result<Vec<Target>, EngineError> {
        let command = control.command();
        let mut found: Vec<Target> = Vec::new();
        let add = |found: &mut Vec<Target>, info: &process::ProcessInfo| {
            if found.iter().all(|target| target.pid != info.id) {
                found.push(Target {
                    pid: info.id,
                    name: info.name.clone(),
                    object: info.value(),
                    exited: false,
                });
            }
        };
        if let Some(ids) = ids {
            let mut values = Vec::new();
            for value in mandatory_strings(command, "Id", ids)? {
                values.push(convert_int32(&value).map_err(|_| refuse("this process ID"))?);
            }
            let table = process::processes().map_err(|_| refuse("reading the process table"))?;
            for id in values {
                let running = process::is_running(id);
                match table.iter().find(|info| info.id == id).filter(|_| running) {
                    Some(info) => add(&mut found, info),
                    None => {
                        let error = not_found(
                            control,
                            "NoProcessFoundForGivenId",
                            &id.to_string(),
                            &format!("Cannot find a process with the process identifier {id}."),
                            Value::Int32(id),
                        );
                        self.cmdlet_result::<()>(Err(error), &bound.named)?;
                    }
                }
            }
        }
        if let Some(names) = names {
            // Elsewhere the process table carries different names, and a name
            // must never select a process that pwsh would leave alone.
            if !cfg!(target_os = "linux") {
                return Err(refuse("selecting processes by name on this platform"));
            }
            let names = mandatory_strings(command, "Name", names)?;
            let table = process::processes().map_err(|_| refuse("reading the process table"))?;
            for name in names {
                let name = name.to_string();
                if control == Control::Wait && name.parse::<i32>().is_ok() {
                    return Err(refuse("Wait-Process with a numeric name"));
                }
                let mut matched = false;
                for info in &table {
                    if ops::wildcard_match(&info.name, &name, false) {
                        matched = true;
                        add(&mut found, info);
                    }
                }
                if !matched && !fs_paths::has_wildcard(&name) {
                    let error = not_found(
                        control,
                        "NoProcessFoundForGivenName",
                        &name,
                        &format!(
                            "Cannot find a process with the name \"{name}\". Verify the process name and call the cmdlet again."
                        ),
                        Value::String(name.as_str().into()),
                    );
                    self.cmdlet_result::<()>(Err(error), &bound.named)?;
                }
            }
        }
        sort_targets(&mut found);
        Ok(found)
    }

    pub(super) fn control_process(
        &mut self,
        control: Control,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(
            arguments,
            match control {
                Control::Wait => WAIT,
                Control::Stop => STOP,
            },
        )?;
        let mut ids = bound.value("Id");
        let mut names = bound.value("Name");
        let objects = bound.value("InputObject");
        if let Some(value) = bound.value("Positional") {
            // Integers bind -Id without conversion, anything else -Name.
            let numbers = flatten_value(value.clone())
                .iter()
                .all(|value| matches!(value.base_value(), Value::Int32(_)));
            let slot = if numbers { &mut ids } else { &mut names };
            if slot.replace(value).is_some() {
                return Err(refuse("this process cmdlet positional argument"));
            }
        }
        if control == Control::Stop
            && ids.is_some_and(|value| {
                flatten_value(value.clone())
                    .iter()
                    .any(|value| value.to_string().parse::<i32>().is_err())
            })
        {
            return Err(refuse("this process ID"));
        }
        let sources = usize::from(ids.is_some())
            + usize::from(names.is_some())
            + usize::from(objects.is_some())
            + usize::from(has_upstream);
        if sources != 1 {
            return Err(refuse("this cmdlet without exactly one process source"));
        }
        let limit = match bound.value("Timeout") {
            Some(value) => {
                let seconds = convert_int32(value).map_err(|_| refuse("this time-out"))?;
                let seconds = u64::try_from(seconds).map_err(|_| refuse("this time-out"))?;
                Some(Duration::from_secs(seconds))
            }
            None => None,
        };

        let targets = if has_upstream {
            input
                .iter()
                .map(input_target)
                .collect::<Result<Vec<_>, _>>()?
        } else if let Some(objects) = objects {
            let mut targets = flatten_value(objects.clone())
                .iter()
                .map(input_target)
                .collect::<Result<Vec<_>, _>>()?;
            sort_targets(&mut targets);
            targets
        } else {
            self.matching_processes(control, &bound, ids, names)?
        };
        let own = i32::try_from(std::process::id()).unwrap_or(-1);
        match control {
            Control::Stop => stop_processes(&targets, own)?,
            Control::Wait => {
                if targets.iter().any(|target| target.pid == own) {
                    return Err(refuse("Wait-Process on the shell itself"));
                }
                self.wait_processes(&targets, limit, &bound)?;
            }
        }
        Ok(if bound.switch("PassThru") {
            targets.into_iter().map(|target| target.object).collect()
        } else {
            Vec::new()
        })
    }

    fn wait_processes(
        &mut self,
        targets: &[Target],
        limit: Option<Duration>,
        bound: &Bound,
    ) -> Result<(), EngineError> {
        let any = bound.switch("Any");
        let deadline = limit.map(|limit| Instant::now() + limit);
        let running = loop {
            let running: Vec<&Target> = targets
                .iter()
                .filter(|target| {
                    !target.exited
                        && (process::is_running(target.pid) || child_process::unreaped(target.pid))
                })
                .collect();
            if running.is_empty() || (any && running.len() < targets.len()) {
                return Ok(());
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                break running;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        for target in running {
            let name = &target.name;
            let error = process_error(
                Control::Wait,
                "ProcessNotTerminated",
                &format!(
                    "CloseError: (System.Diagnostics.Process ({name}):Process) [Wait-Process], TimeoutException"
                ),
                "System.TimeoutException",
                &format!(
                    "This command stopped operation because process \"{name} ({})\" is not stopped in the specified time-out.",
                    target.pid
                ),
                target.object.clone(),
            );
            self.cmdlet_result::<()>(Err(error), &bound.named)?;
        }
        Ok(())
    }
}

fn stop_processes(targets: &[Target], own: i32) -> Result<(), EngineError> {
    // The shell itself goes last, after every other target.
    let others = targets.iter().filter(|target| target.pid != own);
    let selves = targets.iter().filter(|target| target.pid == own);
    for target in others.chain(selves) {
        // An exited process is left alone: its ID may have been reused.
        if target.exited {
            continue;
        }
        if target.pid == own {
            std::io::Write::flush(&mut std::io::stdout())?;
        }
        if rpsh_native::kill_process(target.pid).is_err() && process::is_running(target.pid) {
            return Err(refuse("this process stop failure"));
        }
    }
    Ok(())
}
