//! PowerShell exceptions, the active handler, and the session's error history.
use super::redirection::ErrorSink;
use super::{Engine, EngineError, Flow, exception_types, hidden_type, member};
use rpsh_runtime::{PsString, RuntimeError, Value};
use rpsh_syntax::{Span, Statement};
use std::fmt;
use std::io::Write;
use std::path::Path;

/// A script error that `try/catch` or `trap` can catch, from the refusal
/// features that are real PowerShell exceptions rather than missing support.
pub(super) fn error_record(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    text: &str,
) -> Value {
    let exception = Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String(exception_type.to_owned().into()),
        ),
        (
            "Message".to_owned(),
            Value::String(message.to_owned().into()),
        ),
    ]);
    record_with_exception(id, category, exception, text, Value::Null)
}

pub(super) fn record_with_exception(
    id: &str,
    category: &str,
    exception: Value,
    text: &str,
    target: Value,
) -> Value {
    Value::object(vec![
        ("__Text".to_owned(), Value::String(text.to_owned().into())),
        (
            "__TypeName".to_owned(),
            Value::String("System.Management.Automation.ErrorRecord".into()),
        ),
        (
            "FullyQualifiedErrorId".to_owned(),
            Value::String(id.to_owned().into()),
        ),
        ("CategoryInfo".to_owned(), category_info(category)),
        ("Exception".to_owned(), exception),
        ("TargetObject".into(), target),
    ])
}

pub(super) fn catchable(error: &RuntimeError) -> Option<Value> {
    if let RuntimeError::WithCause { outer, ty, message } = error
        && let Some(script) = outer.script()
    {
        let inner = Value::object(vec![
            ("__TypeName".into(), Value::String((*ty).into())),
            ("Message".into(), Value::String(message.as_str().into())),
        ]);
        let exception = Value::object(vec![
            (
                "__TypeName".into(),
                Value::String(script.exception_type.into()),
            ),
            ("Message".into(), Value::String(script.message.into())),
            ("InnerException".into(), inner),
        ]);
        return Some(record_with_exception(
            script.id,
            script.category,
            exception,
            script.message,
            Value::Null,
        ));
    }
    if let Some(script) = error.script() {
        return Some(error_record(
            script.id,
            script.category,
            script.exception_type,
            script.message,
            script.message,
        ));
    }
    let feature = match error {
        RuntimeError::NotImplemented { feature } => feature,
        RuntimeError::Script { .. } | RuntimeError::WithCause { .. } => return None,
    };
    let (id, message) = match *feature {
        "cannot convert a string to a double" => (
            "InvalidCastFromStringToDouble",
            "Cannot convert value to type \"System.Double\".",
        ),
        _ => return None,
    };
    Some(error_record(
        id,
        "NotSpecified: (:) [], RuntimeException",
        "System.Management.Automation.RuntimeException",
        message,
        message,
    ))
}

const RECORD: &str = "System.Management.Automation.ErrorRecord";
const CATEGORIES: &[&str] = &[
    "NotSpecified",
    "OpenError",
    "CloseError",
    "DeviceError",
    "DeadlockDetected",
    "InvalidArgument",
    "InvalidData",
    "InvalidOperation",
    "InvalidResult",
    "InvalidType",
    "MetadataError",
    "NotImplemented",
    "NotInstalled",
    "ObjectNotFound",
    "OperationStopped",
    "OperationTimeout",
    "SyntaxError",
    "ParserError",
    "PermissionDenied",
    "ResourceBusy",
    "ResourceExists",
    "ResourceUnavailable",
    "ReadError",
    "WriteError",
    "FromStdErr",
    "SecurityError",
    "ProtocolError",
    "ConnectionError",
    "AuthenticationError",
    "LimitsExceeded",
    "QuotaExceeded",
    "NotEnabled",
];

pub(super) fn enum_value(ty: &str, name: &str, names: &[&str]) -> Value {
    let number = names.iter().position(|entry| *entry == name).unwrap_or(0);
    enum_number(ty, name, number as i32)
}

