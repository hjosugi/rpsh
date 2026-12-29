//! Export-Alias and Import-Alias. Upstream: `ImportExportAliasCommands.cs`
//! (`Microsoft.PowerShell.Commands.Utility`).

use std::io::Write as _;
use std::path::Path;

use rpsh_runtime::{RuntimeError, Value};

use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, ScriptException, aliases, encoding,
    errors, function_drive, functions, ops,
};

fn export_binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "append" | "force" | "noclobber" | "nooverwrite" | "passthru" | "whatif" | "confirm" => {
            ArgumentBinding::Switch
        }
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn import_binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "force" | "passthru" | "whatif" | "confirm" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// A non-terminating error from `class` (`ExportAlias` or `ImportAlias`).
fn error(
    class: &str,
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let command = class.replace("Alias", "-Alias");
    let reason = exception_type.rsplit('.').next().unwrap_or(exception_type);
    let described = match &target {
        Value::Null => ":".to_owned(),
        target => format!("{target}:String"),
    };
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},Microsoft.PowerShell.Commands.{class}Command"),
        &format!("{category}: ({described}) [{command}], {reason}"),
        exception,
        message,
        target,
    )))
}

/// The path parameter, refusing the wildcard forms of `-Path`.
fn file_path(
    positional: &mut std::vec::IntoIter<Value>,
    named: &[(String, Value)],
) -> Result<String, EngineError> {
    let value = if let Some(value) = function_drive::option(named, &["LiteralPath", "PSPath", "LP"])
    {
        value.clone()
    } else {
        let value = function_drive::option(named, &["Path"])
            .cloned()
            .or_else(|| positional.next())
            .ok_or_else(|| refuse("an alias file command without a path"))?;
        if value.to_string().contains(['*', '?', '[']) {
            return Err(refuse("a wildcard alias file path"));
        }
        value
    };
    if value.sequence().is_some() || value.to_string().is_empty() {
        return Err(refuse("this alias file path"));
    }
    Ok(value.to_string())
}

fn full_path(path: &str) -> String {
    std::path::absolute(path)
        .map(|full| full.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned())
}

/// One `name,definition,description,options` line. Quotes toggle quoting and
/// are doubled to stand for themselves inside it.
fn fields(line: &str) -> Option<[String; 4]> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut()?.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(String::new()),
            ch => fields.last_mut()?.push(ch),
        }
    }
    if quoted {
        return None;
    }
    fields.try_into().ok()
}

