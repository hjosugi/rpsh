//! New-PSRoleCapabilityFile and New-PSSessionConfigurationFile. Upstream:
//! `NewPSRoleCapabilityFileCommand` and `NewPSSessionConfigurationFileCommand`.
//! Both write a commented template as UTF-16 with a byte order mark.

use std::path::Path;

use rpsh_runtime::{RuntimeError, Value};

use super::localized_data::full_path;
use super::manifest::{guid, quoted, user_name};
use super::{
    ArgumentBinding, Engine, EngineError, PreparedArguments, ScriptException, errors,
    flatten_value, functions,
};

/// What a parameter's value looks like in the file.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    List,
    Switch,
    /// One of the names of an enumeration, written in its own casing.
    Choice(&'static [&'static str]),
    /// A hashtable, which is not handled.
    Table,
}

const SESSION_TYPES: &[&str] = &["Empty", "RestrictedRemoteServer", "Default"];
const LANGUAGE_MODES: &[&str] = &[
    "FullLanguage",
    "RestrictedLanguage",
    "NoLanguage",
    "ConstrainedLanguage",
];
const EXECUTION_POLICIES: &[&str] = &[
    "Unrestricted",
    "RemoteSigned",
    "AllSigned",
    "Restricted",
    "Bypass",
    "Undefined",
];

/// One section: the parameter, its comment, and the commented-out sample.
/// A section without a sample is left out unless the parameter is given.
struct Section {
    name: &'static str,
    kind: Kind,
    comment: &'static str,
    sample: Option<&'static str>,
}

const fn section(
    name: &'static str,
    kind: Kind,
    comment: &'static str,
    sample: Option<&'static str>,
) -> Section {
    Section {
        name,
        kind,
        comment,
        sample,
    }
}

const GUID_COMMENT: &str = "ID used to uniquely identify this document";
const AUTHOR_COMMENT: &str = "Author of this document";
const DESCRIPTION_COMMENT: &str = "Description of the functionality provided by these settings";
const COMPANY_COMMENT: &str = "Company associated with this document";
const COPYRIGHT_COMMENT: &str = "Copyright statement for this document";