pub(super) fn enum_number(ty: &str, name: &str, number: i32) -> Value {
    Value::object(vec![
        ("__TypeName".into(), Value::String(ty.into())),
        ("__Text".into(), Value::String(name.into())),
        ("__EnumValue".into(), Value::Int32(number)),
    ])
}

/// The `ErrorCategory` named by a word or by its number.
pub(super) fn category_name(wanted: &str) -> Option<&'static str> {
    match wanted.parse::<usize>() {
        Ok(number) => CATEGORIES.get(number).copied(),
        Err(_) => CATEGORIES
            .iter()
            .find(|name| name.eq_ignore_ascii_case(wanted))
            .copied(),
    }
}

fn category_info(text: &str) -> Value {
    let (kind, rest) = text.split_once(": (").unwrap_or(("NotSpecified", ""));
    let (target, rest) = rest.rsplit_once(") [").unwrap_or(("", ""));
    let (name, ty) = target.rsplit_once(':').unwrap_or(("", ""));
    let (activity, reason) = rest.split_once("], ").unwrap_or(("", ""));
    let abbreviated = |s: &str| {
        let units: Vec<u16> = s.encode_utf16().collect();
        if units.len() > 40 {
            let mut result = units[..19].to_vec();
            result.push('…' as u16);
            result.extend_from_slice(&units[units.len() - 19..]);
            PsString::from_units(result)
        } else {
            PsString::from(s)
        }
    };
    let display = if [name, ty, activity].iter().any(|s| s.len() > 40) {
        PsString::from(format!("{kind}: ("))
            .concat(&abbreviated(name))
            .concat(&":".into())
            .concat(&abbreviated(ty))
            .concat(&") [".into())
            .concat(&abbreviated(activity))
            .concat(&format!("], {reason}").into())
    } else {
        text.into()
    };
    Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.Management.Automation.ErrorCategoryInfo".into()),
        ),
        ("__Text".into(), Value::String(display)),
        (
            "Category".into(),
            enum_value(
                "System.Management.Automation.ErrorCategory",
                kind,
                CATEGORIES,
            ),
        ),
        ("Activity".into(), Value::String(activity.into())),
        ("Reason".into(), Value::String(reason.into())),
        ("TargetName".into(), Value::String(name.into())),
        ("TargetType".into(), Value::String(ty.into())),
    ])
}

pub(super) fn constant_error(remove: bool) -> RuntimeError {
    RuntimeError::Script {
        id: if remove { "VariableNotRemovable" } else { "VariableNotWritable" },
        category: "WriteError: (Error:String) [], SessionStateUnauthorizedAccessException".into(),
        exception_type: "System.Management.Automation.SessionStateUnauthorizedAccessException",
        message: if remove { "Cannot remove variable Error because it is constant or read-only. If the variable is read-only, try the operation again specifying the Force option." } else { "Cannot overwrite variable Error because it is read-only or constant." }.into(),
    }
}

fn constant_cmdlet(command: &str, force: bool) -> RuntimeError {
    let (id, name) = match command {
        "new-variable" if !force => {
            return RuntimeError::Script {
                id: "VariableAlreadyExists,Microsoft.PowerShell.Commands.NewVariableCommand",
                category: "ResourceExists: (Error:String) [New-Variable], SessionStateException"
                    .into(),
                exception_type: "System.Management.Automation.SessionStateException",
                message: "A variable with name 'Error' already exists.".into(),
            };
        }
        "new-variable" => (
            "VariableNotWritable,Microsoft.PowerShell.Commands.NewVariableCommand",
            "New-Variable",
        ),
        "set-variable" => (
            "VariableNotWritable,Microsoft.PowerShell.Commands.SetVariableCommand",
            "Set-Variable",
        ),
        "clear-variable" => (
            "VariableNotWritable,Microsoft.PowerShell.Commands.ClearVariableCommand",
            "Clear-Variable",
        ),
        "remove-variable" => (
            "VariableNotRemovable,Microsoft.PowerShell.Commands.RemoveVariableCommand",
            "Remove-Variable",
        ),
        _ => unreachable!("variable cmdlet"),
    };
    let mut error = constant_error(command == "remove-variable");
    if let RuntimeError::Script {
        id: slot, category, ..
    } = &mut error
    {
        *slot = id;
        *category =
            format!("WriteError: (Error:String) [{name}], SessionStateUnauthorizedAccessException");
    }
    error
}

