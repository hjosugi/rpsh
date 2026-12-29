//! Session history: Get-History, Add-History, Clear-History, Invoke-History.
//!
//! Upstream: `engine/hostifaces/History.cs`. Only the interactive host records
//! the commands it runs, so a script sees what Add-History put there.

use rpsh_commands::framework::{BoundParameters, Cmdlet, CommandRuntime};
use rpsh_commands::signature::{Parameter, ParameterType, Signature};
use rpsh_runtime::{PsString, RuntimeError, Value};

use super::cmdlet::{self, binding_error, binding_record};
use super::{
    CallArgument, Engine, EngineError, Flow, PreparedArguments, ScriptException, convert_int64,
    datetime_fields, datetime_ticks, datetime_value, errors, format_marker,
    format_table_properties, format_timespan, member, ops, parse, timespan_value,
};

macro_rules! implementation {
    ($command:literal) => {
        concat!("Microsoft.PowerShell.Commands.", $command)
    };
}

static GET_HISTORY: Signature = Signature::new(
    "Get-History",
    "Microsoft.PowerShell.Core",
    &[
        Parameter::new("Id", ParameterType::Int64Array)
            .positional(0)
            .pipeline(),
        Parameter::new("Count", ParameterType::Int32).positional(1),
    ],
)
.implementation(
    implementation!("GetHistoryCommand"),
    "https://go.microsoft.com/fwlink/?LinkID=2096788",
);

static ADD_HISTORY: Signature = Signature::new(
    "Add-History",
    "Microsoft.PowerShell.Core",
    &[
        Parameter::new("InputObject", ParameterType::PsObject)
            .positional(0)
            .pipeline(),
        Parameter::new("Passthru", ParameterType::Switch),
    ],
)
.implementation(
    implementation!("AddHistoryCommand"),
    "https://go.microsoft.com/fwlink/?LinkID=2096485",
);

static CLEAR_HISTORY: Signature = Signature::new(
    "Clear-History",
    "Microsoft.PowerShell.Core",
    &[
        Parameter::new("Id", ParameterType::Int32Array).positional(0),
        Parameter::new("CommandLine", ParameterType::StringArray),
        Parameter::new("Count", ParameterType::Int32).positional(1),
        Parameter::new("Newest", ParameterType::Switch),
    ],
)
.implementation(
    implementation!("ClearHistoryCommand"),
    "https://go.microsoft.com/fwlink/?LinkID=2096691",
);

static INVOKE_HISTORY: Signature = Signature::new(
    "Invoke-History",
    "Microsoft.PowerShell.Core",
    // Declared loosely so that a null stays apart from an empty string.
    &[Parameter::new("Id", ParameterType::PsObject).positional(0)],
)
.implementation(
    implementation!("InvokeHistoryCommand"),
    "https://go.microsoft.com/fwlink/?LinkID=2096586",
);

const TYPE_NAME: &str = "Microsoft.PowerShell.Commands.HistoryInfo";
const STATES: [&str; 7] = [
    "NotStarted",
    "Running",
    "Stopping",
    "Stopped",
    "Completed",
    "Failed",
    "Disconnected",
];

#[derive(Debug, Default)]
pub(super) struct State {
    entries: Vec<Record>,
    last_id: i64,
    /// Entries Invoke-History is running now.
    invoking: Vec<i64>,
}

#[derive(Clone, Debug)]
struct Time {
    fields: [i32; 6],
    /// Ticks within the second, which `DateTime` values here do not keep.
    fraction: i64,
}

impl Time {
    fn ticks(&self) -> i64 {
        datetime_ticks(self.fields) + self.fraction
    }

    fn value(&self) -> Value {
        let [year, month, day, hour, minute, second] = self.fields;
        datetime_value(year, month, day, hour, minute, second)
    }
}

#[derive(Clone, Debug)]
struct Record {
    id: i64,
    command_line: PsString,
    status: &'static str,
    start: Time,
    end: Time,
}

impl Record {
    fn value(&self) -> Value {
        Value::object(vec![
            ("__TypeName".into(), Value::String(TYPE_NAME.into())),
            ("__Text".into(), Value::String(self.command_line.clone())),
            ("Id".into(), Value::Int64(self.id)),
            (
                "CommandLine".into(),
                Value::String(self.command_line.clone()),
            ),
            ("ExecutionStatus".into(), Value::String(self.status.into())),
            ("StartExecutionTime".into(), self.start.value()),
            ("EndExecutionTime".into(), self.end.value()),
            ("Duration".into(), self.duration()),
        ])
    }

