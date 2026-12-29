//! Test-Connection -TcpPort: whether a TCP connection can be opened. The ping,
//! trace route and detailed forms are not implemented.
//! Upstream: `TestConnectionCommand.ProcessConnectionByTCPPort`.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, cmdlet_params::Param, convert_int32,
    convert_path::mandatory_strings, errors,
};

const COMMAND: (&str, &str) = (
    "Test-Connection",
    "Microsoft.PowerShell.Commands.TestConnectionCommand",
);

const PARAMETERS: &[Param] = &[
    Param::value("TargetName", Some(0)).alias(&["ComputerName"]),
    Param::value("TcpPort", None),
    Param::value("TimeoutSeconds", None),
    Param::switch("Quiet"),
    Param::unsupported_switch("Ping"),
    Param::unsupported_switch("IPv4"),
    Param::unsupported_switch("IPv6"),
    Param::unsupported_switch("ResolveDestination"),
    Param::unsupported("Source"),
    Param::unsupported("MaxHops"),
    Param::unsupported("Count"),
    Param::unsupported("Delay"),
    Param::unsupported("BufferSize"),
    Param::unsupported_switch("DontFragment"),
    Param::unsupported_switch("Repeat"),
    Param::unsupported_switch("Traceroute"),
    Param::unsupported_switch("MtuSize"),
    Param::unsupported_switch("Detailed"),
];

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn script_error(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let (_, class) = COMMAND;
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

impl Engine {
    pub(super) fn test_connection(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, PARAMETERS)?;
        let Some(port) = bound.value("TcpPort") else {
            return Err(refuse("Test-Connection without -TcpPort"));
        };
        let port = convert_int32(port).map_err(|_| refuse("this TCP port"))?;
        let Ok(port) = u16::try_from(port) else {
            return Err(refuse("a TCP port out of range"));
        };
        let timeout = match bound.value("TimeoutSeconds") {
            Some(value) => {
                let seconds = convert_int32(value).map_err(|_| refuse("this time-out"))?;
                match u64::try_from(seconds) {
                    Ok(seconds) if seconds > 0 => seconds,
                    _ => return Err(refuse("a time-out below one second")),
                }
            }
            None => 5,
        };
        let targets = match (bound.value("TargetName"), has_upstream) {
            (Some(value), false) => mandatory_strings(COMMAND, "TargetName", value)?,
            (None, true) => input.to_vec(),
            _ => return Err(refuse("Test-Connection without one target source")),
        };

        let mut output = Vec::new();
        for target in targets {
            let Value::String(name) = target.base_value() else {
                return Err(refuse("this Test-Connection target"));
            };
            let name = name.to_string();
            // Only the first address is tried.
            let address = (name.as_str(), port)
                .to_socket_addrs()
                .ok()
                .and_then(|mut addresses| addresses.next());
            let Some(address) = address else {
                if bound.switch("Quiet") {
                    output.push(Value::Bool(false));
                }
                let error = script_error(
                    "TestConnectionException",
                    &format!(
                        "ResourceUnavailable: ({name}:String) [Test-Connection], PingException"
                    ),
                    "System.Net.NetworkInformation.PingException",
                    &format!(
                        "Testing connection to computer '{name}' failed: Cannot resolve the target name."
                    ),
                    Value::String(name.as_str().into()),
                );
                self.cmdlet_result::<()>(Err(error), &bound.named)?;
                continue;
            };
            let connected =
                TcpStream::connect_timeout(&address, Duration::from_secs(timeout)).is_ok();
            output.push(Value::Bool(connected));
        }
        Ok(output)
    }
}
