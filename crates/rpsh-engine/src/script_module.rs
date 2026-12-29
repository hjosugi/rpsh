//! Script modules: New-Module, Export-ModuleMember, and Import-Module and
//! Remove-Module of modules that have their own session state. Upstream:
//! `engine/Modules` (`ModuleCmdletBase`, `NewModuleCommand`,
//! `ImportModuleCommand`, `ExportModuleMemberCommand`).

use std::path::{Path, PathBuf};

use rpsh_commands::MODULES;
use rpsh_format::{CommandTableItem, module_table};
use rpsh_runtime::{RuntimeError, ScriptEnvironment, ScriptModule, Value, ops};
use rpsh_syntax::parse;

use super::{
    ArgumentBinding, Engine, EngineError, Flow, FunctionDef, LoadedModule, PreparedArguments,
    ScriptException, capture_sink, encoding, errors, expand_glob, expand_home, flatten_value,
    functions, startup,
};

/// What a module hands to the session state that imports it.
#[derive(Debug, Default, Clone)]
pub(super) struct Exports {
    functions: Vec<FunctionDef>,
    /// A name and the PSVariable object both session states share.
    variables: Vec<(String, Value)>,
    aliases: Vec<(String, String)>,
}

/// The export declarations of a module whose body is running.
#[derive(Debug, Default)]
pub(super) struct Loading {
    explicit: bool,
    exports: Exports,
}

/// A script entry of the module table.
#[derive(Debug)]
pub(super) struct Loaded {
    pub(super) name: String,
    /// Absent for a script that was run in the caller's session state.
    pub(super) module: Option<ScriptModule>,
    path: Option<PathBuf>,
}

impl Loaded {
    pub(super) fn script(name: String) -> Self {
        Self {
            name,
            module: None,
            path: None,
        }
    }
}

