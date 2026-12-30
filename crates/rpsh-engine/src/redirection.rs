use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::process::Stdio;

use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{Expr, ExprKind, Redirection, Stream};

use super::{
    CallTarget, Engine, EngineError, StageCommand, error_record, expand_glob, format_out_string,
    hidden_type, streams::Route,
};

/// Where a redirection on a running command sends the errors it reports.
#[derive(Debug)]
pub(super) enum ErrorSink {
    Discard,
    /// The records, for the command's output.
    Merge(Vec<Value>),
}

/// Native stdout goes directly to the file. PowerShell values use Out-File's
/// formatting and UTF-8 encoding before they reach the same destination.
pub(super) enum OutputTarget {
    File(File),
    Discard,
}

impl OutputTarget {
    pub(super) fn open(path: Value, append: bool) -> Result<Self, EngineError> {
        if path.is_null_like() {
            return Ok(Self::Discard);
        }
        let text = path.to_string();
        let mut path = if let Some((provider, tail)) = text.split_once("::")
            && (provider.eq_ignore_ascii_case("FileSystem")
                || provider.eq_ignore_ascii_case("Microsoft.PowerShell.Core\\FileSystem"))
        {
            tail.to_owned()
        } else if let Some((drive, tail)) = text.split_once(':')
            && !drive.contains(['/', '\\'])
            && !(cfg!(windows) && drive.len() == 1)
        {
            if !drive.eq_ignore_ascii_case("Temp") {
                return Err(RuntimeError::NotImplemented {
                    feature: "redirection to this PowerShell drive",
                }
                .into());
            }
            std::env::temp_dir()
                .join(tail.trim_start_matches(['/', '\\']))
                .to_string_lossy()
                .into_owned()
        } else {
            text
        };
        if (path == "~" || path.starts_with("~/"))
            && let Some(home) = std::env::var_os("HOME")
        {
            path = std::path::Path::new(&home)
                .join(path.get(2..).unwrap_or(""))
                .to_string_lossy()
                .into_owned();
        }
        if path.contains(['*', '?', '[']) {
            let matches = expand_glob(&path);
            let [only] = matches.as_slice() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "redirection wildcard resolving to other than one file",
                }
                .into());
            };
            path.clone_from(only);
        }
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .append(append)
            .truncate(!append)
            .open(path)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "redirection to an unwritable file",
            })?;
        Ok(Self::File(file))
    }

    pub(super) fn stdio(&self) -> io::Result<Stdio> {
        match self {
            Self::Discard => Ok(Stdio::null()),
            Self::File(file) => Ok(Stdio::from(file.try_clone()?)),
        }
    }

    fn write_values(&self, values: &[Value]) -> io::Result<()> {
        if let Self::File(file) = self {
            let mut writer = file;
            writer.write_all(format_out_string(values, text_output_width()).as_bytes())?;
        }
        Ok(())
    }
}

pub(super) fn text_output_width() -> usize {
    if std::env::var_os("TERM").is_some_and(|term| !term.is_empty()) {
        80
    } else {
        120
    }
}

impl Engine {
    pub(super) fn run_redirected(
        &mut self,
        command: &StageCommand<'_>,
        input: Vec<Value>,
        has_upstream: bool,
        redirections: &[Redirection],
    ) -> Result<Vec<Value>, EngineError> {
        let stream = match command {
            StageCommand::Call(CallTarget::Name(name), _) => {
                let resolved = self.discover_alias(name);
                let name = resolved.as_deref().unwrap_or(name).to_ascii_lowercase();
                if self.functions.contains_key(&name) {
                    None
                } else {
                    cmdlet_stream(&name)
                }
            }
            StageCommand::Call(CallTarget::Cmdlet(name), _) => {
                cmdlet_stream(&name.to_ascii_lowercase())
            }
            _ => None,
        };
        // Write-Host writes to the information stream.
        let host_stream = stream.is_some_and(|stream| stream != Stream::Error);
        let mut file = None;
        let mut route = None;
        // What the redirections take away from the command as a whole.
        let (mut drop_error, mut merge_error, mut drop_output) = (false, false, false);
        let mut muted = 0;
        let mut merged = 0;
        for redirect in redirections {
            match redirect {
                Redirection::File {
                    from: Stream::Output,
                    append,
                    path,
                } => {
                    drop_output |= is_null_variable(path);
                    file = Some((path, *append));
                }
                Redirection::MergeOutput { from }
                    if stream.is_some_and(|stream| *from == stream || *from == Stream::All) =>
                {
                    route = Some(Route::Merge);
                }
                Redirection::MergeOutput {
                    from: Stream::Error,
                } => merge_error = true,
                Redirection::MergeOutput { from } if stream_bit(*from) != 0 => {
                    merged |= stream_bit(*from);
                }
                Redirection::File { from, path, .. }
                    if host_stream
                        && (Some(*from) == stream || *from == Stream::All)
                        && is_null_variable(path) =>
                {
                    route = Some(Route::Discard);
                }
                Redirection::File { from, path, .. } if is_null_variable(path) => match from {
                    Stream::Error => drop_error = true,
                    Stream::All => {
                        (drop_error, drop_output) = (true, true);
                        muted = u8::MAX;
                        file = Some((path, false));
                    }
                    other => muted |= stream_bit(*other),
                },
                _ => return Err(unsupported_stream().into()),
            }
        }
        // Errors merged into an output that is thrown away are thrown away.
        if merge_error && drop_output {
            (drop_error, merge_error) = (true, false);
        }
        if drop_error && merge_error {
            return Err(unsupported_stream().into());
        }
        let output = match file {
            Some((path, append)) => Some(OutputTarget::open(self.eval_expression(path)?, append)?),
            None => None,
        };
        // A host stream cmdlet makes its own records.
        if host_stream {
            self.stream_route = route;
        }
        let sink = if drop_error {
            Some(ErrorSink::Discard)
        } else if merge_error {
            Some(ErrorSink::Merge(Vec::new()))
        } else {
            None
        };
        let redirects_errors = sink.is_some();
        if let Some(sink) = sink {
            self.error_sinks.push(sink);
        }
        let outer_muted = self.muted_streams;
        let outer_merged = self.merged_streams;
        self.muted_streams = (outer_muted & !merged) | muted;
        self.merged_streams = (outer_merged & !muted) | merged;
        let values = self.run_object_stage(command, input, has_upstream, output.as_ref());
        self.muted_streams = outer_muted;
        self.merged_streams = outer_merged;
        self.stream_route = None;
        let errors = match redirects_errors.then(|| self.error_sinks.pop()).flatten() {
            Some(ErrorSink::Merge(errors)) => errors,
            _ => Vec::new(),
        };
        let mut values = values?;
        if !errors.is_empty() {
            // The order of the two among each other is not kept.
            if !values.is_empty() {
                return Err(RuntimeError::NotImplemented {
                    feature: "2>&1 on a command that writes both output and errors",
                }
                .into());
            }
            values = errors;
        }
        let records = if stream == Some(Stream::Error) && route == Some(Route::Merge) {
            values
                .into_iter()
                .map(|value| stream_record(Stream::Error, value))
                .collect()
        } else {
            values
        };
        match output {
            Some(target) => {
                target.write_values(&records)?;
                Ok(Vec::new())
            }
            None => Ok(records),
        }
    }
}

