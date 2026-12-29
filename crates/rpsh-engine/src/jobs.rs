//! Background jobs. Upstream: `StartJobCommand`, `WaitJobCommand`,
//! `StopJobCommand`, `RemoveJobCommand` and `ReceiveJobCommand`.
//!
//! The reference runs a job in a child `pwsh`; this runs it in a child
//! `rpsh --rpsh-job`. Each value the job writes comes back on the child's
//! standard output as one line, so only values whose type survives that trip
//! are handled: primitives, strings, `$null` and arrays of them. A job that
//! produces anything else, including errors and host messages, is refused when
//! it is received. The remoting note properties the reference adds to received
//! values (`PSComputerName`, `RunspaceId`) are not added.

use std::borrow::Cow;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rpsh_runtime::{ArrayList, PsString, RuntimeError, Value};

use super::events::Bound;
use super::{Engine, EngineError, PreparedArguments, ScriptException, errors, flatten_value};

/// The switch that makes `rpsh` run one job from its standard input.
pub const HOST_SWITCH: &str = "--rpsh-job";
pub(super) const TYPE: &str = "System.Management.Automation.PSRemotingJob";

/// Starts every line that is not host output.
const MARK: u8 = 1;
const RUNNING: u8 = 0;
const COMPLETED: u8 = 1;
const FAILED: u8 = 2;
const STOPPED: u8 = 3;
/// The job needed something rpsh does not implement.
const UNSUPPORTED: u8 = 4;

/// What the thread watching a job's process shares with the engine.
#[derive(Debug, Default)]
struct Shared {
    status: AtomicU8,
    stop: AtomicBool,
    /// The job produced something that cannot be passed back.
    other: AtomicBool,
    unread: Mutex<Vec<String>>,
}

impl Shared {
    fn status(&self) -> u8 {
        self.status.load(Ordering::SeqCst)
    }

