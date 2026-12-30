//! `Write-Host`, `Write-Warning`, `Write-Verbose`, `Write-Debug` and
//! `Write-Information`.
//!
//! What they write goes to the host and never enters the pipeline. Only a
//! redirection such as `3>&1` turns it into a record.

use std::io::{self, Write};

use rpsh_runtime::{RuntimeError, Value, ops};
use rpsh_syntax::Stream;

use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, dictionary_view, flatten_value,
    hidden_type, redirection, redirection::stream_record, visible_entries,
};

/// Where a redirection sends a stream cmdlet's records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Route {
    /// `n>&1`: each one is a pipeline object.
    Merge,
    /// `n>$null`.
    Discard,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Writer {
    Host,
    Warning,
    Verbose,
    Debug,
    Information,
}

/// Canonical name, alias, whether it is a switch.
type Parameter = (&'static str, &'static str, bool);

const COMMON: &[Parameter] = &[
    ("ErrorAction", "ea", false),
    ("WarningAction", "wa", false),
    ("InformationAction", "infa", false),
    ("Verbose", "vb", true),
    ("Debug", "db", true),
];

const COLORS: &[&str] = &[
    "Black",
    "DarkBlue",
    "DarkGreen",
    "DarkCyan",
    "DarkRed",
    "DarkMagenta",
    "DarkYellow",
    "Gray",
    "DarkGray",
    "Blue",
    "Green",
    "Cyan",
    "Red",
    "Magenta",
    "Yellow",
    "White",
];

impl Writer {
    pub(super) fn named(lowercase: &str) -> Option<Self> {
        match lowercase {
            "write-host" => Some(Self::Host),
            "write-warning" => Some(Self::Warning),
            "write-verbose" => Some(Self::Verbose),
            "write-debug" => Some(Self::Debug),
            "write-information" => Some(Self::Information),
            _ => None,
        }
    }

    pub(super) fn stream(self) -> Stream {
        match self {
            Self::Host | Self::Information => Stream::Information,
            Self::Warning => Stream::Warning,
            Self::Verbose => Stream::Verbose,
            Self::Debug => Stream::Debug,
        }
    }

    fn parameters(self) -> &'static [Parameter] {
        match self {
            Self::Host => &[
                ("Object", "", false),
                ("NoNewline", "", true),
                ("Separator", "", false),
                ("ForegroundColor", "", false),
                ("BackgroundColor", "", false),
            ],
            Self::Warning | Self::Verbose | Self::Debug => &[("Message", "Msg", false)],
            Self::Information => &[("MessageData", "Msg", false), ("Tags", "", false)],
        }
    }

    /// The parameter `typed` names: in full, by alias or by a unique prefix.
    fn parameter(self, typed: &str) -> Option<Parameter> {
        let typed = typed.to_ascii_lowercase();
        let all = || self.parameters().iter().chain(COMMON).copied();
        all()
            .find(|(name, alias, _)| {
                name.eq_ignore_ascii_case(&typed) || alias.eq_ignore_ascii_case(&typed)
            })
            .or_else(|| {
                let mut found =
                    all().filter(|(name, ..)| name.to_ascii_lowercase().starts_with(&typed));
                found.next().filter(|_| found.next().is_none())
            })
    }
}

#[derive(Default)]
struct Bound {
    data: Option<Value>,
    separator: Option<String>,
    no_newline: bool,
    tags: Option<Vec<Value>>,
    verbose: Option<bool>,
    debug: Option<bool>,
    warning_action: Option<Value>,
    information_action: Option<Value>,
}

/// What an action preference asks for.
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Continue,
    Silent,
    Ignore,
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The text `Write-Host` shows: collections are spread with the separator.
fn host_text(value: &Value, separator: &str) -> String {
    if dictionary_view::is_dictionary(value)
        && let Value::Object(entries) = value
    {
        return entries
            .entries()
            .iter()
            .filter(|(key, _)| !key.starts_with("__"))
            .map(|(key, value)| format!("[{key}, {value}]"))
            .collect::<Vec<_>>()
            .join(separator);
    }
    match value.sequence() {
        Some(items) => items
            .iter()
            .map(|item| host_text(item, separator))
            .collect::<Vec<_>>()
            .join(separator),
        None => value.to_string(),
    }
}

