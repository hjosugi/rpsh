//! New-ModuleManifest, Test-ModuleManifest and the manifest reading that
//! Import-Module shares with them. Upstream: `NewModuleManifestCommand`,
//! `TestModuleManifestCommand` and `ModuleCmdletBase.LoadModuleManifest`.

use std::path::{Path, PathBuf};

use rpsh_runtime::{RuntimeError, Value, ops};
use rpsh_syntax::{ExprKind, Statement, parse};

use super::data_file::{Data, classify};
use super::script_module::{Exports, Meta, description, matching};
use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, ScriptException, encoding, errors,
    expand_glob, expand_home, flatten_value, functions, localized_data::full_path,
};

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The passwd entry's name, as `Environment.UserName` reports it.
pub(super) fn user_name() -> Option<String> {
    let Ok(status) = std::fs::read_to_string("/proc/self/status") else {
        // macOS has no /proc, and its accounts are not all in /etc/passwd.
        let output = std::process::Command::new("/usr/bin/id")
            .arg("-un")
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        let name = String::from_utf8(output.stdout).ok()?;
        return Some(name.trim_end().to_owned()).filter(|name| !name.is_empty());
    };
    let uid = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .nth(1)?
        .to_owned();
    std::fs::read_to_string("/etc/passwd")
        .ok()?
        .lines()
        .find_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            (fields.nth(1)? == uid).then(|| name.to_owned())
        })
}

/// `CodeGeneration.EscapeSingleQuotedStringContent` between quotes.
pub(super) fn quoted(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        quoted.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

fn list(items: &[String]) -> String {
    items
        .iter()
        .map(|item| quoted(item))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The array form module specifications use, one entry per line.
fn specifications(items: &[String]) -> String {
    format!("@({})", items.join(&format!(", \n{}", " ".repeat(15))))
}

fn version(text: &str) -> Option<String> {
    let parts = text
        .split('.')
        .map(|part| part.parse::<i32>().ok().filter(|n| *n >= 0))
        .collect::<Option<Vec<_>>>()?;
    (2..=4).contains(&parts.len()).then(|| {
        parts
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(".")
    })
}

pub(super) fn guid(text: &str) -> Option<String> {
    let valid = text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    valid.then(|| text.to_ascii_lowercase())
}

/// Only URIs that `System.Uri` would print as written.
fn canonical_uri(text: &str) -> Option<String> {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host_ok = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b));
    let path_ok = path.split('/').all(|part| part != "." && part != "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_.-~".contains(&b));
    (host_ok && path_ok).then(|| text.to_owned())
}

/// Every setting the template shows, in no particular order.
#[derive(Default)]
struct Settings {
    values: Vec<(&'static str, String)>,
}

impl Settings {
    fn set(&mut self, key: &'static str, rendered: String) {
        self.values.retain(|(known, _)| *known != key);
        self.values.push((key, rendered));
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(known, _)| *known == key)
            .map(|(_, value)| value.as_str())
    }

    /// `Key = value`, or the commented placeholder.
    fn line(&self, key: &str, placeholder: &str) -> String {
        match self.get(key) {
            Some(value) => format!("{key} = {value}"),
            None => format!("# {key} = {placeholder}"),
        }
    }
}

