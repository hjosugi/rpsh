//! Get-ItemPropertyValue over file system items. Upstream:
//! `GetPropertyValueCommand` (`Microsoft.PowerShell.Commands.Management`).

use rpsh_runtime::{RuntimeError, Value};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, errors, expand_glob, expand_home,
    flatten_value, item_value, visible_entries,
};

/// FileSystemInfo properties. One that the item object lacks is refused rather
/// than reported as missing.
const FILE_SYSTEM_PROPERTIES: &[&str] = &[
    "Attributes",
    "BaseName",
    "CreationTime",
    "CreationTimeUtc",
    "Directory",
    "DirectoryName",
    "Exists",
    "Extension",
    "FullName",
    "IsReadOnly",
    "LastAccessTime",
    "LastAccessTimeUtc",
    "LastWriteTime",
    "LastWriteTimeUtc",
    "Length",
    "LinkTarget",
    "LinkType",
    "Mode",
    "ModeWithoutHardLink",
    "Name",
    "Parent",
    "ResolvedTarget",
    "Root",
    "Target",
    "UnixFileMode",
    "UnixMode",
    "VersionInfo",
];

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

impl Engine {
    pub(super) fn get_item_property_value(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let mut positional = positional.into_iter();
        let (mut path, mut name) = (None, None);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" | "literalpath" | "pspath" | "lp" => path = Some(value.clone()),
                "name" | "psproperty" => name = Some(value.clone()),
                "erroraction" => {}
                _ => return Err(refuse("this Get-ItemPropertyValue parameter")),
            }
        }
        let literal = named.iter().any(|(key, _)| {
            ["literalpath", "pspath", "lp"]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name))
        });
        let (Some(path), Some(name)) = (
            path.or_else(|| positional.next()),
            name.or_else(|| positional.next()),
        ) else {
            return Err(refuse("Get-ItemPropertyValue without a path and name"));
        };
        let names = flatten_value(name);
        let mut outputs = Vec::new();
        for path in flatten_value(path) {
            let path = expand_home(&path.to_string());
            if path.contains(':') {
                return Err(refuse("Get-ItemPropertyValue for this provider"));
            }
            let matched = if !literal && path.contains(['*', '?', '[']) {
                expand_glob(&path)
            } else {
                vec![path]
            };
            for path in matched {
                if !std::path::Path::new(&path).exists() {
                    let full = std::path::absolute(&path)
                        .map(|full| full.to_string_lossy().into_owned())
                        .unwrap_or(path);
                    let message = format!("Cannot find path '{full}' because it does not exist.");
                    let exception = Value::object(vec![
                        (
                            "__TypeName".into(),
                            Value::String(
                                "System.Management.Automation.ItemNotFoundException".into(),
                            ),
                        ),
                        ("Message".into(), Value::String(message.as_str().into())),
                        ("InnerException".into(), Value::Null),
                    ]);
                    let missing = EngineError::Script(ScriptException::new(
                        errors::record_with_exception(
                            "PathNotFound,Microsoft.PowerShell.Commands.GetItemPropertyValueCommand",
                            &format!(
                                "ObjectNotFound: ({full}:String) [Get-ItemPropertyValue], ItemNotFoundException"
                            ),
                            exception,
                            &message,
                            Value::String(full.into()),
                        ),
                    ));
                    self.cmdlet_result::<()>(Err(missing), &named)?;
                    continue;
                }
                let Value::Object(entries) = item_value(&path) else {
                    return Err(refuse("Get-ItemPropertyValue for this item"));
                };
                let entries = entries.entries();
                let properties = visible_entries(&entries);
                let mut values = Vec::new();
                for name in &names {
                    let name = name.to_string();
                    let found = properties
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(&name));
                    if let Some((_, value)) = found {
                        values.push((*value).clone());
                        continue;
                    }
                    if name.contains(['*', '?', '['])
                        || FILE_SYSTEM_PROPERTIES
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(&name))
                    {
                        return Err(refuse("Get-ItemPropertyValue for this property"));
                    }
                    return Err(RuntimeError::Script {
                        id: "System.IO.IOException,Microsoft.PowerShell.Commands.GetItemPropertyValueCommand",
                        category: "NotSpecified: (:) [Get-ItemPropertyValue], IOException".into(),
                        exception_type: "System.IO.IOException",
                        message: format!("The property {name} does not exist or was not found."),
                    }
                    .into());
                }
                outputs.extend(values);
            }
        }
        Ok(outputs)
    }
}