/// A custom object's table is still waiting for more rows when host text is
/// written, so the text appears first. Other views are written at once.
pub(super) fn delayed_view(first: Option<&Value>) -> bool {
    first.is_some_and(|value| {
        // Five or more properties make a list, which does not wait.
        matches!(value, Value::Object(entries) if visible_entries(&entries.entries()).len() <= 4)
            && !dictionary_view::is_dictionary(value)
            && hidden_type(value)
                .is_none_or(|name| name == "System.Management.Automation.PSCustomObject")
    })
}

impl Engine {
    pub(super) fn write_stream(
        &mut self,
        writer: Writer,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        // Taken first, so that a command among the arguments does not see it.
        let bit = redirection::stream_bit(writer.stream());
        let route = self
            .stream_route
            .take()
            .or((self.muted_streams & bit != 0).then_some(Route::Discard))
            .or((self.merged_streams & bit != 0).then_some(Route::Merge));
        let bound = self.bind_stream(writer, arguments)?;
        let Some(action) = self.stream_action(writer, &bound)? else {
            return Ok(Vec::new());
        };
        let records = match (bound.data, pipeline) {
            (Some(value), None) => vec![value],
            (None, Some(items)) => items.to_vec(),
            (None, None) if writer == Writer::Host => vec![Value::String("".into())],
            _ => return Err(refuse("this binding of a message")),
        };
        let separator = bound.separator.as_deref().unwrap_or(" ");
        let mut outputs = Vec::new();
        for record in records {
            let text = match writer {
                Writer::Host => host_text(&record, separator),
                Writer::Information if record.is_null_like() => {
                    return Err(refuse("a null message"));
                }
                Writer::Information => record.to_string(),
                _ if record.is_null_like() => return Err(refuse("a null message")),
                _ if record.sequence().is_some() => {
                    return Err(refuse("a collection as a message"));
                }
                _ => record.to_string(),
            };
            match route {
                Some(Route::Discard) => {}
                Some(Route::Merge) => {
                    outputs.push(match writer {
                        Writer::Host => {
                            let message = Value::String(text.as_str().into());
                            let message = Value::object(vec![
                                (
                                    "__TypeName".to_owned(),
                                    Value::String(
                                        "System.Management.Automation.HostInformationMessage"
                                            .into(),
                                    ),
                                ),
                                ("__Text".to_owned(), message.clone()),
                                ("Message".to_owned(), message),
                                ("NoNewLine".to_owned(), Value::Bool(bound.no_newline)),
                            ]);
                            stream_record(Stream::Information, message)
                        }
                        Writer::Information => {
                            // pwsh carries the whole record over the merge.
                            let __text = record.to_string();
                            let mut record =
                                information_record(&record, bound.tags.clone().unwrap_or_default());
                            if let Value::Object(created) = &mut record {
                                created.update(|fields| {
                                    fields.push(("__Merged".into(), Value::Bool(true)))
                                });
                            }
                            if let Value::Object(created) = &mut record {
                                created.update(|fields| {
                                    fields.push((
                                        "__Text".into(),
                                        Value::String(__text.as_str().into()),
                                    ))
                                });
                            }
                            record
                        }
                        _ => stream_record(writer.stream(), Value::String(text.into())),
                    });
                }
                None if action != Action::Continue => {}
                None => {
                    let line = match writer {
                        Writer::Warning => format!("WARNING: {text}\n"),
                        Writer::Verbose => format!("VERBOSE: {text}\n"),
                        Writer::Debug => format!("DEBUG: {text}\n"),
                        Writer::Information if record.sequence().is_some() => {
                            return Err(refuse("showing a collection as information"));
                        }
                        Writer::Host if bound.no_newline => text,
                        Writer::Host | Writer::Information => format!("{text}\n"),
                    };
                    self.show_host(line)?;
                }
            }
        }
        Ok(outputs)
    }