    fn duration(&self) -> Value {
        let ticks = self.end.ticks() - self.start.ticks();
        let mut value = timespan_value(ticks);
        if let Value::Object(object) = &mut value {
            let text = Value::String(format_timespan(ticks).into());
            object.update(|entries| entries.push(("__Text".into(), text)));
        }
        value
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The ShouldProcess parameters upstream has and rpsh does not run.
fn refuse_should_process(arguments: &PreparedArguments<'_>) -> Result<(), EngineError> {
    let unsupported = arguments.for_binding().any(|argument| {
        matches!(&argument, CallArgument::Parameter { name, .. }
            if ["whatif", "wi", "confirm", "cf"]
                .iter()
                .any(|known| name.eq_ignore_ascii_case(known)))
    });
    if unsupported {
        return Err(refuse("-WhatIf and -Confirm on history cmdlets"));
    }
    Ok(())
}

fn record(
    signature: &Signature,
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> Value {
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    errors::record_with_exception(
        &format!("{id},{}", signature.implementation),
        category,
        exception,
        message,
        target,
    )
}

fn terminating(record: Value) -> EngineError {
    EngineError::Script(ScriptException::new(record))
}

fn no_history_for_id(signature: &Signature, id: &str, number: i64) -> Value {
    record(
        signature,
        id,
        &format!(
            "ObjectNotFound: ({number}:Int64) [{}], ArgumentException",
            signature.name
        ),
        "System.ArgumentException",
        &rpsh_messages::format("HistoryStrings/NoHistoryForId", &[&number.to_string()]),
        Value::Int64(number),
    )
}

/// An integer argument, checked against the parameter's `ValidateRange`.
pub(super) fn number(
    signature: &Signature,
    parameter: &str,
    value: &Value,
    min: i64,
    max: i64,
) -> Result<i64, EngineError> {
    let number = match value.base_value() {
        Value::Int32(n) => i64::from(*n),
        Value::Int64(n) => *n,
        Value::Null | Value::AutomationNull => 0,
        Value::String(_) => {
            convert_int64(value).map_err(|_| refuse("this history parameter value"))?
        }
        _ => {
            // HistoryInfo pipes into -Id through its own Id property upstream
            // only for Invoke-History.
            return Err(refuse("this history parameter value"));
        }
    };
    let (key, limit) = if number < min {
        ("Metadata/ValidateRangeSmallerThanMinRangeFailure", min)
    } else if number > max {
        ("Metadata/ValidateRangeGreaterThanMaxRangeFailure", max)
    } else {
        return Ok(number);
    };
    let detail = rpsh_messages::format(key, &[&number.to_string(), &limit.to_string()]);
    let message = rpsh_messages::format(
        "ParameterBinderStrings/ParameterArgumentValidationError",
        &["", parameter, "", "", "", "", &detail],
    );
    Err(terminating(record(
        signature,
        "ParameterArgumentValidationError",
        &format!(
            "InvalidData: (:) [{}], ParameterBindingValidationException",
            signature.name
        ),
        "System.Management.Automation.ParameterBindingValidationException",
        &message,
        Value::Null,
    )))
}

fn numbers(
    signature: &Signature,
    parameter: &str,
    value: &Value,
    max: i64,
) -> Result<Vec<i64>, EngineError> {
    value
        .sequence()
        .map_or_else(|| vec![value.clone()], |items| items.to_vec())
        .iter()
        .map(|item| number(signature, parameter, item, 1, max))
        .collect()
}

impl State {
    /// Drops the oldest entries beyond `$MaximumHistoryCount`.
    fn trim(&mut self, capacity: usize) {
        let excess = self.entries.len().saturating_sub(capacity);
        self.entries.drain(..excess);
    }

    fn find(&self, id: i64) -> Option<usize> {
        self.entries.iter().position(|entry| entry.id == id)
    }

    /// Indexes of up to `count` entries matching `keep`, from the oldest or
    /// the newest end.
    fn select(&self, count: usize, newest: bool, keep: impl Fn(&Record) -> bool) -> Vec<i64> {
        let matching = self.entries.iter().filter(|entry| keep(entry));
        let ids = matching.map(|entry| entry.id);
        if newest {
            let mut all: Vec<i64> = ids.collect();
            all.drain(..all.len().saturating_sub(count));
            all
        } else {
            ids.take(count).collect()
        }
    }

    fn remove(&mut self, ids: &[i64]) {
        self.entries.retain(|entry| !ids.contains(&entry.id));
    }
}

struct GetHistory<'a> {
    state: &'a State,
}

impl Cmdlet<EngineError> for GetHistory<'_> {
    fn process(
        &mut self,
        args: &BoundParameters,
        runtime: &mut dyn CommandRuntime<EngineError>,
    ) -> Result<(), EngineError> {
        let count = args
            .get("Count")
            .map(|value| number(&GET_HISTORY, "Count", value, 0, 32767))
            .transpose()?
            .map(|count| count as usize);
        let entries = &self.state.entries;
        let Some(ids) = args.get("Id") else {
            let skip = entries.len().saturating_sub(count.unwrap_or(entries.len()));
            for entry in &entries[skip..] {
                runtime.write_object(entry.value(), false)?;
            }
            return Ok(());
        };
        let ids = numbers(&GET_HISTORY, "Id", ids, i64::MAX)?;
        if let Some(count) = count {
            let [id] = ids[..] else {
                return Err(terminating(no_count_with_ids(&GET_HISTORY, count)));
            };
            if let Some(end) = self.state.find(id) {
                for entry in &entries[(end + 1).saturating_sub(count)..=end] {
                    runtime.write_object(entry.value(), false)?;
                }
            }
            return Ok(());
        }
        for id in ids {
            match self.state.find(id) {
                Some(index) => runtime.write_object(entries[index].value(), false)?,
                None => runtime.write_error(no_history_for_id(
                    &GET_HISTORY,
                    "GetHistoryNoHistoryForId",
                    id,
                ))?,
            }
        }
        Ok(())
    }
}

fn no_count_with_ids(signature: &Signature, count: usize) -> Value {
    record(
        signature,
        "GetHistoryNoCountWithMultipleIds",
        &format!(
            "InvalidArgument: ({count}:Int32) [{}], ArgumentException",
            signature.name
        ),
        "System.ArgumentException",
        rpsh_messages::text("HistoryStrings/NoCountWithMultipleIds"),
        Value::Int32(count as i32),
    )
}

/// `yyyy-MM-dd`, optionally followed by `HH:mm:ss` and a fraction. Upstream
/// accepts anything the current culture parses; the rest is refused.
fn parse_time(text: &str) -> Option<Time> {
    let (date, time) = text
        .trim()
        .split_once([' ', 'T'])
        .unwrap_or((text.trim(), "00:00:00"));
    let digits = |part: &str, length: usize| {
        (part.len() == length && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse::<i32>().ok())
            .flatten()
    };
    let mut date = date.split('-');
    let year = digits(date.next()?, 4)?;
    let month = digits(date.next()?, 2)?;
    let day = digits(date.next()?, 2)?;
    let (time, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut time = time.split(':');
    let hour = digits(time.next()?, 2)?;
    let minute = digits(time.next()?, 2)?;
    let second = digits(time.next()?, 2)?;
    if date.next().is_some()
        || time.next().is_some()
        || year == 0
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || (day > 28 && (month == 2 || day > 30))
        || hour > 23
        || minute > 59
        || second > 59
        || fraction.len() > 7
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let fraction = format!("{fraction:0<7}").parse().ok()?;
    Some(Time {
        fields: [year, month, day, hour, minute, second],
        fraction,
    })
}

/// A property of an Add-History input object as a time. `Ok(None)` is a value
/// upstream rejects too.
fn time_value(value: Option<Value>) -> Result<Option<Time>, EngineError> {
    let Some(value) = value.filter(|value| !value.is_null_like()) else {
        return Ok(None);
    };
    if let Some(fields) = datetime_fields(&value) {
        return Ok(Some(Time {
            fields,
            fraction: 0,
        }));
    }
    match &value {
        Value::String(text) => parse_time(&text.to_string_lossy())
            .map(Some)
            .ok_or_else(|| refuse("this history time format")),
        _ => Err(refuse("this history time value")),
    }
}

fn status_value(value: Option<Value>) -> Result<Option<&'static str>, EngineError> {
    Ok(match value {
        Some(Value::String(text)) => {
            let text = text.to_string_lossy();
            let text = text.trim();
            if text.starts_with(|c: char| c.is_ascii_digit() || c == '-') || text.contains(',') {
                return Err(refuse("this history execution status"));
            }
            STATES
                .iter()
                .copied()
                .find(|state| state.eq_ignore_ascii_case(text))
        }
        Some(Value::Int32(number)) => usize::try_from(number)
            .ok()
            .and_then(|number| STATES.get(number).copied()),
        Some(Value::Null | Value::AutomationNull) | None => None,
        Some(_) => return Err(refuse("this history execution status")),
    })
}

struct AddHistory<'a> {
    state: &'a mut State,
    capacity: usize,
}

