//! New-ModuleManifest. Upstream: `NewModuleManifestCommand`. The file is the
//! reference's commented template with the supplied values filled in.

use std::path::Path;

use rpsh_runtime::{RuntimeError, Value, ops};

use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, ScriptException, errors,
    flatten_value, functions, localized_data::full_path,
};

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The passwd entry's name, as `Environment.UserName` reports it.
fn user_name() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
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

fn guid(text: &str) -> Option<String> {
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
    let (mut name, mut id, mut wanted) = (None, None, None);
    for (key, value) in super::visible_entries(entries) {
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

impl Engine {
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
                    let entries: Vec<_> = super::visible_entries(entries);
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
