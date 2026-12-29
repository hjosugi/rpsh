//! Variables that cannot be written: PowerShell's constants and read-only
//! automatic variables, and the ones `Set-Variable -Option` makes.

use super::{Engine, EngineError, Value, error_record, ops, strip_scope};
use rpsh_runtime::RuntimeError;

/// The automatic variables no script may write.
const AUTOMATIC: &[&str] = &[
    "?",
    "EnabledExperimentalFeatures",
    "ExecutionContext",
    "false",
    "HOME",
    "Host",
    "IsCoreCLR",
    "IsLinux",
    "IsMacOS",
    "IsWindows",
    "PID",
    "PSCulture",
    "PSEdition",
    "PSHOME",
    "PSStyle",
    "PSUICulture",
    "PSVersionTable",
    "ShellId",
    "true",
];

/// Why a variable cannot be written.
pub(super) struct Protection {
    /// The name as it was declared, which the error repeats.
    pub name: String,
    pub constant: bool,
}

fn message(name: &str, remove: bool) -> String {
    if remove {
        format!(
            "Cannot remove variable {name} because it is constant or read-only. If the variable is read-only, try the operation again specifying the Force option."
        )
    } else {
        format!("Cannot overwrite variable {name} because it is read-only or constant.")
    }
}

const EXCEPTION: &str = "System.Management.Automation.SessionStateUnauthorizedAccessException";

/// The error of an assignment to a protected variable.
pub(super) fn not_writable(name: &str) -> RuntimeError {
    RuntimeError::Script {
        id: "VariableNotWritable",
        category: format!(
            "WriteError: ({name}:String) [], SessionStateUnauthorizedAccessException"
        ),
        exception_type: EXCEPTION,
        message: message(name, false),
    }
}

impl Engine {
    pub(super) fn protection(&self, name: &str) -> Option<Protection> {
        let key = strip_scope(name);
        if let Some(known) = AUTOMATIC
            .iter()
            .find(|known| known.eq_ignore_ascii_case(key))
        {
            return Some(Protection {
                name: (*known).to_owned(),
                constant: true,
            });
        }
        self.variables
            .protection(name, key)
            .map(|(name, constant)| Protection { name, constant })
    }

    fn variable_error(
        &mut self,
        id: &str,
        verb: &str,
        name: &str,
        category: &str,
        exception: &str,
        message: &str,
    ) -> Result<(), EngineError> {
        let record = error_record(
            &format!("{id},Microsoft.PowerShell.Commands.{verb}VariableCommand"),
            &format!(
                "{category}: ({name}:String) [{verb}-Variable], {}",
                exception.rsplit('.').next().unwrap_or(exception)
            ),
            exception,
            message,
            message,
        );
        self.report_record(record)
    }

    /// Applies what protects `name` to one of the variable cmdlets. Returns
    /// whether the cmdlet may go on; if not, its error has been reported.
    pub(super) fn allow_variable_change(
        &mut self,
        verb: &str,
        name: &str,
        named: &[(String, Value)],
    ) -> Result<bool, EngineError> {
        let force = named
            .iter()
            .any(|(key, value)| key.eq_ignore_ascii_case("Force") && ops::is_true(value));
        if verb == "New" && !force && self.variables.is_local(strip_scope(name)) {
            let text = format!(
                "A variable with name '{}' already exists.",
                strip_scope(name)
            );
            self.variable_error(
                "VariableAlreadyExists",
                verb,
                strip_scope(name),
                "ResourceExists",
                "System.Management.Automation.SessionStateException",
                &text,
            )?;
            return Ok(false);
        }
        let Some(protection) = self.protection(name) else {
            return Ok(true);
        };
        if force && !protection.constant {
            return Ok(true);
        }
        let remove = verb == "Remove";
        self.variable_error(
            if remove {
                "VariableNotRemovable"
            } else {
                "VariableNotWritable"
            },
            verb,
            &protection.name,
            "WriteError",
            EXCEPTION,
            &message(&protection.name, remove),
        )?;
        Ok(false)
    }

    /// `-Option Constant` is only for a variable that does not exist yet.
    pub(super) fn allow_constant(&mut self, verb: &str, name: &str) -> Result<bool, EngineError> {
        if !self.variables.is_local(strip_scope(name)) {
            return Ok(true);
        }
        let name = strip_scope(name);
        let text = format!(
            "Existing variable {name} cannot be made constant. Variables can be made constant only at creation time."
        );
        self.variable_error(
            "VariableCannotBeMadeConstant",
            verb,
            name,
            "WriteError",
            EXCEPTION,
            &text,
        )?;
        Ok(false)
    }
}

/// What `-Option` asks for: `None` or nothing, `ReadOnly`, or `Constant`.
pub(super) fn requested(named: &[(String, Value)]) -> Result<Option<bool>, RuntimeError> {
    let Some((_, value)) = named
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("Option"))
    else {
        return Ok(None);
    };
    match value.to_string().to_ascii_lowercase().as_str() {
        "none" => Ok(None),
        "readonly" => Ok(Some(false)),
        "constant" => Ok(Some(true)),
        _ => Err(RuntimeError::NotImplemented {
            feature: "this variable option",
        }),
    }
}
