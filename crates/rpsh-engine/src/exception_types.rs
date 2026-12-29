//! Which `catch [type]` clauses an exception reaches.

/// Each exception type rpsh reports or a script commonly names, and the type
/// it derives from.
const BASES: &[(&str, &str)] = &[
    ("System.SystemException", "System.Exception"),
    ("System.ApplicationException", "System.Exception"),
    ("System.AggregateException", "System.Exception"),
    ("System.ArithmeticException", "System.SystemException"),
    ("System.DivideByZeroException", "System.ArithmeticException"),
    ("System.OverflowException", "System.ArithmeticException"),
    ("System.ArgumentException", "System.SystemException"),
    ("System.ArgumentNullException", "System.ArgumentException"),
    (
        "System.ArgumentOutOfRangeException",
        "System.ArgumentException",
    ),
    ("System.FormatException", "System.SystemException"),
    ("System.InvalidCastException", "System.SystemException"),
    ("System.InvalidOperationException", "System.SystemException"),
    ("System.NotImplementedException", "System.SystemException"),
    ("System.NotSupportedException", "System.SystemException"),
    (
        "System.PlatformNotSupportedException",
        "System.NotSupportedException",
    ),
    ("System.NullReferenceException", "System.SystemException"),
    ("System.IndexOutOfRangeException", "System.SystemException"),
    (
        "System.UnauthorizedAccessException",
        "System.SystemException",
    ),
    ("System.TimeoutException", "System.SystemException"),
    ("System.IO.IOException", "System.SystemException"),
    (
        "System.IO.DirectoryNotFoundException",
        "System.IO.IOException",
    ),
    ("System.IO.FileNotFoundException", "System.IO.IOException"),
    ("System.IO.PathTooLongException", "System.IO.IOException"),
    (
        "System.Management.Automation.RuntimeException",
        "System.SystemException",
    ),
    (
        "System.Management.Automation.ActionPreferenceStopException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.CommandNotFoundException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.ParameterBindingException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.SessionStateException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.ItemNotFoundException",
        "System.Management.Automation.SessionStateException",
    ),
    (
        "System.Management.Automation.MethodException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.MethodInvocationException",
        "System.Management.Automation.MethodException",
    ),
    (
        "System.Management.Automation.MetadataException",
        "System.Management.Automation.RuntimeException",
    ),
    (
        "System.Management.Automation.ArgumentTransformationMetadataException",
        "System.Management.Automation.MetadataException",
    ),
    (
        "System.Management.Automation.ValidationMetadataException",
        "System.Management.Automation.MetadataException",
    ),
    (
        "System.Management.Automation.PSArgumentException",
        "System.ArgumentException",
    ),
    (
        "System.Management.Automation.PSArgumentNullException",
        "System.ArgumentNullException",
    ),
    (
        "System.Management.Automation.PSInvalidCastException",
        "System.InvalidCastException",
    ),
    (
        "System.Management.Automation.PSInvalidOperationException",
        "System.InvalidOperationException",
    ),
    (
        "System.Management.Automation.PSNotImplementedException",
        "System.NotImplementedException",
    ),
    (
        "System.Management.Automation.PSNotSupportedException",
        "System.NotSupportedException",
    ),
    (
        "Microsoft.PowerShell.Commands.WriteErrorException",
        "System.SystemException",
    ),
];

/// A type name is written in full or without its leading `System.`.
fn names(full: &str, written: &str) -> bool {
    written.eq_ignore_ascii_case(full)
        || full
            .strip_prefix("System.")
            .is_some_and(|short| written.eq_ignore_ascii_case(short))
}

/// Whether `catch [written]` takes an exception of type `actual`. `None` when
/// rpsh does not know enough about `actual` to say.
pub(super) fn catches(actual: &str, written: &str) -> Option<bool> {
    let mut current = actual;
    loop {
        if names(current, written) {
            return Some(true);
        }
        if current == "System.Exception" {
            return Some(false);
        }
        current = BASES.iter().find(|(name, _)| *name == current)?.1;
    }
}

/// The exception PowerShell would carry inside `actual`, where rpsh records
/// only the outer one.
pub(super) fn inner(actual: &str, id: &str, message: &str) -> Option<String> {
    let name = id.split(',').next().unwrap_or(id);
    match actual {
        "System.Management.Automation.RuntimeException"
            if message == "Attempted to divide by zero." =>
        {
            Some("System.DivideByZeroException".into())
        }
        "System.Management.Automation.RuntimeException" if name.starts_with("InvalidCast") => {
            Some("System.Management.Automation.PSInvalidCastException".into())
        }
        "System.Management.Automation.MethodInvocationException" => BASES
            .iter()
            .map(|(full, _)| *full)
            .find(|full| full.rsplit('.').next() == Some(name))
            .map(str::to_owned),
        _ => None,
    }
}