    fn bind_stream(
        &mut self,
        writer: Writer,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Bound, EngineError> {
        let (mut positional, named) =
            self.evaluate_arguments_matching(arguments, |name| match writer.parameter(name) {
                Some((.., true)) => ArgumentBinding::Switch,
                _ => ArgumentBinding::Named,
            })?;
        let mut bound = Bound::default();
        for (name, value) in named {
            let (name, ..) = writer
                .parameter(&name)
                .ok_or_else(|| refuse("this parameter of a stream cmdlet"))?;
            match name {
                "Object" | "Message" | "MessageData" => bound.data = Some(value),
                "NoNewline" => bound.no_newline = ops::is_true(&value),
                "Separator" => bound.separator = Some(value.to_string()),
                "ForegroundColor" | "BackgroundColor" => {
                    let value = value.to_string();
                    if !COLORS
                        .iter()
                        .any(|color| color.eq_ignore_ascii_case(&value))
                    {
                        return Err(refuse("this console color"));
                    }
                }
                "Tags" => {
                    let values = flatten_value(value.clone());
                    match &mut bound.tags {
                        Some(tags) => tags.extend(values),
                        None => bound.tags = Some(values),
                    }
                }
                "Verbose" => bound.verbose = Some(ops::is_true(&value)),
                "Debug" => bound.debug = Some(ops::is_true(&value)),
                "WarningAction" => bound.warning_action = Some(value),
                "InformationAction" => bound.information_action = Some(value),
                // These cmdlets report no errors.
                _ => {}
            }
        }
        if !positional.is_empty() {
            if bound.data.is_some() {
                return Err(refuse("this positional argument"));
            }
            let most = match writer {
                Writer::Host => usize::MAX,
                Writer::Information => 2,
                _ => 1,
            };
            if positional.len() > most {
                return Err(refuse("this positional argument"));
            }
            if writer == Writer::Information && positional.len() == 2 {
                let tags = flatten_value(positional.pop().unwrap_or(Value::Null));
                bound.tags = Some(tags);
            }
            bound.data = Some(if positional.len() == 1 {
                positional.remove(0)
            } else {
                Value::array(positional.into_iter().flat_map(flatten_value).collect())
            });
        }
        Ok(bound)
    }

    /// The action in force, or `None` when the cmdlet writes no record at all.
    fn stream_action(&self, writer: Writer, bound: &Bound) -> Result<Option<Action>, EngineError> {
        let (given, preference, default) = match writer {
            Writer::Warning => (
                bound.warning_action.clone(),
                "WarningPreference",
                Action::Continue,
            ),
            Writer::Host | Writer::Information => (
                bound.information_action.clone(),
                "InformationPreference",
                Action::Silent,
            ),
            Writer::Verbose => (
                bound.verbose.map(switch_action),
                "VerbosePreference",
                Action::Silent,
            ),
            Writer::Debug => (
                bound.debug.map(switch_action),
                "DebugPreference",
                Action::Silent,
            ),
        };
        let action = match given.or_else(|| self.variables.get(preference)) {
            None => default,
            Some(value) => match value.to_string().to_ascii_lowercase().as_str() {
                "continue" => Action::Continue,
                "silentlycontinue" => Action::Silent,
                "ignore" => Action::Ignore,
                _ => return Err(refuse("this action preference for a stream")),
            },
        };
        Ok(match (writer, action) {
            (_, Action::Ignore) => None,
            // Write-Host shows its text whatever the preference.
            (Writer::Host, _) => Some(Action::Continue),
            // The record exists even when the host does not show it.
            (Writer::Information, action) => Some(action),
            (_, Action::Silent) => None,
            (_, action) => Some(action),
        })
    }

    /// A warning from another cmdlet, under its `-WarningAction` or
    /// `$WarningPreference`.
    pub(super) fn cmdlet_warning(
        &mut self,
        named: &[(String, Value)],
        text: &str,
    ) -> Result<(), EngineError> {
        let action = named
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("warningaction"))
            .map(|(_, value)| value.clone());
        let bound = Bound {
            warning_action: action,
            ..Bound::default()
        };
        if self.stream_action(Writer::Warning, &bound)? == Some(Action::Continue) {
            self.show_host(format!("WARNING: {text}\n"))?;
        }
        Ok(())
    }