    fn unread(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.unread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Wait for a stop request to take effect.
    fn stop_now(&self) {
        self.stop.store(true, Ordering::SeqCst);
        while self.status() == RUNNING {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// A job object holds its index here, so `State` is read live.
static REGISTRY: Mutex<Vec<Arc<Shared>>> = Mutex::new(Vec::new());

fn registry() -> std::sync::MutexGuard<'static, Vec<Arc<Shared>>> {
    REGISTRY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Debug)]
pub(super) struct Background {
    pub(super) id: i32,
    pub(super) name: String,
    pub(super) object: Value,
    shared: Arc<Shared>,
}

/// The reference ends a job's process when the session ends.
impl Drop for Background {
    fn drop(&mut self) {
        if self.shared.status() == RUNNING {
            self.shared.stop_now();
        }
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

/// The live properties of the job registered as `key`.
pub(super) fn property(key: i64, name: &str) -> Option<Result<Value, RuntimeError>> {
    const UNHANDLED: [&str; 16] = [
        "ChildJobs",
        "Output",
        "Error",
        "Warning",
        "Verbose",
        "Debug",
        "Information",
        "Progress",
        "JobStateInfo",
        "InstanceId",
        "StatusMessage",
        "PSBeginTime",
        "PSEndTime",
        "Finished",
        "Runspace",
        "OnBeginTime",
    ];
    let shared = registry().get(usize::try_from(key).ok()?)?.clone();
    let status = shared.status();
    let refuse = |feature| Some(Err(RuntimeError::NotImplemented { feature }));
    if name.eq_ignore_ascii_case("State") {
        let state = match status {
            RUNNING => "Running",
            COMPLETED => "Completed",
            FAILED => "Failed",
            STOPPED => "Stopped",
            _ => return refuse("a background job rpsh cannot run"),
        };
        Some(Ok(text(state)))
    } else if name.eq_ignore_ascii_case("HasMoreData") {
        let more =
            status == RUNNING || shared.other.load(Ordering::SeqCst) || !shared.unread().is_empty();
        Some(Ok(Value::Bool(more)))
    } else if UNHANDLED
        .iter()
        .any(|known| known.eq_ignore_ascii_case(name))
    {
        refuse("this property of a background job")
    } else {
        None
    }
}

fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<String> {
    let bytes = text
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect::<Option<Vec<_>>>()?;
    String::from_utf8(bytes).ok()
}

/// Append `value` as a tag, its text and `;`. `false` for a value whose type
/// cannot be passed between the two processes.
fn encode(value: &Value, out: &mut String) -> bool {
    let string = |tag: char, value: &PsString, out: &mut String| {
        let shown = value.to_string_lossy();
        // A lone surrogate would not survive.
        if PsString::from(shown.as_str()) != *value {
            return false;
        }
        out.push(tag);
        out.push_str(&hex(&shown));
        out.push(';');
        true
    };
    let items = |items: &[Value], out: &mut String| {
        out.push_str(&format!("a{};", items.len()));
        items.iter().all(|item| encode(item, out))
    };
    match value.base_value() {
        Value::Null => out.push_str("n;"),
        Value::Bool(value) => out.push_str(if *value { "t;" } else { "f;" }),
        Value::Char(value) => out.push_str(&format!("c{value};")),
        Value::Int32(value) => out.push_str(&format!("i{value};")),
        Value::Int64(value) => out.push_str(&format!("l{value};")),
        Value::UInt32(value) => out.push_str(&format!("j{value};")),
        Value::UInt64(value) => out.push_str(&format!("k{value};")),
        Value::Int16(value) => out.push_str(&format!("h{value};")),
        Value::UInt16(value) => out.push_str(&format!("q{value};")),
        Value::Byte(value) => out.push_str(&format!("y{value};")),
        Value::SByte(value) => out.push_str(&format!("z{value};")),
        Value::Double(value) => out.push_str(&format!("d{};", value.to_bits())),
        Value::Decimal(value) => return string('m', value, out),
        Value::BigInteger(value) => return string('g', value, out),
        Value::String(value) => return string('s', value, out),
        Value::Array(values) | Value::StringArray(values) => return items(values, out),
        Value::ArrayList(list) | Value::ObjectList(list) => return items(&list.items(), out),
        _ => return false,
    }
    true
}

/// Read one value from the front of `text`. Arrays come back as `ArrayList`,
/// as they do from the reference's deserializer.
fn decode(text: &mut &str) -> Option<Value> {
    let (first, rest) = text.split_once(';')?;
    *text = rest;
    let mut characters = first.chars();
    let tag = characters.next()?;
    let body = characters.as_str();
    Some(match tag {
        'n' => Value::Null,
        't' => Value::Bool(true),
        'f' => Value::Bool(false),
        'c' => Value::Char(body.parse().ok()?),
        'i' => Value::Int32(body.parse().ok()?),
        'l' => Value::Int64(body.parse().ok()?),
        'j' => Value::UInt32(body.parse().ok()?),
        'k' => Value::UInt64(body.parse().ok()?),
        'h' => Value::Int16(body.parse().ok()?),
        'q' => Value::UInt16(body.parse().ok()?),
        'y' => Value::Byte(body.parse().ok()?),
        'z' => Value::SByte(body.parse().ok()?),
        'd' => Value::Double(f64::from_bits(body.parse().ok()?)),
        'm' => Value::Decimal(unhex(body)?.as_str().into()),
        'g' => Value::BigInteger(unhex(body)?.as_str().into()),
        's' => Value::String(unhex(body)?.as_str().into()),
        'a' => {
            let count: usize = body.parse().ok()?;
            let items = (0..count)
                .map(|_| decode(text))
                .collect::<Option<Vec<_>>>()?;
            Value::ArrayList(ArrayList::from_values(items))
        }
        _ => return None,
    })
}

/// Collect what the job's process writes and record how it ended.
fn watch(mut child: Child, shared: Arc<Shared>) {
    let output = child.stdout.take().map(|stdout| {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let mut ended = None;
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                match line.split_first() {
                    Some((&MARK, [b'V', value @ ..])) => shared
                        .unread()
                        .push(String::from_utf8_lossy(value).into_owned()),
                    Some((&MARK, b"E")) => ended = Some(COMPLETED),
                    Some((&MARK, b"F")) => ended = Some(FAILED),
                    _ => shared.other.store(true, Ordering::SeqCst),
                }
            }
            ended
        })
    });
    let errors = child.stderr.take().map(|mut stderr| {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while stderr.read(&mut buffer).is_ok_and(|read| read > 0) {
                shared.other.store(true, Ordering::SeqCst);
            }
        })
    });
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            // This is the process started for this job and no other.
            let _ = child.kill();
            let _ = child.wait();
            // Take what it had written. A program the job started can hold
            // the pipe open, so do not wait for long.
            let limit = Instant::now() + Duration::from_millis(200);
            while output.as_ref().is_some_and(|reader| !reader.is_finished())
                && Instant::now() < limit
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            shared.status.store(STOPPED, Ordering::SeqCst);
            return;
        }
        match child.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Ok(Some(_)) | Err(_) => break,
        }
    }
    let ended = output.and_then(|reader| reader.join().ok()).flatten();
    if let Some(reader) = errors {
        let _ = reader.join();
    }
    shared
        .status
        .store(ended.unwrap_or(UNSUPPORTED), Ordering::SeqCst);
}

