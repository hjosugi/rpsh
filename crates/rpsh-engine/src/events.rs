//! The event queue and engine event subscriptions. Upstream:
//! `PSLocalEventManager`, `NewEventCommand`, `RegisterEngineEventCommand`,
//! `WaitEventCommand` and `ReceiveJobCommand` for a `PSEventJob`.
//!
//! The reference runs a pending `-Action` when the next command, script block
//! or loop starts, and when the script ends. `run_event_actions` is called at
//! those points.

use std::collections::VecDeque;
use std::io::Write;

use rpsh_format::CommandTableItem;
use rpsh_runtime::{
    ArrayList, RuntimeError, ScriptBlock, ScriptEnvironment, ScriptModule, Value, ops,
};

use super::script_module::{Exports, Meta, description};
use super::{
    ArgumentBinding, Engine, EngineError, FunctionDef, PreparedArguments, ScriptException, errors,
    flatten_value, functions,
};

const EVENT: &str = "System.Management.Automation.PSEventArgs";
const SUBSCRIBER: &str = "System.Management.Automation.PSEventSubscriber";
const JOB: &str = "System.Management.Automation.PSEventJob";
const EXITING: &str = "PowerShell.Exiting";
/// Holds a job's state, so every copy of the job object sees it change.
const STATE: &str = "__JobState";

#[derive(Debug, Default)]
pub(super) struct Events {
    runspace: Option<String>,
    raised: i32,
    subscribed: i32,
    job_count: i32,
    /// Events no subscriber's action took.
    queue: Vec<Value>,
    subscribers: Vec<Subscriber>,
    jobs: Vec<Job>,
    pending: VecDeque<Pending>,
    running: bool,
}

impl Events {
    pub(super) fn has_pending(&self) -> bool {
        !self.pending.is_empty() && !self.running
    }

    pub(super) fn running(&self) -> bool {
        self.running
    }
}

#[derive(Debug, Clone)]
struct Subscriber {
    id: i32,
    source: String,
    job: i32,
    /// Triggers left before it unsubscribes itself.
    remaining: Option<i32>,
    object: Value,
}

#[derive(Debug, Clone)]
struct Job {
    id: i32,
    name: String,
    module: ScriptModule,
    action: ScriptBlock,
    state: ArrayList,
    output: Vec<Value>,
    object: Value,
}

#[derive(Debug, Clone)]
struct Pending {
    job: i32,
    subscriber: Value,
    event: Value,
    last: bool,
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn property(value: &Value, name: &str) -> Value {
    super::member(value, name).unwrap_or(Value::Null)
}

fn job_state(state: &ArrayList) -> String {
    state
        .items()
        .first()
        .map_or_else(String::new, ToString::to_string)
}

fn set_state(state: &ArrayList, value: &str) {
    if let Some(slot) = state.items_mut().first_mut() {
        *slot = text(value);
    }
}

/// `State` and `HasMoreData` of a job object, read live.
pub(super) fn job_property(entries: &[(String, Value)], name: &str) -> Option<Value> {
    let (_, Value::ArrayList(state)) = entries.iter().find(|(key, _)| key == STATE)? else {
        return None;
    };
    if name.eq_ignore_ascii_case("State") {
        Some(text(&job_state(state)))
    } else if name.eq_ignore_ascii_case("HasMoreData") {
        Some(Value::Bool(job_state(state) == "Running"))
    } else {
        None
    }
}

/// The type whose default view an object uses, if it is one of these.
pub(super) fn view_type(value: &Value) -> Option<&'static str> {
    if !matches!(value, Value::Object(_)) {
        return None;
    }
    let name = super::hidden_type(value)?;
    [EVENT, SUBSCRIBER, JOB]
        .into_iter()
        .find(|known| *known == name.as_str())
}

/// Give a job object the state it has now, in place of the live lookup.
/// Formatting happens later than output, and reads the stored entries.
pub(super) fn freeze_job(entries: &mut Vec<(String, Value)>) {
    let Some(state) = job_property(entries, "State") else {
        return;
    };
    let more = job_property(entries, "HasMoreData").unwrap_or(Value::Null);
    entries.retain_mut(|(key, stored)| {
        match key.as_str() {
            "State" => *stored = state.clone(),
            "HasMoreData" => *stored = more.clone(),
            _ => {}
        }
        key != STATE
    });
}

