//! The current location: what `Get-Location` returns and `$PWD` holds.

use rpsh_runtime::Value;

/// Upstream's `PathInfo` for the FileSystem provider. Its default view shows
/// the path alone.
pub(super) fn current() -> Value {
    let path =
        std::env::current_dir().map_or_else(|_| String::new(), |path| path.display().to_string());
    let text = |text: &str| Value::String(text.into());
    Value::object(vec![
        ("Drive".to_owned(), text("/")),
        (
            "Provider".to_owned(),
            text("Microsoft.PowerShell.Core\\FileSystem"),
        ),
        ("ProviderPath".to_owned(), text(&path)),
        ("Path".to_owned(), text(&path)),
        (
            "__TypeName".to_owned(),
            text("System.Management.Automation.PathInfo"),
        ),
        ("__Format".to_owned(), text("Table")),
        (
            "__TableProperty".to_owned(),
            Value::array(vec![text("Path")]),
        ),
    ])
}