impl AddHistory<'_> {
    fn add(
        &mut self,
        input: &Value,
        passthru: bool,
        runtime: &mut dyn CommandRuntime<EngineError>,
    ) -> Result<(), EngineError> {
        let property = |name| member(input, name).ok();
        let command_line = match property("CommandLine") {
            Some(Value::String(text)) => Some(text),
            _ => None,
        };
        let entry = match command_line {
            Some(command_line) => {
                let status = status_value(property("ExecutionStatus"))?;
                match status {
                    Some(status) => time_value(property("StartExecutionTime"))?
                        .zip(time_value(property("EndExecutionTime"))?)
                        .map(|(start, end)| Record {
                            id: self.state.last_id + 1,
                            command_line,
                            status,
                            start,
                            end,
                        }),
                    None => None,
                }
            }
            None => None,
        };
        let Some(entry) = entry else {
            return runtime.write_error(record(
                &ADD_HISTORY,
                "AddHistoryInvalidInput",
                &format!("InvalidData: ({input}:PSObject) [Add-History], InvalidDataException"),
                "System.IO.InvalidDataException",
                rpsh_messages::text("HistoryStrings/AddHistoryInvalidInput"),
                input.clone(),
            ));
        };
        self.state.last_id += 1;
        let output = passthru.then(|| entry.value());
        self.state.entries.push(entry);
        self.state.trim(self.capacity);
        match output {
            Some(value) => runtime.write_object(value, false),
            None => Ok(()),
        }
    }
}