/// A catchable PowerShell error, including its original statement on a rethrow.
#[derive(Clone, Debug)]
pub struct ScriptException {
    record: Value,
    span: Option<Span>,
    recorded: bool,
    explicit_throw: bool,
    /// Ends the script, not only its statement: `throw` or `-ErrorAction Stop`.
    terminating: bool,
    /// `-ErrorAction SilentlyContinue` hides what would be shown.
    quiet: bool,
}

/// Greedy word wrap; a word longer than the width keeps its own line.
fn wrap_words(text: &str, width: usize) -> String {
    let mut wrapped = String::new();
    for line in text.lines() {
        let mut current = String::new();
        for word in line.split(' ') {
            if current.is_empty() {
                current.push_str(word);
            } else if current.chars().count() + 1 + word.chars().count() <= width {
                current.push(' ');
                current.push_str(word);
            } else {
                wrapped.push_str(&current);
                wrapped.push('\n');
                current.clear();
                current.push_str(word);
            }
        }
        wrapped.push_str(&current);
        wrapped.push('\n');
    }
    wrapped
}

pub(super) fn is_error_record(value: &Value) -> bool {
    if super::hidden_type(value).as_deref() != Some(RECORD) {
        return false;
    }
    // Native stderr records flow as pipeline objects and keep their own
    // rendering; a `2>&1` merge marks what it produced.
    if super::native::error_prefix(value).is_some() {
        return false;
    }
    let Value::Object(entries) = value else {
        return false;
    };
    let entries = entries.entries();
    !entries.iter().any(|(key, _)| key == "__Merged")
}

impl ScriptException {
    pub(super) fn new(record: Value) -> Self {
        Self {
            record,
            span: None,
            recorded: false,
            explicit_throw: false,
            terminating: false,
            quiet: false,
        }
    }

    /// What `throw` raises ends the script unless something catches it.
    pub(super) fn terminating(mut self) -> Self {
        self.terminating = true;
        self
    }

    /// A cmdlet that lets an error from a script through adds its own name.
    pub(super) fn with_id_suffix(mut self, suffix: &str) -> Self {
        if let Value::Object(object) = &mut self.record {
            object.detach(|entries| {
                for (key, value) in entries {
                    if key == "FullyQualifiedErrorId" {
                        *value = Value::String(format!("{value}{suffix}").into());
                    }
                }
            });
        }
        self
    }

    pub(super) fn record(&self) -> &Value {
        &self.record
    }

    pub(super) fn rethrow(&self) -> Self {
        Self {
            recorded: false,
            ..self.clone()
        }
    }

    fn exception_type(&self) -> String {
        member(&self.record, "Exception")
            .ok()
            .and_then(|value| hidden_type(&value))
            .unwrap_or_default()
    }

    pub(super) fn matches(&self, kind: &str) -> Result<bool, RuntimeError> {
        let actual = self.exception_type();
        if kind.eq_ignore_ascii_case(&actual) {
            return Ok(true);
        }
        // Every error is one of these to PowerShell, whatever it wraps.
        if [
            "Exception",
            "System.Exception",
            "Management.Automation.RuntimeException",
            "System.Management.Automation.RuntimeException",
        ]
        .iter()
        .any(|ty| kind.eq_ignore_ascii_case(ty))
        {
            return Ok(true);
        }
        let text = |value: Result<Value, _>| value.map(|v: Value| v.to_string());
        let id = text(member(&self.record, "FullyQualifiedErrorId")).unwrap_or_default();
        let message = member(&self.record, "Exception")
            .and_then(|exception| text(member(&exception, "Message")))
            .unwrap_or_default();
        let inner = exception_types::inner(&actual, &id, &message);
        if let Some(inner) = &inner
            && exception_types::catches(inner, kind) == Some(true)
        {
            return Ok(true);
        }
        exception_types::catches(&actual, kind).ok_or(RuntimeError::NotImplemented {
            feature: "catching this exception by type",
        })
    }

