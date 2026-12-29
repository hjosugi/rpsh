//! Checks that keep the file cmdlets from changing what pwsh would leave alone.
//! Their arms read only the parameters listed here, so anything else is refused
//! before the file system is touched. Upstream: `FileSystemProvider`.

use std::{
    fs::Metadata,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use rpsh_runtime::{RuntimeError, Value, ops};

use super::{
    ArgumentBinding, Engine, EngineError, expand_glob, flatten_value, fs_paths, function_drive,
};

pub(super) struct FileCommand {
    name: &'static str,
    class: &'static str,
    /// Positional parameters, in order.
    positions: &'static [&'static str],
    /// Other parameters the arm reads.
    named: &'static [&'static str],
    /// Parameters that take one value, never an array.
    single: &'static [&'static str],
    /// Whether the arm expands `*` and `?` in its path.
    globs: bool,
    refusal: &'static str,
}

macro_rules! file_command {
    (
        $constant:ident, $name:literal, $class:literal,
        $positions:expr, $named:expr, $single:expr, $globs:literal
    ) => {
        pub(super) const $constant: FileCommand = FileCommand {
            name: $name,
            class: concat!("Microsoft.PowerShell.Commands.", $class),
            positions: $positions,
            named: $named,
            single: $single,
            globs: $globs,
            refusal: concat!("this use of ", $name),
        };
    };
}

file_command!(
    REMOVE_ITEM,
    "Remove-Item",
    "RemoveItemCommand",
    &["Path"],
    &["LiteralPath", "Recurse", "Force"],
    &[],
    true
);
file_command!(
    RENAME_ITEM,
    "Rename-Item",
    "RenameItemCommand",
    &["Path", "NewName"],
    &["LiteralPath", "Force"],
    &["Path", "LiteralPath", "NewName"],
    false
);
file_command!(
    MOVE_ITEM,
    "Move-Item",
    "MoveItemCommand",
    &["Path", "Destination"],
    &["LiteralPath", "Force"],
    &["Destination"],
    true
);
file_command!(
    COPY_ITEM,
    "Copy-Item",
    "CopyItemCommand",
    &["Path", "Destination"],
    &["LiteralPath", "Recurse", "Force"],
    &["Destination"],
    true
);
file_command!(
    NEW_ITEM,
    "New-Item",
    "NewItemCommand",
    &["Path"],
    &[
        "LiteralPath",
        "Name",
        "ItemType",
        "Value",
        "Target",
        "Force"
    ],
    &["Path", "LiteralPath", "Name"],
    false
);
file_command!(
    SET_CONTENT,
    "Set-Content",
    "SetContentCommand",
    &["Path", "Value"],
    &[
        "LiteralPath",
        "NoNewline",
        "AsByteStream",
        "Force",
        "Encoding"
    ],
    &[],
    true
);
file_command!(
    ADD_CONTENT,
    "Add-Content",
    "AddContentCommand",
    &["Path", "Value"],
    &["LiteralPath", "NoNewline", "Force", "Encoding"],
    &[],
    true
);
file_command!(
    CLEAR_CONTENT,
    "Clear-Content",
    "ClearContentCommand",
    &["Path"],
    &["LiteralPath", "Force"],
    &[],
    true
);
file_command!(
    SET_ITEM,
    "Set-Item",
    "SetItemCommand",
    &["Path", "Value"],
    &["LiteralPath", "Force"],
    &[],
    false
);

file_command!(
    EXPORT_CSV,
    "Export-Csv",
    "ExportCsvCommand",
    &["Path"],
    &[
        "LiteralPath",
        "Delimiter",
        "NoHeader",
        "IncludeTypeInformation",
        "NoTypeInformation",
        "UseQuotes",
        "QuoteFields",
        "Append",
        "Force",
        "Encoding"
    ],
    &["Path", "LiteralPath"],
    false
);
file_command!(
    TEE_OBJECT,
    "Tee-Object",
    "TeeObjectCommand",
    &["FilePath"],
    &[
        "LiteralPath",
        "Variable",
        "InputObject",
        "Append",
        "Encoding"
    ],
    &["FilePath", "LiteralPath"],
    false
);

/// Binding for the two writers whose arms treat every parameter as named.
pub(super) fn writer_binding(name: &str) -> ArgumentBinding {
    if known(
        &[
            "NoHeader",
            "IncludeTypeInformation",
            "NoTypeInformation",
            "NoClobber",
        ],
        name,
    ) {
        ArgumentBinding::Switch
    } else {
        function_drive::binding(name)
    }
}