/// An error about a job that was not found, or could not be removed.
fn job_error(
    command: &str,
    id: &str,
    category: &str,
    kind: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let exception = Value::object(vec![
        ("__TypeName".into(), text(&format!("System.{kind}"))),
        ("Message".into(), text(message)),
        ("InnerException".into(), Value::Null),
    ]);
    let record = errors::record_with_exception(
        &format!(
            "{id},Microsoft.PowerShell.Commands.{}Command",
            command.replace('-', "")
        ),
        category,
        exception,
        message,
        target,
    );
    EngineError::Script(ScriptException::new(record))
}

pub(super) fn not_found(command: &str, value: &Value) -> EngineError {
    let shown = value.to_string();
    let (id, type_name, message) = if matches!(value, Value::Int32(_)) {
        (
            "JobWithSpecifiedSessionNotFound",
            "Int32",
            format!(
                "The command cannot find a job with the job ID {shown}. Verify the value of the Id parameter and then try the command again."
            ),
        )
    } else {
        (
            "JobWithSpecifiedNameNotFound",
            "String",
            format!(
                "The command cannot find the job because the job name {shown} was not found. Verify the value of the Name parameter, and then try the command again."
            ),
        )
    };
    job_error(
        command,
        id,
        &format!("ObjectNotFound: ({shown}:{type_name}) [{command}], PSArgumentException"),
        "Management.Automation.PSArgumentException",
        &message,
        value.clone(),
    )
}

/// The error for removing a job that is still running.
pub(super) fn not_finished(id: i32, job: Value) -> EngineError {
    job_error(
        "Remove-Job",
        "JobObjectNotFinishedCannotBeRemoved",
        "InvalidOperation: (System.Management.A…ation.PSRemotingJob:PSRemotingJob) [Remove-Job], ArgumentException",
        "ArgumentException",
        &format!(
            "The command cannot remove the job with the job ID {id} because the job is not finished. To remove the job, first stop the job, or use the Force parameter. (Parameter 'Job')"
        ),
        job,
    )
}

impl Background {
    /// Start `script` with `arguments` in a child process.
    pub(super) fn start(
        id: i32,
        name: String,
        script: &PsString,
        arguments: &[Value],
        environment: &[(String, Option<String>)],
    ) -> Result<Self, EngineError> {
        let mut request = String::new();
        if !encode(&Value::String(script.clone()), &mut request) {
            return Err(refuse("this job script"));
        }
        request.push('\n');
        request.push_str(&format!("a{};", arguments.len()));
        if !arguments.iter().all(|item| encode(item, &mut request)) {
            return Err(refuse("a job argument of this type"));
        }
        let program = std::env::current_exe().map_err(|_| refuse("starting a job"))?;
        let mut command = Command::new(program);
        for (name, value) in environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        // The job starts in the caller's location, as PowerShell spells it.
        command.env("PWD", super::location::path());
        let mut child = command
            .arg(HOST_SWITCH)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| refuse("starting a job"))?;
        if let Some(mut input) = child.stdin.take() {
            input
                .write_all(request.as_bytes())
                .map_err(|_| refuse("starting a job"))?;
        }
        let shared = Arc::new(Shared::default());
        let watched = shared.clone();
        std::thread::spawn(move || watch(child, watched));
        let key = {
            let mut registry = registry();
            registry.push(shared.clone());
            registry.len() - 1
        };
        let object = Value::object(vec![
            ("__TypeName".into(), text(TYPE)),
            ("__Text".into(), text(TYPE)),
            (
                super::events::STATE.into(),
                Value::Int64(i64::try_from(key).unwrap_or(i64::MAX)),
            ),
            ("State".into(), Value::Null),
            ("HasMoreData".into(), Value::Null),
            ("Location".into(), text("localhost")),
            ("Command".into(), Value::String(script.clone())),
            ("Id".into(), Value::Int32(id)),
            ("Name".into(), text(&name)),
            ("PSJobTypeName".into(), text("BackgroundJob")),
        ]);
        Ok(Self {
            id,
            name,
            object,
            shared,
        })
    }

    pub(super) fn running(&self) -> bool {
        self.shared.status() == RUNNING
    }

    /// Stop the job if it is still running.
    pub(super) fn stop(&self) {
        if self.running() {
            self.shared.stop_now();
        }
    }

    /// Refuse a finished job whose state cannot be trusted.
    pub(super) fn check(&self) -> Result<(), EngineError> {
        if self.shared.status() == UNSUPPORTED {
            return Err(refuse("a background job rpsh cannot run"));
        }
        Ok(())
    }

    /// The values written since the last call, keeping them if `keep`.
    pub(super) fn receive(&self, keep: bool) -> Result<Vec<Value>, EngineError> {
        self.check()?;
        // The error that ended a failed job would be shown here.
        if self.shared.other.load(Ordering::SeqCst) || self.shared.status() == FAILED {
            return Err(refuse("errors or host messages from a background job"));
        }
        let lines = if keep {
            self.shared.unread().clone()
        } else {
            std::mem::take(&mut *self.shared.unread())
        };
        lines
            .iter()
            .map(|line| decode(&mut line.as_str()).ok_or_else(|| refuse("this job output")))
            .collect()
    }
}