    /// Show text on the host. With a real console it appears at once;
    /// otherwise it waits for the next write to the caller's output.
    pub(super) fn show_host(&mut self, text: String) -> Result<(), EngineError> {
        if self.job_host {
            self.job_messages = true;
            return Ok(());
        }
        self.host_notices.push(text);
        if !self.console_stdio {
            return Ok(());
        }
        let mut out = io::stdout();
        if !delayed_view(self.host_objects.first()) {
            self.flush_host_objects(&mut out)?;
        }
        self.flush_notices(&mut out)?;
        out.flush()?;
        Ok(())
    }
}

fn switch_action(on: bool) -> Value {
    Value::String(if on { "Continue" } else { "SilentlyContinue" }.into())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[allow(unsafe_code)]
fn native_thread_id() -> u32 {
    unsafe extern "C" {
        fn gettid() -> i32;
    }
    // SAFETY: gettid takes no arguments and returns the caller's thread ID.
    unsafe { gettid() as u32 }
}

#[cfg(target_vendor = "apple")]
#[allow(unsafe_code)]
fn native_thread_id() -> u32 {
    unsafe extern "C" {
        fn pthread_threadid_np(thread: *mut std::ffi::c_void, id: *mut u64) -> i32;
    }
    let mut id = 0;
    // SAFETY: null selects the current thread and id points to writable
    // storage for the full 64-bit value. InformationRecord exposes UInt32.
    if unsafe { pthread_threadid_np(std::ptr::null_mut(), &mut id) } == 0 {
        id as u32
    } else {
        0
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn native_thread_id() -> u32 {
    0
}

#[cfg(unix)]
#[allow(unsafe_code)]
fn hostname() -> String {
    let mut name = [0u8; 256];
    unsafe extern "C" {
        fn gethostname(name: *mut u8, len: usize) -> i32;
    }
    // SAFETY: writes into the local buffer, at most its length.
    if unsafe { gethostname(name.as_mut_ptr(), name.len()) } == 0 {
        let end = name.iter().position(|byte| *byte == 0).unwrap_or(0);
        return String::from_utf8_lossy(&name[..end]).into_owned();
    }
    std::env::var("HOSTNAME").unwrap_or_default()
}

#[cfg(not(unix))]
fn hostname() -> String {
    std::env::var("HOSTNAME").unwrap_or_default()
}

fn information_record(data: &Value, tags: Vec<Value>) -> Value {
    let user = std::env::var("USER").unwrap_or_default();
    let computer = hostname();
    let time = super::datetime_at(std::time::SystemTime::now(), super::KIND_LOCAL);
    Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String("System.Management.Automation.InformationRecord".into()),
        ),
        ("MessageData".to_owned(), data.clone()),
        (
            "Source".to_owned(),
            Value::String("Write-Information".into()),
        ),
        ("TimeGenerated".to_owned(), time),
        ("Tags".to_owned(), Value::array(tags)),
        ("User".to_owned(), Value::String(user.into())),
        ("Computer".to_owned(), Value::String(computer.into())),
        (
            "ProcessId".to_owned(),
            Value::Int32(std::process::id() as i32),
        ),
        (
            "NativeThreadId".to_owned(),
            Value::UInt32(native_thread_id()),
        ),
        (
            "ManagedThreadId".to_owned(),
            Value::Int32(std::process::id() as i32),
        ),
    ])
}