/// A table row shows the job as it was when it was written.
pub(super) fn snapshot(value: Value) -> Value {
    match &value {
        Value::Object(entries) if view_type(&value) == Some(JOB) => {
            let mut entries = entries.as_ref().clone();
            freeze_job(&mut entries);
            Value::object(entries)
        }
        _ => value,
    }
}

/// The text of one value in a list view, or `None` for a value whose view is
/// not rendered here.
fn list_text(value: &Value) -> Option<String> {
    let scalar = |value: &Value| {
        matches!(
            value,
            Value::Null
                | Value::Bool(_)
                | Value::Int32(_)
                | Value::Int64(_)
                | Value::Double(_)
                | Value::Decimal(_)
                | Value::String(_)
        )
    };
    let shown = match value {
        Value::AutomationNull => String::new(),
        value if scalar(value) => value.to_string(),
        Value::Array(items) | Value::StringArray(items) => {
            if !items.iter().all(scalar) {
                return None;
            }
            let mut shown: Vec<_> = items.iter().take(4).map(ToString::to_string).collect();
            if items.len() > 4 {
                shown[3].push('…');
            }
            format!("{{{}}}", shown.join(", "))
        }
        Value::Object(_) => match super::hidden_type(value)?.as_str() {
            "System.Guid" => value.to_string(),
            JOB => JOB.to_owned(),
            "System.DateTime" => {
                let [year, month, day, hour, minute, second] = super::datetime_fields(value)?;
                let half = if hour < 12 { "AM" } else { "PM" };
                let hour = match hour % 12 {
                    0 => 12,
                    hour => hour,
                };
                format!("{month}/{day}/{year} {hour}:{minute:02}:{second:02}\u{202f}{half}")
            }
            _ => return None,
        },
        _ => return None,
    };
    // A longer value wraps, and line breaks are laid out differently.
    (shown.chars().count() <= 60 && !shown.contains(['\r', '\n'])).then_some(shown)
}

fn list_rows(value: &Value) -> Option<Vec<(&'static str, String)>> {
    let names: &[&'static str] = match view_type(value)? {
        EVENT => &[
            "ComputerName",
            "RunspaceId",
            "EventIdentifier",
            "Sender",
            "SourceEventArgs",
            "SourceArgs",
            "SourceIdentifier",
            "TimeGenerated",
            "MessageData",
        ],
        SUBSCRIBER => &[
            "SubscriptionId",
            "SourceObject",
            "EventName",
            "SourceIdentifier",
            "Action",
            "HandlerDelegate",
            "SupportEvent",
            "ForwardEvent",
        ],
        _ => return None,
    };
    names
        .iter()
        .map(|name| Some((*name, list_text(&property(value, name))?)))
        .collect()
}

/// Refuse an object whose default view would not come out as pwsh's.
pub(super) fn check_view(value: &Value) -> Result<(), EngineError> {
    if matches!(view_type(value), Some(EVENT | SUBSCRIBER)) && list_rows(value).is_none() {
        return Err(refuse("the default view of this event"));
    }
    Ok(())
}

/// The default view of events, subscribers and event jobs.
pub(super) fn format_view(input: &[Value], width: usize) -> String {
    if input.first().and_then(view_type) == Some(JOB) {
        let items: Vec<_> = input
            .iter()
            .filter(|value| !value.is_null_like())
            .map(|value| {
                if view_type(value) != Some(JOB) {
                    return CommandTableItem::Text(value.to_string());
                }
                CommandTableItem::Command(
                    [
                        "Id",
                        "Name",
                        "PSJobTypeName",
                        "State",
                        "HasMoreData",
                        "Location",
                        "Command",
                    ]
                    .map(|name| property(value, name).to_string()),
                )
            })
            .collect();
        return rpsh_format::job_table(&items, width);
    }
    let mut out = String::from("\n");
    for value in input.iter().filter(|value| !value.is_null_like()) {
        match list_rows(value) {
            Some(rows) => {
                for (name, shown) in rows {
                    out.push_str(&format!("{name:<16} : {shown}\n"));
                }
                out.push('\n');
            }
            None => {
                out.push_str(&value.to_string());
                out.push('\n');
            }
        }
    }
    out
}