pub(super) fn module_name(module: &ScriptModule) -> String {
    match module.info() {
        Value::Object(entries) => entries
            .iter()
            .find(|(key, _)| key == "Name")
            .map(|(_, value)| value.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn error(command: &str, id: &str, category: &str, exception_type: &str, message: &str) -> Value {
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
        category,
        exception,
        message,
        Value::Null,
    )
}

fn terminating(record: Value) -> EngineError {
    EngineError::Script(ScriptException::new(record))
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

fn dictionary<'a>(entries: impl Iterator<Item = (&'a str, Value)>) -> Value {
    let fields = entries
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    super::mark_hashtable(Value::object(fields), "System.Collections.Hashtable")
}

/// The `PSModuleInfo` of a script module with no manifest.
fn description(name: &str, path: &str, base: &str, exports: &Exports) -> Value {
    let functions = dictionary(
        exports
            .functions
            .iter()
            .map(|function| (function.name.as_str(), function.info())),
    );
    let variables = dictionary(
        exports
            .variables
            .iter()
            .map(|(name, object)| (name.as_str(), object.clone())),
    );
    let aliases = dictionary(
        exports
            .aliases
            .iter()
            .map(|(name, definition)| (name.as_str(), text(definition))),
    );
    Value::object(vec![
        (
            "__TypeName".into(),
            text("System.Management.Automation.PSModuleInfo"),
        ),
        ("__Text".into(), text(name)),
        ("Name".into(), text(name)),
        ("Path".into(), text(path)),
        ("Description".into(), text("")),
        (
            "Guid".into(),
            super::typed_scalar("System.Guid", "00000000-0000-0000-0000-000000000000"),
        ),
        ("Version".into(), super::version_value("0.0".into())),
        ("ModuleBase".into(), text(base)),
        (
            "ModuleType".into(),
            errors::enum_number("System.Management.Automation.ModuleType", "Script", 0),
        ),
        ("PrivateData".into(), Value::Null),
        (
            "AccessMode".into(),
            errors::enum_number(
                "System.Management.Automation.ModuleAccessMode",
                "ReadWrite",
                0,
            ),
        ),
        ("ExportedAliases".into(), aliases),
        ("ExportedCmdlets".into(), dictionary(std::iter::empty())),
        ("ExportedFunctions".into(), functions.clone()),
        ("ExportedVariables".into(), variables),
        ("ExportedCommands".into(), functions),
        ("Author".into(), text("")),
        ("CompanyName".into(), text("")),
        ("Copyright".into(), text("")),
        ("RootModule".into(), Value::Null),
        ("Prefix".into(), Value::Null),
    ])
}

pub(super) fn is_module(value: &Value) -> bool {
    matches!(value, Value::Module(_))
        || super::hidden_type(value).as_deref() == Some("System.Management.Automation.PSModuleInfo")
}

fn property(entries: &[(String, Value)], name: &str) -> String {
    entries
        .iter()
        .find(|(key, _)| key == name)
        .map_or_else(String::new, |(_, value)| value.to_string())
}

/// The default view of module objects.
pub(super) fn table(input: &[Value], width: usize) -> String {
    let items: Vec<_> = input
        .iter()
        .filter(|value| !value.is_null_like())
        .map(|value| {
            let Value::Object(entries) = value.base_value() else {
                return CommandTableItem::Text(value.to_string());
            };
            if !is_module(value) {
                return CommandTableItem::Text(value.to_string());
            }
            let name = property(entries, "Name");
            let exported = entries
                .iter()
                .find(|(key, _)| key == "ExportedCommands")
                .map_or_else(
                    // The built-in modules list their cmdlets; the default
                    // width only ever shows the start of the first name.
                    || match name.as_str() {
                        "Microsoft.PowerShell.Management" => {
                            vec!["Add-Content".to_owned(), "Clear-Content".to_owned()]
                        }
                        "Microsoft.PowerShell.Utility" => {
                            vec!["Add-Member".to_owned(), "Add-Type".to_owned()]
                        }
                        _ => Vec::new(),
                    },
                    |(_, commands)| match commands {
                        Value::Object(commands) => super::visible_entries(commands)
                            .into_iter()
                            .map(|(name, _)| name.clone())
                            .collect(),
                        _ => Vec::new(),
                    },
                );
            let exported = match exported.as_slice() {
                [] => String::new(),
                [only] => only.clone(),
                all => format!("{{{}}}", all.join(", ")),
            };
            CommandTableItem::Command([
                property(entries, "ModuleType"),
                property(entries, "Version"),
                String::new(),
                name,
                exported,
            ])
        })
        .collect();
    module_table(&items, width)
}

const RESTRICTED: &str = "#,(){}[]&-/\\$^;:\"'<>|?@`*%+=~";

fn strings(values: Vec<Value>) -> Vec<String> {
    values
        .into_iter()
        .flat_map(flatten_value)
        .map(|value| value.to_string())
        .collect()
}

fn matching(patterns: &[String], name: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| ops::wildcard_match(name, pattern, false))
}

impl Engine {
    /// pwsh switches to a list when other objects join a table of modules,
    /// which is not rendered here.
    pub(super) fn check_module_mix(&self, value: &Value) -> Result<(), EngineError> {
        let Some(first) = self.host_objects.first() else {
            return Ok(());
        };
        let modules = is_module(first);
        let mixed = flatten_value(value.clone())
            .iter()
            .any(|item| !matches!(item, Value::String(_)) && is_module(item) != modules);
        if mixed {
            return Err(refuse("formatting modules together with other objects"));
        }
        Ok(())
    }

    /// Run a module body in its own session state and collect what it exports.
    fn run_module_body(
        &mut self,
        module: &ScriptModule,
        body: &FunctionDef,
        arguments: Vec<Value>,
        path: Option<&Path>,
    ) -> Result<(Vec<Value>, Exports), EngineError> {
        self.loading.push(Loading::default());
        let environment = ScriptEnvironment::Module(module.clone());
        let result = self.in_script_environment(&environment, |engine| {
            if let Some(path) = path {
                engine.variables.set_script_path(path);
            }
            let caller_file = std::mem::replace(&mut engine.source_file, body.file.clone());
            let caller_trap = engine.trap.take();
            let output = engine.module_statements(body, arguments);
            engine.source_file = caller_file;
            engine.trap = caller_trap;
            let output = output?;
            let exports = match engine.loading.last() {
                Some(loading) if loading.explicit => loading.exports.clone(),
                _ => Exports {
                    functions: engine.functions.module_definitions(),
                    ..Exports::default()
                },
            };
            Ok((output, exports))
        });
        self.loading.pop();
        result
    }