const BEFORE_PRIVATE_DATA: &[(&str, &str, &str)] = &[
    (
        "Script module or binary module file associated with this manifest.",
        "RootModule",
        "''",
    ),
    ("Version number of this module.", "ModuleVersion", "''"),
    ("Supported PSEditions", "CompatiblePSEditions", "@()"),
    ("ID used to uniquely identify this module", "GUID", "''"),
    ("Author of this module", "Author", "''"),
    ("Company or vendor of this module", "CompanyName", "''"),
    ("Copyright statement for this module", "Copyright", "''"),
    (
        "Description of the functionality provided by this module",
        "Description",
        "''",
    ),
    (
        "Minimum version of the PowerShell engine required by this module",
        "PowerShellVersion",
        "''",
    ),
    (
        "Name of the PowerShell host required by this module",
        "PowerShellHostName",
        "''",
    ),
    (
        "Minimum version of the PowerShell host required by this module",
        "PowerShellHostVersion",
        "''",
    ),
    (
        "Minimum version of Microsoft .NET Framework required by this module. This prerequisite is valid for the PowerShell Desktop edition only.",
        "DotNetFrameworkVersion",
        "''",
    ),
    (
        "Minimum version of the common language runtime (CLR) required by this module. This prerequisite is valid for the PowerShell Desktop edition only.",
        "ClrVersion",
        "''",
    ),
    (
        "Processor architecture (None, X86, Amd64) required by this module",
        "ProcessorArchitecture",
        "''",
    ),
    (
        "Modules that must be imported into the global environment prior to importing this module",
        "RequiredModules",
        "@()",
    ),
    (
        "Assemblies that must be loaded prior to importing this module",
        "RequiredAssemblies",
        "@()",
    ),
    (
        "Script files (.ps1) that are run in the caller's environment prior to importing this module.",
        "ScriptsToProcess",
        "@()",
    ),
    (
        "Type files (.ps1xml) to be loaded when importing this module",
        "TypesToProcess",
        "@()",
    ),
    (
        "Format files (.ps1xml) to be loaded when importing this module",
        "FormatsToProcess",
        "@()",
    ),
    (
        "Modules to import as nested modules of the module specified in RootModule/ModuleToProcess",
        "NestedModules",
        "@()",
    ),
    (
        "Functions to export from this module, for best performance, do not use wildcards and do not delete the entry, use an empty array if there are no functions to export.",
        "FunctionsToExport",
        "@()",
    ),
    (
        "Cmdlets to export from this module, for best performance, do not use wildcards and do not delete the entry, use an empty array if there are no cmdlets to export.",
        "CmdletsToExport",
        "@()",
    ),
    (
        "Variables to export from this module",
        "VariablesToExport",
        "@()",
    ),
    (
        "Aliases to export from this module, for best performance, do not use wildcards and do not delete the entry, use an empty array if there are no aliases to export.",
        "AliasesToExport",
        "@()",
    ),
    (
        "DSC resources to export from this module",
        "DscResourcesToExport",
        "@()",
    ),
    (
        "List of all modules packaged with this module",
        "ModuleList",
        "@()",
    ),
    (
        "List of all files packaged with this module",
        "FileList",
        "@()",
    ),
];

const PS_DATA: &[(&str, &str, &str)] = &[
    (
        "Tags applied to this module. These help with module discovery in online galleries.",
        "Tags",
        "@()",
    ),
    ("A URL to the license for this module.", "LicenseUri", "''"),
    (
        "A URL to the main website for this project.",
        "ProjectUri",
        "''",
    ),
    (
        "A URL to an icon representing this module.",
        "IconUri",
        "''",
    ),
    ("ReleaseNotes of this module", "ReleaseNotes", "''"),
    ("Prerelease string of this module", "Prerelease", "''"),
    (
        "Flag to indicate whether the module requires explicit user acceptance for install/update/save",
        "RequireLicenseAcceptance",
        "$false",
    ),
    (
        "External dependent modules of this module",
        "ExternalModuleDependencies",
        "@()",
    ),
];

fn template(module: &str, author: &str, date: &str, settings: &Settings, private: &str) -> String {
    let mut text = format!(
        "#\n# Module manifest for module '{module}'\n#\n# Generated by: {author}\n#\n# Generated on: {date}\n#\n\n@{{\n\n"
    );
    for (comment, key, placeholder) in BEFORE_PRIVATE_DATA {
        text.push_str(&format!(
            "# {comment}\n{}\n\n",
            settings.line(key, placeholder)
        ));
    }
    text.push_str("# Private data to pass to the module specified in RootModule/ModuleToProcess. This may also contain a PSData hashtable with additional module metadata used by PowerShell.\nPrivateData = @{\n\n    PSData = @{\n\n");
    for (comment, key, placeholder) in PS_DATA {
        text.push_str(&format!(
            "        # {comment}\n        {}\n\n",
            settings.line(key, placeholder)
        ));
    }
    text.push_str("    } # End of PSData hashtable\n");
    text.push_str(private);
    text.push_str("\n} # End of PrivateData hashtable\n\n");
    for (comment, key) in [
        ("HelpInfo URI of this module", "HelpInfoURI"),
        (
            "Default prefix for commands exported from this module. Override the default prefix using Import-Module -Prefix.",
            "DefaultCommandPrefix",
        ),
    ] {
        text.push_str(&format!("# {comment}\n{}\n\n", settings.line(key, "''")));
    }
    text.push_str("}\n\n");
    text
}