/// Switches that change nothing when they are given as `$false`.
const SWITCHES: &[&str] = &[
    "WhatIf",
    "Confirm",
    "Verbose",
    "Debug",
    "Force",
    "Recurse",
    "PassThru",
    "NoClobber",
];

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn known(names: &[&str], name: &str) -> bool {
    names.iter().any(|known| known.eq_ignore_ascii_case(name))
}

/// A drive whose paths the arms handle without the file system.
fn provider_drive(path: &str) -> bool {
    path.split_once(':')
        .is_some_and(|(drive, _)| known(&["env", "variable", "alias", "function"], drive))
}

/// Refuse a path that the arms would read differently from pwsh.
fn check_path(path: &str, literal: bool) -> Result<(), EngineError> {
    if path.is_empty() {
        return Err(refuse("an empty path to a file cmdlet"));
    }
    if provider_drive(path) {
        return Ok(());
    }
    let wild = |part: &str| part.contains(['*', '?']);
    if !literal && path.contains(['[', ']', '`']) {
        return Err(refuse("wildcard brackets in a path that is written to"));
    }
    if literal && wild(path) {
        return Err(refuse("a literal path with wildcard characters"));
    }
    if Path::new(path)
        .parent()
        .is_some_and(|parent| wild(&parent.to_string_lossy()))
    {
        return Err(refuse("a wildcard above the last path segment"));
    }
    if cfg!(windows) {
        return Ok(());
    }
    if path.contains('\\') || path.starts_with('~') {
        return Err(refuse("a backslash or ~ in a path that is written to"));
    }
    if path
        .split('/')
        .next()
        .is_some_and(|part| part.contains(':'))
    {
        return Err(refuse("a drive path that is written to"));
    }
    Ok(())
}

/// Wildcard matches, without the hidden items pwsh skips unless -Force is set.
pub(super) fn matches(pattern: &str, force: bool) -> Vec<String> {
    expand_glob(pattern)
        .into_iter()
        .filter(|path| force || !hidden(Path::new(path)))
        .collect()
}

