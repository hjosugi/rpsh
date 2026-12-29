//! New-, Remove-, Clear-, Copy-, Move- and Rename-ItemProperty. No provider on
//! Linux has dynamic item properties, so these report which interface is
//! missing; Clear-ItemProperty can still reset the file system Attributes.
//! Upstream: `ItemPropertyCmdletProviderIntrinsics`.

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException,
    cmdlet_params::{Bound, Param},
    convert_path::mandatory_strings,
    environment, errors, fs_paths,
};

const DYNAMIC: &str = "Cannot use interface. The IDynamicPropertyCmdletProvider interface is not implemented by this provider.";
const PROPERTY: &str = "Cannot use interface. The IPropertyCmdletProvider interface is not supported by this provider.";
const ONLY_ATTRIBUTES: &str = "The property cannot be cleared because the property is not supported. Only the Attributes property can be cleared.";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    New,
    Remove,
    Clear,
    Copy,
    Move,
    Rename,
}

const fn path(position: u8) -> Param {
    Param::value("Path", Some(position))
}

const LITERAL: Param = Param::value("LiteralPath", None).alias(&["PSPath", "LP"]);
const FORCE: Param = Param::switch("Force");
const PASSTHRU: Param = Param::switch("PassThru");
const FILTER: Param = Param::unsupported("Filter");
const INCLUDE: Param = Param::unsupported("Include");
const EXCLUDE: Param = Param::unsupported("Exclude");
const CREDENTIAL: Param = Param::unsupported("Credential");
const WHATIF: Param = Param::unsupported_switch("WhatIf").alias(&["wi"]);
const CONFIRM: Param = Param::unsupported_switch("Confirm").alias(&["cf"]);

const NEW: &[Param] = &[
    path(0),
    LITERAL,
    Param::value("Name", Some(1)).alias(&["PSProperty"]),
    Param::value("PropertyType", None).alias(&["Type"]),
    Param::value("Value", None),
    FORCE,
    FILTER,
    INCLUDE,
    EXCLUDE,
    CREDENTIAL,
    WHATIF,
    CONFIRM,
];
const REMOVE: &[Param] = &[
    path(0),
    LITERAL,
    Param::value("Name", Some(1)).alias(&["PSProperty"]),
    FORCE,
    FILTER,
    INCLUDE,
    EXCLUDE,
    CREDENTIAL,
    WHATIF,
    CONFIRM,
];
const CLEAR: &[Param] = &[
    path(0),
    LITERAL,
    Param::value("Name", Some(1)),
    Param::unsupported_switch("PassThru"),
    FORCE,
    FILTER,
    INCLUDE,
    EXCLUDE,
    CREDENTIAL,
    WHATIF,
    CONFIRM,
];
/// Copy-ItemProperty and Move-ItemProperty.
const TRANSFER: &[Param] = &[
    path(0),
    LITERAL,
    Param::value("Destination", Some(1)),
    Param::value("Name", Some(2)).alias(&["PSProperty"]),
    PASSTHRU,
    FORCE,
    FILTER,
    INCLUDE,
    EXCLUDE,
    CREDENTIAL,
    WHATIF,
    CONFIRM,
];
const RENAME: &[Param] = &[
    path(0),
    LITERAL,
    Param::value("Name", Some(1)).alias(&["PSProperty"]),
    Param::value("NewName", Some(2)),
    PASSTHRU,
    FORCE,
    FILTER,
    INCLUDE,
    EXCLUDE,
    CREDENTIAL,
    WHATIF,
    CONFIRM,
];

impl Change {
    fn command(self) -> (&'static str, &'static str) {
        match self {
            Self::New => (
                "New-ItemProperty",
                "Microsoft.PowerShell.Commands.NewItemPropertyCommand",
            ),
            Self::Remove => (
                "Remove-ItemProperty",
                "Microsoft.PowerShell.Commands.RemoveItemPropertyCommand",
            ),
            Self::Clear => (
                "Clear-ItemProperty",
                "Microsoft.PowerShell.Commands.ClearItemPropertyCommand",
            ),
            Self::Copy => (
                "Copy-ItemProperty",
                "Microsoft.PowerShell.Commands.CopyItemPropertyCommand",
            ),
            Self::Move => (
                "Move-ItemProperty",
                "Microsoft.PowerShell.Commands.MoveItemPropertyCommand",
            ),
            Self::Rename => (
                "Rename-ItemProperty",
                "Microsoft.PowerShell.Commands.RenameItemPropertyCommand",
            ),
        }
    }

    fn parameters(self) -> &'static [Param] {
        match self {
            Self::New => NEW,
            Self::Remove => REMOVE,
            Self::Clear => CLEAR,
            Self::Copy | Self::Move => TRANSFER,
            Self::Rename => RENAME,
        }
    }

    fn required(self) -> &'static [&'static str] {
        match self {
            Self::New | Self::Remove | Self::Clear => &["Name"],
            Self::Copy | Self::Move => &["Destination", "Name"],
            Self::Rename => &["Name", "NewName"],
        }
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn argument_error(command: (&str, &str)) -> EngineError {
    let (cmdlet, class) = command;
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.Management.Automation.PSArgumentException".into()),
        ),
        ("Message".into(), Value::String(ONLY_ATTRIBUTES.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("Argument,{class}"),
        &format!("InvalidArgument: (:) [{cmdlet}], PSArgumentException"),
        exception,
        ONLY_ATTRIBUTES,
        Value::Null,
    )))
}