/// One entry of RequiredModules, NestedModules or ModuleList.
fn specification(value: &Value) -> Result<String, EngineError> {
    let Value::Object(entries) = value else {
        let name = value.to_string();
        if name.is_empty() {
            return Err(refuse("an empty module specification"));
        }
        return Ok(quoted(&name));
    };
    let entries = entries.entries();
    let (mut name, mut id, mut wanted) = (None, None, None);
    for (key, value) in super::visible_entries(&entries) {
        match key.to_ascii_lowercase().as_str() {
            "modulename" => name = Some(value.to_string()),
            "guid" => id = guid(&value.to_string()),
            "moduleversion" => wanted = version(&value.to_string()).map(|v| ("ModuleVersion", v)),
            "requiredversion" => {
                wanted = version(&value.to_string()).map(|v| ("RequiredVersion", v));
            }
            _ => return Err(refuse("this module specification key")),
        }
    }
    let (Some(name), Some((kind, wanted))) = (name, wanted) else {
        return Err(refuse("this module specification"));
    };
    if id.is_some() && kind != "RequiredVersion" {
        return Err(refuse("this module specification"));
    }
    let id = id.map_or_else(String::new, |id| format!("GUID = {}; ", quoted(&id)));
    Ok(format!(
        "@{{ModuleName = {}; {id}{kind} = {}; }}",
        quoted(&name),
        quoted(&wanted)
    ))
}

const MEMBERS: &[&str] = &[
    "ModuleToProcess",
    "NestedModules",
    "GUID",
    "Author",
    "CompanyName",
    "Copyright",
    "ModuleVersion",
    "Description",
    "PowerShellVersion",
    "PowerShellHostName",
    "PowerShellHostVersion",
    "CLRVersion",
    "DotNetFrameworkVersion",
    "ProcessorArchitecture",
    "RequiredModules",
    "TypesToProcess",
    "FormatsToProcess",
    "ScriptsToProcess",
    "PrivateData",
    "RequiredAssemblies",
    "ModuleList",
    "FileList",
    "FunctionsToExport",
    "VariablesToExport",
    "AliasesToExport",
    "CmdletsToExport",
    "DscResourcesToExport",
    "CompatiblePSEditions",
    "HelpInfoURI",
    "RootModule",
    "DefaultCommandPrefix",
];

/// A validated manifest.
#[derive(Debug, Clone)]
pub(super) struct Manifest {
    /// The script the manifest runs, if it names one.
    pub(super) root: Option<PathBuf>,
    pub(super) meta: Meta,
    functions: Option<Vec<String>>,
    variables: Option<Vec<String>>,
    aliases: Option<Vec<String>>,
}

impl Manifest {
    /// Keep the exports the manifest also names.
    pub(super) fn restrict(&self, exports: &mut Exports) {
        if let Some(patterns) = &self.functions {
            exports
                .functions
                .retain(|function| matching(patterns, &function.name));
        }
        if let Some(patterns) = &self.variables {
            exports
                .variables
                .retain(|(name, _)| matching(patterns, name));
        }
        if let Some(patterns) = &self.aliases {
            exports.aliases.retain(|(name, _)| matching(patterns, name));
        }
    }
}

fn record(
    command: &str,
    id: &str,
    category: &str,
    target: &str,
    exception_type: &str,
    message: &str,
) -> Value {
    let reason = exception_type.rsplit('.').next().unwrap_or(exception_type);
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    errors::record_with_exception(
        &format!(
            "{id},Microsoft.PowerShell.Commands.{}Command",
            command.replace('-', "")
        ),
        &format!("{category}: ({target}:String) [{command}], {reason}"),
        exception,
        message,
        Value::String(target.into()),
    )
}

/// The functions static analysis lists for a script without running it.
fn declared_functions(path: &Path) -> Result<Vec<String>, EngineError> {
    let bytes = std::fs::read(path).map_err(|_| refuse("an unreadable module file"))?;
    let script = parse(&encoding::decode_with_bom(&bytes))
        .map_err(|_| refuse("analysing this module script"))?;
    let mut names = Vec::new();
    for statement in &script.statements {
        match statement {
            Statement::Function { name, .. } if !name.contains(':') => names.push(name.clone()),
            Statement::Assign { .. } => {}
            Statement::Command { name, .. }
                if name.eq_ignore_ascii_case("Set-Alias")
                    || name.eq_ignore_ascii_case("New-Alias") => {}
            _ => return Err(refuse("analysing this module script")),
        }
    }
    names.sort_by_cached_key(|name| name.to_ascii_lowercase());
    Ok(names)
}

