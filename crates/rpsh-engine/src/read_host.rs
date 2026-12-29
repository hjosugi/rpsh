//! Read-Host.
//!
//! Upstream: `commands/utility/ConsoleCommands.cs` and the ConsoleHost line
//! reader, which shows each line it takes from a redirected input.

use std::io::{self, BufRead, IsTerminal, Write};

use rpsh_commands::signature::{Parameter, ParameterType, Signature};
use rpsh_runtime::{RuntimeError, Value};

use super::cmdlet;
use super::{Engine, EngineError, PreparedArguments, ScriptException, errors};

static READ_HOST: Signature = Signature::new(
    "Read-Host",
    "Microsoft.PowerShell.Utility",
    &[
        Parameter::new("Prompt", ParameterType::PsObject)
            .positional(0)
            .remaining(),
        Parameter::new("MaskInput", ParameterType::Switch),
        Parameter::new("AsSecureString", ParameterType::Switch),
    ],
)
.implementation(
    "Microsoft.PowerShell.Commands.ReadHostCommand",
    "https://go.microsoft.com/fwlink/?LinkID=2096807",
);

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn non_interactive() -> EngineError {
    let message =
        rpsh_messages::text("ConsoleHostUserInterfaceStrings/ReadFailsOnNonInteractiveFlag");
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.Management.Automation.PSInvalidOperationException".into()),
        ),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        "InvalidOperation,Microsoft.PowerShell.Commands.ReadHostCommand",
        "InvalidOperation: (:) [Read-Host], PSInvalidOperationException",
        exception,
        message,
        Value::Null,
    )))
}

/// The next line with its terminator, empty at the end of the input.
fn raw_line(reader: &mut impl BufRead) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let chunk = match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if chunk.is_empty() {
            return Ok(bytes);
        }
        let Some(end) = chunk.iter().position(|&byte| matches!(byte, b'\r' | b'\n')) else {
            bytes.extend_from_slice(chunk);
            let length = chunk.len();
            reader.consume(length);
            continue;
        };
        let terminator = chunk[end];
        bytes.extend_from_slice(&chunk[..=end]);
        reader.consume(end + 1);
        if terminator == b'\r' && reader.fill_buf()?.first() == Some(&b'\n') {
            bytes.push(b'\n');
            reader.consume(1);
        }
        return Ok(bytes);
    }
}

impl Engine {
    pub(super) fn read_host(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        if !input.is_empty() {
            return Err(refuse("Read-Host with pipeline input"));
        }
        let call = cmdlet::bind(&READ_HOST, arguments)?;
        if call.common.iter().any(|(name, _)| {
            !["ErrorAction", "Verbose", "Debug"]
                .iter()
                .any(|common| name.eq_ignore_ascii_case(common))
        }) {
            return Err(refuse("this Read-Host parameter"));
        }
        if self.non_interactive {
            return Err(non_interactive());
        }
        if ["MaskInput", "AsSecureString"]
            .iter()
            .any(|name| call.bound.get(name).is_some_and(rpsh_runtime::ops::is_true))
        {
            return Err(refuse("masked console input"));
        }
        let prompt = call
            .bound
            .get("Prompt")
            .filter(|value| !value.is_null_like())
            .map(|value| match value.sequence() {
                Some(items) => items
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(" "),
                None => value.to_string(),
            });
        if prompt.as_deref() == Some("") {
            return Err(refuse("an empty Read-Host prompt"));
        }
        // The same stream the engine writes to; it is locked by this thread.
        let mut out = io::stdout().lock();
        self.flush_host(&mut out)?;
        if let Some(prompt) = &prompt {
            self.write_host(&mut out, format_args!("{prompt}: "))?;
        }
        out.flush()?;
        let stdin = io::stdin();
        let echo = !stdin.is_terminal();
        let mut bytes = raw_line(&mut stdin.lock())?;
        if bytes.is_empty() {
            if prompt.is_some() {
                self.write_host(&mut out, format_args!("\n"))?;
            }
            return Ok(vec![Value::Null]);
        }
        if echo {
            self.write_host(
                &mut out,
                format_args!("{}", String::from_utf8_lossy(&bytes)),
            )?;
        }
        while matches!(bytes.last(), Some(b'\r' | b'\n')) {
            bytes.pop();
        }
        Ok(vec![Value::String(
            String::from_utf8_lossy(&bytes).as_ref().into(),
        )])
    }
}