    fn module_statements(
        &mut self,
        body: &FunctionDef,
        arguments: Vec<Value>,
    ) -> Result<Vec<Value>, EngineError> {
        let block = body.syntax()?;
        if !block.named_blocks.is_empty() {
            return Err(refuse("a module body with named blocks"));
        }
        let mut arguments = arguments.into_iter();
        let named: Vec<_> = body
            .parameters
            .iter()
            .map_while(|parameter| {
                arguments
                    .next()
                    .map(|value| (parameter.name.clone(), value))
            })
            .collect();
        let rest: Vec<_> = arguments.collect();
        self.bind_parameters(&body.parameters, &rest, &named)?;
        let saved = self.capture.replace(Vec::new());
        let flow = self.exec_block(&block.statements, &mut capture_sink());
        let mut output = std::mem::replace(&mut self.capture, saved).unwrap_or_default();
        match flow? {
            Flow::Normal | Flow::Return(None) => {}
            Flow::Return(Some(value)) => output.extend(flatten_value(value)),
            _ => return Err(refuse("break, continue or exit in a module body")),
        }
        Ok(output)
    }

    /// Define a module's exports in the importing session state.
    fn install_exports(&mut self, module: &ScriptModule, exports: &Exports, global: bool) {
        let in_module = !global && self.active_module.is_some();
        let name = module_name(module);
        for function in &exports.functions {
            let mut function = function.clone();
            let scope = if in_module { "script" } else { "global" };
            function.name = format!("{scope}:{}", function.name);
            self.functions.insert(function);
        }
        for (variable, object) in &exports.variables {
            self.variables
                .import_shared(usize::from(in_module), variable.clone(), object.clone());
        }
        for (alias, definition) in &exports.aliases {
            self.aliases.export(in_module, alias, definition, &name);
        }
    }

    /// Import-Module's table entry, command index and naming warnings.
    fn register_module(
        &mut self,
        module: &ScriptModule,
        path: Option<PathBuf>,
        exports: &Exports,
        check_names: bool,
    ) -> Result<(), EngineError> {
        let name = module_name(module);
        let names: Vec<String> = exports
            .functions
            .iter()
            .map(|function| function.name.clone())
            .collect();
        if check_names {
            self.warn_about_names(&name, &names)?;
        }
        self.module_functions
            .insert(name.to_ascii_lowercase(), names);
        let known = self.modules.iter().any(|entry| {
            matches!(entry, LoadedModule::Script(loaded) if loaded.module.as_ref() == Some(module))
        });
        if !known {
            startup::module_loaded(&name);
            self.modules.push(LoadedModule::Script(Box::new(Loaded {
                name,
                module: Some(module.clone()),
                path,
            })));
        }
        Ok(())
    }

    fn warn_about_names(&mut self, module: &str, names: &[String]) -> Result<(), EngineError> {
        let approved = rpsh_commands::verbs::all();
        let unapproved = names.iter().any(|name| {
            name.split_once('-').is_some_and(|(verb, _)| {
                !approved
                    .iter()
                    .any(|known| known.verb.eq_ignore_ascii_case(verb))
            })
        });
        let restricted = names.iter().any(|name| {
            let noun = name.split_once('-').map_or(name.as_str(), |(_, noun)| noun);
            noun.contains(|c| RESTRICTED.contains(c))
        });
        if !unapproved && !restricted {
            return Ok(());
        }
        let preference = self
            .variables
            .get("WarningPreference")
            .map_or_else(String::new, |value| value.to_string().to_ascii_lowercase());
        match preference.as_str() {
            "silentlycontinue" | "ignore" => return Ok(()),
            "" | "continue" => {}
            _ => return Err(refuse("this WarningPreference during a module import")),
        }
        if unapproved {
            self.host_notices.push(format!(
                "WARNING: The names of some imported commands from the module '{module}' include unapproved verbs that might make them less discoverable. To find the commands with unapproved verbs, run the Import-Module command again with the Verbose parameter. For a list of approved verbs, type Get-Verb."
            ));
        }
        if restricted {
            self.host_notices.push(
                "WARNING: Some imported command names contain one or more of the following restricted characters: # , ( ) {{ }} [ ] & - / \\ $ ^ ; : \" ' < > | ? @ ` * % + = ~"
                    .to_owned(),
            );
        }
        Ok(())
    }