impl Cmdlet<EngineError> for AddHistory<'_> {
    fn process(
        &mut self,
        args: &BoundParameters,
        runtime: &mut dyn CommandRuntime<EngineError>,
    ) -> Result<(), EngineError> {
        let Some(input) = args.get("InputObject") else {
            return Ok(());
        };
        let passthru = args.get("Passthru").is_some_and(ops::is_true);
        let items = input
            .sequence()
            .map_or_else(|| vec![input.clone()], |items| items.to_vec());
        for item in items {
            if !item.is_null_like() {
                self.add(&item, passthru, runtime)?;
            }
        }
        Ok(())
    }
}

struct ClearHistory<'a> {
    state: &'a mut State,
}

impl Cmdlet<EngineError> for ClearHistory<'_> {
    fn process(
        &mut self,
        args: &BoundParameters,
        runtime: &mut dyn CommandRuntime<EngineError>,
    ) -> Result<(), EngineError> {
        if args.get("Id").is_some() && args.get("CommandLine").is_some() {
            return Err(binding_error(
                &CLEAR_HISTORY,
                "AmbiguousParameterSet",
                &[""],
            ));
        }
        let count = args
            .get("Count")
            .map(|value| number(&CLEAR_HISTORY, "Count", value, 1, i64::from(i32::MAX)))
            .transpose()?
            .map(|count| count as usize);
        let newest = args.get("Newest").is_some_and(ops::is_true);
        let state = &mut *self.state;
        if let Some(patterns) = args.get("CommandLine").filter(|v| !v.is_null_like()) {
            let patterns: Vec<String> = patterns
                .sequence()
                .map_or_else(|| vec![patterns.clone()], |items| items.to_vec())
                .iter()
                .map(ToString::to_string)
                .collect();
            if count.is_some() && patterns.len() > 1 {
                // The trailing space is upstream's.
                return Err(terminating(record(
                    &CLEAR_HISTORY,
                    "NoCountWithMultipleCmdLine ",
                    "InvalidArgument: (System.String[]:String[]) [Clear-History], \
                     ArgumentException",
                    "System.ArgumentException",
                    rpsh_messages::text("HistoryStrings/NoCountWithMultipleCmdLine"),
                    Value::Null,
                )));
            }
            for pattern in patterns {
                if pattern.contains('`') {
                    return Err(refuse("an escaped Clear-History pattern"));
                }
                // A literal removes one entry, a wildcard every match.
                let wildcard = pattern.contains(['*', '?', '[']);
                let count = count.unwrap_or(if wildcard { usize::MAX } else { 1 });
                let ids = state.select(count, newest, |entry| {
                    ops::wildcard_match(&entry.command_line.to_string_lossy(), &pattern, false)
                });
                state.remove(&ids);
            }
            return Ok(());
        }
        let Some(ids) = args.get("Id").filter(|v| !v.is_null_like()) else {
            match count {
                Some(count) => {
                    let ids = state.select(count, newest, |_| true);
                    state.remove(&ids);
                }
                None => state.entries.clear(),
            }
            return Ok(());
        };
        let ids = numbers(&CLEAR_HISTORY, "Id", ids, i64::from(i32::MAX))?;
        if let Some(count) = count {
            let [id] = ids[..] else {
                return Err(terminating(no_count_with_ids(&CLEAR_HISTORY, count)));
            };
            if state.find(id).is_none() {
                return runtime.write_error(no_history_for_id(
                    &CLEAR_HISTORY,
                    "GetHistoryNoHistoryForId",
                    id,
                ));
            }
            // -Newest counts forward from the entry, otherwise back from it.
            let selected = state.select(count, !newest, |entry| {
                if newest {
                    entry.id >= id
                } else {
                    entry.id <= id
                }
            });
            state.remove(&selected);
            return Ok(());
        }
        for id in ids {
            match state.find(id) {
                Some(index) => {
                    state.entries.remove(index);
                }
                None => runtime.write_error(no_history_for_id(
                    &CLEAR_HISTORY,
                    "GetHistoryNoHistoryForId",
                    id,
                ))?,
            }
        }
        Ok(())
    }
}