impl Engine {
    /// Send one output record of a job to the process that started it.
    pub(super) fn send_job_value(
        &mut self,
        value: &Value,
        out: &mut dyn Write,
    ) -> Result<(), EngineError> {
        if matches!(value, Value::AutomationNull) {
            return Ok(());
        }
        let mut line = String::new();
        if encode(value, &mut line) {
            writeln!(out, "{}V{line}", char::from(MARK))?;
        } else {
            // Anything but a marked line makes the job's output refused.
            writeln!(out, "unsupported")?;
        }
        out.flush()?;
        Ok(())
    }

    /// Run the job described by `request`, writing its records to `out`.
    pub fn run_job(&mut self, request: &str, out: &mut dyn Write) -> Result<(), EngineError> {
        let bad = || refuse("this job request");
        let (mut script, mut arguments) = request.split_once('\n').ok_or_else(bad)?;
        let script = decode(&mut script).ok_or_else(bad)?.to_string();
        let Value::ArrayList(arguments) = decode(&mut arguments).ok_or_else(bad)? else {
            return Err(bad());
        };
        let arguments = arguments.items().to_vec();
        self.variables
            .insert("__rpshjobarguments".to_owned(), Value::array(arguments));
        self.job_host = true;
        let source = format!("& {{{script}\n}} @__rpshJobArguments");
        let result = self.run_command_text(&source, out);
        if self.job_messages {
            // An unmarked line refuses the output, as host text does.
            writeln!(out, "message")?;
        }
        match result {
            Ok(_) => writeln!(out, "{}E", char::from(MARK))?,
            Err(EngineError::Script(_)) => writeln!(out, "{}F", char::from(MARK))?,
            Err(error) => return Err(error),
        }
        out.flush()?;
        Ok(())
    }
}

/// A job of either kind, by its place in the list of that kind.
#[derive(Clone, Copy)]
enum Found {
    Event(usize),
    Background(usize),
}

impl Engine {
    /// The jobs `value` names: an id, a name or a job object.
    fn find_jobs(&self, value: &Value) -> Result<Vec<Found>, EngineError> {
        let events = &self.events;
        let by_id = |id: i32| {
            let event = events.jobs.iter().position(|job| job.id == id);
            let background = events.background.iter().position(|job| job.id == id);
            event
                .map(Found::Event)
                .or(background.map(Found::Background))
                .into_iter()
                .collect::<Vec<_>>()
        };
        Ok(match value {
            Value::Int32(id) => by_id(*id),
            Value::String(name) => {
                let name = name.to_string_lossy();
                let every = name == "*";
                if !every && name.contains(['*', '?', '[']) {
                    return Err(refuse("a wildcard job name"));
                }
                let event = events
                    .jobs
                    .iter()
                    .enumerate()
                    .filter(|(_, job)| every || job.name.eq_ignore_ascii_case(&name))
                    .map(|(index, job)| (job.id, Found::Event(index)));
                let background = events
                    .background
                    .iter()
                    .enumerate()
                    .filter(|(_, job)| every || job.name.eq_ignore_ascii_case(&name))
                    .map(|(index, job)| (job.id, Found::Background(index)));
                let mut found: Vec<_> = event.chain(background).collect();
                found.sort_by_key(|(id, _)| *id);
                found.into_iter().map(|(_, job)| job).collect()
            }
            value if super::events::view_type(value).is_some() => {
                let found = match super::member(value, "Id") {
                    Ok(Value::Int32(id)) => by_id(id),
                    _ => Vec::new(),
                };
                if found.is_empty() {
                    return Err(refuse("a job that was removed"));
                }
                found
            }
            _ => return Err(refuse("this way of naming a job")),
        })
    }