fn hidden(path: &Path) -> bool {
    !cfg!(windows)
        && path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

fn protected(path: &Path, metadata: &Metadata) -> bool {
    hidden(path) || (!metadata.is_symlink() && metadata.permissions().readonly())
}

/// Whether anything below `directory` needs -Force to be removed.
fn has_protected(directory: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        let metadata = path.symlink_metadata()?;
        if protected(&path, &metadata) || metadata.is_dir() && has_protected(&path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(unix)]
fn same_file(first: &Metadata, second: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    first.dev() == second.dev() && first.ino() == second.ino()
}

#[cfg(not(unix))]
fn same_file(_: &Metadata, _: &Metadata) -> bool {
    false
}

/// The real location of a path that may not exist yet.
fn real_path(path: &Path) -> Option<PathBuf> {
    let full = PathBuf::from(fs_paths::full_path(path.to_str()?));
    let mut missing = Vec::new();
    let mut existing = full.as_path();
    loop {
        if let Ok(real) = existing.canonicalize() {
            return Some(
                missing
                    .iter()
                    .rev()
                    .fold(real, |path, name| path.join(name)),
            );
        }
        missing.push(existing.file_name()?.to_owned());
        existing = existing.parent()?;
    }
}

fn switch_on(named: &[(String, Value)], name: &str) -> bool {
    function_drive::switch(named, name)
}

impl Engine {
    /// Check the evaluated arguments of an arm before it does anything.
    pub(super) fn check_file_command(
        &self,
        command: &FileCommand,
        positional: &[Value],
        named: &mut [(String, Value)],
    ) -> Result<(), EngineError> {
        for (name, _) in named.iter_mut() {
            if name.eq_ignore_ascii_case("ea") {
                *name = "ErrorAction".to_owned();
            } else if command.name == "New-Item" && name.eq_ignore_ascii_case("type") {
                *name = "ItemType".to_owned();
            }
        }
        let path_named = function_drive::option(named, &["Path", "FilePath", "LiteralPath"]);
        let paths: Vec<String> = path_named
            .or_else(|| positional.first())
            .map(|value| flatten_value(value.clone()))
            .unwrap_or_default()
            .iter()
            .map(ToString::to_string)
            .collect();
        // The Function drive code checks its own parameters.
        if !paths.is_empty()
            && paths
                .iter()
                .all(|path| function_drive::name(path).is_some())
        {
            return Ok(());
        }
        let preference = |name: &str| self.variables.get(name);
        if preference("WhatIfPreference").is_some_and(|value| ops::is_true(&value))
            || preference("ConfirmPreference").is_some_and(|value| {
                let value = value.to_string();
                value.eq_ignore_ascii_case("Low") || value.eq_ignore_ascii_case("Medium")
            })
        {
            return Err(refuse("$WhatIfPreference and $ConfirmPreference here"));
        }
        for (name, value) in named.iter() {
            let read = name.eq_ignore_ascii_case("ErrorAction")
                || known(command.positions, name)
                || known(command.named, name)
                || known(SWITCHES, name) && !ops::is_true(value);
            if !read
                || known(command.single, name) && value.sequence().is_some()
                || name.eq_ignore_ascii_case("Encoding")
                    && command.name != "Tee-Object"
                    && !known(&["utf8", "utf8NoBOM", "default"], &value.to_string())
            {
                return Err(refuse(command.refusal));
            }
        }
        let open = command.positions.iter().copied().filter(|position| {
            function_drive::option(named, &[position]).is_none()
                && !(matches!(*position, "Path" | "FilePath") && path_named.is_some())
        });
        let assigned: Vec<(&str, &Value)> = open.zip(positional).collect();
        if assigned.len() < positional.len()
            || assigned.iter().any(|(position, value)| {
                known(command.single, position) && value.sequence().is_some()
            })
        {
            return Err(refuse(command.refusal));
        }
        let literal = function_drive::option(named, &["LiteralPath"]).is_some();
        for path in &paths {
            check_path(path, literal)?;
            if !command.globs && path.contains(['*', '?']) && !provider_drive(path) {
                return Err(refuse(command.refusal));
            }
        }
        for name in ["Destination", "NewName", "Name"] {
            let value = function_drive::option(named, &[name]).or_else(|| {
                assigned
                    .iter()
                    .find(|(position, _)| *position == name)
                    .map(|(_, value)| *value)
            });
            if let Some(path) = value.map(ToString::to_string) {
                check_path(&path, true)?;
                if name == "NewName" && path.contains('/') {
                    return Err(refuse("Rename-Item to a name with a directory"));
                }
            }
        }
        Ok(())
    }

    /// Report one of pwsh's own errors and carry on with the next item.
    fn file_error(
        &mut self,
        command: &FileCommand,
        (id, category, exception): (&str, &str, &str),
        message: &str,
        target: Value,
        named: &[(String, Value)],
    ) -> Result<bool, EngineError> {
        let error = fs_paths::cmdlet_error(
            (command.name, command.class),
            id,
            category,
            exception,
            message,
            target,
        );
        self.cmdlet_result::<()>(Err(error), named)?;
        Ok(false)
    }

    /// The item Remove-Item may delete for `path`, or `None` to leave it.
    pub(super) fn may_remove(
        &mut self,
        path: &str,
        named: &[(String, Value)],
    ) -> Result<Option<PathBuf>, EngineError> {
        let mut full = fs_paths::full_path(path);
        // A trailing separator would follow a link to a directory.
        while full.len() > 1 && full.ends_with('/') {
            full.pop();
        }
        let target = Value::String(full.as_str().into());
        let item = Path::new(&full);
        let metadata = match item.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return self
                    .file_error(
                        &REMOVE_ITEM,
                        (
                            "PathNotFound",
                            "ObjectNotFound",
                            "System.Management.Automation.ItemNotFoundException",
                        ),
                        &format!("Cannot find path '{full}' because it does not exist."),
                        target,
                        named,
                    )
                    .map(|_| None);
            }
            Err(_) => return Err(refuse("Remove-Item cannot inspect this item")),
        };
        if !metadata.is_symlink()
            && let (Some(real), Ok(current)) = (real_path(item), std::env::current_dir())
            && current.starts_with(&real)
        {
            return self
                .file_error(
                    &REMOVE_ITEM,
                    (
                        "InvalidOperation",
                        "InvalidOperation",
                        "System.Management.Automation.PSInvalidOperationException",
                    ),
                    &format!("Cannot remove the item at '{full}' because it is in use."),
                    Value::Null,
                    named,
                )
                .map(|_| None);
        }
        let force = switch_on(named, "Force");
        if !force && protected(item, &metadata) {
            return self
                    .file_error(
                &REMOVE_ITEM,
                (
                    "RemoveFileSystemItemUnAuthorizedAccess",
                    "PermissionDenied",
                    "System.IO.IOException",
                ),
                "You do not have sufficient access rights to perform this operation or the item is hidden, system, or read only.",
                target,
                named,
            )
            .map(|_| None);
        }
        if !metadata.is_dir() {
            return Ok(Some(full.into()));
        }
        let empty = std::fs::read_dir(item)
            .map_err(|_| refuse("Remove-Item cannot read this directory"))?
            .next()
            .is_none();
        if empty {
            return Ok(Some(full.into()));
        }
        if !switch_on(named, "Recurse") {
            if !self.non_interactive {
                return Err(refuse("the Remove-Item confirmation prompt"));
            }
            return self
                    .file_error(
                &REMOVE_ITEM,
                (
                    "InvalidOperation",
                    "InvalidOperation",
                    "System.Management.Automation.PSInvalidOperationException",
                ),
                "PowerShell is in NonInteractive mode. Read and Prompt functionality is not available.",
                Value::Null,
                named,
            )
            .map(|_| None);
        }
        if !force && !matches!(has_protected(item), Ok(false)) {
            return Err(refuse(
                "Remove-Item over hidden or read-only items without -Force",
            ));
        }
        Ok(Some(full.into()))
    }

    /// Whether Move-Item or Rename-Item may put `source` at `target`.
    pub(super) fn may_place(
        &mut self,
        command: &FileCommand,
        source: &str,
        target: &Path,
        named: &[(String, Value)],
    ) -> Result<bool, EngineError> {
        let (Ok(from), Ok(to)) = (
            Path::new(source).symlink_metadata(),
            target.symlink_metadata(),
        ) else {
            return Ok(true);
        };
        let source = fs_paths::full_path(source);
        let target = fs_paths::full_path(&target.to_string_lossy());
        if same_file(&from, &to) {
            return if source == target {
                Err(refuse("moving an item onto itself"))
            } else {
                Ok(true)
            };
        }
        // The file system rejects the other combinations with a directory.
        let replace = command.name == "Move-Item" && switch_on(named, "Force");
        if from.is_dir() || to.is_dir() || replace {
            return Ok(true);
        }
        let id = if command.name == "Move-Item" {
            "MoveFileInfoItemIOError"
        } else {
            "RenameItemIOError"
        };
        self.file_error(
            command,
            (id, "WriteError", "System.IO.IOException"),
            &format!("The file '{target}' already exists."),
            Value::String(source.into()),
            named,
        )
    }

    /// Whether Copy-Item may write `source` to `target`.
    pub(super) fn may_copy(
        &mut self,
        source: &str,
        target: &str,
        named: &[(String, Value)],
    ) -> Result<bool, EngineError> {
        let (from, to) = (Path::new(source), Path::new(target));
        if let (Ok(first), Ok(second)) = (from.metadata(), to.metadata())
            && same_file(&first, &second)
        {
            let source = fs_paths::full_path(source);
            return self.file_error(
                &COPY_ITEM,
                ("CopyError", "WriteError", "System.IO.IOException"),
                &format!("Cannot overwrite the item {source} with itself."),
                Value::String(source.as_str().into()),
                named,
            );
        }
        if from.is_dir()
            && let (Some(from), Some(to)) = (real_path(from), real_path(to))
            && to.starts_with(&from)
        {
            return Err(refuse("copying a directory into itself"));
        }
        Ok(true)
    }

    /// Whether New-Item may create a file or directory at `path`.
    pub(super) fn may_create(
        &mut self,
        path: &str,
        directory: bool,
        named: &[(String, Value)],
    ) -> Result<bool, EngineError> {
        let Ok(metadata) = Path::new(path).symlink_metadata() else {
            return Ok(true);
        };
        let full = fs_paths::full_path(path);
        let target = Value::String(full.as_str().into());
        if switch_on(named, "Force") {
            return if metadata.is_symlink() {
                Err(refuse("New-Item -Force over a symbolic link"))
            } else {
                Ok(true)
            };
        }
        if directory && metadata.is_dir() {
            return self.file_error(
                &NEW_ITEM,
                ("DirectoryExist", "ResourceExists", "System.IO.IOException"),
                &format!("An item with the specified name {full} already exists."),
                target,
                named,
            );
        }
        if !directory && !metadata.is_dir() {
            return self.file_error(
                &NEW_ITEM,
                ("NewItemIOError", "WriteError", "System.IO.IOException"),
                &format!("The file '{full}' already exists."),
                target,
                named,
            );
        }
        Ok(true)
    }
}