fn entry(value: &Value, name: &str) -> Option<Value> {
    let Value::Object(object) = value else {
        return None;
    };
    object
        .entries()
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}

/// The module properties `PrivateData.PSData` fills.
fn gallery_properties(data: &Value) -> Result<Vec<(String, Value)>, EngineError> {
    let mut properties = Vec::new();
    if let Some(tags) = entry(data, "Tags") {
        // The reference lists every tag twice.
        let once: Vec<_> = flatten_value(tags.clone())
            .iter()
            .map(|tag| Value::String(tag.to_string().into()))
            .collect();
        let twice = once.iter().chain(&once).cloned().collect::<Vec<_>>();
        properties.push(("Tags".into(), Value::Array(twice.into())));
    }
    for name in ["ProjectUri", "LicenseUri", "IconUri"] {
        if let Some(value) = entry(data, name) {
            let uri = canonical_uri(&value.to_string()).ok_or_else(|| refuse("this module URI"))?;
            properties.push((name.into(), super::typed_scalar("System.Uri", &uri)));
        }
    }
    if let Some(notes) = entry(data, "ReleaseNotes") {
        properties.push((
            "ReleaseNotes".into(),
            Value::String(notes.to_string().into()),
        ));
    }
    Ok(properties)
}

impl Engine {
    /// The outer error refuses the file; the inner one is the record the
    /// cmdlet writes for a manifest that pwsh rejects.
    pub(super) fn read_manifest(
        &mut self,
        path: &Path,
        command: &str,
    ) -> Result<Result<Manifest, Value>, EngineError> {
        let shown = path.to_string_lossy().into_owned();
        let bytes = std::fs::read(path).map_err(|_| refuse("an unreadable module manifest"))?;
        let source = encoding::decode_with_bom(&bytes).into_owned();
        let script = parse(&source).map_err(|_| refuse("this module manifest"))?;
        let root = match script.single_clause() {
            Some([Statement::Expression(expr)])
                if matches!(expr.kind, ExprKind::Object(_))
                    && matches!(classify(expr), Some(Data::Constant)) =>
            {
                expr
            }
            _ => return Err(refuse("this module manifest")),
        };
        let table = self.eval_expression(root)?;
        let Value::Object(entries) = &table else {
            return Err(refuse("this module manifest"));
        };
        let entries = entries.entries();
        let entries: Vec<(String, Value)> = super::visible_entries(&entries)
            .into_iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let invalid: Vec<_> = entries
            .iter()
            .filter(|(key, _)| !MEMBERS.iter().any(|known| known.eq_ignore_ascii_case(key)))
            .map(|(key, _)| format!("'{key}'"))
            .collect();
        if !invalid.is_empty() {
            if invalid.len() > 1 {
                return Err(refuse("several invalid manifest members"));
            }
            let valid: Vec<_> = MEMBERS.iter().map(|name| format!("'{name}'")).collect();
            return Ok(Err(record(
                command,
                "Modules_InvalidManifestMember",
                "InvalidData",
                &shown,
                "System.InvalidOperationException",
                &format!(
                    "The '{shown}' module cannot be imported because its manifest contains one or more members that are not valid. The valid manifest members are ({}). Remove the members that are not valid ({}), then try to import the module again.",
                    valid.join(", "),
                    invalid.join(", ")
                ),
            )));
        }
        let get = |name: &str| {
            entries
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value)
        };
        let items = |name: &str| {
            get(name).map(|value| {
                flatten_value(value.clone())
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            })
        };
        let text = |name: &str| get(name).map(ToString::to_string).unwrap_or_default();
        for name in [
            "NestedModules",
            "RequiredModules",
            "TypesToProcess",
            "FormatsToProcess",
            "ScriptsToProcess",
            "RequiredAssemblies",
            "DefaultCommandPrefix",
            "PowerShellHostName",
            "PowerShellHostVersion",
            "ProcessorArchitecture",
            "CLRVersion",
            "DotNetFrameworkVersion",
            "DscResourcesToExport",
            "ModuleList",
            "FileList",
        ] {
            if items(name).is_some_and(|items| items.iter().any(|item| !item.is_empty())) {
                return Err(refuse("this module manifest member"));
            }
        }
        for name in ["FunctionsToExport", "VariablesToExport", "AliasesToExport"] {
            if get(name).is_some_and(|value| matches!(value, Value::Null)) {
                return Err(refuse("a null export list in a manifest"));
            }
        }
        let editions = items("CompatiblePSEditions");
        if let Some(editions) = &editions
            && !editions
                .iter()
                .any(|item| item.eq_ignore_ascii_case("Core"))
        {
            return Err(refuse("a manifest for another PSEdition"));
        }
        let Some(module_version) = get("ModuleVersion").and_then(|v| version(&v.to_string()))
        else {
            return Err(refuse("a manifest without a usable ModuleVersion"));
        };
        let mut declared = Vec::new();
        let required = text("PowerShellVersion");
        if !required.is_empty() {
            let Some(required) = version(&required) else {
                return Err(refuse("this PowerShellVersion"));
            };
            let numbers: Vec<i32> = required.split('.').filter_map(|n| n.parse().ok()).collect();
            if numbers > vec![7, 7, 1] {
                return Ok(Err(record(
                    command,
                    "Modules_InsufficientPowerShellVersion",
                    "ResourceUnavailable",
                    &shown,
                    "System.InvalidOperationException",
                    &format!(
                        "The version of PowerShell on this computer is '7.7.1'. The module '{shown}' requires a minimum PowerShell version of '{required}' to run. Verify that you have the minimum required version of PowerShell installed, and then try again."
                    ),
                )));
            }
            declared.push(("PowerShellVersion".into(), super::version_value(required)));
        }
        if let Some(editions) = editions {
            let editions: Vec<_> = editions
                .into_iter()
                .map(|edition| Value::String(edition.into()))
                .collect();
            declared.push(("CompatiblePSEditions".into(), Value::Array(editions.into())));
        }
        if let Some(uri) = get("HelpInfoURI") {
            declared.push(("HelpInfoUri".into(), uri.clone()));
        }
        if let Some(data) = get("PrivateData").and_then(|data| entry(data, "PSData")) {
            declared.extend(gallery_properties(&data)?);
        }
        let identifier = match get("GUID") {
            Some(value) => guid(&value.to_string()).ok_or_else(|| refuse("this manifest GUID"))?,
            None => Meta::default().guid,
        };
        let directory = path.parent().unwrap_or_else(|| Path::new("/"));
        let named = match (text("RootModule"), text("ModuleToProcess")) {
            (root, _) if !root.is_empty() => root,
            (_, root) => root,
        };
        let mut script_path = None;
        if !named.is_empty() {
            let mut target = full_path(&directory.join(named.replace('\\', "/")));
            if target.extension().is_none() {
                target.set_extension("psm1");
            }
            if !target
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("psm1"))
            {
                return Err(refuse("this kind of root module"));
            }
            if !target.is_file() {
                if command != "Import-Module" {
                    return Err(refuse("Test-ModuleManifest with a missing root module"));
                }
                let stem = path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return Ok(Err(record(
                    command,
                    "Modules_ModuleFileNotFound",
                    "ResourceUnavailable",
                    &stem,
                    "System.Management.Automation.PSInvalidOperationException",
                    &format!(
                        "The module to process '{named}', listed in field 'ModuleToProcess/RootModule' of module manifest '{shown}' was not processed because no valid module was found in any module directory."
                    ),
                )));
            }
            script_path = Some(target);
        }
        Ok(Ok(Manifest {
            meta: Meta {
                version: module_version,
                guid: identifier,
                author: text("Author"),
                company: text("CompanyName"),
                copyright: text("Copyright"),
                description: text("Description"),
                private_data: get("PrivateData").cloned().unwrap_or(Value::Null),
                root_module: if named.is_empty() {
                    Value::Null
                } else {
                    Value::String(named.into())
                },
                script: script_path.is_some(),
                declared,
            },
            root: script_path,
            functions: items("FunctionsToExport"),
            variables: items("VariablesToExport"),
            aliases: items("AliasesToExport"),
        }))
    }

    pub(super) fn test_module_manifest(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let mut paths: Vec<Value> = pipeline.map_or_else(Vec::new, <[Value]>::to_vec);
        paths.extend(positional);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" => paths.push(value.clone()),
                "erroraction" | "ea" => {}
                _ => return Err(refuse("this Test-ModuleManifest parameter")),
            }
        }
        if paths.is_empty() {
            return Err(refuse("Test-ModuleManifest without a path"));
        }
        let mut outputs = Vec::new();
        for given in paths {
            let given = given.to_string();
            let mut path = expand_home(&given);
            if path.contains(['*', '?', '[']) {
                let mut matched = expand_glob(&path);
                if matched.len() != 1 {
                    return Err(refuse("a manifest wildcard without one match"));
                }
                path = matched.remove(0);
            }
            if !Path::new(&path).is_file() {
                let failure = record(
                    "Test-ModuleManifest",
                    "Modules_ModuleNotFound",
                    "ResourceUnavailable",
                    &given,
                    "System.IO.FileNotFoundException",
                    &format!(
                        "The specified module '{given}' was not loaded because no valid module file was found in any module directory."
                    ),
                );
                self.cmdlet_result::<()>(
                    Err(EngineError::Script(ScriptException::new(failure))),
                    &named,
                )?;
                continue;
            }
            if !path.to_ascii_lowercase().ends_with(".psd1") {
                return Err(refuse("Test-ModuleManifest of another kind of file"));
            }
            let path = full_path(Path::new(&path));
            let Ok(manifest) = self.read_manifest(&path, "Test-ModuleManifest")? else {
                return Err(refuse("Test-ModuleManifest of an invalid manifest"));
            };
            outputs.push(self.manifest_module(&path, manifest)?);
        }
        Ok(outputs)
    }

    /// The module object a manifest describes without being loaded.
    fn manifest_module(
        &mut self,
        path: &Path,
        mut manifest: Manifest,
    ) -> Result<Value, EngineError> {
        let wild = |name: &String| name.contains(['*', '?', '[']);
        let literal = |patterns: &Option<Vec<String>>| {
            patterns
                .iter()
                .flatten()
                .filter(|name| !wild(name))
                .cloned()
                .collect::<Vec<_>>()
        };
        let exact = manifest
            .functions
            .as_ref()
            .is_some_and(|names| !names.iter().any(wild));
        let mut names = match &manifest.root {
            Some(root) if !exact => {
                let mut names = declared_functions(root)?;
                if let Some(patterns) = &manifest.functions {
                    names.retain(|name| matching(patterns, name));
                }
                names
            }
            _ => literal(&manifest.functions),
        };
        names.sort_by_cached_key(|name| name.to_ascii_lowercase());
        let mut exports = Exports::default();
        for name in names {
            let body = parse("").map_err(|_| refuse("an empty function body"))?;
            let mut function = super::FunctionDef::from_script_block(body);
            function.name = name;
            exports.functions.push(function);
        }
        for name in literal(&manifest.variables) {
            exports.variables.push((name, Value::Null));
        }
        for name in literal(&manifest.aliases) {
            exports.aliases.push((name, String::new()));
        }
        if let Some(root) = &manifest.root {
            let file = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            manifest.meta.root_module = Value::String(file.into());
        }
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let base = path
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default();
        let shown = path.to_string_lossy();
        let described = description(&name, &shown, &base, &exports, &manifest.meta);
        Ok(Value::Module(self.new_script_module(described)))
    }

    pub(super) fn new_module_manifest(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            match key.to_ascii_lowercase().as_str() {
                "passthru" | "requirelicenseacceptance" => ArgumentBinding::Switch,
                other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
            }
        })?;
        if positional.len() > 1 {
            return Err(refuse("this New-ModuleManifest argument"));
        }
        let mut path = positional.into_iter().next();
        let mut settings = Settings::default();
        let (mut author, mut company, mut copyright) = (None, None, None);
        let (mut module_version, mut id, mut pass_thru) = (None, None, false);
        let (mut wildcard_exports, mut private) = (false, String::new());
        let mut tags_or_private = false;
        for (key, value) in named {
            let key = key.to_ascii_lowercase();
            let items = || {
                flatten_value(value.clone())
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            };
            let text = value.to_string();
            let strings = |name: &'static str| -> Result<(&'static str, String), EngineError> {
                let items = items();
                if items.is_empty() || items.iter().any(String::is_empty) {
                    return Err(refuse("an empty New-ModuleManifest list"));
                }
                Ok((name, list(&items)))
            };
            let specs = || -> Result<String, EngineError> {
                let items = flatten_value(value.clone())
                    .iter()
                    .map(specification)
                    .collect::<Result<Vec<_>, _>>()?;
                if items.is_empty() {
                    return Err(refuse("an empty New-ModuleManifest list"));
                }
                Ok(specifications(&items))
            };
            let simple = |name: &'static str| (!text.is_empty()).then(|| (name, quoted(&text)));
            let versioned = |name: &'static str| {
                version(&text)
                    .map(|v| (name, quoted(&v)))
                    .ok_or_else(|| refuse("this version value"))
            };
            let uri = |name: &'static str| {
                canonical_uri(&text)
                    .map(|v| (name, quoted(&v)))
                    .ok_or_else(|| refuse("a URI that System.Uri would rewrite"))
            };
            let export = |name: &'static str| {
                let items = items();
                if !items.is_empty() {
                    Some((name, list(&items)))
                } else if name == "VariablesToExport" {
                    None
                } else {
                    Some((name, "@()".to_owned()))
                }
            };
            let setting = match key.as_str() {
                "path" => {
                    path = Some(value.clone());
                    None
                }
                "passthru" => {
                    pass_thru = ops::is_true(&value);
                    None
                }
                "guid" => {
                    id = Some(guid(&text).ok_or_else(|| refuse("this GUID value"))?);
                    None
                }
                "author" => {
                    author = Some(text.clone()).filter(|t| !t.is_empty());
                    None
                }
                "companyname" => {
                    company = Some(text.clone()).filter(|t| !t.is_empty());
                    None
                }
                "copyright" => {
                    copyright = Some(text.clone()).filter(|t| !t.is_empty());
                    None
                }
                "moduleversion" => {
                    module_version =
                        Some(version(&text).ok_or_else(|| refuse("this version value"))?);
                    None
                }
                "rootmodule" => {
                    wildcard_exports |= !text.is_empty();
                    simple("RootModule")
                }
                "description" => simple("Description"),
                "powershellversion" => Some(versioned("PowerShellVersion")?),
                "powershellhostname" => simple("PowerShellHostName"),
                "powershellhostversion" => Some(versioned("PowerShellHostVersion")?),
                "dotnetframeworkversion" => Some(versioned("DotNetFrameworkVersion")?),
                "clrversion" => Some(versioned("ClrVersion")?),
                "processorarchitecture" => Some((
                    "ProcessorArchitecture",
                    quoted(
                        ["None", "MSIL", "X86", "IA64", "Amd64", "Arm"]
                            .iter()
                            .find(|known| known.eq_ignore_ascii_case(&text))
                            .ok_or_else(|| refuse("this processor architecture"))?,
                    ),
                )),
                "compatiblepseditions" => {
                    if items().iter().any(|item| {
                        !["Desktop", "Core"]
                            .iter()
                            .any(|known| known.eq_ignore_ascii_case(item))
                    }) {
                        return Err(refuse("this PSEdition"));
                    }
                    Some(strings("CompatiblePSEditions")?)
                }
                "requiredmodules" => {
                    wildcard_exports = true;
                    Some(("RequiredModules", specs()?))
                }
                "nestedmodules" => {
                    wildcard_exports = true;
                    Some(("NestedModules", specs()?))
                }
                "modulelist" => Some(("ModuleList", specs()?)),
                "requiredassemblies" => Some(strings("RequiredAssemblies")?),
                "scriptstoprocess" => Some(strings("ScriptsToProcess")?),
                "typestoprocess" => Some(strings("TypesToProcess")?),
                "formatstoprocess" => Some(strings("FormatsToProcess")?),
                "functionstoexport" => export("FunctionsToExport"),
                "cmdletstoexport" => export("CmdletsToExport"),
                "aliasestoexport" => export("AliasesToExport"),
                "variablestoexport" => {
                    let setting = export("VariablesToExport");
                    // An explicit empty list also suppresses the '*' default.
                    if setting.is_none() {
                        settings.set("__NoVariables", String::new());
                    }
                    setting
                }
                "dscresourcestoexport" => Some(strings("DscResourcesToExport")?),
                "filelist" => Some(strings("FileList")?),
                "tags" => {
                    tags_or_private = true;
                    Some(strings("Tags")?)
                }
                "licenseuri" => Some(uri("LicenseUri")?),
                "projecturi" => Some(uri("ProjectUri")?),
                "iconuri" => Some(uri("IconUri")?),
                "releasenotes" => simple("ReleaseNotes"),
                "prerelease" => simple("Prerelease"),
                "requirelicenseacceptance" => {
                    ops::is_true(&value).then(|| ("RequireLicenseAcceptance", "$true".to_owned()))
                }
                "externalmoduledependencies" => Some(strings("ExternalModuleDependencies")?),
                "helpinfouri" => simple("HelpInfoURI"),
                "defaultcommandprefix" => simple("DefaultCommandPrefix"),
                "privatedata" => {
                    let Value::Object(entries) = &value else {
                        return Err(refuse("PrivateData that is not a hashtable"));
                    };
                    let entries = entries.entries();
                    let entries: Vec<_> = super::visible_entries(&entries);
                    if entries.len() > 1 {
                        return Err(refuse("PrivateData with several keys"));
                    }
                    for (name, value) in entries {
                        if PS_DATA
                            .iter()
                            .any(|(_, key, _)| key.eq_ignore_ascii_case(name))
                            || name.eq_ignore_ascii_case("PSData")
                            || !matches!(value, Value::String(_) | Value::Int32(_) | Value::Bool(_))
                        {
                            return Err(refuse("this PrivateData entry"));
                        }
                        private = format!(
                            "\n\n    # {name}\n    {name} = {}\n",
                            quoted(&value.to_string())
                        );
                    }
                    None
                }
                "erroraction" | "ea" => None,
                _ => return Err(refuse("this New-ModuleManifest parameter")),
            };
            if let Some((name, rendered)) = setting {
                settings.set(name, rendered);
            }
        }
        if tags_or_private && !private.is_empty() {
            return Err(refuse("PrivateData together with Tags"));
        }
        let Some(path) = path.map(|path| path.to_string()).filter(|p| !p.is_empty()) else {
            return Err(refuse("New-ModuleManifest without a path"));
        };
        if !path.to_ascii_lowercase().ends_with(".psd1") {
            let message = format!(
                "The module manifest path '{path}' is not valid. The value of the Path argument must resolve to a single file that has a '.psd1' extension. Change the value of the Path argument to point to a valid psd1 file, and then try again."
            );
            let exception = Value::object(vec![
                (
                    "__TypeName".into(),
                    Value::String("System.InvalidOperationException".into()),
                ),
                ("Message".into(), Value::String(message.as_str().into())),
                ("InnerException".into(), Value::Null),
            ]);
            return Err(EngineError::Script(ScriptException::new(
                errors::record_with_exception(
                    "Modules_InvalidModuleManifestPath,Microsoft.PowerShell.Commands.NewModuleManifestCommand",
                    &format!(
                        "InvalidArgument: ({path}:String) [New-ModuleManifest], InvalidOperationException"
                    ),
                    exception,
                    &message,
                    Value::String(path.as_str().into()),
                ),
            )));
        }
        if path.contains(['*', '?', '[']) {
            return Err(refuse("a wildcard manifest path"));
        }
        let author = match author {
            Some(author) => author,
            None => user_name().ok_or_else(|| refuse("an unknown user name"))?,
        };
        settings.set(
            "ModuleVersion",
            quoted(&module_version.unwrap_or_else(|| "0.0.1".to_owned())),
        );
        let id = id.unwrap_or_else(super::closure::dynamic_name);
        settings.set("GUID", quoted(&id));
        settings.set("Author", quoted(&author));
        settings.set(
            "CompanyName",
            quoted(&company.unwrap_or_else(|| "Unknown".to_owned())),
        );
        settings.set(
            "Copyright",
            quoted(&copyright.unwrap_or_else(|| format!("(c) {author}. All rights reserved."))),
        );
        for key in ["FunctionsToExport", "CmdletsToExport", "AliasesToExport"] {
            if settings.get(key).is_none() {
                let fallback = if wildcard_exports { "'*'" } else { "@()" };
                settings.set(key, fallback.to_owned());
            }
        }
        if settings.get("VariablesToExport").is_none() && settings.get("__NoVariables").is_none() {
            settings.set("VariablesToExport", "'*'".to_owned());
        }
        let target = full_path(Path::new(&path));
        let module = target
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (year, month, day, ..) = super::current_datetime_fields();
        let text = template(
            &module,
            &author,
            &format!("{month}/{day}/{year}"),
            &settings,
            &private,
        );
        std::fs::write(&target, &text).map_err(|_| refuse("an unwritable manifest path"))?;
        Ok(if pass_thru {
            vec![Value::String(text.into())]
        } else {
            Vec::new()
        })
    }
}