    pub(super) fn is_explicit_throw(&self) -> bool {
        self.explicit_throw
    }

    fn label(&self) -> String {
        if self.explicit_throw {
            return "Exception".into();
        }
        if let Ok(category) = member(&self.record, "CategoryInfo")
            && let Ok(Value::String(activity)) = member(&category, "Activity")
            && !activity.is_empty()
        {
            return activity.to_string_lossy();
        }
        let ty = self.exception_type();
        if ty.ends_with(".CommandNotFoundException")
            && let Ok(category) = member(&self.record, "CategoryInfo")
            && let Ok(name) = member(&category, "TargetName")
        {
            return name.to_string();
        }
        // ConciseView names the category, unless it is `NotSpecified`, whose
        // value of zero counts as none.
        if let Ok(category) = member(&self.record, "CategoryInfo")
            && let Ok(kind) = member(&category, "Category")
            && kind.to_string() != "NotSpecified"
        {
            return kind.to_string();
        }
        ty.rsplit('.').next().unwrap_or("Exception").into()
    }

    /// ConsoleHost's plain ConciseView for a command or a single-line script extent.
    pub fn diagnostic(&self, source: &str, path: Option<&Path>) -> String {
        let Some((span, path)) = self.span.zip(path) else {
            return self.to_string();
        };
        let Some(before) = source.get(..span.start as usize) else {
            return self.to_string();
        };
        let Some(fragment) = source.get(span.start as usize..span.end as usize) else {
            return self.to_string();
        };
        let Some(line) = source[before.rfind('\n').map_or(0, |n| n + 1)..]
            .lines()
            .next()
        else {
            return self.to_string();
        };
        let number = before.bytes().filter(|b| *b == b'\n').count() + 1;
        let indent = before
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count();
        let width = fragment
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .count()
            .max(1);
        let label = self.label();
        let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        // ConsoleHost's ConciseView wraps the message at the console width,
        // 80 columns in the reference environment, with every message line
        // under the same `     | ` gutter.
        let message = wrap_words(&self.record.to_string(), 80 - "     | ".len())
            .lines()
            .collect::<Vec<_>>()
            .join("\n     | ");
        let mut diagnostic = format!(
            "{label}: {}:{number}\nLine |\n{number:>4} |  {}\n     |  {}{}\n     | {message}",
            path.display(),
            line.trim_end(),
            " ".repeat(indent),
            "~".repeat(width)
        );
        if std::env::var_os("TERM").as_deref() != Some(std::ffi::OsStr::new("dumb")) {
            diagnostic.push('\n');
        }
        diagnostic
    }
}

impl fmt::Display for ScriptException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.label(), self.record)
    }
}

pub(super) fn thrown(value: Value) -> ScriptException {
    if hidden_type(&value).as_deref() == Some(RECORD) {
        return ScriptException::new(value);
    }
    let (message, target) = if value.is_null_like() {
        ("ScriptHalted".to_owned(), ":".to_owned())
    } else {
        let ty = value.type_name().rsplit('.').next().unwrap_or_default();
        (value.to_string(), format!("{value}:{ty}"))
    };
    let mut record = error_record(
        &message,
        &format!("OperationStopped: ({target}) [], RuntimeException"),
        "System.Management.Automation.RuntimeException",
        &message,
        &message,
    );
    if let Value::Object(object) = &mut record {
        object.update(|fields| {
            if let Some((_, target)) = fields.iter_mut().find(|(key, _)| key == "TargetObject") {
                *target = value;
            }
        });
    }
    ScriptException {
        explicit_throw: true,
        ..ScriptException::new(record)
    }
}