    /// The jobs named on the command line and in the pipeline, reporting the
    /// ones that do not exist.
    fn named_jobs(
        &mut self,
        command: &str,
        bound: &Bound,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Found>, EngineError> {
        let mut wanted: Vec<Value> = pipeline.map_or_else(Vec::new, <[Value]>::to_vec);
        for (key, value) in &bound.values {
            if matches!(key.as_str(), "job" | "id" | "name") {
                wanted.extend(flatten_value(value.clone()));
            }
        }
        if wanted.is_empty() {
            return Err(refuse("a job command without a job"));
        }
        let mut jobs = Vec::new();
        for value in wanted {
            let found = self.find_jobs(&value)?;
            if found.is_empty() && value != Value::String("*".into()) {
                self.cmdlet_result::<()>(Err(not_found(command, &value)), &bound.named)?;
            }
            jobs.extend(found);
        }
        Ok(jobs)
    }

    fn job_object(&self, job: Found) -> Value {
        match job {
            Found::Event(index) => self.events.jobs[index].object.clone(),
            Found::Background(index) => self.events.background[index].object.clone(),
        }
    }

    fn job_finished(&self, job: Found) -> bool {
        match job {
            Found::Event(index) => matches!(
                super::member(&self.events.jobs[index].object, "State")
                    .map(|state| state.to_string())
                    .as_deref(),
                Ok("Completed" | "Failed" | "Stopped")
            ),
            Found::Background(index) => !self.events.background[index].running(),
        }
    }

    /// Wait for `jobs`, or for the first of them with `any`. Returns those
    /// that finished, which is none of them after a timeout.
    fn await_jobs(
        &mut self,
        jobs: &[Found],
        any: bool,
        timeout: Option<Duration>,
    ) -> Result<Vec<Found>, EngineError> {
        let deadline = timeout.map(|limit| Instant::now() + limit);
        loop {
            let finished: Vec<_> = jobs
                .iter()
                .copied()
                .filter(|job| self.job_finished(*job))
                .collect();
            let done = if any {
                !finished.is_empty()
            } else {
                finished.len() == jobs.len()
            };
            if done {
                for job in &finished {
                    if let Found::Background(index) = job {
                        self.events.background[*index].check()?;
                    }
                }
                let count = if any { 1 } else { finished.len() };
                return Ok(finished.into_iter().take(count).collect());
            }
            match deadline {
                Some(deadline) if Instant::now() >= deadline => {
                    if finished.is_empty() {
                        return Ok(finished);
                    }
                    return Err(refuse("a wait that timed out with some jobs finished"));
                }
                // An event job runs until it is unregistered.
                None if jobs.iter().any(|job| matches!(job, Found::Event(_))) => {
                    return Err(refuse("waiting on an event job forever"));
                }
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }

    pub(super) fn start_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &["scriptblock", "argumentlist", "name", "args"],
            1,
            &[],
        )?;
        if pipeline.is_some() {
            return Err(refuse("pipeline input to a job"));
        }
        let Some(Value::ScriptBlock(block)) = bound.get("scriptblock") else {
            return Err(refuse("Start-Job without a script block"));
        };
        let script = block.source().clone();
        if script
            .to_string_lossy()
            .to_ascii_lowercase()
            .contains("$using:")
        {
            return Err(refuse("$using: in a job"));
        }
        let passed = match bound.get("argumentlist").or_else(|| bound.get("args")) {
            None => Vec::new(),
            Some(Value::Null) => vec![Value::Null],
            Some(value) => flatten_value(value.clone()),
        };
        // The reference numbers a job and its child job.
        let id = self.events.job_count + 1;
        let name = bound.text("name").unwrap_or_else(|| format!("Job{id}"));
        let environment: Vec<_> = super::environment::child_overrides(&self.variables)
            .map(|(name, value)| (name.to_owned(), value.map(Cow::into_owned)))
            .collect();
        let job = Background::start(id, name, &script, &passed, &environment)?;
        self.events.job_count += 2;
        let object = job.object.clone();
        self.events.background.push(job);
        Ok(vec![object])
    }

    pub(super) fn get_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["id", "name"], 1, &[])?;
        if bound.values.is_empty() {
            let event = self.events.jobs.iter().map(|job| (job.id, &job.object));
            let background = self
                .events
                .background
                .iter()
                .map(|job| (job.id, &job.object));
            let mut all: Vec<_> = event.chain(background).collect();
            all.sort_by_key(|(id, _)| *id);
            return Ok(all.into_iter().map(|(_, job)| job.clone()).collect());
        }
        let jobs = self.named_jobs("Get-Job", &bound, None)?;
        Ok(jobs.into_iter().map(|job| self.job_object(job)).collect())
    }

    pub(super) fn wait_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound =
            self.bind_event_command(arguments, &["job", "id", "name", "timeout"], 1, &["any"])?;
        let jobs = self.named_jobs("Wait-Job", &bound, pipeline)?;
        let timeout = bound
            .number("timeout")?
            .and_then(|seconds| u64::try_from(seconds).ok())
            .map(Duration::from_secs);
        let finished = self.await_jobs(&jobs, bound.switch("any"), timeout)?;
        Ok(finished
            .into_iter()
            .map(|job| self.job_object(job))
            .collect())
    }

    pub(super) fn receive_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &["job", "id", "name"],
            1,
            &["keep", "wait", "autoremovejob"],
        )?;
        let (keep, wait) = (bound.switch("keep"), bound.switch("wait"));
        let remove = bound.switch("autoremovejob");
        if remove && !wait {
            return Err(refuse("Receive-Job -AutoRemoveJob without -Wait"));
        }
        let jobs = self.named_jobs("Receive-Job", &bound, pipeline)?;
        if wait {
            self.await_jobs(&jobs, false, None)?;
        }
        let mut output = Vec::new();
        let mut received = Vec::new();
        for job in jobs {
            match job {
                Found::Event(index) => {
                    let job = &mut self.events.jobs[index];
                    if keep {
                        output.extend(job.output.iter().cloned());
                    } else {
                        output.append(&mut job.output);
                    }
                }
                Found::Background(index) => {
                    let job = &self.events.background[index];
                    output.extend(job.receive(keep)?);
                    received.push(job.id);
                }
            }
        }
        if remove {
            self.events
                .background
                .retain(|job| !received.contains(&job.id));
        }
        Ok(output)
    }

    pub(super) fn stop_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["job", "id", "name"], 1, &["passthru"])?;
        let jobs = self.named_jobs("Stop-Job", &bound, pipeline)?;
        let mut stopped = Vec::new();
        for job in jobs {
            let Found::Background(index) = job else {
                return Err(refuse("stopping an event job"));
            };
            self.events.background[index].stop();
            stopped.push(self.job_object(job));
        }
        if !bound.switch("passthru") {
            stopped.clear();
        }
        Ok(stopped)
    }

    pub(super) fn remove_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["job", "id", "name"], 1, &["force"])?;
        let jobs = self.named_jobs("Remove-Job", &bound, pipeline)?;
        let force = bound.switch("force");
        let (mut event, mut background) = (Vec::new(), Vec::new());
        for job in jobs {
            match job {
                Found::Event(index) => {
                    if !self.job_finished(job) {
                        return Err(refuse("removing an event job that is still subscribed"));
                    }
                    event.push(self.events.jobs[index].id);
                }
                Found::Background(index) => {
                    let found = &self.events.background[index];
                    if found.running() && !force {
                        let error = not_finished(found.id, found.object.clone());
                        self.cmdlet_result::<()>(Err(error), &bound.named)?;
                        continue;
                    }
                    background.push(found.id);
                }
            }
        }
        self.events.jobs.retain(|job| !event.contains(&job.id));
        // Dropping a job stops it.
        self.events
            .background
            .retain(|job| !background.contains(&job.id));
        Ok(Vec::new())
    }
}