fn is_null_variable(path: &Expr) -> bool {
    matches!(&path.kind, ExprKind::Variable(name) if name.eq_ignore_ascii_case("null"))
}

/// The bit of a message stream in `Engine::muted_streams`.
pub(super) fn stream_bit(stream: Stream) -> u8 {
    match stream {
        Stream::Warning => 1,
        Stream::Verbose => 2,
        Stream::Debug => 4,
        Stream::Information => 8,
        Stream::Output | Stream::Error | Stream::All => 0,
    }
}

fn cmdlet_stream(lowercase: &str) -> Option<Stream> {
    match lowercase {
        "write-error" => Some(Stream::Error),
        "write-host" => Some(Stream::Information),
        "write-warning" => Some(Stream::Warning),
        "write-verbose" => Some(Stream::Verbose),
        "write-debug" => Some(Stream::Debug),
        "write-information" => Some(Stream::Information),
        _ => None,
    }
}

pub(super) fn stream_record(stream: Stream, value: Value) -> Value {
    let kind = match stream {
        Stream::Warning => "WarningRecord",
        Stream::Verbose => "VerboseRecord",
        Stream::Debug => "DebugRecord",
        Stream::Information => "InformationRecord",
        Stream::Error => {
            // `Write-Error` answers the records it built from its parameters;
            // only a bare value becomes the default record.
            let mut record = match &value {
                Value::Object(entries)
                    if entries
                        .entries()
                        .iter()
                        .any(|(name, _)| name == "FullyQualifiedErrorId") =>
                {
                    value
                }
                _ => {
                    let text = value.to_string();
                    error_record(
                        "Microsoft.PowerShell.Commands.WriteErrorException",
                        "NotSpecified: (:) [Write-Error], WriteErrorException",
                        "Microsoft.PowerShell.Commands.WriteErrorException",
                        &text,
                        &text,
                    )
                }
            };
            // The merge turned the record into a pipeline object; without
            // this marker the plain-output path would route it to stderr.
            if let Value::Object(created) = &mut record {
                created.update(|fields| fields.push(("__Merged".into(), Value::Bool(true))));
            }
            return record;
        }
        Stream::Output | Stream::All => return value,
    };
    let property = if stream == Stream::Information {
        "MessageData"
    } else {
        "Message"
    };
    Value::object(vec![
        (
            "__TypeName".into(),
            Value::String(format!("System.Management.Automation.{kind}").into()),
        ),
        ("__Text".into(), Value::String(value.to_string().into())),
        (property.into(), value),
    ])
}

pub(super) fn record_prefix(value: &Value) -> Option<&'static str> {
    match hidden_type(value)?.as_str() {
        "System.Management.Automation.WarningRecord" => Some("WARNING: "),
        "System.Management.Automation.VerboseRecord" => Some("VERBOSE: "),
        "System.Management.Automation.DebugRecord" => Some("DEBUG: "),
        "System.Management.Automation.InformationRecord" => Some(""),
        _ => None,
    }
}

fn unsupported_stream() -> RuntimeError {
    RuntimeError::NotImplemented {
        feature: "this combination of command and redirected streams",
    }
}
