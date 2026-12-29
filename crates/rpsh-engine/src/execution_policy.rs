//! Get-ExecutionPolicy and Set-ExecutionPolicy. Outside Windows there is no
//! policy to store: every scope is Unrestricted and nothing can be set.
//! Upstream: `SecurityManagerCommands` and `SecuritySupport`.

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException,
    cmdlet_params::{Bound, Param},
    enum_table::{EnumEntry, EnumTable},
    errors,
};

const POLICY: EnumTable<()> = EnumTable {
    ty: "Microsoft.PowerShell.ExecutionPolicy",
    entries: &[
        ("Unrestricted", 0, ()),
        ("RemoteSigned", 1, ()),
        ("AllSigned", 2, ()),
        ("Restricted", 3, ()),
        ("Default", 3, ()),
        ("Bypass", 4, ()),
        ("Undefined", 5, ()),
    ],
};

const SCOPE: EnumTable<()> = EnumTable {
    ty: "Microsoft.PowerShell.ExecutionPolicyScope",
    entries: &[
        ("Process", 0, ()),
        ("CurrentUser", 1, ()),
        ("LocalMachine", 2, ()),
        ("UserPolicy", 3, ()),
        ("MachinePolicy", 4, ()),
    ],
};

/// The order -List reports the scopes in: the one that wins comes first.
const PRECEDENCE: [usize; 5] = [4, 3, 0, 1, 2];

const GET: &[Param] = &[Param::value("Scope", Some(0)), Param::switch("List")];

const SET: &[Param] = &[
    Param::value("ExecutionPolicy", Some(0)),
    Param::value("Scope", Some(1)),
    Param::switch("Force"),
    Param::switch("WhatIf").alias(&["wi"]),
    Param::unsupported_switch("Confirm").alias(&["cf"]),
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
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        id, category, exception, message, target,
    )))
}

/// An enum value that can be compared with the names of its type.
fn member(table: &EnumTable<()>, index: usize) -> Value {
    let Value::Object(entries) = table.value(&table.entries[index]) else {
        return Value::Null;
    };
    let entries = entries.entries();
    let names = table
        .entries
        .iter()
        .map(|(name, number, ())| ((*name).to_owned(), Value::Int32(*number)))
        .collect();
    let mut entries = entries.to_vec();
    entries.push(("__EnumNames".into(), Value::object(names)));
    Value::object(entries)
}

/// Bind an argument to an enum parameter.
fn bind<'a>(
    table: &'a EnumTable<()>,
    cmdlet: &str,
    parameter: &str,
    value: &Value,
) -> Result<&'a EnumEntry<()>, EngineError> {
    table.parse(value).map_err(|(_, message)| {
        if value.is_null_like() {
            return refuse("a null execution policy or scope");
        }
        script_error(
            &format!(
                "CannotConvertArgumentNoMessage,Microsoft.PowerShell.Commands.{}Command",
                cmdlet.replace('-', "")
            ),
            &format!("InvalidArgument: (:) [{cmdlet}], ParameterBindingException"),
            "System.Management.Automation.ParameterBindingException",
            &format!("Cannot bind parameter '{parameter}'. {message}"),
            Value::Null,
        )
    })
}

impl Engine {
    pub(super) fn get_execution_policy(
        &mut self,
        arguments: &PreparedArguments<'_>,
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound: Bound = self.bind_cmdlet(arguments, GET)?;
        if has_upstream {
            return Err(refuse("Get-ExecutionPolicy pipeline input"));
        }
        if cfg!(windows) {
            return Err(refuse("the Windows execution policy"));
        }
        let scope = bound
            .value("Scope")
            .map(|value| bind(&SCOPE, "Get-ExecutionPolicy", "Scope", value))
            .transpose()?;
        let unrestricted = member(&POLICY, 0);
        if !bound.switch("List") {
            return Ok(vec![unrestricted]);
        }
        if scope.is_some() {
            return Err(refuse("Get-ExecutionPolicy with both -List and -Scope"));
        }
        Ok(PRECEDENCE
            .iter()
            .map(|&index| {
                Value::object(vec![
                    ("Scope".into(), member(&SCOPE, index)),
                    ("ExecutionPolicy".into(), unrestricted.clone()),
                ])
            })
            .collect())
    }

    pub(super) fn set_execution_policy(
        &mut self,
        arguments: &PreparedArguments<'_>,
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, SET)?;
        if has_upstream {
            return Err(refuse("Set-ExecutionPolicy pipeline input"));
        }
        if cfg!(windows) {
            return Err(refuse("the Windows execution policy"));
        }
        let Some(policy) = bound.value("ExecutionPolicy") else {
            return Err(refuse("Set-ExecutionPolicy without a policy"));
        };
        let policy = bind(&POLICY, "Set-ExecutionPolicy", "ExecutionPolicy", policy)?;
        if let Some(scope) = bound.value("Scope") {
            bind(&SCOPE, "Set-ExecutionPolicy", "Scope", scope)?;
        }
        if bound.switch("WhatIf") {
            // Upstream rewrites Default before it asks.
            if policy.0 == "Default" {
                return Err(refuse("Set-ExecutionPolicy Default -WhatIf"));
            }
            let text = rpsh_messages::format(
                "CommandBaseStrings/ShouldProcessMessage",
                &["Set-ExecutionPolicy", policy.0],
            );
            let message =
                rpsh_messages::format("CommandBaseStrings/ShouldProcessWhatIfMessage", &[&text]);
            // The message reaches the host before anything that follows.
            let mut console = std::io::stdout();
            self.flush_host(&mut console)?;
            self.write_host(&mut console, format_args!("{message}\n"))?;
            return Ok(Vec::new());
        }
        let kind = "System.PlatformNotSupportedException";
        Err(script_error(
            &format!("{kind},Microsoft.PowerShell.Commands.SetExecutionPolicyCommand"),
            "NotSpecified: (:) [Set-ExecutionPolicy], PlatformNotSupportedException",
            kind,
            "Operation is not supported on this platform.",
            Value::Null,
        ))
    }
}