    fn module_exports(&self, module: &ScriptModule) -> Option<Exports> {
        self.created_modules
            .iter()
            .find(|(known, _)| known == module)
            .map(|(_, exports)| exports.clone())
    }

    pub(super) fn new_module(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            match key.to_ascii_lowercase().as_str() {
                "returnresult" | "ascustomobject" => ArgumentBinding::Switch,
                other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
            }
        })?;
        let (mut name, mut block, mut values, mut result) = (None, None, Vec::new(), false);
        for (key, value) in named {
            match key.to_ascii_lowercase().as_str() {
                "name" => name = Some(value.to_string()),
                "scriptblock" => block = Some(value),
                "argumentlist" | "args" => values = flatten_value(value),
                "returnresult" => result = ops::is_true(&value),
                _ => return Err(refuse("this New-Module parameter")),
            }
        }
        let mut positional = positional.into_iter();
        let mut next = positional.next();
        if name.is_none()
            && block.is_none()
            && next
                .as_ref()
                .is_some_and(|value| !matches!(value, Value::ScriptBlock(_)))
        {
            name = next.map(|value| value.to_string());
            next = positional.next();
        }
        if block.is_none() {
            block = next.take();
        }
        if next.is_some() || positional.next().is_some() {
            return Err(refuse("this New-Module argument"));
        }
        let Some(Value::ScriptBlock(block)) = block else {
            return Err(refuse("New-Module without a script block"));
        };
        let name =
            name.unwrap_or_else(|| format!("__DynamicModule_{}", super::closure::dynamic_name()));
        let base = std::env::current_dir()
            .map_err(|_| refuse("New-Module without a current directory"))?;
        let path = base.join(super::closure::dynamic_name());
        let (path, base) = (path.to_string_lossy(), base.to_string_lossy());
        let module = self.new_script_module(description(&name, &path, &base, &Exports::default()));
        let body =
            FunctionDef::from_block_value(&block.bind(ScriptEnvironment::Module(module.clone())))?;
        let (output, exports) = match self.run_module_body(&module, &body, values, None) {
            Err(EngineError::Script(_)) => {
                return Err(refuse("an error in a New-Module script block"));
            }
            other => other?,
        };
        module.publish(description(&name, &path, &base, &exports));
        self.install_exports(&module, &exports, false);
        self.created_modules.push((module.clone(), exports));
        Ok(if result {
            output
        } else {
            vec![Value::Module(module)]
        })
    }

    pub(super) fn export_module_member(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let mut functions = strings(positional);
        let (mut variables, mut aliases) = (Vec::new(), Vec::new());
        for (key, value) in named {
            match key.to_ascii_lowercase().as_str() {
                "function" => functions.extend(strings(vec![value])),
                "variable" => variables.extend(strings(vec![value])),
                "alias" => aliases.extend(strings(vec![value])),
                // A script module has no cmdlets of its own to export.
                "cmdlet" => {}
                _ => return Err(refuse("this Export-ModuleMember parameter")),
            }
        }
        if self.active_module.is_none() {
            return Err(terminating(error(
                "Export-ModuleMember",
                "Modules_CanOnlyExecuteExportModuleMemberInsideAModule",
                "PermissionDenied: (:) [Export-ModuleMember], InvalidOperationException",
                "System.InvalidOperationException",
                "The Export-ModuleMember cmdlet can only be called from inside a module.",
            )));
        }
        if self.loading.is_empty() {
            return Err(refuse("Export-ModuleMember after the module has loaded"));
        }
        let functions: Vec<_> = self
            .functions
            .module_definitions()
            .into_iter()
            .filter(|function| matching(&functions, &function.name))
            .collect();
        let variables: Vec<_> = self
            .variables
            .module_names()
            .into_iter()
            .filter(|name| matching(&variables, name))
            .filter_map(|name| {
                let object = self.variables.expose(&format!("script:{name}"), &name)?;
                Some((name, object))
            })
            .collect();
        let aliases: Vec<_> = self
            .aliases
            .module_definitions()
            .into_iter()
            .filter(|(name, _)| matching(&aliases, name))
            .collect();
        let loading = self.loading.last_mut().expect("a module is loading");
        loading.explicit = true;
        let exports = &mut loading.exports;
        for function in functions {
            if !exports
                .functions
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&function.name))
            {
                exports.functions.push(function);
            }
        }
        for (name, object) in variables {
            if !exports
                .variables
                .iter()
                .any(|(known, _)| known.eq_ignore_ascii_case(&name))
            {
                exports.variables.push((name, object));
            }
        }
        for (name, definition) in aliases {
            if !exports
                .aliases
                .iter()
                .any(|(known, _)| known.eq_ignore_ascii_case(&name))
            {
                exports.aliases.push((name, definition));
            }
        }
        exports
            .functions
            .sort_by_cached_key(|function| function.name.to_ascii_lowercase());
        exports
            .variables
            .sort_by_cached_key(|(name, _)| name.to_ascii_lowercase());
        exports
            .aliases
            .sort_by_cached_key(|(name, _)| name.to_ascii_lowercase());
        Ok(Vec::new())
    }

    pub(super) fn import_module(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            match key.to_ascii_lowercase().as_str() {
                "force" | "passthru" | "global" | "disablenamechecking" => ArgumentBinding::Switch,
                other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
            }
        })?;
        let mut sources: Vec<Value> = pipeline.map_or_else(Vec::new, <[Value]>::to_vec);
        sources.extend(positional.into_iter().flat_map(flatten_value));
        let mut options = ImportOptions::default();
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "name" | "moduleinfo" => sources.extend(flatten_value(value.clone())),
                "force" => options.force = ops::is_true(value),
                "passthru" => options.pass_thru = ops::is_true(value),
                "global" => options.global = ops::is_true(value),
                "disablenamechecking" => options.unchecked = ops::is_true(value),
                "argumentlist" | "args" => options.arguments = flatten_value(value.clone()),
                "erroraction" | "ea" => {}
                _ => return Err(refuse("this Import-Module parameter")),
            }
        }
        if sources.is_empty() {
            return Err(refuse("Import-Module without a name"));
        }
        let mut outputs = Vec::new();
        for source in sources {
            if let Value::Module(module) = &source {
                let Some(exports) = self.module_exports(module) else {
                    return Err(refuse("importing this module object"));
                };
                self.install_exports(module, &exports, options.global);
                self.register_module(module, None, &exports, !options.unchecked)?;
                if options.pass_thru {
                    outputs.push(source);
                }
                continue;
            }
            let path = source.to_string();
            if let Some(module) = MODULES
                .iter()
                .find(|module| path.eq_ignore_ascii_case(module.name))
            {
                if options.pass_thru || options.global || !options.arguments.is_empty() {
                    return Err(refuse("built-in module import options"));
                }
                self.import_builtin(module);
                continue;
            }
            let path = if path.contains(['*', '?']) {
                let mut matches = expand_glob(&path);
                if matches.len() != 1 {
                    return Err(RuntimeError::Script {
                        id: "Modules_InvalidModulePath",
                        category: format!(
                            "InvalidArgument: ({path}:String) [Import-Module], ArgumentException"
                        ),
                        exception_type: "System.ArgumentException",
                        message: "The path cannot be processed because it resolved to more than one file; only one file at a time can be processed.".to_owned(),
                    }
                    .into());
                }
                matches.remove(0)
            } else {
                path
            };
            if let Some(module) = self.import_file(&path, &options, &named)?
                && options.pass_thru
            {
                outputs.push(Value::Module(module));
            }
        }
        Ok(outputs)
    }

    fn import_file(
        &mut self,
        given: &str,
        options: &ImportOptions,
        named: &[(String, Value)],
    ) -> Result<Option<ScriptModule>, EngineError> {
        let missing = |engine: &mut Self| {
            let exception = Value::object(vec![
                ("__TypeName".into(), text("System.IO.FileNotFoundException")),
                (
                    "Message".into(),
                    text(&format!(
                        "The specified module '{given}' was not loaded because no valid module file was found in any module directory."
                    )),
                ),
                ("InnerException".into(), Value::Null),
            ]);
            let message = super::member(&exception, "Message")?.to_string();
            let record = errors::record_with_exception(
                "Modules_ModuleNotFound,Microsoft.PowerShell.Commands.ImportModuleCommand",
                &format!(
                    "ResourceUnavailable: ({given}:String) [Import-Module], FileNotFoundException"
                ),
                exception,
                &message,
                text(given),
            );
            engine.cmdlet_result::<()>(Err(terminating(record)), named)?;
            Ok::<_, EngineError>(None)
        };
        let mut path = PathBuf::from(expand_home(given));
        if path.is_dir() {
            let Some(stem) = path.file_name().map(ToOwned::to_owned) else {
                return Err(refuse("importing this directory"));
            };
            let stem = stem.to_string_lossy().into_owned();
            if path.join(format!("{stem}.psd1")).is_file() {
                return Err(refuse("importing a module manifest"));
            }
            path = path.join(format!("{stem}.psm1"));
        } else if path.extension().is_none() && !path.is_file() {
            let manifest = path.with_extension("psd1");
            path = if manifest.is_file() {
                manifest
            } else {
                path.with_extension("psm1")
            };
        }
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        if !path.is_file() {
            return missing(self);
        }
        match extension.as_deref() {
            Some("psm1") => {}
            Some("ps1") => return self.import_script(&path).map(|()| None),
            Some("psd1") => return Err(refuse("importing a module manifest")),
            _ => return Err(refuse("importing this kind of file")),
        }
        let path = super::localized_data::full_path(&path);
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let loaded = self.modules.iter().find_map(|entry| match entry {
            LoadedModule::Script(loaded) if loaded.path.as_deref() == Some(path.as_path()) => {
                loaded.module.clone()
            }
            _ => None,
        });
        if let Some(module) = loaded {
            if !options.force {
                let exports = self.module_exports(&module).unwrap_or_default();
                self.install_exports(&module, &exports, options.global);
                return Ok(Some(module));
            }
            self.remove_loaded(&name);
        }
        let bytes = std::fs::read(&path).map_err(|_| refuse("an unreadable module file"))?;
        let source = encoding::decode_with_bom(&bytes).into_owned();
        let mut body = FunctionDef::from_script_block(parse(&source)?);
        body.file = Some(path.to_string_lossy().as_ref().into());
        let shown = path.to_string_lossy();
        let base = path
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned())
            .unwrap_or_default();
        let module = self.new_script_module(description(&name, &shown, &base, &Exports::default()));
        let result = self.run_module_body(&module, &body, options.arguments.clone(), Some(&path));
        let (_, exports) = match result {
            Err(EngineError::Script(failure)) => {
                return Err(EngineError::Script(failure.with_id_suffix(
                    ",Microsoft.PowerShell.Commands.ImportModuleCommand",
                )));
            }
            other => other?,
        };
        module.publish(description(&name, &shown, &base, &exports));
        self.install_exports(&module, &exports, options.global);
        self.register_module(&module, Some(path), &exports, !options.unchecked)?;
        self.created_modules.push((module.clone(), exports));
        Ok(Some(module))
    }

    /// Import-Module of a `.ps1` runs it in the caller's session state.
    fn import_script(&mut self, path: &Path) -> Result<(), EngineError> {
        let source =
            std::fs::read_to_string(path).map_err(|_| refuse("an unreadable module script"))?;
        let script = parse(&source)?;
        let before: std::collections::HashSet<String> = self.functions.keys().cloned().collect();
        self.exec_block(&script.statements, &mut capture_sink())?;
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let added: Vec<String> = self
            .functions
            .keys()
            .filter(|function| !before.contains(*function))
            .cloned()
            .collect();
        self.module_functions
            .insert(name.to_ascii_lowercase(), added);
        if !self
            .modules
            .iter()
            .any(|module| module.name().eq_ignore_ascii_case(&name))
        {
            startup::module_loaded(&name);
            self.modules
                .push(LoadedModule::Script(Box::new(Loaded::script(name))));
        }
        Ok(())
    }

    /// Take every module of this name out of the table with what it exported.
    fn remove_loaded(&mut self, target: &str) -> bool {
        let mut removed = Vec::new();
        let mut index = 0;
        while index < self.modules.len() {
            if self.modules[index].name().eq_ignore_ascii_case(target) {
                removed.push(self.modules.remove(index));
            } else {
                index += 1;
            }
        }
        let found = !removed.is_empty();
        for entry in removed {
            match entry {
                LoadedModule::Builtin(module) => self.aliases.unload(module),
                LoadedModule::Script(loaded) => self.remove_script(*loaded),
            }
        }
        found
    }

    fn remove_script(&mut self, loaded: Loaded) {
        let functions = self
            .module_functions
            .remove(&loaded.name.to_ascii_lowercase())
            .unwrap_or_default();
        let Some(module) = loaded.module else {
            for function in functions {
                self.functions.remove(&function);
            }
            return;
        };
        for function in functions {
            let function = function.to_ascii_lowercase();
            if self
                .functions
                .get(&function)
                .is_some_and(|found| found.environment == ScriptEnvironment::Module(module.clone()))
            {
                self.functions.remove(&function);
            }
        }
        let exports = self.module_exports(&module).unwrap_or_default();
        for (variable, _) in exports.variables {
            let scope = usize::from(self.active_module.is_some());
            self.variables.remove_shared(scope, &variable);
        }
        for (alias, _) in exports.aliases {
            if self
                .aliases
                .get(&alias)
                .is_some_and(|found| found.owner == Some(loaded.name.as_str()))
            {
                self.aliases.remove(&alias);
            }
        }
    }

    pub(super) fn remove_module(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, |key| {
            match key.to_ascii_lowercase().as_str() {
                "force" => ArgumentBinding::Switch,
                other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
            }
        })?;
        let mut sources: Vec<Value> = pipeline.map_or_else(Vec::new, <[Value]>::to_vec);
        sources.extend(positional.into_iter().flat_map(flatten_value));
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "name" | "moduleinfo" => sources.extend(flatten_value(value.clone())),
                "force" | "erroraction" | "ea" => {}
                _ => return Err(refuse("this Remove-Module parameter")),
            }
        }
        if sources.is_empty() {
            return Err(refuse("Remove-Module without a name"));
        }
        for source in sources {
            let (name, wildcard) = match &source {
                Value::Module(module) => (module_name(module), false),
                Value::Object(entries) => (
                    entries
                        .iter()
                        .find(|(key, _)| key == "Name")
                        .map(|(_, value)| value.to_string())
                        .ok_or_else(|| refuse("removing this module object"))?,
                    false,
                ),
                other => {
                    let name = other.to_string();
                    let wildcard = name.contains(['*', '?']);
                    (name, wildcard)
                }
            };
            let targets: Vec<String> = if wildcard {
                self.modules
                    .iter()
                    .map(LoadedModule::name)
                    .filter(|module| ops::wildcard_match(module, &name, false))
                    .map(str::to_owned)
                    .collect()
            } else {
                vec![name]
            };
            for target in targets {
                if !self.remove_loaded(&target) && !wildcard {
                    let failure = terminating(error(
                        "Remove-Module",
                        "Modules_NoModulesRemoved",
                        "ResourceUnavailable: (:) [Remove-Module], InvalidOperationException",
                        "System.InvalidOperationException",
                        "No modules were removed. Verify that the specification of modules to remove is correct and those modules exist in the runspace.",
                    ));
                    self.cmdlet_result::<()>(Err(failure), &named)?;
                }
            }
        }
        Ok(Vec::new())
    }
}

#[derive(Debug, Default)]
struct ImportOptions {
    force: bool,
    pass_thru: bool,
    global: bool,
    unchecked: bool,
    arguments: Vec<Value>,
}