fn event_error(command: &str, id: &str, message: &str) -> EngineError {
    let exception = Value::object(vec![
        ("__TypeName".into(), text("System.ArgumentException")),
        ("Message".into(), text(message)),
        ("InnerException".into(), Value::Null),
    ]);
    let record = errors::record_with_exception(
        &format!(
            "{id},Microsoft.PowerShell.Commands.{}Command",
            command.replace('-', "")
        ),
        &format!("InvalidArgument: (:) [{command}], ArgumentException"),
        exception,
        message,
        Value::Null,
    );
    EngineError::Script(ScriptException::new(record))
}

/// The arguments of one of these commands, matched to its parameters.
struct Bound {
    values: Vec<(String, Value)>,
    named: Vec<(String, Value)>,
}

impl Bound {
    fn get(&self, name: &str) -> Option<&Value> {
        self.values
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    fn switch(&self, name: &str) -> bool {
        self.get(name).is_some_and(ops::is_true)
    }

    fn text(&self, name: &str) -> Option<String> {
        self.get(name).map(ToString::to_string)
    }

    fn number(&self, name: &str) -> Result<Option<i32>, EngineError> {
        self.get(name)
            .map(|value| super::convert_int32(value).map_err(Into::into))
            .transpose()
    }
}

impl Engine {
    /// Match arguments to `parameters`; the first `positional` of them can also
    /// be given by position, and `switches` take no value.
    fn bind_event_command(
        &mut self,
        arguments: &PreparedArguments<'_>,
        parameters: &[&str],
        positional: usize,
        switches: &[&str],
    ) -> Result<Bound, EngineError> {
        let (unnamed, named) = self.evaluate_arguments_matching(arguments, |key| {
            let key = key.to_ascii_lowercase();
            if switches.contains(&key.as_str()) {
                ArgumentBinding::Switch
            } else {
                functions::common_binding(&key).unwrap_or(ArgumentBinding::Named)
            }
        })?;
        let mut values = Vec::new();
        for (key, value) in &named {
            let key = key.to_ascii_lowercase();
            if key == "erroraction" || key == "ea" {
                continue;
            }
            if !parameters.contains(&key.as_str()) && !switches.contains(&key.as_str()) {
                return Err(refuse("this parameter of an event command"));
            }
            values.push((key, value.clone()));
        }
        let mut unnamed = unnamed.into_iter();
        for name in &parameters[..positional] {
            if values.iter().any(|(key, _)| key == name) {
                continue;
            }
            let Some(value) = unnamed.next() else {
                break;
            };
            values.push(((*name).to_owned(), value));
        }
        if unnamed.next().is_some() {
            return Err(refuse("this argument of an event command"));
        }
        Ok(Bound { values, named })
    }

    fn runspace_id(&mut self) -> String {
        self.events
            .runspace
            .get_or_insert_with(super::new_guid_v7)
            .clone()
    }

    /// Queue an event, or hand it to the actions subscribed to its source.
    fn raise_event(&mut self, source: &str, sender: Value, args: Vec<Value>, data: Value) -> Value {
        self.events.raised += 1;
        let runspace = self.runspace_id();
        let (year, month, day, hour, minute, second) = super::current_datetime_fields();
        let event = Value::object(vec![
            ("__TypeName".into(), text(EVENT)),
            ("__Text".into(), text(EVENT)),
            ("ComputerName".into(), Value::Null),
            (
                "RunspaceId".into(),
                super::typed_scalar("System.Guid", &runspace),
            ),
            ("EventIdentifier".into(), Value::Int32(self.events.raised)),
            ("Sender".into(), sender),
            ("SourceEventArgs".into(), Value::Null),
            ("SourceArgs".into(), Value::array(args)),
            ("SourceIdentifier".into(), text(source)),
            (
                "TimeGenerated".into(),
                super::datetime_value(year, month, day, hour, minute, second),
            ),
            ("MessageData".into(), data),
        ]);
        let mut taken = false;
        let pending = &mut self.events.pending;
        self.events.subscribers.retain_mut(|subscriber| {
            if !subscriber.source.eq_ignore_ascii_case(source) {
                return true;
            }
            taken = true;
            if let Some(remaining) = &mut subscriber.remaining {
                *remaining -= 1;
            }
            let last = subscriber.remaining == Some(0);
            pending.push_back(Pending {
                job: subscriber.job,
                subscriber: subscriber.object.clone(),
                event: event.clone(),
                last,
            });
            !last
        });
        if !taken {
            self.events.queue.push(event.clone());
        }
        event
    }