const ROLE_SECTIONS: &[Section] = &[
    section(
        "ModulesToImport",
        Kind::List,
        "Modules to import when applied to a session",
        Some(
            "'MyCustomModule', @{ ModuleName = 'MyCustomModule'; ModuleVersion = '1.0.0.0'; GUID = '4d30d5f0-cb16-4898-812d-f20a6c596bdf' }",
        ),
    ),
    section(
        "VisibleAliases",
        Kind::List,
        "Aliases to make visible when applied to a session",
        Some("'Item1', 'Item2'"),
    ),
    section(
        "VisibleCmdlets",
        Kind::List,
        "Cmdlets to make visible when applied to a session",
        Some(
            "'Invoke-Cmdlet1', @{ Name = 'Invoke-Cmdlet2'; Parameters = @{ Name = 'Parameter1'; ValidateSet = 'Item1', 'Item2' }, @{ Name = 'Parameter2'; ValidatePattern = 'L*' } }",
        ),
    ),
    section(
        "VisibleFunctions",
        Kind::List,
        "Functions to make visible when applied to a session",
        Some(
            "'Invoke-Function1', @{ Name = 'Invoke-Function2'; Parameters = @{ Name = 'Parameter1'; ValidateSet = 'Item1', 'Item2' }, @{ Name = 'Parameter2'; ValidatePattern = 'L*' } }",
        ),
    ),
    section(
        "VisibleExternalCommands",
        Kind::List,
        "External commands (scripts and applications) to make visible when applied to a session",
        Some("'Item1', 'Item2'"),
    ),
    section(
        "VisibleProviders",
        Kind::List,
        "Providers to make visible when applied to a session",
        Some("'Item1', 'Item2'"),
    ),
    section(
        "ScriptsToProcess",
        Kind::List,
        "Scripts to run when applied to a session",
        Some(r#"'C:\ConfigData\InitScript1.ps1', 'C:\ConfigData\InitScript2.ps1'"#),
    ),
    section(
        "AliasDefinitions",
        Kind::Table,
        "Aliases to be defined when applied to a session",
        Some(
            "@{ Name = 'Alias1'; Value = 'Invoke-Alias1'}, @{ Name = 'Alias2'; Value = 'Invoke-Alias2'}",
        ),
    ),
    section(
        "FunctionDefinitions",
        Kind::Table,
        "Functions to define when applied to a session",
        Some("@{ Name = 'MyFunction'; ScriptBlock = { param($MyInput) $MyInput } }"),
    ),
    section(
        "VariableDefinitions",
        Kind::Table,
        "Variables to define when applied to a session",
        Some(
            "@{ Name = 'Variable1'; Value = { 'Dynamic' + 'InitialValue' } }, @{ Name = 'Variable2'; Value = 'StaticInitialValue' }",
        ),
    ),
    section(
        "EnvironmentVariables",
        Kind::Table,
        "Environment variables to define when applied to a session",
        Some("@{ Variable1 = 'Value1'; Variable2 = 'Value2' }"),
    ),
    section(
        "TypesToProcess",
        Kind::List,
        "Type files (.ps1xml) to load when applied to a session",
        Some(r#"'C:\ConfigData\MyTypes.ps1xml', 'C:\ConfigData\OtherTypes.ps1xml'"#),
    ),
    section(
        "FormatsToProcess",
        Kind::List,
        "Format files (.ps1xml) to load when applied to a session",
        Some(r#"'C:\ConfigData\MyFormats.ps1xml', 'C:\ConfigData\OtherFormats.ps1xml'"#),
    ),
    section(
        "AssembliesToLoad",
        Kind::List,
        "Assemblies to load when applied to a session",
        Some(
            "'System.Web', 'System.OtherAssembly, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b03f5f7f11d50a3a'",
        ),
    ),
];

const SESSION_SECTIONS: &[Section] = &[
    section(
        "SessionType",
        Kind::Choice(SESSION_TYPES),
        "Session type defaults to apply for this session configuration. Can be 'RestrictedRemoteServer' (recommended), 'Empty', or 'Default'",
        None,
    ),
    section(
        "TranscriptDirectory",
        Kind::Text,
        "Directory to place session transcripts for this session configuration",
        Some(r#"'C:\Transcripts\'"#),
    ),
    section(
        "RunAsVirtualAccount",
        Kind::Switch,
        "Whether to run this session configuration as the machine's (virtual) administrator account",
        Some("$true"),
    ),
    section(
        "ScriptsToProcess",
        Kind::List,
        "Scripts to run when applied to a session",
        Some(r#"'C:\ConfigData\InitScript1.ps1', 'C:\ConfigData\InitScript2.ps1'"#),
    ),
    section(
        "RoleDefinitions",
        Kind::Table,
        "User roles (security groups), and the role capabilities that should be applied to them when applied to a session",
        Some(
            r#"@{ 'CONTOSO\SqlAdmins' = @{ RoleCapabilities = 'SqlAdministration' }; 'CONTOSO\SqlManaged' = @{ RoleCapabilityFiles = 'C:\RoleCapability\SqlManaged.psrc' }; 'CONTOSO\ServerMonitors' = @{ VisibleCmdlets = 'Get-Process' } } "#,
        ),
    ),
    section(
        "LanguageMode",
        Kind::Choice(LANGUAGE_MODES),
        "Language mode to apply when applied to a session. Can be 'NoLanguage' (recommended), 'RestrictedLanguage', 'ConstrainedLanguage', or 'FullLanguage'",
        None,
    ),
    section(
        "ExecutionPolicy",
        Kind::Choice(EXECUTION_POLICIES),
        "Execution policy to apply when applied to a session",
        None,
    ),
    section(
        "ModulesToImport",
        Kind::List,
        "Modules to import when applied to a session",
        None,
    ),
    section(
        "VisibleAliases",
        Kind::List,
        "Aliases to make visible when applied to a session",
        None,
    ),
    section(
        "VisibleCmdlets",
        Kind::List,
        "Cmdlets to make visible when applied to a session",
        None,
    ),
    section(
        "VisibleFunctions",
        Kind::List,
        "Functions to make visible when applied to a session",
        None,
    ),
    section(
        "VisibleExternalCommands",
        Kind::List,
        "External commands (scripts and applications) to make visible when applied to a session",
        None,
    ),
    section(
        "VisibleProviders",
        Kind::List,
        "Providers to make visible when applied to a session",
        None,
    ),
    section(
        "TypesToProcess",
        Kind::List,
        "Type files (.ps1xml) to load when applied to a session",
        None,
    ),
    section(
        "FormatsToProcess",
        Kind::List,
        "Format files (.ps1xml) to load when applied to a session",
        None,
    ),
    section(
        "AssembliesToLoad",
        Kind::List,
        "Assemblies to load when applied to a session",
        None,
    ),
];

impl Engine {
    pub(super) fn new_session_file(
        &mut self,
        role: bool,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            match key.to_ascii_lowercase().as_str() {
                "runasvirtualaccount" => ArgumentBinding::Switch,
                other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
            }
        })?;
        let sections = if role {
            ROLE_SECTIONS
        } else {
            SESSION_SECTIONS
        };
        if positional.len() > 1 {
            return Err(refuse("this session file argument"));
        }
        let mut path = positional.into_iter().next();
        let (mut identifier, mut author, mut description) = (None, None, None);
        let (mut company, mut copyright, mut schema) = (None, None, None);
        let mut given = Vec::new();
        for (key, value) in named {
            let lower = key.to_ascii_lowercase();
            let text = value.to_string();
            match lower.as_str() {
                "path" => path = Some(value),
                "guid" => {
                    identifier = Some(guid(&text).ok_or_else(|| refuse("this document GUID"))?);
                }
                "author" => author = Some(text),
                "description" => description = Some(text),
                "companyname" => company = Some(text),
                "copyright" => copyright = Some(text),
                "schemaversion" if !role => {
                    let parts: Vec<_> = text.split('.').collect();
                    if !(2..=4).contains(&parts.len())
                        || !parts.iter().all(|part| part.parse::<u16>().is_ok())
                    {
                        return Err(refuse("this schema version"));
                    }
                    schema = Some(text);
                }
                "erroraction" | "ea" => {}
                _ => {
                    let Some(section) = sections
                        .iter()
                        .find(|section| section.name.eq_ignore_ascii_case(&lower))
                    else {
                        return Err(refuse("this session file parameter"));
                    };
                    given.push((section.name, shown(section.kind, &value)?));
                }
            }
        }
        if [&author, &description, &company, &copyright, &schema]
            .iter()
            .any(|value| value.as_deref() == Some(""))
        {
            return Err(refuse("an empty session file value"));
        }
        let Some(path) = path.map(|value| value.to_string()) else {
            return Err(refuse("a session file without a path"));
        };
        let (command, extension, id, label) = if role {
            (
                "New-PSRoleCapabilityFile",
                "psrc",
                "InvalidRoleCapabilityFilePath",
                "Role Capability",
            )
        } else {
            (
                "New-PSSessionConfigurationFile",
                "pssc",
                "InvalidPSSessionConfigurationFilePath",
                "PSSession Configuration",
            )
        };
        if !Path::new(&path)
            .extension()
            .is_some_and(|found| found.eq_ignore_ascii_case(extension))
        {
            return Err(path_error(command, id, label, extension, &path));
        }
        let target = full_path(Path::new(&path));
        if !target.parent().is_some_and(Path::is_dir) || path.contains(['*', '?', '[']) {
            return Err(refuse("this session file path"));
        }

        let author = match author {
            Some(author) => author,
            None => user_name().ok_or_else(|| refuse("an unknown user name"))?,
        };
        let mut file = String::from("@{\n\n");
        let mut line = |comment: &str, name: &str, value: Option<&str>, sample: &str| {
            file.push_str(&format!("# {comment}\n"));
            match value {
                Some(value) => file.push_str(&format!("{name} = {value}\n\n")),
                None => file.push_str(&format!("# {name} = {sample}\n\n")),
            }
        };
        if !role {
            let schema = quoted(schema.as_deref().unwrap_or("2.0.0.0"));
            line(
                "Version number of the schema used for this document",
                "SchemaVersion",
                Some(&schema),
                "",
            );
        }
        let identifier = identifier.unwrap_or_else(super::closure::dynamic_name);
        line(GUID_COMMENT, "GUID", Some(&quoted(&identifier)), "");
        line(AUTHOR_COMMENT, "Author", Some(&quoted(&author)), "");
        let description = description.map(|text| quoted(&text));
        line(
            DESCRIPTION_COMMENT,
            "Description",
            description.as_deref(),
            "''",
        );
        if role {
            company.get_or_insert_with(|| "Unknown".to_owned());
            copyright.get_or_insert_with(|| format!("(c) {author}. All rights reserved."));
        }
        if let Some(company) = company {
            line(COMPANY_COMMENT, "CompanyName", Some(&quoted(&company)), "");
        }
        if let Some(copyright) = copyright {
            line(
                COPYRIGHT_COMMENT,
                "Copyright",
                Some(&quoted(&copyright)),
                "",
            );
        }
        for section in sections {
            let value = given
                .iter()
                .find(|(name, _)| *name == section.name)
                .map(|(_, value)| value.as_str())
                .or_else(|| (section.name == "SessionType").then_some("'Default'"));
            match (value, section.sample) {
                (Some(value), _) => line(section.comment, section.name, Some(value), ""),
                (None, Some(sample)) => line(section.comment, section.name, None, sample),
                (None, None) => {}
            }
        }
        file.push('}');
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(file.encode_utf16().flat_map(u16::to_le_bytes));
        std::fs::write(&target, bytes).map_err(|_| refuse("writing this session file"))?;
        Ok(Vec::new())
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// A parameter value as it appears after `=`.
fn shown(kind: Kind, value: &Value) -> Result<String, EngineError> {
    let items = flatten_value(value.clone());
    if items.is_empty()
        || items.iter().any(|item| {
            !matches!(item, Value::String(_) | Value::Bool(_)) || item.to_string().is_empty()
        })
    {
        return Err(refuse("this session file value"));
    }
    Ok(match kind {
        Kind::Switch if rpsh_runtime::ops::is_true(value) => "$true".to_owned(),
        Kind::Switch => return Err(refuse("a session file switch turned off")),
        Kind::Text if items.len() == 1 => quoted(&items[0].to_string()),
        Kind::Text | Kind::Table => return Err(refuse("this session file value")),
        Kind::Choice(names) => {
            let text = items[0].to_string();
            match names.iter().find(|name| name.eq_ignore_ascii_case(&text)) {
                Some(name) if items.len() == 1 => quoted(name),
                _ => return Err(refuse("this session file value")),
            }
        }
        Kind::List => items
            .iter()
            .map(|item| quoted(&item.to_string()))
            .collect::<Vec<_>>()
            .join(", "),
    })
}

fn path_error(command: &str, id: &str, label: &str, extension: &str, path: &str) -> EngineError {
    let message = format!(
        "{label} file path '{path}' is not valid. The path argument must resolve to a single file in the file system with a '.{extension}' extension. Please fix the path specification and try again."
    );
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.InvalidOperationException".into()),
        ),
        ("Message".into(), Value::String(message.as_str().into())),
        ("InnerException".into(), Value::Null),
    ]);
    let record = errors::record_with_exception(
        &format!(
            "{id},Microsoft.PowerShell.Commands.{}Command",
            command.replace('-', "")
        ),
        &format!("InvalidArgument: ({path}:String) [{command}], InvalidOperationException"),
        exception,
        &message,
        Value::String(path.into()),
    );
    EngineError::Script(ScriptException::new(record))
}