fn not_supported(command: (&str, &str), message: &str) -> EngineError {
    let (cmdlet, class) = command;
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.Management.Automation.PSNotSupportedException".into()),
        ),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("NotSupported,{class}"),
        &format!("NotImplemented: (:) [{cmdlet}], PSNotSupportedException"),
        exception,
        message,
        Value::Null,
    )))
}

/// FileInfo.Attributes = Normal: give the owner back the write bit of a
/// read-only item. Only the owner may chmod, so an item that someone else
/// owns is refused instead of looking as if it had been cleared.
fn clear_attributes(path: &str) -> Result<(), EngineError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let refused = || refuse("clearing the attributes of this item");
        let metadata = std::fs::symlink_metadata(path).map_err(|_| refused())?;
        if metadata.file_type().is_symlink() {
            return Err(refused());
        }
        let mut permissions = metadata.permissions();
        permissions.set_mode(permissions.mode() | 0o200);
        std::fs::set_permissions(path, permissions).map_err(|_| refused())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(refuse("clearing item attributes on this platform"))
    }
}

/// An item a provider path names: on the file system, or in a drive that has
/// no item properties at all.
enum Item {
    File(String),
    Provider,
}

impl Engine {
    fn property_items(
        &mut self,
        command: (&str, &str),
        input: &str,
        literal: bool,
        force: bool,
    ) -> Result<Vec<Item>, EngineError> {
        let drive = input
            .split_once(':')
            .filter(|(drive, rest)| !rest.starts_with(':') && !drive.contains(['/', '\\']));
        if let Some((drive, rest)) = drive {
            let name = rest.trim_start_matches(['/', '\\']);
            let provider = ["Alias", "Env", "Function", "Variable"]
                .into_iter()
                .find(|known| drive.eq_ignore_ascii_case(known));
            if let Some(provider) = provider {
                if fs_paths::has_wildcard(name) && !literal {
                    return Err(refuse("a wildcard over this provider"));
                }
                let found = name.is_empty()
                    || match provider {
                        "Env" => environment::get(&self.variables, name).is_some(),
                        "Variable" => self.variables.get(name).is_some(),
                        "Function" => self.functions.contains_key(&name.to_ascii_lowercase()),
                        _ => self.resolve_alias(name)?.is_some(),
                    };
                return if found {
                    Ok(vec![Item::Provider])
                } else if provider == "Env" {
                    let full = if literal {
                        input.to_owned()
                    } else {
                        format!("Env:/{name}")
                    };
                    Err(fs_paths::path_not_found(command, &full))
                } else {
                    // rpsh does not define every built-in item of these.
                    Err(refuse("a missing item of this provider"))
                };
            }
        }
        Ok(fs_paths::resolve(command, input, literal, force)?
            .into_iter()
            .map(Item::File)
            .collect())
    }

    pub(super) fn change_item_property(
        &mut self,
        change: Change,
        arguments: &PreparedArguments<'_>,
        has_upstream: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let command = change.command();
        let bound: Bound = self.bind_cmdlet(arguments, change.parameters())?;
        if has_upstream {
            return Err(refuse("pipeline input to this item property cmdlet"));
        }
        // Remove- and Move-ItemProperty report once for every name.
        let mut names = vec![Value::Null];
        for name in change.required() {
            let Some(value) = bound.value(name) else {
                return Err(refuse("this cmdlet without a mandatory parameter"));
            };
            let values = mandatory_strings(command, name, value)?;
            let many = *name == "Name" && matches!(change, Change::Remove | Change::Move);
            if many {
                names = values;
            } else if values.len() > 1 {
                return Err(refuse("an array for a single string parameter"));
            }
        }
        let (paths, literal) = match (bound.value("Path"), bound.value("LiteralPath")) {
            (Some(path), None) => (mandatory_strings(command, "Path", path)?, false),
            (None, Some(path)) => (mandatory_strings(command, "LiteralPath", path)?, true),
            _ => return Err(refuse("this cmdlet without exactly one path source")),
        };
        let force = bound.switch("Force");
        for path in paths {
            let (path, from_object) = fs_paths::path_text(&path)?;
            let items = self.property_items(command, &path, literal || from_object, force);
            let Some(items) = self.cmdlet_result(items, &bound.named)? else {
                continue;
            };
            // Clearing acts on every match. A missing interface is reported
            // once for the path, however many items it matched.
            let reported = if change == Change::Clear {
                items.len()
            } else {
                items.len().min(1)
            };
            for item in &items[..reported] {
                for _ in &names {
                    self.change_one_property(change, &bound, item, force)?;
                }
            }
        }
        Ok(Vec::new())
    }

    fn change_one_property(
        &mut self,
        change: Change,
        bound: &Bound,
        item: &Item,
        force: bool,
    ) -> Result<(), EngineError> {
        let command = change.command();
        if let Some(destination) = bound.value("Destination") {
            let (destination, _) = fs_paths::path_text(destination)?;
            let found = self.property_items(command, &destination, false, force);
            match self.cmdlet_result(found, &bound.named)? {
                Some(found) if found.len() == 1 => {}
                Some(_) => return Err(refuse("this item property destination")),
                None => return Ok(()),
            }
        }
        let result = match (change, item) {
            (Change::Clear, Item::File(file)) => {
                let name = bound.value("Name").map(ToString::to_string);
                if !name.is_some_and(|name| name.eq_ignore_ascii_case("Attributes")) {
                    return Err(argument_error(command));
                }
                clear_attributes(file)?;
                Ok(())
            }
            (Change::Clear, Item::Provider) => Err(not_supported(command, PROPERTY)),
            _ => Err(not_supported(command, DYNAMIC)),
        };
        self.cmdlet_result(result, &bound.named)?;
        Ok(())
    }
}