    /// Run the actions whose events have been raised.
    pub(super) fn run_event_actions(&mut self) -> Result<(), EngineError> {
        if !self.events.has_pending() {
            return Ok(());
        }
        self.events.running = true;
        let mut result = Ok(());
        while result.is_ok()
            && let Some(pending) = self.events.pending.pop_front()
        {
            result = self.run_event_action(pending);
        }
        self.events.running = false;
        result
    }

    fn run_event_action(&mut self, pending: Pending) -> Result<(), EngineError> {
        let Some(job) = self.events.jobs.iter().find(|job| job.id == pending.job) else {
            return Ok(());
        };
        let (module, action, state) = (job.module.clone(), job.action.clone(), job.state.clone());
        set_state(&state, "Running");
        let body = FunctionDef::from_block_value(&action)?;
        let args = flatten_value(property(&pending.event, "SourceArgs"));
        let mut host = Vec::new();
        let caller_capture = self.capture.replace(Vec::new());
        let caller_failed = self.last_failed;
        // A table the caller has open stays open around the action.
        let caller_objects = std::mem::take(&mut self.host_objects);
        let caller_notices = std::mem::take(&mut self.host_notices);
        let flow = self.in_script_environment(&ScriptEnvironment::Module(module), |engine| {
            engine.bind_parameters(&[], &args, &[])?;
            let sender = property(&pending.event, "Sender");
            for (name, value) in [
                ("Event", pending.event.clone()),
                ("EventSubscriber", pending.subscriber.clone()),
                ("Sender", sender),
                ("EventArgs", Value::Null),
            ] {
                engine.variables.insert(name.to_owned(), value);
            }
            let block = body.syntax()?;
            if !block.named_blocks.is_empty() || !body.parameters.is_empty() {
                return Err(refuse("an event action with parameters or named blocks"));
            }
            let flow = engine.exec_block(&block.statements, &mut host)?;
            engine.flush_host(&mut host)?;
            Ok(flow)
        });
        let mut output = std::mem::replace(&mut self.capture, caller_capture).unwrap_or_default();
        self.last_failed = caller_failed;
        self.host_objects = caller_objects;
        self.host_notices = caller_notices;
        match flow {
            Ok(super::Flow::Normal) => {}
            Ok(super::Flow::Return(value)) => output.extend(value),
            Ok(_) => return Err(refuse("exit, break or continue in an event action")),
            Err(EngineError::Script(_)) => return Err(refuse("an error in an event action")),
            Err(other) => return Err(other),
        }
        if !host.is_empty() {
            let mut shown =
                String::from_utf8(host).map_err(|_| refuse("this output of an event action"))?;
            if shown.ends_with('\n') {
                shown.pop();
            }
            if self
                .host_objects
                .first()
                .is_some_and(super::uses_command_table)
            {
                self.host_objects.push(Value::String(shown.into()));
            } else {
                self.host_notices.push(shown);
            }
        }
        if pending.last {
            set_state(&state, "Stopped");
        }
        if let Some(job) = self
            .events
            .jobs
            .iter_mut()
            .find(|job| job.id == pending.job)
        {
            job.output.extend(output);
        }
        Ok(())
    }

    /// pwsh raises PowerShell.Exiting after the script, even one that failed.
    pub fn finish(&mut self, out: &mut dyn Write) -> Result<(), EngineError> {
        if self
            .events
            .subscribers
            .iter()
            .any(|subscriber| subscriber.source.eq_ignore_ascii_case(EXITING))
        {
            self.raise_event(EXITING, Value::Null, Vec::new(), Value::Null);
        }
        self.run_event_actions()?;
        self.flush_host(out)
    }