fn exception_field(record: &Value) -> Option<Value> {
    let Value::Object(fields) = record else {
        return None;
    };
    fields
        .entries()
        .iter()
        .find(|(name, _)| name == "Exception")
        .map(|(_, value)| value.clone())
}

/// A command's `-ErrorAction` also governs the error that ends it.
pub(super) fn with_error_action(error: EngineError, action: &str) -> EngineError {
    let stop = action.eq_ignore_ascii_case("stop");
    let quiet = ["silentlycontinue", "ignore"]
        .iter()
        .any(|name| action.eq_ignore_ascii_case(name));
    if !stop && !quiet {
        return error;
    }
    let mut script = match error {
        EngineError::Script(script) => script,
        EngineError::Runtime(error) => match catchable(&error) {
            Some(record) => ScriptException::new(record),
            None => return EngineError::Runtime(error),
        },
        other => return other,
    };
    script.terminating |= stop;
    script.quiet |= quiet;
    EngineError::Script(script)
}

impl Engine {
    /// A missing path is reported and the command goes on with its other paths.
    pub(super) fn report_missing_path(
        &mut self,
        command: &str,
        path: &str,
    ) -> Result<(), EngineError> {
        let path = if path.contains(':') {
            path.to_owned()
        } else {
            std::path::absolute(path)
                .map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned())
        };
        self.report_path_not_found(command, &path)
    }

    /// The same error for a path to be shown as it is given.
    pub(super) fn report_path_not_found(
        &mut self,
        command: &str,
        path: &str,
    ) -> Result<(), EngineError> {
        let class = command.replace('-', "");
        let message = format!("Cannot find path '{path}' because it does not exist.");
        let record = error_record(
            &format!("PathNotFound,Microsoft.PowerShell.Commands.{class}Command"),
            &format!("ObjectNotFound: ({path}:String) [{command}], ItemNotFoundException"),
            "System.Management.Automation.ItemNotFoundException",
            &message,
            &message,
        );
        self.report_record(record)
    }

    pub(super) fn report_missing_variable(
        &mut self,
        command: &str,
        name: &str,
    ) -> Result<(), EngineError> {
        let class = command.replace('-', "");
        let message = format!("Cannot find a variable with the name '{name}'.");
        let record = error_record(
            &format!("VariableNotFound,Microsoft.PowerShell.Commands.{class}Command"),
            &format!("ObjectNotFound: ({name}:String) [{command}], ItemNotFoundException"),
            "System.Management.Automation.ItemNotFoundException",
            &message,
            &message,
        );
        self.report_record(record)
    }

    /// Writes a non-terminating error of the running command, as its
    /// `-ErrorAction` or `$ErrorActionPreference` says.
    pub(super) fn report_record(&mut self, record: Value) -> Result<(), EngineError> {
        let action = self
            .command_error_action
            .clone()
            .or_else(|| {
                self.variables
                    .get("ErrorActionPreference")
                    .map(|value| value.to_string())
            })
            .unwrap_or_default()
            .to_ascii_lowercase();
        if action == "ignore" {
            return Ok(());
        }
        self.emit_error(record, action != "silentlycontinue")
    }

    /// `Get-Variable` of a name no variable has.
    pub(super) fn report_missing_get_variable(&mut self, name: &str) -> Result<(), EngineError> {
        // One PowerShell defines and rpsh does not is not missing.
        let automatic = include_str!("../../../inventory/variables.tsv")
            .lines()
            .filter_map(|line| line.split('\t').next())
            .any(|known| known.eq_ignore_ascii_case(name));
        if automatic {
            return Err(RuntimeError::NotImplemented {
                feature: "this automatic variable",
            }
            .into());
        }
        let message = format!("Cannot find a variable with the name '{name}'.");
        let exception = Value::object(vec![
            (
                "__TypeName".to_owned(),
                Value::String("System.Management.Automation.ItemNotFoundException".into()),
            ),
            ("Message".to_owned(), Value::String(message.as_str().into())),
        ]);
        self.report_record(record_with_exception(
            "VariableNotFound,Microsoft.PowerShell.Commands.GetVariableCommand",
            &format!("ObjectNotFound: ({name}:String) [Get-Variable], ItemNotFoundException"),
            exception,
            &message,
            Value::String(name.into()),
        ))
    }

    /// An error that ends only its statement is shown, and the next statement
    /// runs, unless something above waits for it: `try`, `trap`, a class
    /// method, `throw` or a `Stop` preference. Returns whether to go on.
    pub(super) fn report_statement_error(
        &mut self,
        error: &mut ScriptException,
    ) -> Result<bool, EngineError> {
        if self.trap_depth > 0 {
            return Ok(false);
        }
        // `SilentlyContinue` and `Ignore` go on even past `throw`, though not
        // past `-ErrorAction Stop`.
        if error.explicit_throw {
            let silent = self
                .variables
                .get("ErrorActionPreference")
                .is_some_and(|preference| {
                    let preference = preference.to_string();
                    preference.eq_ignore_ascii_case("SilentlyContinue")
                        || preference.eq_ignore_ascii_case("Ignore")
                });
            return Ok(silent && self.error_propagates == 0 && !self.job_host);
        }
        if error.terminating {
            return Ok(false);
        }
        self.report_handled_error(error)
    }

    /// Shows an error and goes on. A `trap` that neither continues nor breaks
    /// ends here too, even for `throw`.
    pub(super) fn report_handled_error(
        &mut self,
        error: &mut ScriptException,
    ) -> Result<bool, EngineError> {
        if self.error_propagates > 0 || self.job_host {
            return Ok(false);
        }
        let preference = self
            .variables
            .get("ErrorActionPreference")
            .map_or_else(|| "continue".into(), |v| v.to_string().to_ascii_lowercase());
        let show = match preference.as_str() {
            "continue" => !error.quiet,
            "silentlycontinue" | "ignore" => false,
            // A caller's preference must not let the script go on.
            _ => {
                error.terminating = true;
                return Ok(false);
            }
        };
        if show && !self.redirect_error(&error.record) {
            let line = match (&self.script_text, self.source_file.as_ref()) {
                (Some(source), Some(path)) => error.diagnostic(
                    &source.to_string_lossy(),
                    Some(Path::new(&path.to_string_lossy())),
                ),
                _ => error.to_string(),
            };
            let mut stderr = std::io::stderr().lock();
            self.write_host(&mut stderr, format_args!("{line}\n"))?;
        }
        Ok(true)
    }

    pub(super) fn check_error_variable(
        &self,
        command: &str,
        name: &str,
        named: &[(String, Value)],
    ) -> Result<(), RuntimeError> {
        let key = super::strip_scope(name);
        let matches = key.eq_ignore_ascii_case("Error")
            || command != "new-variable"
                && key.contains(['*', '?', '['])
                && rpsh_runtime::ops::wildcard_match("Error", key, false);
        if matches {
            let at_root = !self.variables.nested
                || super::is_global_scope(name)
                || named.iter().any(|(parameter, v)| {
                    parameter.eq_ignore_ascii_case("Scope")
                        && matches!(
                            v.to_string().to_ascii_lowercase().as_str(),
                            "global" | "script"
                        )
                });
            if at_root {
                let force = named
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("Force") && rpsh_runtime::ops::is_true(v));
                return Err(constant_cmdlet(command, force));
            }
        }
        Ok(())
    }

    pub(super) fn remember_error(&self, record: &Value) {
        let history = self.variables.errors();
        let mut entries = history.items_mut();
        let same = |a: &Value, b: &Value| matches!((a,b),(Value::Object(x), Value::Object(y)) if x.same(y));
        if let Some(first) = entries.first()
            && (same(first, record)
                || exception_field(first)
                    .zip(exception_field(record))
                    .is_some_and(|(a, b)| same(&a, &b)))
        {
            return;
        }
        entries.truncate(255);
        entries.insert(0, record.clone());
    }

    /// Outputs of an unredirected command: error records do not enter the
    /// pipeline, they are displayed and remembered. Records that a `2>&1`
    /// merge converted into pipeline objects carry `__Merged` and flow on.
    pub(super) fn emit_plain_errors(
        &mut self,
        values: Vec<Value>,
    ) -> Result<Vec<Value>, EngineError> {
        let mut rest = Vec::with_capacity(values.len());
        for value in values {
            if is_error_record(&value) {
                self.emit_error(value, true)?;
            } else {
                rest.push(value);
            }
        }
        Ok(rest)
    }

    /// Takes a record that a redirection sends away from the error stream.
    pub(super) fn redirect_error(&mut self, record: &Value) -> bool {
        match self.error_sinks.last_mut() {
            Some(ErrorSink::Discard) => true,
            Some(ErrorSink::Merge(records)) => {
                let mut record = record.clone();
                // The mark keeps the record in the pipeline it is merged into.
                if let Value::Object(object) = &record {
                    let mut entries = object.entries().as_ref().clone();
                    entries.push(("__Merged".into(), Value::Bool(true)));
                    record = Value::object(entries);
                }
                records.push(record);
                true
            }
            None => false,
        }
    }

    /// A non-terminating cmdlet error: remembered in $Error, counted by $?,
    /// and, unless `-ErrorAction` suppressed the display, shown the way
    /// ConsoleHost's ConciseView shows it. The record does not enter the
    /// pipeline.
    pub(super) fn emit_error(&mut self, record: Value, display: bool) -> Result<(), EngineError> {
        let stop = self
            .command_error_action
            .clone()
            .or_else(|| {
                self.variables
                    .get("ErrorActionPreference")
                    .map(|value| value.to_string())
            })
            .is_some_and(|action| action.eq_ignore_ascii_case("stop"));
        if stop && display {
            return Err(EngineError::Script(
                ScriptException::new(record).terminating(),
            ));
        }
        self.remember_error(&record);
        for list in &self.error_captures {
            list.items_mut().push(record.clone());
        }
        self.last_failed = true;
        self.cmdlet_has_errors = true;
        if !display || self.redirect_error(&record) {
            return Ok(());
        }
        // The reference keeps an action's errors on its job.
        if self.events.running() {
            return Err(rpsh_runtime::RuntimeError::NotImplemented {
                feature: "an error in an event action",
            }
            .into());
        }
        let mut stderr = std::io::stderr().lock();
        let line = match (
            &self.script_text,
            self.source_file.as_ref(),
            self.statement_span,
        ) {
            (Some(source), Some(path), Some(span)) => {
                let mut exception = ScriptException::new(record.clone());
                exception.span = Some(span);
                let path = std::path::PathBuf::from(path.to_string_lossy());
                let source = source.to_string_lossy();
                exception.diagnostic(&source, Some(&path))
            }
            _ => ScriptException::new(record).to_string(),
        };
        self.write_host(&mut stderr, format_args!("{line}\n"))?;
        Ok(())
    }

    pub(super) fn record_exception(&mut self, err: EngineError, span: Span) -> EngineError {
        let mut error = match err {
            EngineError::Runtime(error) => match catchable(&error) {
                Some(record) => ScriptException::new(record),
                None => return EngineError::Runtime(error),
            },
            EngineError::Script(error) => error,
            other => return other,
        };
        error.span.get_or_insert(span);
        if !error.recorded {
            self.remember_error(&error.record);
            error.recorded = true;
        }
        self.last_failed = true;
        EngineError::Script(error)
    }

    pub(super) fn handle_exception(
        &mut self,
        error: &ScriptException,
        body: &[Statement],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        let previous = self.current_exception.replace(error.clone());
        let item = self.variables.insert("_".into(), error.record.clone());
        self.last_failed = true;
        let result = self.exec_block(body, out);
        self.current_exception = previous;
        match item {
            Some(value) => {
                self.variables.insert("_".into(), value);
            }
            None => {
                self.variables.remove("_");
            }
        }
        result
    }
}