/// `{0}` for hours, `{0:m\:ss\.fff}` below them, as the upstream view does.
fn duration_text(ticks: i64) -> Option<String> {
    if ticks < 0 {
        return None;
    }
    let milliseconds = ticks / 10_000 % 1000;
    let seconds = ticks / 10_000_000 % 60;
    let minutes = ticks / 600_000_000 % 60;
    let hours = ticks as f64 / 36_000_000_000.0;
    Some(if hours >= 10.0 {
        // The view rounds the total hours, to even on a tie.
        format!(
            "{}:{minutes:02}:{seconds:02}.{milliseconds:03}",
            hours.round_ties_even() as i64
        )
    } else if hours >= 1.0 {
        format!(
            "{}:{minutes:02}:{seconds:02}.{milliseconds:03}",
            hours as i64
        )
    } else if ticks >= 600_000_000 {
        format!("{minutes}:{seconds:02}.{milliseconds:03}")
    } else {
        format!("{seconds}.{milliseconds:03}")
    })
}

/// Whether this record is shown as a row of the history table.
pub(super) fn joins_table(value: &Value) -> bool {
    is_instance(value) && format_marker(value).as_deref() != Some("List")
}

/// Whether an open history table ends before this value: a `Format-List` or
/// `Format-Table` result starts its own view.
pub(super) fn ends_table(open: &[Value], value: &Value) -> bool {
    is_instance(value)
        && open
            .iter()
            .rev()
            .find(|shown| is_instance(shown))
            .is_some_and(|shown| {
                !joins_table(value) || format_marker(shown) != format_marker(value)
            })
}

pub(super) fn is_instance(value: &Value) -> bool {
    matches!(value, Value::Object(entries) if entries.entries().iter().any(|(key, value)| {
        key == "__TypeName"
            && matches!(value, Value::String(text) if text.to_string_lossy() == TYPE_NAME)
    }))
}