    pub(super) fn new_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &[
                "sourceidentifier",
                "sender",
                "eventarguments",
                "messagedata",
            ],
            4,
            &[],
        )?;
        let Some(source) = bound
            .text("sourceidentifier")
            .filter(|name| !name.is_empty())
        else {
            return Err(refuse("New-Event without a source identifier"));
        };
        let sender = bound.get("sender").cloned().unwrap_or(Value::Null);
        let args = match bound.get("eventarguments") {
            None | Some(Value::Null) => Vec::new(),
            Some(value) => flatten_value(value.clone()),
        };
        if args.iter().any(|value| {
            super::hidden_type(value).is_some_and(|name| name.as_str().ends_with("EventArgs"))
        }) {
            return Err(refuse("New-Event with an EventArgs argument"));
        }
        let data = bound.get("messagedata").cloned().unwrap_or(Value::Null);
        Ok(vec![self.raise_event(&source, sender, args, data)])
    }

    /// The queued events a `-SourceIdentifier` or `-EventIdentifier` selects.
    fn select_events(
        &mut self,
        command: &str,
        bound: &Bound,
        missing_id: &str,
    ) -> Result<Vec<Value>, EngineError> {
        let found: Vec<Value>;
        let missing;
        if let Some(id) = bound.number("eventidentifier")? {
            found = self
                .events
                .queue
                .iter()
                .filter(|event| property(event, "EventIdentifier") == Value::Int32(id))
                .cloned()
                .collect();
            missing = Some((
                missing_id,
                format!("Event with identifier '{id}' does not exist."),
            ));
        } else if let Some(source) = bound.text("sourceidentifier") {
            found = self
                .events
                .queue
                .iter()
                .filter(|event| {
                    let name = property(event, "SourceIdentifier").to_string();
                    ops::wildcard_match(&name, &source, false)
                })
                .cloned()
                .collect();
            missing = (!source.contains(['*', '?', '['])).then(|| {
                (
                    "INVALID_SOURCE_IDENTIFIER",
                    format!("Event with source identifier '{source}' does not exist."),
                )
            });
        } else {
            return Ok(self.events.queue.clone());
        }
        if found.is_empty()
            && let Some((id, message)) = missing
        {
            self.cmdlet_result::<()>(Err(event_error(command, id, &message)), &bound.named)?;
        }
        Ok(found)
    }

    pub(super) fn get_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound =
            self.bind_event_command(arguments, &["sourceidentifier", "eventidentifier"], 1, &[])?;
        self.select_events("Get-Event", &bound, "INVALID_SOURCE_IDENTIFIER")
    }

    pub(super) fn remove_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound =
            self.bind_event_command(arguments, &["sourceidentifier", "eventidentifier"], 1, &[])?;
        let selected = match pipeline {
            Some(input) => {
                if !bound.values.is_empty() || input.iter().any(|v| view_type(v) != Some(EVENT)) {
                    return Err(refuse("Remove-Event of this input"));
                }
                input.to_vec()
            }
            None => {
                if bound.values.is_empty() {
                    return Err(refuse("Remove-Event without an identifier"));
                }
                self.select_events("Remove-Event", &bound, "INVALID_EVENT_IDENTIFIER")?
            }
        };
        let gone: Vec<Value> = selected
            .iter()
            .map(|event| property(event, "EventIdentifier"))
            .collect();
        self.events
            .queue
            .retain(|event| !gone.contains(&property(event, "EventIdentifier")));
        Ok(Vec::new())
    }

    pub(super) fn wait_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["sourceidentifier", "timeout"], 1, &[])?;
        let source = bound.text("sourceidentifier").unwrap_or_else(|| "*".into());
        let found = self.events.queue.iter().find(|event| {
            let name = property(event, "SourceIdentifier").to_string();
            ops::wildcard_match(&name, &source, false)
        });
        if let Some(event) = found {
            return Ok(vec![event.clone()]);
        }
        // Nothing else can raise an event while this waits.
        match bound.number("timeout")? {
            Some(seconds) if seconds >= 0 => {
                std::thread::sleep(std::time::Duration::from_secs(seconds as u64));
                Ok(Vec::new())
            }
            _ => Err(refuse("Wait-Event that would never return")),
        }
    }

    pub(super) fn register_engine_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &[
                "sourceidentifier",
                "action",
                "messagedata",
                "maxtriggercount",
            ],
            2,
            &["supportevent", "forward"],
        )?;
        if bound.switch("supportevent") || bound.switch("forward") {
            return Err(refuse("support or forwarded event subscriptions"));
        }
        let Some(source) = bound
            .text("sourceidentifier")
            .filter(|name| !name.is_empty())
        else {
            return Err(refuse("Register-EngineEvent without a source identifier"));
        };
        if source.to_ascii_lowercase().starts_with("powershell.")
            && !source.eq_ignore_ascii_case(EXITING)
        {
            return Err(refuse("this engine event"));
        }
        let remaining = bound.number("maxtriggercount")?;
        if remaining.is_some_and(|count| count <= 0) {
            return Err(refuse("this MaxTriggerCount"));
        }
        let action = match bound.get("action") {
            Some(Value::ScriptBlock(block)) => block.clone(),
            // ThrowTerminatingError: -ErrorAction does not hide it.
            None | Some(Value::Null) => {
                return Err(event_error(
                    "Register-EngineEvent",
                    "ACTION_MANDATORY_FOR_LOCAL",
                    "Action must be specified for non-forwarded events.",
                ));
            }
            Some(_) => return Err(refuse("this event action")),
        };
        self.events.subscribed += 1;
        self.events.job_count += 1;
        let (subscription, id) = (self.events.subscribed, self.events.job_count);

        let name = format!("__DynamicModule_{}", super::new_guid_v7());
        let base = std::env::current_dir()
            .map_err(|_| refuse("an event action without a current directory"))?;
        let path = base.join(super::closure::dynamic_name());
        let described = description(
            &name,
            &path.to_string_lossy(),
            &base.to_string_lossy(),
            &Exports::default(),
            &Meta::default(),
        );
        let module = self.new_script_module(described);
        let state = ArrayList::from_values(vec![text("NotStarted")]);
        let job = Value::object(vec![
            ("__TypeName".into(), text(JOB)),
            ("__Text".into(), text(JOB)),
            (STATE.into(), Value::ArrayList(state.clone())),
            ("State".into(), Value::Null),
            ("Module".into(), Value::Module(module.clone())),
            ("StatusMessage".into(), Value::Null),
            ("HasMoreData".into(), Value::Null),
            ("Location".into(), text("")),
            ("Command".into(), Value::String(action.source().clone())),
            (
                "InstanceId".into(),
                super::typed_scalar("System.Guid", &super::new_guid_v7()),
            ),
            ("Id".into(), Value::Int32(id)),
            ("Name".into(), text(&source)),
            ("ChildJobs".into(), Value::array(Vec::new())),
            ("PSJobTypeName".into(), Value::Null),
        ]);
        let object = Value::object(vec![
            ("__TypeName".into(), text(SUBSCRIBER)),
            ("__Text".into(), text(SUBSCRIBER)),
            ("SubscriptionId".into(), Value::Int32(subscription)),
            ("SourceObject".into(), Value::Null),
            ("EventName".into(), Value::Null),
            ("SourceIdentifier".into(), text(&source)),
            ("Action".into(), job.clone()),
            ("HandlerDelegate".into(), Value::Null),
            ("SupportEvent".into(), Value::Bool(false)),
            ("ForwardEvent".into(), Value::Bool(false)),
            (
                "MaxTriggerCount".into(),
                remaining.map_or(Value::Null, Value::Int32),
            ),
        ]);
        self.events.jobs.push(Job {
            id,
            name: source.clone(),
            action: action.bind(ScriptEnvironment::Module(module.clone())),
            module,
            state,
            output: Vec::new(),
            object: job.clone(),
        });
        self.events.subscribers.push(Subscriber {
            id: subscription,
            source,
            job: id,
            remaining,
            object,
        });
        Ok(vec![job])
    }

    /// The subscriptions an identifier or id selects, as indices.
    fn select_subscribers(
        &mut self,
        command: &str,
        bound: &Bound,
        unknown_id: &str,
    ) -> Result<Vec<usize>, EngineError> {
        let id = bound.number("subscriptionid")?;
        let source = bound.text("sourceidentifier");
        let found: Vec<usize> = self
            .events
            .subscribers
            .iter()
            .enumerate()
            .filter(|(_, subscriber)| {
                id.is_none_or(|id| subscriber.id == id)
                    && source
                        .as_ref()
                        .is_none_or(|source| ops::wildcard_match(&subscriber.source, source, false))
            })
            .map(|(index, _)| index)
            .collect();
        if found.is_empty() {
            let missing = match (id, source) {
                (Some(id), _) => Some((
                    unknown_id,
                    format!("Event subscription with identifier '{id}' does not exist."),
                )),
                (None, Some(source)) if !source.contains(['*', '?', '[']) => Some((
                    "INVALID_SOURCE_IDENTIFIER",
                    format!("Event subscription with identifier '{source}' does not exist."),
                )),
                _ => None,
            };
            if let Some((id, mut message)) = missing {
                // Only Get-EventSubscriber calls a name a source identifier.
                if command == "Get-EventSubscriber" && bound.get("subscriptionid").is_none() {
                    message = message.replace("with identifier", "with source identifier");
                }
                self.cmdlet_result::<()>(Err(event_error(command, id, &message)), &bound.named)?;
            }
        }
        Ok(found)
    }

    pub(super) fn get_event_subscriber(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &["sourceidentifier", "subscriptionid"],
            1,
            &["force"],
        )?;
        let found =
            self.select_subscribers("Get-EventSubscriber", &bound, "INVALID_SOURCE_IDENTIFIER")?;
        Ok(found
            .into_iter()
            .map(|index| self.events.subscribers[index].object.clone())
            .collect())
    }

    pub(super) fn unregister_event(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(
            arguments,
            &["sourceidentifier", "subscriptionid"],
            1,
            &["force"],
        )?;
        let selected: Vec<i32> = match pipeline {
            Some(input) => {
                let chosen = bound.values.iter().any(|(key, _)| key != "force");
                if chosen || input.iter().any(|v| view_type(v) != Some(SUBSCRIBER)) {
                    return Err(refuse("Unregister-Event of this input"));
                }
                input
                    .iter()
                    .map(|value| super::convert_int32(&property(value, "SubscriptionId")))
                    .collect::<Result<_, _>>()?
            }
            None => {
                if bound.values.iter().all(|(key, _)| key == "force") {
                    return Err(refuse("Unregister-Event without an identifier"));
                }
                self.select_subscribers(
                    "Unregister-Event",
                    &bound,
                    "INVALID_SUBSCRIPTION_IDENTIFIER",
                )?
                .into_iter()
                .map(|index| self.events.subscribers[index].id)
                .collect()
            }
        };
        for subscriber in &self.events.subscribers {
            if selected.contains(&subscriber.id)
                && let Some(job) = self.events.jobs.iter().find(|job| job.id == subscriber.job)
            {
                set_state(&job.state, "Stopped");
            }
        }
        self.events
            .subscribers
            .retain(|subscriber| !selected.contains(&subscriber.id));
        Ok(Vec::new())
    }

    /// The jobs named by id, name or job object. Event jobs are the only jobs.
    fn job_index(&self, value: &Value) -> Result<usize, EngineError> {
        let jobs = &self.events.jobs;
        let found = match value {
            Value::Int32(id) => jobs.iter().position(|job| job.id == *id),
            Value::String(name) => {
                let name = name.to_string_lossy();
                jobs.iter()
                    .position(|job| job.name.eq_ignore_ascii_case(&name))
            }
            value if view_type(value) == Some(JOB) => {
                let id = property(value, "Id");
                jobs.iter().position(|job| Value::Int32(job.id) == id)
            }
            _ => None,
        };
        found.ok_or_else(|| refuse("a job that does not exist or is not an event job"))
    }

    pub(super) fn get_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["id", "name"], 1, &[])?;
        if bound.values.is_empty() {
            return Ok(self
                .events
                .jobs
                .iter()
                .map(|job| job.object.clone())
                .collect());
        }
        let mut found = Vec::new();
        for (_, value) in &bound.values {
            for one in flatten_value(value.clone()) {
                let index = self.job_index(&one)?;
                found.push(self.events.jobs[index].object.clone());
            }
        }
        Ok(found)
    }

    pub(super) fn receive_job(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_event_command(arguments, &["job", "id", "name"], 1, &["keep"])?;
        let mut wanted: Vec<Value> = pipeline.map_or_else(Vec::new, <[Value]>::to_vec);
        for (key, value) in &bound.values {
            if key != "keep" {
                wanted.extend(flatten_value(value.clone()));
            }
        }
        if wanted.is_empty() {
            return Err(refuse("Receive-Job without a job"));
        }
        let keep = bound.switch("keep");
        let mut output = Vec::new();
        for value in wanted {
            let index = self.job_index(&value)?;
            let job = &mut self.events.jobs[index];
            if keep {
                output.extend(job.output.iter().cloned());
            } else {
                output.append(&mut job.output);
            }
        }
        Ok(output)
    }
}