impl Engine {
    pub(super) fn export_alias(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, export_binding)?;
        for (key, _) in &named {
            if ![
                "Path",
                "LiteralPath",
                "PSPath",
                "LP",
                "Name",
                "As",
                "Description",
                "Append",
                "Force",
                "NoClobber",
                "NoOverwrite",
                "PassThru",
                "ErrorAction",
            ]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(key))
            {
                return Err(refuse("this Export-Alias parameter"));
            }
        }
        let mut positional = positional.into_iter();
        let path = file_path(&mut positional, &named)?;
        let names = function_drive::option(&named, &["Name"])
            .cloned()
            .or_else(|| positional.next());
        let script = match function_drive::option(&named, &["As"]) {
            None => false,
            Some(value) if value.to_string().eq_ignore_ascii_case("csv") => false,
            Some(value) if value.to_string().eq_ignore_ascii_case("script") => true,
            Some(_) => return Err(refuse("this Export-Alias -As value")),
        };
        let append = function_drive::switch(&named, "Append");
        let no_clobber =
            function_drive::option(&named, &["NoClobber", "NoOverwrite"]).is_some_and(ops::is_true);

        let mut selected = Vec::new();
        let patterns = names.map_or_else(|| vec![Value::String("*".into())], super::flatten_value);
        for pattern in patterns {
            let name = pattern.to_string();
            let found = self
                .aliases
                .query(Vec::new(), &[("Name".into(), pattern)])?;
            if found.is_empty() && !name.contains(['*', '?', '[']) {
                let message = format!("Cannot find alias because alias '{name}' does not exist.");
                let missing = error(
                    "ExportAlias",
                    "AliasNotFound",
                    "ObjectNotFound",
                    "System.Management.Automation.ItemNotFoundException",
                    &message,
                    Value::String(name.into()),
                );
                self.cmdlet_result::<()>(Err(missing), &named)?;
            }
            selected.extend(found);
        }

        let existing = std::fs::metadata(&path).ok();
        if no_clobber && !append && existing.is_some() {
            let full = full_path(&path);
            let message = format!("The file '{full}' already exists.");
            let clobber = error(
                "ExportAlias",
                "NoClobber",
                "ResourceExists",
                "System.IO.IOException",
                &message,
                Value::String(full.into()),
            );
            return Err(clobber);
        }

        let mut text = format!(
            "# Alias File\n# Exported by : {}\n# Date/Time : {}\n# Computer : {}\n",
            std::env::var("USER").unwrap_or_default(),
            super::format_datetime_long(super::current_datetime_fields().into()),
            machine_name(),
        );
        if let Some(description) = function_drive::option(&named, &["Description"]) {
            let description = description.to_string();
            if !description.is_empty() {
                text.push_str("#\n");
                for line in description.split('\n') {
                    text.push_str("# ");
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
        for alias in &selected {
            let property = |name: &str| {
                super::member(alias, name)
                    .map(|value| value.to_string())
                    .unwrap_or_default()
            };
            let [name, definition, description, options] =
                ["Name", "Definition", "Description", "Options"].map(property);
            text.push_str(&if script {
                format!(
                    "set-alias -Name:\"{name}\" -Value:\"{definition}\" -Description:\"{description}\" -Option:\"{options}\"\n"
                )
            } else {
                format!("\"{name}\",\"{definition}\",\"{description}\",\"{options}\"\n")
            });
        }

        // Upstream writes UTF-16; an appended block has no second byte mark.
        let unicode = encoding::Encoding::property("unicode")
            .ok_or_else(|| refuse("the Unicode encoding"))?;
        let mut bytes = Vec::new();
        if !append || existing.as_ref().is_none_or(|file| file.len() == 0) {
            bytes.extend_from_slice(unicode.preamble());
        }
        unicode.encode(&text, &mut bytes);

        let mut restore = None;
        if function_drive::switch(&named, "Force")
            && let Some(file) = &existing
            && file.permissions().readonly()
        {
            let permissions = file.permissions();
            let mut writable = permissions.clone();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                writable.set_mode(permissions.mode() | 0o200);
            }
            #[cfg(not(unix))]
            writable.set_readonly(false);
            if std::fs::set_permissions(&path, writable).is_ok() {
                restore = Some(permissions);
            }
        }
        let written = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&path)
            .and_then(|mut file| file.write_all(&bytes));
        if let Some(permissions) = restore {
            let _ = std::fs::set_permissions(&path, permissions);
        }
        if let Err(failure) = written {
            let parent_missing = Path::new(&path)
                .parent()
                .is_some_and(|parent| !parent.as_os_str().is_empty() && !parent.is_dir());
            if failure.kind() != std::io::ErrorKind::NotFound || !parent_missing {
                return Err(refuse("Export-Alias cannot write this file"));
            }
            let message = format!("Could not find a part of the path '{}'.", full_path(&path));
            let open = error(
                "ExportAlias",
                "FileOpenFailure",
                "OpenError",
                "System.IO.DirectoryNotFoundException",
                &message,
                Value::Null,
            );
            return Err(open);
        }
        Ok(if function_drive::switch(&named, "PassThru") {
            selected
        } else {
            Vec::new()
        })
    }

    pub(super) fn import_alias(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, import_binding)?;
        for (key, _) in &named {
            if ![
                "Path",
                "LiteralPath",
                "PSPath",
                "LP",
                "Force",
                "PassThru",
                "ErrorAction",
            ]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(key))
            {
                return Err(refuse("this Import-Alias parameter"));
            }
        }
        let path = file_path(&mut positional.into_iter(), &named)?;
        let full = full_path(&path);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
                let message = format!("Cannot find path '{full}' because it does not exist.");
                let missing = error(
                    "ImportAlias",
                    "PathNotFound",
                    "ObjectNotFound",
                    "System.Management.Automation.ItemNotFoundException",
                    &message,
                    Value::String(full.into()),
                );
                return Err(missing);
            }
            Err(_) => return Err(refuse("Import-Alias cannot read this file")),
        };

        // A malformed line stops the import before any alias is defined; an
        // unknown option only skips its line.
        let mut entries = Vec::new();
        for (index, line) in encoding::decode_with_bom(&bytes).lines().enumerate() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let number = index + 1;
            let Some([name, definition, description, options]) = fields(line.trim_start()) else {
                let message = format!(
                    "Cannot import an alias. Line number {number} in the file '{full}' is not a properly-formatted, comma-separated values (CSV) line for aliases. Change the line to contain four values separated by commas. If the value text itself contains a comma, then the value must be contained in quotation marks."
                );
                let format = error(
                    "ImportAlias",
                    "ImportAliasFileFormatError",
                    "ReadError",
                    "System.FormatException",
                    &message,
                    Value::String(full.into()),
                );
                return Err(format);
            };
            let known = options.split(',').all(|option| {
                ["None", "ReadOnly", "Constant", "Private", "AllScope"]
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(option.trim()))
            });
            if !known {
                let message = format!(
                    "Cannot import the alias because line number {number} in the file '{full}' contains an option that is not recognized for aliases. Change the file to contain valid options."
                );
                let option = error(
                    "ImportAlias",
                    "ImportAliasOptionsError",
                    "ReadError",
                    "System.ArgumentException",
                    &message,
                    Value::String(full.as_str().into()),
                );
                self.cmdlet_result::<()>(Err(option), &named)?;
                continue;
            }
            if !options.trim().eq_ignore_ascii_case("none") {
                return Err(refuse("setting alias options"));
            }
            if name.is_empty() || definition.is_empty() {
                return Err(refuse("an alias file line without a name and value"));
            }
            entries.push((name, definition, description));
        }

        let force = function_drive::switch(&named, "Force");
        let pass_thru = function_drive::switch(&named, "PassThru");
        let mut outputs = Vec::new();
        for (name, definition, description) in entries {
            if let Some(alias) = self.aliases.get(&name) {
                if !force {
                    let message = format!(
                        "The alias is not allowed, because an alias with the name '{name}' already exists."
                    );
                    let exists = error(
                        "ImportAlias",
                        "AliasAlreadyExists",
                        "ResourceExists",
                        "System.Management.Automation.SessionStateException",
                        &message,
                        Value::String(name.into()),
                    );
                    self.cmdlet_result::<()>(Err(exists), &named)?;
                    continue;
                }
                if alias.options.all_scope() {
                    return Err(refuse("changing a protected alias"));
                }
            }
            let alias: aliases::Alias<'_> = self.aliases.set(name, definition, description);
            if pass_thru {
                outputs.push(alias.value());
            }
        }
        Ok(outputs)
    }
}

/// .NET's `Environment.MachineName`: the host name up to its first dot.
fn machine_name() -> String {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    name.trim().split('.').next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::fields;

    #[test]
    fn alias_file_lines_split_on_unquoted_commas() {
        let split = |line| fields(line).map(|parts| parts.join("|"));
        assert_eq!(split("a,b,,None").as_deref(), Some("a|b||None"));
        assert_eq!(
            split("\"a\",\"b\",\"x\"\"y, z\",\"None\"").as_deref(),
            Some("a|b|x\"y, z|None")
        );
        assert_eq!(split("a,b,"), None);
        assert_eq!(split("a,b,,None,more"), None);
        assert_eq!(split("a,b,\"open,None"), None);
    }
}