/// The HistoryInfo table view, when it applies to these objects.
pub(super) fn table(objects: &[Value], width: usize) -> Option<String> {
    use rpsh_format::CommandTableItem;
    let first = objects.first()?;
    if !is_instance(first)
        || format_marker(first).as_deref() == Some("List")
        || !format_table_properties(first).is_empty()
    {
        return None;
    }
    let flag = |name| matches!(first, Value::Object(fields) if fields.entries().iter().any(|(k, v)| k == name && ops::is_true(v)));
    let rows = objects
        .iter()
        .filter(|value| !value.is_null_like())
        .map(|value| {
            if !is_instance(value) {
                return CommandTableItem::Text(value.to_string());
            }
            let text = |name| member(value, name).unwrap_or(Value::Null).to_string();
            let duration = member(value, "Duration")
                .and_then(|span| member(&span, "Ticks"))
                .ok()
                .and_then(|ticks| convert_int64(&ticks).ok())
                .and_then(duration_text)
                .unwrap_or_else(|| text("Duration"));
            let command_line = text("CommandLine");
            let command_line = match command_line.split_once(['\r', '\n']) {
                Some((first_line, _)) => format!("{first_line}…"),
                None => command_line,
            };
            CommandTableItem::Command([text("Id"), duration, command_line])
        })
        .collect::<Vec<_>>();
    Some(rpsh_format::history_table(
        &rows,
        width,
        flag("__AutoSize"),
        flag("__HideHeaders"),
    ))
}

impl Engine {
    fn history_capacity(&self) -> Result<usize, EngineError> {
        let Some(value) = self.variables.get("MaximumHistoryCount") else {
            return Ok(4096);
        };
        match value.base_value() {
            Value::Int32(count @ 1..=32767) => Ok(*count as usize),
            _ => Err(refuse("this $MaximumHistoryCount value")),
        }
    }

    /// Get-History, Add-History and Clear-History.
    pub(super) fn history_cmdlet(
        &mut self,
        command: &str,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let capacity = self.history_capacity()?;
        let mut state = std::mem::take(&mut self.history);
        state.trim(capacity);
        let result = match command {
            "get-history" => {
                let state = &state;
                self.run_cmdlet(
                    &GET_HISTORY,
                    move || Box::new(GetHistory { state }),
                    arguments,
                    pipeline,
                )
            }
            "add-history" => {
                let state = &mut state;
                self.run_cmdlet(
                    &ADD_HISTORY,
                    move || Box::new(AddHistory { state, capacity }),
                    arguments,
                    pipeline,
                )
            }
            _ => refuse_should_process(arguments).and_then(|()| {
                let state = &mut state;
                self.run_cmdlet(
                    &CLEAR_HISTORY,
                    move || Box::new(ClearHistory { state }),
                    arguments,
                    pipeline,
                )
            }),
        };
        self.history = state;
        result
    }

    pub(super) fn invoke_history(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let capacity = self.history_capacity()?;
        self.history.trim(capacity);
        refuse_should_process(arguments)?;
        let call = cmdlet::bind(&INVOKE_HISTORY, arguments)?;
        if call.common.iter().any(|(name, _)| {
            !["ErrorAction", "Verbose", "Debug"]
                .iter()
                .any(|common| name.eq_ignore_ascii_case(common))
        }) {
            return Err(refuse("this Invoke-History parameter"));
        }
        let mut id = match call.bound.get("Id").filter(|value| !value.is_null_like()) {
            Some(value) if value.sequence().is_some() => {
                return Err(binding_error(
                    &INVOKE_HISTORY,
                    "CannotConvertArgument",
                    &[
                        "",
                        "Id",
                        "System.String",
                        "",
                        "",
                        "",
                        value.type_name(),
                        "Specified method is not supported.",
                    ],
                ));
            }
            value => value.map(ToString::to_string),
        };
        if let Some(input) = pipeline {
            // -Id binds from the property of the same name.
            if input.len() > 1 {
                return Err(terminating(record(
                    &INVOKE_HISTORY,
                    "InvokeHistoryMultipleCommandsError",
                    "InvalidArgument: (:) [Invoke-History], ArgumentException",
                    "System.ArgumentException",
                    rpsh_messages::text("HistoryStrings/InvokeHistoryMultipleCommandsError"),
                    Value::Null,
                )));
            }
            let Some(value) = input.first() else {
                return Ok(Vec::new());
            };
            match member(value, "Id").ok().filter(|_| id.is_none()) {
                Some(property) if !property.is_null_like() => id = Some(property.to_string()),
                // Upstream reports the input and still runs.
                _ => {
                    let error =
                        binding_record(&INVOKE_HISTORY, "InputObjectNotBound", &[], value.clone());
                    self.cmdlet_result::<()>(Err(terminating(error)), &call.common)?;
                }
            }
        }
        let entry = self.history_entry(id.as_deref())?;
        if self.history.invoking.contains(&entry.id) {
            return Err(terminating(record(
                &INVOKE_HISTORY,
                "InvokeHistoryLoopDetected",
                "InvalidOperation: (:) [Invoke-History], InvalidOperationException",
                "System.InvalidOperationException",
                rpsh_messages::text("HistoryStrings/InvokeHistoryLoopDetected"),
                Value::Null,
            )));
        }
        let script = parse(&entry.command_line.to_string_lossy())?;
        // The host shows the command before running it.
        self.host_notices
            .push(entry.command_line.to_string_lossy() + "\n");
        self.history.invoking.push(entry.id);
        let saved = self.capture.replace(Vec::new());
        self.error_propagates += 1;
        let flow = self.exec_block(&script.statements, &mut super::capture_sink());
        self.error_propagates -= 1;
        let outputs = std::mem::replace(&mut self.capture, saved).unwrap_or_default();
        self.history.invoking.pop();
        match flow {
            Ok(Flow::Normal) => Ok(outputs),
            Err(EngineError::Script(error)) if error.is_explicit_throw() => {
                Err(EngineError::Script(error))
            }
            Err(EngineError::Script(_)) | Ok(_) => Err(refuse(
                "this error or control flow from a command run by Invoke-History",
            )),
            Err(other) => Err(other),
        }
    }

    /// The entry `-Id` names: a number, the start of a command line, or the
    /// newest one without it.
    fn history_entry(&self, id: Option<&str>) -> Result<Record, EngineError> {
        let entries = &self.history.entries;
        let not_found = |name: &str, message: &str, category: &str, target| {
            terminating(record(
                &INVOKE_HISTORY,
                name,
                category,
                if category.ends_with("InvalidOperationException") {
                    "System.InvalidOperationException"
                } else {
                    "System.ArgumentException"
                },
                message,
                target,
            ))
        };
        let Some(id) = id else {
            return entries.last().cloned().ok_or_else(|| {
                not_found(
                    "InvokeHistoryNoLastHistoryEntryFound",
                    rpsh_messages::text("HistoryStrings/NoLastHistoryEntryFound"),
                    "InvalidOperation: (:) [Invoke-History], InvalidOperationException",
                    Value::Null,
                )
            });
        };
        let text = id.trim();
        let digits = text.strip_prefix('-').unwrap_or(text);
        if digits.bytes().all(|byte| byte.is_ascii_digit()) {
            let number: i64 = if text.is_empty() {
                0
            } else {
                text.parse()
                    .map_err(|_| refuse("this Invoke-History -Id"))?
            };
            if number <= 0 {
                let message = rpsh_messages::format(
                    "HistoryStrings/InvalidIdGetHistory",
                    &[&number.to_string()],
                );
                return Err(terminating(record(
                    &INVOKE_HISTORY,
                    "InvokeHistoryInvalidIdGetHistory",
                    &format!(
                        "InvalidArgument: ({number}:Int64) [Invoke-History], \
                         ArgumentOutOfRangeException"
                    ),
                    "System.ArgumentOutOfRangeException",
                    &format!("{message} (Parameter 'Id')"),
                    Value::Int64(number),
                )));
            }
            return self
                .history
                .find(number)
                .map(|index| entries[index].clone())
                .ok_or_else(|| {
                    terminating(no_history_for_id(
                        &INVOKE_HISTORY,
                        "InvokeHistoryNoHistoryForId",
                        number,
                    ))
                });
        }
        // Other numeric forms convert to an Id upstream.
        if text.parse::<f64>().is_ok() || text.starts_with(['+', '.']) || text.starts_with("0x") {
            return Err(refuse("this Invoke-History -Id"));
        }
        entries
            .iter()
            .rev()
            .find(|entry| entry.command_line.to_string_lossy().starts_with(id))
            .cloned()
            .ok_or_else(|| {
                not_found(
                    "InvokeHistoryNoHistoryForCommandline",
                    &rpsh_messages::format("HistoryStrings/NoHistoryForCommandline", &[id]),
                    &format!("ObjectNotFound: ({id}:String) [Invoke-History], ArgumentException"),
                    Value::String(id.into()),
                )
            })
    }
}
