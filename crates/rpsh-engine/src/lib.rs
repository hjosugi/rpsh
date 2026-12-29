//! PowerShell execution engine.
//!
//! Upstream: `src/System.Management.Automation/engine` — the compiler
//! (`parser/Compiler.cs`), the interpreter, session state, command discovery,
//! parameter binding and the pipeline. Nushell analogue: `nu-engine`.
//!
//! # Status
//!
//! A tree-walking evaluator for the walking skeleton. There is no session
//! state yet, so constructing an [`Engine`] costs nothing; DESIGN.md §4
//! requires that this stays true as state is added, by building each table
//! on first use.

mod alias_files;
mod aliases;
mod array_list;
mod child_process;
mod classes;
mod clixml;
mod closure;
mod cmdlet;
mod cmdlet_params;
mod command_arguments;
mod constraint;
mod content;
mod convert_path;
mod convert_to_xml;
mod data_file;
mod dictionary_view;
mod element_assign;
mod encoding;
mod enum_table;
mod environment;
mod errors;
mod events;
mod exception_types;
mod execution_policy;
mod expression;
mod file_guard;
mod format_custom;
mod format_hex;
mod format_views;
mod format_wide;
mod fs_item;
mod fs_paths;
mod function_drive;
mod functions;
mod get_command;
mod globalization;
mod group_info;
mod hashtable;
mod help;
mod history;
mod input;
mod invocation;
mod invoke_context;
mod item_property;
mod item_property_changes;
mod jobs;
mod join_path;
mod json_write;
mod localized_data;
mod location;
mod manifest;
mod parameter_attributes;
mod parameter_gate;
use item_property_changes::Change;
mod metadata;
mod method_error;
mod native;
mod preferences;
mod process;
mod process_control;
mod secure_string;
mod test_connection;
use process_control::Control;
mod progress;
mod protected_variables;
mod proxy_command;
mod ps_variable;
mod read_host;
mod redirection;
mod regex_ops;
use regex_ops::{regex_match, regex_replace, regex_split};
mod script_methods;
mod script_module;
mod select_string;
mod session_files;
mod sorting;
pub mod startup;
mod streams;
mod strict_mode;
mod string_compare;
mod string_search;
#[cfg(unix)]
mod switch_process;
mod variables;
mod wildcards;
mod write_error;
mod xml_reader;
pub use jobs::HOST_SWITCH as JOB_HOST_SWITCH;

use aliases::Aliases;
use command_arguments::{CallArgument, PreparedArguments};
use encoding::Encoding;
pub use errors::ScriptException;
use errors::{error_record, is_error_record};
use function_drive::Command as ProviderCommand;
use invocation::{CallTarget, PipelineStage, ScriptCall, StageCommand};
use method_error::{ambiguous_overload, overload_error};
use native::NativeOutput;
use redirection::{OutputTarget, record_prefix};
use startup::Stage;
use std::collections::HashMap;
use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use variables::Variables;

use rpsh_commands::{BuiltinModule, MODULES};
use rpsh_format::{CommandTableItem, command_table};
use rpsh_runtime::format_timespan;
use rpsh_runtime::{Object, PsString, RuntimeError, Value, ops};
use rpsh_syntax::{
    AssignmentValue, BinaryOp, ChainOperator, CommandArgument, Expr, ExprKind, InvocationOperator,
    MethodDef, NumberLiteral, Parameter, ParseError, PipelineChain, PipelineCommand, PropertyDef,
    ScriptBlockAst, Statement, SwitchClause, UnaryOp, parse,
};

/// Runs scripts.
#[derive(Debug, Default)]
pub struct Engine {
    variables: Variables,
    statement_span: Option<rpsh_syntax::Span>,
    source_file: Option<PsString>,
    /// The name of the running function or script, empty for a script block.
    caller_name: Option<String>,
    /// The script text under execution, for ConciseView diagnostics of
    /// non-terminating errors.
    script_text: Option<PsString>,
    active_module: Option<rpsh_runtime::ScriptModule>,
    suspended_global: Option<Box<closure::Frames>>,
    help_topics: Option<Box<help::topics::Cache>>,
    functions: functions::Functions,
    last_failed: bool,
    /// Whether the active cmdlet wrote a non-terminating error.
    cmdlet_has_errors: bool,
    /// The console host can hand its actual descriptors to native children.
    /// Embedded engines continue to use the caller's Write implementation.
    console_stdio: bool,
    non_interactive: bool,
    command_paths: native::LookupPaths,
    /// While running a pipeline stage, output is collected here instead of
    /// being written to the host.
    capture: Option<Vec<Value>>,
    /// The active `trap` block of the function being run.
    trap: Option<Vec<Statement>>,
    /// How many pipelines are being run for their value.
    collecting: u32,
    /// How many callers wait for an error instead of letting the script go on.
    error_propagates: u32,
    /// The `-ErrorVariable` lists of the cmdlets now running.
    error_captures: Vec<rpsh_runtime::ArrayList>,
    /// The parameter the function being entered binds pipeline input to.
    pipeline_parameter: Option<(String, Parameter)>,
    /// In a class method, `return` gives the value instead of writing it.
    in_method: bool,
    /// How many enclosing blocks have a `trap` for it.
    trap_depth: u32,
    /// The `-ErrorAction` of the command that is running.
    command_error_action: Option<String>,
    /// The active catch or trap for a bare rethrow.
    current_exception: Option<ScriptException>,
    /// Objects written to the host, formatted as one table at the end.
    host_objects: Vec<Value>,
    /// ShouldProcess notices belong to the host, independently of success output.
    /// Host text waiting to be written, line ends included.
    host_notices: Vec<String>,
    /// The blank line that opens the waiting table has been written.
    table_opened: bool,
    /// How the current command's stream is redirected.
    stream_route: Option<streams::Route>,
    /// Out-Default opens an implicit list once per format stream, even
    /// when individual strings appear between its objects.
    host_list_started: bool,
    // ConsoleHost keeps its text writer once the first host value is rendered.
    // Native stdout bypasses that writer and does not select its encoding.
    host_encoding: Option<Encoding>,
    /// The generator Get-Random draws from; -SetSeed replaces it.
    random: Option<RandomGenerator>,
    /// User-defined PowerShell classes.
    classes: HashMap<String, ClassDef>,
    /// Session aliases shared by command discovery, dispatch, and the provider.
    aliases: Aliases,
    modules: Vec<LoadedModule>,
    /// Functions introduced by each imported module.
    module_functions: HashMap<String, Vec<String>>,
    /// Module bodies being run, innermost last.
    loading: Vec<script_module::Loading>,
    /// Every script module of the session with what it exports.
    created_modules: Vec<(rpsh_runtime::ScriptModule, script_module::Exports)>,
    events: events::Events,
    /// Set while running a background job: output records go to the parent.
    job_host: bool,
    /// The job wrote a message its parent cannot show.
    job_messages: bool,
    /// Locations saved by Push-Location.
    locations: Vec<std::path::PathBuf>,
    /// True when a typed host value was written, so the format stream gets a
    /// final blank line.
    host_text: bool,
    strict: strict_mode::State,
    history: history::State,
}

#[derive(Debug)]
enum LoadedModule {
    Script(Box<script_module::Loaded>),
    Builtin(&'static BuiltinModule),
}

impl LoadedModule {
    fn name(&self) -> &str {
        match self {
            Self::Script(loaded) => &loaded.name,
            Self::Builtin(module) => module.name,
        }
    }

    fn value(&self) -> Value {
        if let Self::Script(loaded) = self
            && let Some(module) = &loaded.module
        {
            return Value::Module(module.clone());
        }
        let mut entries = vec![
            ("Name".to_owned(), Value::String(self.name().into())),
            (
                "__TypeName".to_owned(),
                Value::String("System.Management.Automation.PSModuleInfo".into()),
            ),
            ("__Text".to_owned(), Value::String(self.name().into())),
        ];
        let kind = match self {
            Self::Script(_) => "Script",
            Self::Builtin(module) => {
                entries.push((
                    "Version".to_owned(),
                    version_value(module.version.to_owned()),
                ));
                "Manifest"
            }
        };
        entries.push(("ModuleType".to_owned(), Value::String(kind.into())));
        Value::object(entries)
    }
}

#[derive(Debug, Clone)]
struct ClassDef {
    name: String,
    base: Option<String>,
    properties: Vec<PropertyDef>,
    constructors: Vec<MethodDef>,
    methods: Vec<MethodDef>,
}

/// .NET's seeded `System.Random` (the subtractive generator).
#[derive(Debug, Clone)]
struct RandomGenerator {
    seed_array: [i32; 56],
    inext: i32,
    inextp: i32,
}

impl RandomGenerator {
    fn new(seed: i32) -> Self {
        const MBIG: i32 = i32::MAX;
        const MSEED: i32 = 161803398;
        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN {
            i32::MAX
        } else {
            seed.abs()
        };
        let mut mj = MSEED.wrapping_sub(subtraction);
        seed_array[55] = mj;
        let mut mk = 1;
        for i in 1..55 {
            let ii = (21 * i) % 55;
            seed_array[ii as usize] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(MBIG);
            }
            mj = seed_array[ii as usize];
        }
        for _ in 1..5 {
            for i in 1..56 {
                seed_array[i] = seed_array[i].wrapping_sub(seed_array[1 + (i + 30) % 55]);
                if seed_array[i] < 0 {
                    seed_array[i] = seed_array[i].wrapping_add(MBIG);
                }
            }
        }
        RandomGenerator {
            seed_array,
            inext: 0,
            inextp: 21,
        }
    }

    fn next_value(&mut self) -> i32 {
        loop {
            let mut bytes = [0u8; 4];
            for byte in &mut bytes {
                *byte = self.sample() as u8;
            }
            let value = i32::from_le_bytes(bytes);
            if value != i32::MAX {
                return if value < 0 {
                    value.wrapping_add(i32::MAX)
                } else {
                    value
                };
            }
        }
    }

    fn next_double(&mut self) -> f64 {
        f64::from(self.next_value()) / f64::from(i32::MAX)
    }

    fn next_max(&mut self, maximum: i32) -> i32 {
        (self.next_double() * f64::from(maximum)) as i32
    }

    fn next_range(&mut self, minimum: i32, maximum: i32) -> i32 {
        let range = i64::from(maximum) - i64::from(minimum);
        (self.next_double() * range as f64) as i32 + minimum
    }

    fn sample(&mut self) -> i32 {
        const MBIG: i32 = i32::MAX;
        let mut inext = self.inext;
        let mut inextp = self.inextp;
        inext += 1;
        if inext >= 56 {
            inext = 1;
        }
        inextp += 1;
        if inextp >= 56 {
            inextp = 1;
        }
        let mut value =
            self.seed_array[inext as usize].wrapping_sub(self.seed_array[inextp as usize]);
        if value == MBIG {
            value -= 1;
        }
        if value < 0 {
            value = value.wrapping_add(MBIG);
        }
        self.seed_array[inext as usize] = value;
        self.inext = inext;
        self.inextp = inextp;
        value
    }
}

fn random_result(
    generator: &mut RandomGenerator,
    positional: &[Value],
    named: &[(String, Value)],
    input: &[Value],
) -> Result<Vec<Value>, EngineError> {
    let object = function_drive::option(named, &["inputobject"]);
    // A single positional value is the maximum; a collection is the input.
    let by_position = positional
        .first()
        .filter(|value| value.sequence().is_none() && object.is_none() && input.is_empty());
    let maximum = function_drive::option(named, &["maximum"]).or(by_position);
    let minimum = function_drive::option(named, &["minimum"]);
    if maximum.is_some() || minimum.is_some() {
        if object.is_some() || !input.is_empty() {
            return Err(RuntimeError::NotImplemented {
                feature: "Get-Random with a range and input",
            }
            .into());
        }
        let count = function_drive::option(named, &["count"])
            .map_or(Ok(1), convert_int32)?
            .max(0);
        let empty_range = RuntimeError::NotImplemented {
            feature: "Get-Random with an empty range",
        };
        let fraction = [minimum, maximum]
            .into_iter()
            .flatten()
            .any(|bound| matches!(bound.base_value(), Value::Double(_)));
        if fraction {
            let minimum = minimum.map_or(Ok(0.0), convert_double)?;
            let maximum = maximum.map_or(Ok(f64::from(i32::MAX)), convert_double)?;
            if minimum.partial_cmp(&maximum) != Some(std::cmp::Ordering::Less) {
                return Err(empty_range.into());
            }
            return Ok((0..count)
                .map(|_| Value::Double(minimum + generator.next_double() * (maximum - minimum)))
                .collect());
        }
        let minimum = minimum.map_or(Ok(0), convert_int32)?;
        let maximum = maximum.map_or(Ok(i32::MAX), convert_int32)?;
        if minimum >= maximum {
            return Err(empty_range.into());
        }
        return Ok((0..count)
            .map(|_| {
                Value::Int32(if minimum == 0 {
                    generator.next_max(maximum)
                } else {
                    generator.next_range(minimum, maximum)
                })
            })
            .collect());
    }
    let input = named
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
        .map(|(_, value)| value.clone())
        .or_else(|| positional.first().cloned())
        .or_else(|| {
            if input.is_empty() {
                None
            } else {
                Some(Value::array(input.to_vec()))
            }
        });
    if let Some(input) = input {
        let items = flatten_value(input);
        if named
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("shuffle") && ops::is_true(value))
        {
            let mut items = items;
            let length = items.len();
            let mut outputs = Vec::with_capacity(length);
            for index in 0..length {
                let pick = generator.next_range(index as i32, length as i32) as usize;
                outputs.push(items[pick].clone());
                if index != pick {
                    items[pick] = items[index].clone();
                }
            }
            return Ok(outputs);
        }
        let count = named
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("count"))
            .map_or(Ok(1), |(_, count)| convert_int32(count))?
            .max(1) as usize;
        let count = count.min(items.len());
        let mut chosen: Vec<Value> = items[..count].to_vec();
        for (index, item) in items.iter().enumerate().skip(count) {
            if generator.next_range(0, index as i32 + 1) < count as i32 {
                let replace = generator.next_range(0, count as i32) as usize;
                chosen[replace] = item.clone();
            }
        }
        let mut output = Vec::new();
        for i in 0..count {
            let j = generator.next_range(i as i32, count as i32) as usize;
            output.push(chosen[j].clone());
            if i != j {
                chosen[j] = chosen[i].clone();
            }
        }
        return Ok(output);
    }
    Ok(vec![Value::Int32(generator.next_max(i32::MAX))])
}

type BoundArguments = (Vec<Value>, Vec<(String, Value)>);

#[derive(PartialEq)]
enum ArgumentBinding {
    Named,
    Switch,
    Unbound,
}

#[derive(Debug, Clone)]
struct FunctionDef {
    name: String,
    source: std::rc::Rc<str>,
    file: Option<PsString>,
    environment: rpsh_runtime::ScriptEnvironment,
    live_source: std::cell::OnceCell<rpsh_runtime::ArrayList>,
    parameters: Vec<Parameter>,
    block: std::rc::Rc<std::cell::OnceCell<ScriptBlockAst>>,
    private: bool,
    filter: bool,
    /// It has `[CmdletBinding()]` or a `[Parameter()]`.
    advanced: bool,
    /// For a module function, the mode its module body chose. It runs under
    /// that alone, never the caller's or the global one.
    module_strict: Option<Option<u8>>,
}

fn command_name(name: &str) -> &str {
    if let Some((module, command)) = name.split_once('\\')
        && module.eq_ignore_ascii_case("Microsoft.PowerShell.Core")
        && rpsh_commands::CORE_CMDLETS
            .binary_search(&command.to_ascii_lowercase().as_str())
            .is_ok()
    {
        command
    } else {
        name
    }
}

#[derive(Debug)]
pub enum EngineError {
    /// The script was refused before anything ran.
    Parse(ParseError),
    /// The script stopped part-way. Output written so far stays written.
    Runtime(RuntimeError),
    /// A PowerShell error that terminated the enclosing block.
    Script(ScriptException),
    /// Writing to the output stream failed.
    Io(io::Error),
    #[doc(hidden)]
    Control(ScriptControl),
}

/// Nonlocal script control during evaluation of a method or expression.
#[doc(hidden)]
#[derive(Debug)]
pub struct ScriptControl(Flow);

impl EngineError {
    /// The label of the missing feature, when that is why the script failed.
    pub fn missing_feature(&self) -> Option<&'static str> {
        match self {
            Self::Parse(error) => Some(error.feature()),
            Self::Runtime(error) => Some(error.feature()),
            Self::Io(_) | Self::Script(_) | Self::Control(_) => None,
        }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(error) => error.fmt(f),
            Self::Runtime(error) => error.fmt(f),
            Self::Script(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
            Self::Control(signal) => write!(f, "script control flow: {:?}", signal.0),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<ParseError> for EngineError {
    fn from(error: ParseError) -> Self {
        Self::Parse(error)
    }
}

impl From<RuntimeError> for EngineError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

impl From<io::Error> for EngineError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl Engine {
    pub fn new() -> Self {
        Stage::Session.enter();
        Self::default()
    }

    /// Use the process's standard streams for native commands that inherit them.
    pub fn for_console() -> Self {
        Self::for_console_with_mode(false)
    }

    /// Initialize a real console host, optionally disallowing prompts.
    pub fn for_console_with_mode(non_interactive: bool) -> Self {
        Stage::Session.enter();
        Self {
            console_stdio: true,
            non_interactive,
            ..Self::default()
        }
    }

    /// Parses `source` in full, then runs it, writing what reaches the end of
    /// the pipeline to `out`. Returns the process exit code: the argument of
    /// `exit`, or 0 when the script runs to its end.
    pub fn run_script(&mut self, source: &str, out: &mut dyn Write) -> Result<i32, EngineError> {
        self.run_script_with(source, &[], None, out)
    }

    /// ConsoleHost's -Command mode returns 1 when its final pipeline failed.
    pub fn run_command_text(
        &mut self,
        source: &str,
        out: &mut dyn Write,
    ) -> Result<i32, EngineError> {
        Stage::Parse.enter();
        let script = parse(source)?;
        self.variables.set_invocation(&[], None);
        self.run_ast_with_status(&script, out, true)
    }

    /// Runs a script file or command with its arguments and path, so `param`,
    /// `$args`, `$PSScriptRoot` and `$PSCommandPath` work.
    pub fn run_script_with(
        &mut self,
        source: &str,
        args: &[String],
        script_path: Option<&std::path::Path>,
        out: &mut dyn Write,
    ) -> Result<i32, EngineError> {
        Stage::Parse.enter();
        let mut script = parse(source)?;
        let path = script_path.map(|path| path.canonicalize().unwrap_or_else(|_| path.to_owned()));
        let file = path.as_ref().map(|p| p.to_string_lossy().as_ref().into());
        self.variables.set_invocation(args, path);
        let caller = std::mem::replace(&mut self.source_file, file);
        let script_text = self.script_text.replace(source.to_owned().into());
        let result = script_path
            .map_or(Ok(()), |path| {
                self.bind_script_file(&mut script, args, path)
            })
            .and_then(|()| self.run_ast(&script, out));
        self.script_text = script_text;
        self.source_file = caller;
        result
    }

    /// Binds `-File` arguments to the script's `param` block by name and
    /// position, and takes the block out of what runs.
    fn bind_script_file(
        &mut self,
        script: &mut ScriptBlockAst,
        args: &[String],
        path: &std::path::Path,
    ) -> Result<(), EngineError> {
        if !matches!(script.statements.first(), Some(Statement::Param { .. })) {
            return Ok(());
        }
        let Statement::Param {
            parameters,
            cmdlet_binding,
            ..
        } = script.statements.remove(0)
        else {
            return Ok(());
        };
        let command = path.file_name().unwrap_or_default().to_string_lossy();
        let advanced = parameter_attributes::is_advanced(cmdlet_binding, &parameters);
        let (unbound, named) = command_arguments::bind_arguments(
            command_arguments::script_arguments(args)?,
            &parameters,
            &command,
            advanced,
        )?;
        parameter_attributes::check_mandatory(&parameters, &named, false, &command)?;
        self.bind_parameters(&parameters, &unbound, &named, &command)
    }

    /// Runs an already parsed script. For a caller that keeps the AST, this
    /// separates parsing from execution, as upstream's `ScriptBlock` does.
    pub fn run_ast(
        &mut self,
        script: &ScriptBlockAst,
        out: &mut dyn Write,
    ) -> Result<i32, EngineError> {
        self.run_ast_with_status(script, out, false)
    }

    fn run_ast_with_status(
        &mut self,
        script: &ScriptBlockAst,
        out: &mut dyn Write,
        command_mode: bool,
    ) -> Result<i32, EngineError> {
        let flow = self.exec_block(&script.statements, out).and_then(|flow| {
            if matches!(flow, Flow::Normal) && !script.named_blocks.is_empty() {
                let input = (self.console_stdio
                    && !std::io::IsTerminal::is_terminal(&std::io::stdin())
                    && script.uses_pipeline_input())
                .then_some(input::Records::Console { after_cr: false });
                self.execute_named_blocks(script, false, input, out)
            } else {
                Ok(flow)
            }
        });
        if matches!(flow, Ok(_) | Err(EngineError::Script(_))) {
            self.run_event_actions()?;
        }
        self.flush_host(out)?;
        self.host_list_started = false;
        if self.host_text {
            self.write_host(out, format_args!("\n"))?;
            self.host_text = false;
        }
        let implicit_exit = i32::from(command_mode && self.last_failed);
        match flow? {
            Flow::Normal => Ok(implicit_exit),
            Flow::Exit(code) => Ok(code),
            Flow::Return(value) => {
                if let Some(value) = value {
                    self.write_value(value, out)?;
                }
                Ok(implicit_exit)
            }
            // `break` and `continue` outside a loop end the script quietly, as
            // upstream's top-level script block does.
            Flow::Break(_) | Flow::Continue(_) => Ok(0),
        }
    }

    fn restore_variables(&mut self, mut saved: Variables) {
        saved.restore_session(&mut self.variables);
        self.variables = saved;
    }

    fn exec_block(
        &mut self,
        statements: &[Statement],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        self.exec_statements(statements, out, true)
    }

    /// `continues` is false for the pipeline of a `( )`, whose error ends the
    /// statement around it.
    fn exec_statements(
        &mut self,
        statements: &[Statement],
        out: &mut dyn Write,
        continues: bool,
    ) -> Result<Flow, EngineError> {
        // A trap serves its whole statement block, wherever it is written.
        let mut traps = statements.iter().filter_map(|statement| match statement {
            Statement::Trap { body, .. } => Some(body),
            _ => None,
        });
        let Some(body) = traps.next() else {
            return self.run_statements(statements, out, continues, false);
        };
        if traps.next().is_some() {
            return Err(RuntimeError::NotImplemented {
                feature: "more than one trap in a block",
            }
            .into());
        }
        let outer = self.trap.replace(body.clone());
        // Blocks and calls inside this one hand their errors up to it.
        self.trap_depth += 1;
        let result = self.run_statements(statements, out, continues, true);
        self.trap_depth -= 1;
        self.trap = outer;
        result
    }

    fn run_statements(
        &mut self,
        statements: &[Statement],
        out: &mut dyn Write,
        continues: bool,
        traps: bool,
    ) -> Result<Flow, EngineError> {
        for statement in statements {
            let caller_span = self.statement_span.replace(statement.span());
            let result = self.exec_statement(statement, out);
            if result.is_err() {
                self.declare_failed_assignment(statement);
            }
            let result = result.map_err(|err| self.record_exception(err, statement.span()));
            self.statement_span = caller_span;
            match result {
                Ok(Flow::Normal) => {}
                Err(EngineError::Control(signal)) => return Ok(signal.0),
                Err(EngineError::Script(mut error)) if traps => {
                    let trap = self.trap.take().expect("active trap");
                    let flow = self.handle_exception(&error, &trap, out);
                    self.trap = Some(trap);
                    // $? stays false however the trap body went.
                    self.last_failed = true;
                    match flow? {
                        Flow::Continue(_) => {}
                        Flow::Break(_) => {
                            return Err(EngineError::Script(error.terminating()));
                        }
                        Flow::Normal => {
                            if !continues || !self.report_handled_error(&mut error)? {
                                return Err(EngineError::Script(error));
                            }
                        }
                        other => return Ok(other),
                    }
                }
                Err(EngineError::Script(mut error)) => {
                    if !continues || !self.report_statement_error(&mut error)? {
                        return Err(EngineError::Script(error));
                    }
                }
                result => return result,
            }
        }
        Ok(Flow::Normal)
    }

    fn exec_statement(
        &mut self,
        statement: &Statement,
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        match statement {
            Statement::Expression(expr) => {
                let value = self.eval_pipeline_expression(expr)?;
                if !matches!(
                    expr.kind,
                    ExprKind::Unary {
                        op: UnaryOp::Increment
                            | UnaryOp::Decrement
                            | UnaryOp::PostIncrement
                            | UnaryOp::PostDecrement,
                        ..
                    }
                ) {
                    self.write_value(value, out)?;
                }
                Ok(Flow::Normal)
            }
            Statement::Constrain {
                type_name,
                name,
                assignment,
                ..
            } => {
                if !constraint::supported(type_name) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "a variable constrained to this type",
                    }
                    .into());
                }
                let key = strip_scope(name);
                let previous = self.variables.set_type(name, key, Some(type_name.clone()));
                let result = self.exec_statement(assignment, out);
                if result.is_err() {
                    self.variables.set_type(name, key, previous);
                }
                result
            }
            Statement::CoalesceAssign { name, value, .. } => {
                if self.read_for_assignment(name)?.is_null_like() {
                    let value = self.eval_expression(value)?;
                    self.assign_variable(name, value)?;
                }
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::AppendAssign { name, value, .. } => {
                let value = self.eval_expression(value)?;
                let old = self.read_for_assignment(name)?;
                let updated = ops::add(&old, &value)?;
                self.assign_variable(name, updated)?;
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::CompoundAssign {
                name, op, value, ..
            } => {
                let value = self.eval_expression(value)?;
                let old = self.read_for_assignment(name)?;
                let updated = match op {
                    BinaryOp::Subtract => ops::subtract(&old, &value)?,
                    BinaryOp::Multiply => ops::multiply(&old, &value)?,
                    BinaryOp::Divide => ops::divide(&old, &value)?,
                    BinaryOp::Remainder => ops::remainder(&old, &value)?,
                    _ => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "this compound assignment operator",
                        }
                        .into());
                    }
                };
                self.assign_variable(name, updated)?;
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::Assign { name, value, .. } => {
                let value = self.eval_pipeline_expression(value)?;
                self.assign_variable(name, value)?;
                Ok(Flow::Normal)
            }
            Statement::MemberAssign {
                target,
                name,
                value,
                ..
            } => {
                let value = self.eval_expression(value)?;
                self.assign_property(
                    target,
                    name,
                    value,
                    "member assignment on a value that is not an object",
                )?;
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::StaticMemberAssign {
                type_name,
                name,
                value,
                ..
            } => {
                if normalize_type(type_name) != "console"
                    || !name.eq_ignore_ascii_case("OutputEncoding")
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "setting this static property",
                    }
                    .into());
                }
                let value = self.eval_expression(value)?;
                self.flush_host(out)?;
                encoding::set_console(&value)?;
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::IndexAssign {
                target,
                index,
                value,
                ..
            } => {
                let value = self.eval_expression(value)?;
                let index = self.eval_expression(index)?;
                self.assign_index(target, index, value)?;
                self.last_failed = false;
                Ok(Flow::Normal)
            }
            Statement::Function {
                name,
                parameters,
                cmdlet_binding,
                block,
                definition,
                filter,
                ..
            } => {
                self.functions.insert(FunctionDef {
                    advanced: parameter_attributes::is_advanced(*cmdlet_binding, parameters),
                    name: name.clone(),
                    source: definition.as_str().into(),
                    file: self.source_file.clone(),
                    environment: self.script_environment(),
                    live_source: Default::default(),
                    parameters: parameters.clone(),
                    block: std::rc::Rc::new(block.as_ref().clone().into()),
                    filter: *filter,
                    private: false,
                    module_strict: None,
                });
                Ok(Flow::Normal)
            }
            Statement::Command {
                name, arguments, ..
            } => {
                let args = self.prepare_arguments(arguments)?;
                self.call_function(name, &args, out)
            }
            Statement::Pipeline { commands, .. } => self.exec_pipeline(commands, out),
            Statement::PipelineChain { chain, .. } => self.exec_chain(chain, out),
            Statement::AssignChain { name, chain, .. } => {
                let (flow, output) = self.capture_chain(chain)?;
                if matches!(flow, Flow::Normal) {
                    self.assign_variable(name, output)?;
                }
                Ok(flow)
            }
            Statement::AssignPipeline { name, commands, .. } => {
                let outputs = self.pipeline_output(commands)?;
                self.assign_variable(name, scalar_or_array(outputs.into_iter()))?;
                Ok(Flow::Normal)
            }
            Statement::MultiAssign { targets, value, .. } => {
                let result = match value {
                    AssignmentValue::Expression(expr) => self.eval_pipeline_expression(expr)?,
                    AssignmentValue::Chain(chain) => {
                        let (flow, output) = self.capture_chain(chain)?;
                        if !matches!(flow, Flow::Normal) {
                            return Ok(flow);
                        }
                        output
                    }
                    AssignmentValue::Pipeline(commands) => {
                        scalar_or_array(self.pipeline_output(commands)?.into_iter())
                    }
                };
                self.assign_multiple(targets, result)?;
                Ok(Flow::Normal)
            }
            Statement::Switch {
                label,
                condition,
                file,
                wildcard,
                regex,
                case_sensitive,
                clauses,
                ..
            } => self.exec_switch(
                condition,
                *file,
                *wildcard,
                *regex,
                *case_sensitive,
                label.as_deref(),
                clauses,
                out,
            ),
            Statement::If {
                condition,
                then,
                elseif,
                otherwise,
                ..
            } => {
                let value = self.eval_expression(condition)?;
                if ops::is_true(&value) {
                    self.last_failed = false;
                    return self.exec_block(then, out);
                }
                for (condition, body) in elseif {
                    let value = self.eval_expression(condition)?;
                    if ops::is_true(&value) {
                        self.last_failed = false;
                        return self.exec_block(body, out);
                    }
                }
                self.last_failed = false;
                self.exec_block(otherwise, out)
            }
            Statement::While {
                label,
                condition,
                body,
                ..
            } => self.exec_loop(label, Some(condition), None, body, out),
            Statement::For {
                label,
                init,
                condition,
                step,
                body,
                ..
            } => {
                if let Some(init) = init {
                    let flow = self.exec_statement(init, out)?;
                    if !matches!(flow, Flow::Normal) {
                        return Ok(flow);
                    }
                }
                self.exec_loop(label, condition.as_ref(), step.as_deref(), body, out)
            }
            Statement::Foreach {
                label,
                name,
                collection,
                body,
                ..
            } => {
                let value = self.eval_expression(collection)?;
                self.declare_strict_local(name);
                let mut items = input::Iteration::new(value);
                let previous = self.expose_enumerator("foreach", body, &mut items);
                while let Some(item) = items.next_value()? {
                    if self.events.has_pending() {
                        self.run_event_actions()?;
                    }
                    self.assign_variable(name, item)?;
                    match self.exec_block(body, out)? {
                        Flow::Normal => {}
                        Flow::Break(None) => break,
                        Flow::Break(Some(target)) if label.as_deref() == Some(target.as_str()) => {
                            break;
                        }
                        Flow::Continue(None) => {}
                        Flow::Continue(Some(target))
                            if label.as_deref() == Some(target.as_str()) => {}
                        other => return Ok(other),
                    }
                }
                self.withdraw_enumerator("foreach", previous);
                Ok(Flow::Normal)
            }
            Statement::Do {
                label,
                body,
                condition,
                until,
                ..
            } => {
                loop {
                    match self.exec_block(body, out)? {
                        Flow::Normal => {}
                        Flow::Break(None) => break,
                        Flow::Break(Some(target)) if label.as_deref() == Some(target.as_str()) => {
                            break;
                        }
                        Flow::Continue(None) => {}
                        Flow::Continue(Some(target))
                            if label.as_deref() == Some(target.as_str()) => {}
                        other => return Ok(other),
                    }
                    let value = self.eval_expression(condition)?;
                    let truth = ops::is_true(&value);
                    if (*until && truth) || (!*until && !truth) {
                        break;
                    }
                }
                Ok(Flow::Normal)
            }
            Statement::Try {
                body,
                catches,
                finally,
                ..
            } => {
                self.strict.try_depth += 1;
                self.error_propagates += 1;
                let result = self.exec_block(body, out);
                self.error_propagates -= 1;
                self.strict.try_depth -= 1;
                let mut result = match result {
                    Err(EngineError::Script(error)) => {
                        let mut chosen = None;
                        'clauses: for clause in catches {
                            if clause.types.is_empty() {
                                chosen = Some(clause);
                                break;
                            }
                            for kind in &clause.types {
                                if error.matches(kind)? {
                                    chosen = Some(clause);
                                    break 'clauses;
                                }
                            }
                        }
                        match chosen {
                            Some(clause) => self.handle_exception(&error, &clause.body, out),
                            None => Err(EngineError::Script(error)),
                        }
                    }
                    other => other,
                };
                if let Some(finally) = finally {
                    // A returned value is written before `finally` runs.
                    if !self.in_method
                        && let Ok(Flow::Return(value)) = &mut result
                        && let Some(value) = value.take()
                    {
                        self.write_value(value, out)?;
                    }
                    let flow = self.exec_block(finally, out)?;
                    if !matches!(flow, Flow::Normal) {
                        return Ok(flow);
                    }
                }
                result
            }
            Statement::Class {
                name,
                base,
                properties,
                constructors,
                methods,
                ..
            } => {
                self.classes.insert(
                    name.to_ascii_lowercase(),
                    ClassDef {
                        name: name.clone(),
                        base: base.clone(),
                        properties: properties.clone(),
                        constructors: constructors.clone(),
                        methods: methods.clone(),
                    },
                );
                Ok(Flow::Normal)
            }
            Statement::Enum { name, members, .. } => {
                let mut next = 0i64;
                for (member, value) in members {
                    let value = value.unwrap_or(next);
                    next = value + 1;
                    let typed = Value::object(vec![
                        ("__TypeName".to_owned(), Value::String(name.clone().into())),
                        ("__Text".to_owned(), Value::String(member.clone().into())),
                        ("__EnumValue".to_owned(), Value::Int64(value)),
                    ]);
                    self.variables
                        .insert(format!("__enum::{name}::{member}"), typed);
                }
                Ok(Flow::Normal)
            }
            Statement::Param { parameters, .. } => {
                let positional = match self.variables.get("args") {
                    Some(Value::Array(items) | Value::StringArray(items)) => items.as_ref().clone(),
                    _ => Vec::new(),
                };
                let mut bound = 0;
                for parameter in parameters {
                    let value = if let Some(value) = positional.get(bound) {
                        bound += 1;
                        value.clone()
                    } else if let Some(default) = &parameter.default {
                        self.eval_expression(default)?
                    } else {
                        Value::Null
                    };
                    let value = match &parameter.type_name {
                        Some(type_name) => cast_to(type_name, value)?,
                        None => value,
                    };
                    self.variables.insert(parameter.name.clone(), value);
                }
                self.variables.insert(
                    "args".to_owned(),
                    Value::array(positional[bound..].to_vec()),
                );
                Ok(Flow::Normal)
            }
            // Set up when its block was entered.
            Statement::Trap { .. } => Ok(Flow::Normal),
            Statement::Throw { value, .. } => {
                let error = match value {
                    None if let Some(current) = &self.current_exception => current.rethrow(),
                    _ => {
                        let value = value
                            .as_ref()
                            .map(|expr| self.eval_expression(expr))
                            .transpose()?
                            .unwrap_or(Value::Null);
                        errors::thrown(value)
                    }
                };
                Err(EngineError::Script(error.terminating()))
            }
            Statement::Return { value, .. } => {
                let value = match value {
                    Some(value) => Some(self.eval_expression(value)?),
                    None => None,
                };
                Ok(Flow::Return(value))
            }
            Statement::Break { label, .. } => Ok(Flow::Break(label.clone())),
            Statement::Continue { label, .. } => Ok(Flow::Continue(label.clone())),
            Statement::Exit { code: None, .. } => Ok(Flow::Exit(0)),
            Statement::Exit {
                code: Some(code), ..
            } => match self.eval_expression(code)? {
                Value::Int32(code) => Ok(Flow::Exit(code)),
                _ => Err(RuntimeError::NotImplemented {
                    feature: "exit with a value other than Int32",
                }
                .into()),
            },
        }
    }

    fn builtin_loaded(&self, module: &BuiltinModule) -> bool {
        self.modules.iter().any(
            |entry| matches!(entry, LoadedModule::Builtin(loaded) if loaded.name == module.name),
        )
    }

    fn assign_variable(&mut self, name: &str, value: Value) -> Result<(), EngineError> {
        if let Some(name) = function_drive::name(name) {
            self.set_drive_function(name, &value, ProviderCommand::Variable, &[])?;
            return Ok(());
        }
        if let Some(name) = environment::drive_name(name) {
            environment::set(&mut self.variables, name, &value);
            return Ok(());
        }
        let key = automatic_spelling(strip_scope(name));
        if key.eq_ignore_ascii_case("Error") {
            if !self.variables.nested || is_global_scope(name) {
                return Err(errors::constant_error(false).into());
            }
            self.variables.insert("Error".into(), value);
            return Ok(());
        }
        if let Some(protection) = self.protection(name) {
            return Err(protected_variables::not_writable(&protection.name).into());
        }
        let (key, value) = if let Some(canonical) = preferences::variable_name(key) {
            (canonical, preferences::assignment(canonical, &value)?)
        } else {
            (key, value)
        };
        let value = match self.variables.type_of(name, key) {
            Some(type_name) => constraint::convert(type_name, value)?,
            None => value,
        };
        let key = if let Some(canonical) = encoding::variable_name(key) {
            if !value.is_null_like() && Encoding::from_value(&value).is_none() {
                return Err(RuntimeError::Script {
                    id: "RuntimeException",
                    category: "MetadataError: (:) [], ArgumentTransformationMetadataException".into(),
                    exception_type: "System.Management.Automation.ArgumentTransformationMetadataException",
                    message: format!("Cannot convert the \"{value}\" value of type \"{}\" to type \"System.Text.Encoding\".", get_type(&value)),
                }.into());
            }
            canonical
        } else { key }.to_owned();
        self.variables.insert_scoped(name, key, value);
        Ok(())
    }

    fn assign_property(
        &mut self,
        target: &Expr,
        name: &str,
        value: Value,
        unsupported: &'static str,
    ) -> Result<(), EngineError> {
        let target_value = self.eval_expression(target)?;
        if name.eq_ignore_ascii_case("Value") && ps_variable::value(&target_value).is_some() {
            return Ok(ps_variable::set_value(&target_value, value)?);
        }
        if name.eq_ignore_ascii_case("Capacity") {
            match &target_value {
                Value::ArrayList(list) => {
                    return Ok(array_list::set_capacity(
                        array_list::Kind::ArrayList,
                        list,
                        &value,
                    )?);
                }
                Value::ObjectList(list) => {
                    return Ok(array_list::set_capacity(
                        array_list::Kind::ObjectList,
                        list,
                        &value,
                    )?);
                }
                _ => (),
            }
        }
        let Value::Object(entries) = target_value else {
            return Err(RuntimeError::NotImplemented {
                feature: unsupported,
            }
            .into());
        };
        // Class instances and custom objects take only the members they have.
        if self
            .assign_declared_member(&entries, name, &value)?
            .is_some()
        {
            return Ok(());
        }
        match &target.kind {
            // An automatic variable built on demand has to be kept, or the
            // write would go to an object nothing holds.
            ExprKind::Variable(name) => {
                let key = strip_scope(name);
                if self.variables.get_scoped(name, key).is_none() {
                    let key = preferences::variable_name(key).unwrap_or(key);
                    self.variables
                        .insert(key.to_owned(), Value::Object(entries.clone()));
                }
            }
            // Deeper than that, only data a variable holds: writing to a .NET
            // object such as `$Host.UI.RawUI` would have to act on it.
            _ if is_data_object(&entries) && self.held_by_variable(target) => {}
            _ => {
                return Err(RuntimeError::NotImplemented {
                    feature: "assignment through a non-variable target",
                }
                .into());
            }
        }
        // Every holder of the object sees the new value.
        if let Some(table) = environment::table_object(&entries.entries()) {
            table.update(|table| {
                if let Some((_, slot)) = table.iter_mut().find(|(entry, _)| entry == name) {
                    *slot = value;
                } else {
                    table.push((name.to_owned(), value));
                }
            });
            return Ok(());
        }
        entries.update(|entries| {
            if let Some(entry) = entries
                .iter_mut()
                .find(|(entry, _)| entry.eq_ignore_ascii_case(name))
            {
                entry.1 = value;
            } else {
                entries.push((name.to_owned(), value));
            }
        });
        Ok(())
    }

    /// Whether the value `expr` reads stays alive in a variable.
    fn held_by_variable(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Variable(name) => {
                self.variables.get_scoped(name, strip_scope(name)).is_some()
            }
            ExprKind::Member { target, .. } | ExprKind::Index { target, .. } => {
                self.held_by_variable(target)
            }
            ExprKind::Paren(inner) => self.held_by_variable(inner),
            _ => false,
        }
    }

    fn assign_multiple(&mut self, targets: &[Expr], value: Value) -> Result<(), EngineError> {
        let Some((last, rest)) = targets.split_last() else {
            return Ok(());
        };
        let mut values = flatten_value(value).into_iter();
        for target in rest {
            self.assign_element(target, values.next().unwrap_or(Value::Null))?;
        }
        let last_value = if values.len() == 0 {
            Value::Null
        } else {
            scalar_or_array(values)
        };
        self.assign_element(last, last_value)
    }

    fn assign_element(&mut self, target: &Expr, value: Value) -> Result<(), EngineError> {
        match &target.kind {
            ExprKind::Variable(name) => {
                self.assign_variable(name, value)?;
                Ok(())
            }
            ExprKind::Paren(inner) => self.assign_element(inner, value),
            ExprKind::Array(targets) => self.assign_multiple(targets, value),
            ExprKind::Member { target, name } => self.assign_property(
                target,
                name,
                value,
                "member assignment on a value that is not an object",
            ),
            ExprKind::Index { target, index } => {
                let index = self.eval_expression(index)?;
                self.assign_property(
                    target,
                    &index.to_string(),
                    value,
                    "index assignment on a value that is not an object",
                )
            }
            _ => Err(RuntimeError::NotImplemented {
                feature: "this multiple-assignment target",
            }
            .into()),
        }
    }

    fn import_builtin(&mut self, module: &'static BuiltinModule) {
        if !self.builtin_loaded(module) {
            startup::module_loaded(module.name);
            self.modules.push(LoadedModule::Builtin(module));
        }
        self.aliases.import(module);
    }

    fn autoload_unqualified(&self) -> bool {
        self.variables
            .get("PSModuleAutoLoadingPreference")
            .is_none_or(|value| {
                value.is_null_like()
                    || matches!(value.to_string().to_ascii_lowercase().as_str(), "all" | "2")
            })
    }

    fn discover_alias(&mut self, name: &str) -> Option<String> {
        if let Some(alias) = self.aliases.get(name) {
            return Some(alias.definition.to_owned());
        }
        if let Some(module) = MODULES.iter().find(|module| module.exports_alias(name))
            && !self.functions.contains_key(&name.to_ascii_lowercase())
            && !self.builtin_loaded(module)
            && self.autoload_unqualified()
        {
            self.import_builtin(module);
            return self.aliases.definition(name);
        }
        None
    }

    fn resolve_alias(&mut self, name: &str) -> Result<Option<String>, RuntimeError> {
        let Some(mut target) = self.discover_alias(name) else {
            return Ok(None);
        };
        let mut visited = std::collections::HashSet::from([name.to_ascii_lowercase()]);
        while let Some(next) = self.discover_alias(&target) {
            if !visited.insert(target.to_ascii_lowercase()) {
                return Err(RuntimeError::NotImplemented {
                    feature: "resolving a cyclic alias",
                });
            }
            target = next;
        }
        Ok(Some(target))
    }

    fn call_function(
        &mut self,
        name: &str,
        arguments: &PreparedArguments<'_>,
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        let resolved = self.resolve_alias(name)?;
        let name = resolved.as_deref().unwrap_or(name);
        if command_name(name).eq_ignore_ascii_case("Switch-Process")
            || name.eq_ignore_ascii_case("exec")
        {
            self.flush_host(out)?;
            out.flush()?;
        }
        if !self.functions.contains_key(&name.to_ascii_lowercase()) {
            if invocation::script_name(name)
                && let CallTarget::Block(call) =
                    self.named_target(name.into(), InvocationOperator::Ampersand)?
            {
                return self.call_definition(&call, arguments, None, out);
            }
            if let Some(outputs) = self.invoke_builtin(name, arguments, None)? {
                for value in outputs {
                    self.write_record(value, out)?;
                }
                return Ok(Flow::Normal);
            }
            let destination = if self.capture.is_some() {
                NativeOutput::Objects
            } else {
                self.flush_host(out)?;
                NativeOutput::Host(out)
            };
            for value in self.run_native(name, arguments, None, destination)? {
                self.write_record(value, out)?;
            }
            return Ok(Flow::Normal);
        }
        let function = self.function(name)?;
        let call = ScriptCall::new(function, InvocationOperator::Ampersand);
        self.call_definition(&call, arguments, None, out)
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_switch(
        &mut self,
        condition: &Expr,
        file: bool,
        wildcard: bool,
        regex: bool,
        case_sensitive: bool,
        label: Option<&str>,
        clauses: &[SwitchClause],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        // `break` and `continue` naming this switch act on it.
        let own = |target: &Option<String>| target.is_none() || target.as_deref() == label;
        let value = self.eval_expression(condition)?;
        let items = if file {
            let path = value.to_string();
            let text =
                std::fs::read_to_string(&path).map_err(|_| RuntimeError::NotImplemented {
                    feature: "switch -File of a missing file",
                })?;
            text.lines()
                .map(|line| Value::String(line.into()))
                .collect()
        } else if matches!(value, Value::Null) {
            // `$null` is one input; no output at all is none.
            vec![value]
        } else {
            flatten_value(value)
        };
        let previous = self.variables.get("_");
        let mut result = Flow::Normal;
        let mut items = input::Iteration::new(Value::array(items));
        let mentioned = clauses
            .iter()
            .any(|clause| rpsh_syntax::mentions_variable(&clause.body, "switch"));
        let previous_switch = mentioned
            .then(|| items.share())
            .map(|enumerator| self.variables.insert("switch".to_owned(), enumerator));
        'items: while let Some(item) = items.next_value()? {
            if self.events.has_pending() {
                self.run_event_actions()?;
            }
            self.variables.insert("_".to_owned(), item.clone());
            let mut matched = false;
            for clause in clauses.iter().filter(|clause| clause.label.is_some()) {
                let label = clause.label.as_ref().unwrap();
                let is_match = if wildcard {
                    let value = self.eval_expression(label)?;
                    let pattern = match &value {
                        Value::Object(entries)
                            if let Some((pattern, _)) =
                                rpsh_runtime::wildcard::stored(&entries.entries()) =>
                        {
                            pattern.clone()
                        }
                        other => other.to_ps_string(),
                    };
                    rpsh_runtime::wildcard::operator_match(
                        &item.to_ps_string(),
                        &pattern,
                        case_sensitive,
                    )?
                } else if regex {
                    let pattern = self.eval_expression(label)?;
                    matches!(
                        regex_match(&item, &pattern, case_sensitive, false, &mut self.variables)?,
                        Value::Bool(true)
                    )
                } else if matches!(label.kind, ExprKind::ScriptBlock { .. }) {
                    self.scriptblock_truth(label)?
                } else {
                    let expected = self.eval_expression(label)?;
                    matches!(
                        compare_values(&item, &expected, ops::Comparison::Eq, case_sensitive)?,
                        Value::Bool(true)
                    )
                };
                if !is_match {
                    continue;
                }
                matched = true;
                match self.exec_block(&clause.body, out)? {
                    Flow::Normal => {}
                    Flow::Break(target) if own(&target) => {
                        result = Flow::Normal;
                        break 'items;
                    }
                    Flow::Continue(target) if own(&target) => continue 'items,
                    other => {
                        result = other;
                        break 'items;
                    }
                }
            }
            if matched {
                continue;
            }
            for clause in clauses.iter().filter(|clause| clause.label.is_none()) {
                match self.exec_block(&clause.body, out)? {
                    Flow::Normal => {}
                    Flow::Break(target) if own(&target) => {
                        result = Flow::Normal;
                        break 'items;
                    }
                    Flow::Continue(target) if own(&target) => continue 'items,
                    other => {
                        result = other;
                        break 'items;
                    }
                }
            }
        }
        if let Some(previous_switch) = previous_switch {
            self.variables.restore_local("switch", previous_switch);
        }
        match previous {
            Some(value) => self.variables.insert("_".to_owned(), value),
            None => self.variables.remove("_"),
        };
        self.declare_switch_item();
        Ok(result)
    }

    fn scriptblock_truth(&mut self, expr: &Expr) -> Result<bool, EngineError> {
        let ExprKind::ScriptBlock { block, .. } = &expr.kind else {
            return Ok(ops::is_true(&self.eval_expression(expr)?));
        };
        let saved = self.capture.take();
        self.capture = Some(Vec::new());
        let flow = self.exec_block(
            invocation::single_clause(block, "switch")?,
            &mut capture_sink(),
        );
        let captured = self.capture.take().unwrap_or_default();
        self.capture = saved;
        flow?;
        Ok(ops::is_true(&scalar_or_array(captured.into_iter())))
    }

    fn exec_pipeline(
        &mut self,
        commands: &[PipelineCommand],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        if let [
            PipelineCommand::Call {
                operator,
                target,
                arguments,
            },
        ] = commands
        {
            let mut source = arguments.as_slice();
            let target = self.call_target(target, *operator, &mut source)?;
            let args = self.prepare_arguments(source)?;
            return match target {
                CallTarget::Name(name) => self.call_function(&name, &args, out),
                CallTarget::ModuleName(module, name) => self.in_script_environment(
                    &rpsh_runtime::ScriptEnvironment::Module(module),
                    |engine| engine.call_function(&name, &args, out),
                ),
                CallTarget::Block(call) => self.call_definition(&call, &args, None, out),
                CallTarget::Cmdlet(name) => {
                    if name.eq_ignore_ascii_case("Switch-Process") {
                        self.flush_host(out)?;
                        out.flush()?;
                    }
                    for value in self.cmdlet_output(&name, &args, None)? {
                        self.write_record(value, out)?;
                    }
                    Ok(Flow::Normal)
                }
            };
        }
        let (outputs, flow) = self.collect_pipeline(commands, Some(out))?;
        for value in outputs {
            self.write_record(value, out)?;
        }
        Ok(flow)
    }

    fn exec_chain(
        &mut self,
        chain: &PipelineChain,
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        let mut flow = self.exec_chain_operand(&chain.first, out)?;
        for (operator, commands) in &chain.rest {
            if !matches!(flow, Flow::Normal) {
                break;
            }
            let run = match operator {
                ChainOperator::AndAnd => !self.last_failed,
                ChainOperator::OrOr => self.last_failed,
            };
            if run {
                flow = self.exec_chain_operand(commands, out)?;
            }
        }
        Ok(flow)
    }

    fn exec_chain_operand(
        &mut self,
        commands: &[PipelineCommand],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        match commands {
            [PipelineCommand::Command { name, arguments }] => {
                let args = self.prepare_arguments(arguments)?;
                self.call_function(name, &args, out)
            }
            _ => self.exec_pipeline(commands, out),
        }
    }

    fn capture_chain(&mut self, chain: &PipelineChain) -> Result<(Flow, Value), EngineError> {
        let saved = self.capture.replace(Vec::new());
        let flow = self.exec_chain(chain, &mut capture_sink());
        let outputs = std::mem::replace(&mut self.capture, saved).unwrap_or_default();
        Ok((flow?, scalar_or_array(outputs.into_iter())))
    }

    fn pipeline_output(&mut self, commands: &[PipelineCommand]) -> Result<Vec<Value>, EngineError> {
        self.collecting += 1;
        let result = self.collect_pipeline(commands, None);
        self.collecting -= 1;
        result.map(|(values, _)| values)
    }

    fn collect_pipeline(
        &mut self,
        commands: &[PipelineCommand],
        mut host: Option<&mut dyn Write>,
    ) -> Result<(Vec<Value>, Flow), EngineError> {
        if commands.len() > 1
            && self.events.has_pending()
            && commands
                .iter()
                .any(|command| !matches!(command, PipelineCommand::Expression(_)))
        {
            self.run_event_actions()?;
        }
        let stages: Vec<_> = commands
            .iter()
            .map(|command| self.pipeline_stage(command))
            .collect::<Result<_, _>>()?;
        let mut commands = stages.as_slice();
        let mut input = Vec::new();
        let mut failed = false;
        let mut has_upstream = false;
        while let Some((command, remaining)) = commands.split_first() {
            commands = remaining;
            if let Some(first) = self.native_stage(command) {
                let mut stages = vec![first];
                while stages.last().is_some_and(native::NativeStage::pipes_bytes) {
                    let Some((next, remaining)) = commands.split_first() else {
                        break;
                    };
                    let Some(next) = self.native_stage(next) else {
                        break;
                    };
                    stages.push(next);
                    commands = remaining;
                }
                let destination = if commands.is_empty()
                    && self.capture.is_none()
                    && !self.job_host
                    && let Some(out) = host.take()
                {
                    self.flush_host(out)?;
                    NativeOutput::Host(out)
                } else {
                    NativeOutput::Objects
                };
                input =
                    self.run_native_stages(&stages, has_upstream.then_some(&input), destination)?;
            } else if command.redirections.is_empty() {
                // Let the last script write to its caller as each clause executes.
                // Output already delivered remains visible if a later clause throws.
                if commands.is_empty()
                    && let Some(out) = host.as_deref_mut()
                    && let StageCommand::Call(CallTarget::Block(call), args) = &command.command
                {
                    let flow =
                        self.call_definition(call, args, has_upstream.then_some(input), out)?;
                    self.last_failed |= failed;
                    return Ok((Vec::new(), flow));
                }
                input = self.run_object_stage(&command.command, input, has_upstream, None)?;
                input = self.emit_plain_errors(input)?;
            } else {
                input = self.run_redirected(
                    &command.command,
                    input,
                    has_upstream,
                    command.redirections,
                )?;
            }
            has_upstream = true;
            failed |= self.last_failed;
        }
        self.last_failed = failed;
        Ok((input, Flow::Normal))
    }

    /// Runs a command for a pipeline stage and collects its output.
    fn run_command(
        &mut self,
        name: &str,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
        has_upstream: bool,
        output: Option<&OutputTarget>,
    ) -> Result<Vec<Value>, EngineError> {
        let resolved = self.resolve_alias(name)?;
        let name = resolved.as_deref().unwrap_or(name);
        if let Some(outputs) =
            self.invoke_builtin(name, arguments, has_upstream.then_some(input))?
        {
            return Ok(outputs);
        }
        let destination = output.map_or(NativeOutput::Objects, NativeOutput::Redirected);
        self.run_native(name, arguments, has_upstream.then_some(input), destination)
    }

    fn invoke_builtin(
        &mut self,
        name: &str,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Option<Vec<Value>>, EngineError> {
        // A later pipeline stage starts before the earlier ones finish, so it
        // does not run the actions of events they raise.
        if pipeline.is_none() && self.events.has_pending() {
            self.run_event_actions()?;
        }
        let lower = command_name(name).to_ascii_lowercase();
        let checked;
        let mut out_variable = None;
        let mut error_variable = None;
        let arguments = match parameter_gate::check(&lower, arguments)? {
            Some(passed) => {
                checked = passed.arguments;
                out_variable = self.capture_cmdlet_variable(capture_name(passed.out_variable))?;
                error_variable =
                    self.capture_cmdlet_variable(capture_name(passed.error_variable))?;
                &checked
            }
            None => arguments,
        };
        if let Some(list) = &error_variable {
            self.error_captures.push(list.clone());
        }
        let outer_errors = std::mem::take(&mut self.cmdlet_has_errors);
        let action = arguments.error_action();
        let outer_action = std::mem::replace(&mut self.command_error_action, action.clone());
        let mut result = self.run_builtin(name, arguments, pipeline);
        self.command_error_action = outer_action;
        let had_errors = std::mem::replace(&mut self.cmdlet_has_errors, outer_errors);
        if error_variable.is_some() {
            self.error_captures.pop();
        }
        if let Some(action) = action {
            result = result.map_err(|error| errors::with_error_action(error, &action));
        }
        let outputs = result?;
        if let (Some(list), Some(outputs)) = (out_variable, &outputs) {
            for value in outputs {
                list.items_mut().push(value.clone());
            }
        }
        if outputs.is_some() {
            self.last_failed = had_errors || name.eq_ignore_ascii_case("Write-Error");
        }
        Ok(outputs)
    }

    /// Commands implemented by the engine itself. `Ok(None)` means the name
    /// is not a builtin and should be resolved as a function.
    fn run_builtin(
        &mut self,
        name: &str,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Option<Vec<Value>>, EngineError> {
        Stage::Cmdlets.enter();
        let lower = command_name(name).to_ascii_lowercase();
        let module = MODULES.iter().find(|module| module.exports_cmdlet(&lower));
        if let Some(module) = module
            && !self.builtin_loaded(module)
        {
            if !self.autoload_unqualified() {
                return Ok(None);
            }
            self.import_builtin(module);
        }
        if help::requested(arguments)
            && let Some(sig) = rpsh_commands::signature::lookup(&lower)
        {
            return self.shorthand_help(sig, pipeline).map(Some);
        }
        if let Some(entry) = rpsh_commands::framework::Registration::lookup(&lower) {
            return self.run_registered(entry, arguments, pipeline).map(Some);
        }
        if let Some(writer) = streams::Writer::named(&lower) {
            return self.write_stream(writer, arguments, pipeline).map(Some);
        }
        let input = pipeline.unwrap_or_default();
        match lower.as_str() {
            #[cfg(unix)]
            "switch-process" => {
                self.switch_process(arguments, input)?;
                Ok(Some(Vec::new()))
            }
            "get-process" => Ok(Some(self.get_process(arguments, input)?)),
            "write-error" => Ok(Some(self.write_error(arguments, input)?)),
            "foreach-object" => {
                let block_for = |wanted: &str| {
                    arguments.source.iter().find_map(|argument| match argument {
                        CommandArgument::Parameter { name, value, .. }
                            if name.eq_ignore_ascii_case(wanted) =>
                        {
                            value.as_ref().and_then(|expr| match &expr.kind {
                                ExprKind::ScriptBlock { block, .. } => {
                                    Some(invocation::single_clause(block, "ForEach-Object"))
                                }
                                _ => None,
                            })
                        }
                        _ => None,
                    })
                };
                let mut begin = block_for("begin").transpose()?;
                let mut process = block_for("process").transpose()?;
                let mut end = block_for("end").transpose()?;
                // `-InputObject` is one object, even when it is a collection.
                let given = arguments.source.iter().find_map(|argument| match argument {
                    CommandArgument::Parameter { name, value, .. }
                        if name.eq_ignore_ascii_case("inputobject") =>
                    {
                        value.as_ref()
                    }
                    _ => None,
                });
                let given = match given {
                    Some(expression) if pipeline.is_none() => {
                        Some([self.eval_expression(expression)?])
                    }
                    _ => None,
                };
                let pipeline = given.as_ref().map_or(pipeline, |value| Some(&value[..]));
                let input = given.as_ref().map_or(input, |value| &value[..]);
                let blocks = arguments
                    .source
                    .iter()
                    .filter_map(|argument| script_block_argument(std::slice::from_ref(argument)))
                    .map(|script| invocation::single_clause(script, "ForEach-Object"))
                    .collect::<Result<Vec<_>, _>>()?;
                let named_blocks = begin.is_some() || process.is_some() || end.is_some();
                // Unnamed blocks are the process block; of two the first is
                // the begin block, and of three the last is the end block.
                match blocks[..] {
                    [] => {}
                    [only] if process.is_none() => process = Some(only),
                    [first, second] if !named_blocks => {
                        (begin, process) = (Some(first), Some(second));
                    }
                    [first, second, third] if !named_blocks => {
                        (begin, process, end) = (Some(first), Some(second), Some(third));
                    }
                    _ => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "this many ForEach-Object script blocks",
                        }
                        .into());
                    }
                }
                if begin.is_some() || process.is_some() || end.is_some() {
                    return self.foreach_blocks(begin, process, end, pipeline).map(Some);
                }
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let mut positional = positional.into_iter();
                let named_value = |key: &str| {
                    named
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(key))
                        .map(|(_, v)| v)
                };
                let Some(member_name) = named_value("MemberName")
                    .cloned()
                    .or_else(|| positional.next())
                else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "ForEach-Object without a script block or member name",
                    }
                    .into());
                };
                let member_name = member_name.to_string();
                let args = named_value("ArgumentList").map_or_else(
                    || positional.collect(),
                    |v| v.sequence().map_or_else(|| vec![v.clone()], |s| s.to_vec()),
                );
                let mut outputs = Vec::new();
                for item in input {
                    if let Value::ScriptBlock(block) = item
                        && let Some(result) = self.script_method(
                            block,
                            &member_name,
                            &args,
                            self.statement_span.unwrap_or_default(),
                        )
                    {
                        let value = result?;
                        if !matches!(value, Value::AutomationNull) {
                            if let Some(items) = value.sequence() {
                                outputs.extend(items.iter().cloned());
                            } else {
                                outputs.push(value);
                            }
                        }
                    } else if let Ok(value) = member(item, &member_name) {
                        self.check_strict_input_member(item, &member_name)?;
                        outputs.push(value);
                    } else {
                        // Not a property, so it names a method.
                        let value = invoke_member(item, &member_name, &args)?;
                        if !matches!(value, Value::AutomationNull) {
                            outputs.push(value);
                        }
                    }
                }
                Ok(Some(outputs))
            }
            "where-object" => {
                if script_block_argument(arguments.source).is_none() {
                    let (positional, named) = self.evaluate_arguments(arguments)?;
                    let parameter = |wanted: &str| {
                        named
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                            .map(|(_, value)| value)
                    };
                    // A switch written before the property takes its word.
                    let negated = parameter("not");
                    let mut words = positional.iter();
                    let property = parameter("property")
                        .or_else(|| negated.filter(|value| !matches!(value, Value::Bool(_))))
                        .or_else(|| words.next())
                        .map(ToString::to_string);
                    let mut operators = named.iter().filter_map(|(name, value)| {
                        where_operator(name).map(|operator| (operator, value))
                    });
                    let operator = operators.next();
                    let expected = parameter("value")
                        .or_else(|| operator.map(|(_, value)| value))
                        .or_else(|| words.next());
                    if operators.next().is_some()
                        || words.next().is_some()
                        || (negated.is_some() && expected.is_some())
                        || (operator.is_none() && expected.is_some())
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Where-Object with these parameters together",
                        }
                        .into());
                    }
                    if let Some(property) = property {
                        let operator = operator.map(|(operator, _)| operator);
                        // `-Is [int]` passes the type's name as a word.
                        let expected = expected.map(|expected| match (operator, expected) {
                            (Some(BinaryOp::Is | BinaryOp::IsNot), Value::String(word)) => {
                                let word = word.to_string_lossy();
                                let name = word
                                    .strip_prefix('[')
                                    .and_then(|rest| rest.strip_suffix(']'))
                                    .unwrap_or(&word);
                                let full = type_full_name(name);
                                if full.starts_with("System.") {
                                    Value::Type(full.into())
                                } else {
                                    expected.clone()
                                }
                            }
                            _ => expected.clone(),
                        });
                        let expected = expected.as_ref();
                        let mut outputs = Vec::new();
                        for item in input {
                            self.check_strict_input_member(item, &property)?;
                            let value = member(item, &property).unwrap_or(Value::Null);
                            let keep = match expected {
                                Some(expected) => ops::is_true(&expression::binary(
                                    operator.unwrap_or(BinaryOp::Eq),
                                    &value,
                                    expected,
                                    &mut self.variables,
                                )?),
                                None => ops::is_true(&value) != negated.is_some(),
                            };
                            if keep {
                                outputs.push(item.clone());
                            }
                        }
                        return Ok(Some(outputs));
                    }
                }
                let Some(script) = script_block_argument(arguments.source) else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Where-Object without a script block",
                    }
                    .into());
                };
                let script = invocation::single_clause(script, "Where-Object")?;
                let mut outputs = Vec::new();
                // The filter is dot-sourced into the current scope.
                let slots = std::mem::replace(&mut self.strict.local_slots, false);
                for item in input {
                    let previous = self.variables.insert("_".to_owned(), item.clone());
                    let saved = self.capture.take();
                    self.capture = Some(Vec::new());
                    let flow = self.exec_block(script, &mut capture_sink());
                    let captured = self.capture.take().unwrap_or_default();
                    self.capture = saved;
                    match previous {
                        Some(value) => self.variables.insert("_".to_owned(), value),
                        None => self.variables.remove("_"),
                    };
                    if let Err(error) = flow {
                        self.strict.local_slots = slots;
                        return Err(error);
                    }
                    // Several results are an array, which is true.
                    if captured.len() > 1 || captured.first().is_some_and(ops::is_true) {
                        outputs.push(item.clone());
                    }
                }
                self.strict.local_slots = slots;
                Ok(Some(outputs))
            }
            "measure-object" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let flag = |wanted: &str| {
                    named
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(wanted))
                };
                let text_mode =
                    flag("word") || flag("line") || flag("character") || flag("ignorewhitespace");
                let numeric_flag = |wanted: &str| flag("allstats") || flag(wanted);
                if text_mode
                    && (flag("allstats")
                        || flag("sum")
                        || flag("average")
                        || flag("minimum")
                        || flag("maximum")
                        || flag("standarddeviation"))
                {
                    return Err(RuntimeError::Script {
                        id: "AmbiguousParameterSet,Microsoft.PowerShell.Commands.MeasureObjectCommand",
                        category: "InvalidArgument: (:) [Measure-Object], ParameterBindingException"
                            .into(),
                        exception_type: "System.Management.Automation.ParameterBindingException",
                        message: "Parameter set cannot be resolved using the specified named parameters. One or more parameters issued cannot be used together or an insufficient number of parameters were provided.".into(),
                    }
                    .into());
                }
                // A null object is not measured.
                let mut items: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| vec![value.clone()]);
                items.retain(|item| !matches!(item, Value::Null | Value::AutomationNull));
                let given: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| flatten_value(value.clone()))
                    .or_else(|| positional.first().map(|value| flatten_value(value.clone())))
                    .unwrap_or_default();
                let mut block_property = None;
                let mut properties: Vec<String> = given.iter().map(ToString::to_string).collect();
                if let [Value::ScriptBlock(block)] = given.as_slice() {
                    items = items
                        .iter()
                        .map(|item| calculated_property_value(self, block, item))
                        .collect::<Result<_, _>>()?;
                    block_property = properties.pop();
                } else if given
                    .iter()
                    .any(|property| matches!(property, Value::ScriptBlock(_)))
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Measure-Object with several script block properties",
                    }
                    .into());
                }
                if properties.iter().any(|name| name.contains(['*', '?'])) {
                    let mut expanded: Vec<String> = Vec::new();
                    for name in &properties {
                        if name.contains(['*', '?']) {
                            for item in &items {
                                let Value::Object(entries) = item else {
                                    continue;
                                };
                                let entries = entries.entries();
                                for (candidate, _) in visible_entries(&entries) {
                                    if ops::wildcard_match(candidate, name, false)
                                        && !expanded
                                            .iter()
                                            .any(|seen| seen.eq_ignore_ascii_case(candidate))
                                    {
                                        expanded.push(candidate.clone());
                                    }
                                }
                            }
                        } else if !expanded.iter().any(|seen| seen.eq_ignore_ascii_case(name)) {
                            expanded.push(name.clone());
                        }
                    }
                    if !expanded.is_empty() {
                        properties = expanded;
                    }
                }
                let ignore_white_space = flag("ignorewhitespace");
                let property_value = |item: &Value, property: Option<&String>| -> Option<Value> {
                    let Some(property) = property else {
                        return Some(item.clone());
                    };
                    match item.base_value() {
                        Value::Object(entries) => {
                            let entries = entries.entries();
                            entries
                                .iter()
                                .find(|(key, _)| {
                                    !is_hidden(key) && key.eq_ignore_ascii_case(property)
                                })
                                .map(|(_, value)| value.clone())
                                .or_else(|| match member(item, property) {
                                    Ok(value) if !value.is_null_like() => Some(value),
                                    _ => None,
                                })
                        }
                        _ => member(item, property).ok(),
                    }
                };
                let targets: Vec<Option<String>> = if properties.is_empty() {
                    vec![None]
                } else {
                    properties.iter().cloned().map(Some).collect()
                };
                let mut outputs = Vec::new();
                let mut numeric_error = false;
                let mut numeric = Vec::new();
                for target in targets {
                    let values: Vec<Value> = items
                        .iter()
                        .filter_map(|item| property_value(item, target.as_ref()))
                        .collect();
                    if target.is_some() && values.is_empty() {
                        continue;
                    }
                    let property_text = target
                        .clone()
                        .or_else(|| block_property.clone())
                        .unwrap_or_default();
                    if text_mode {
                        let mut words = 0usize;
                        let mut lines = 0usize;
                        let mut characters = 0usize;
                        for value in &values {
                            let text = value.to_string();
                            words += text.split_whitespace().count();
                            lines += text.lines().count();
                            if ignore_white_space {
                                characters += text.chars().filter(|ch| !ch.is_whitespace()).count();
                            } else {
                                characters += text.chars().count();
                            }
                        }
                        let entry = |wanted: &str, total: usize| {
                            if flag(wanted) {
                                Value::Int32(total as i32)
                            } else {
                                Value::Null
                            }
                        };
                        outputs.push(Value::object(vec![
                            ("Lines".to_owned(), entry("line", lines)),
                            ("Words".to_owned(), entry("word", words)),
                            ("Characters".to_owned(), entry("character", characters)),
                            ("Property".to_owned(), Value::String(property_text.into())),
                        ]));
                        continue;
                    }
                    let count = values.len();
                    let mut numeric_count = 0usize;
                    let mut sum = 0.0f64;
                    let mut sum_squares = 0.0f64;
                    let mut minimum: Option<Value> = None;
                    let mut maximum: Option<Value> = None;
                    let mut text_minimum: Option<Value> = None;
                    let mut text_maximum: Option<Value> = None;
                    // With a numeric aggregation PowerShell treats a
                    // non-numeric string as an error and leaves it out of
                    // Minimum and Maximum.
                    let text_orders = !(flag("allstats")
                        || flag("sum")
                        || flag("average")
                        || flag("standarddeviation"));
                    for value in &values {
                        if value.is_null_like() {
                            numeric_count += 1;
                            continue;
                        }
                        let Some(number) = measure_number(value) else {
                            numeric_error = true;
                            if text_orders {
                                let less = |left: &Value, right: &Value| {
                                    matches!(
                                        ops::compare(left, right, ops::Comparison::Lt, false),
                                        Ok(Value::Bool(true))
                                    )
                                };
                                if text_minimum
                                    .as_ref()
                                    .is_none_or(|current| less(value, current))
                                {
                                    text_minimum = Some(value.clone());
                                }
                                if text_maximum
                                    .as_ref()
                                    .is_none_or(|current| less(current, value))
                                {
                                    text_maximum = Some(value.clone());
                                }
                            }
                            continue;
                        };
                        numeric_count += 1;
                        sum += number;
                        sum_squares += number * number;
                        let numeric = Value::Double(number);
                        if minimum.as_ref().is_none_or(|current| {
                            measure_number(current).is_some_and(|current| number < current)
                        }) {
                            minimum = Some(numeric.clone());
                        }
                        if maximum.as_ref().is_none_or(|current| {
                            measure_number(current).is_some_and(|current| number > current)
                        }) {
                            maximum = Some(numeric);
                        }
                    }
                    // A non-numeric string orders after every number, so it is
                    // the maximum of a mixed set and the minimum stays numeric.
                    let minimum = minimum.or(text_minimum);
                    let maximum = text_maximum.or(maximum);
                    let average =
                        (numeric_count > 0).then(|| Value::Double(sum / numeric_count as f64));
                    let deviation = if numeric_count > 1 {
                        let mean = sum / numeric_count as f64;
                        Some(Value::Double(
                            ((sum_squares / numeric_count as f64 - mean * mean)
                                * numeric_count as f64
                                / (numeric_count as f64 - 1.0))
                                .max(0.0)
                                .sqrt(),
                        ))
                    } else {
                        Some(Value::Double(0.0))
                    };
                    numeric.push((
                        property_text,
                        count,
                        average,
                        sum,
                        minimum,
                        maximum,
                        deviation,
                    ));
                }
                for (property_text, count, average, sum, minimum, maximum, deviation) in numeric {
                    let stat = |wanted: &str, value: Option<Value>| {
                        if numeric_flag(wanted) {
                            value.unwrap_or(Value::Null)
                        } else {
                            Value::Null
                        }
                    };
                    outputs.push(Value::object(vec![
                        ("Count".to_owned(), Value::Int32(count as i32)),
                        (
                            "Average".to_owned(),
                            stat("average", (!numeric_error).then_some(average).flatten()),
                        ),
                        (
                            "Sum".to_owned(),
                            stat("sum", (!numeric_error).then_some(Value::Double(sum))),
                        ),
                        ("Maximum".to_owned(), stat("maximum", maximum)),
                        ("Minimum".to_owned(), stat("minimum", minimum)),
                        (
                            "StandardDeviation".to_owned(),
                            stat(
                                "standarddeviation",
                                (!numeric_error).then_some(deviation).flatten(),
                            ),
                        ),
                        ("Property".to_owned(), Value::String(property_text.into())),
                    ]));
                }
                Ok(Some(outputs))
            }
            "sort-object" => self.sort_objects(arguments, input).map(Some),
            "group-object" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let case_sensitive = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("casesensitive") && ops::is_true(value)
                });
                let no_element = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("noelement") && ops::is_true(value)
                });
                let as_hashtable = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("ashashtable") && ops::is_true(value)
                });
                let as_string = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("asstring") && ops::is_true(value)
                });
                if as_string && !as_hashtable {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Group-Object -AsString without -AsHashtable",
                    }
                    .into());
                }
                let mut items: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| vec![value.clone()]);
                items.retain(|item| !matches!(item, Value::Null | Value::AutomationNull));
                let properties: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| flatten_value(value.clone()))
                    .or_else(|| positional.first().map(|value| flatten_value(value.clone())))
                    .unwrap_or_default();
                if properties.iter().any(|property| {
                    matches!(property, Value::String(name) if name.to_string_lossy().contains(['*', '?']))
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Group-Object with wildcard properties",
                    }
                    .into());
                }
                let culture = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("culture"))
                    .map(|(_, value)| value.to_string())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(rpsh_runtime::culture::current_locale);
                let group_key = |value: &Value| -> Result<Vec<u8>, RuntimeError> {
                    rpsh_runtime::culture::sort_key(
                        &PsString::from(value.to_string()),
                        &culture,
                        case_sensitive,
                    )
                };
                if !properties.is_empty() {
                    type MultiGroup = (Vec<Vec<u8>>, Vec<Value>, Vec<Value>);
                    let mut groups: Vec<MultiGroup> = Vec::new();
                    for item in &items {
                        let mut components = Vec::with_capacity(properties.len());
                        for property in &properties {
                            components.push(match property {
                                Value::ScriptBlock(block) => {
                                    calculated_property_value(self, block, item)?
                                }
                                Value::String(name) => {
                                    member(item, &name.to_string_lossy()).unwrap_or(Value::Null)
                                }
                                _ => {
                                    return Err(RuntimeError::NotImplemented {
                                        feature: "this Group-Object property",
                                    }
                                    .into());
                                }
                            });
                        }
                        let key: Vec<Vec<u8>> = components
                            .iter()
                            .map(&group_key)
                            .collect::<Result<_, _>>()?;
                        if let Some((_, _, members)) =
                            groups.iter_mut().find(|(group, _, _)| group == &key)
                        {
                            members.push(item.clone());
                        } else {
                            groups.push((key, components, vec![item.clone()]));
                        }
                    }
                    groups.sort_by(|left, right| left.0.cmp(&right.0));
                    if as_hashtable {
                        let mut entries: Vec<(String, Value)> = groups
                            .into_iter()
                            .map(|(_, components, members)| {
                                (
                                    components
                                        .iter()
                                        .filter(|value| !value.is_null_like())
                                        .map(ToString::to_string)
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    Value::array(members),
                                )
                            })
                            .collect();
                        entries.push((
                            "__TypeName".to_owned(),
                            Value::String("System.Collections.Hashtable".into()),
                        ));
                        return Ok(Some(vec![Value::object(entries)]));
                    }
                    let outputs = groups
                        .into_iter()
                        .map(|(_, components, group)| {
                            let name = components
                                .iter()
                                .filter(|value| !value.is_null_like())
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(", ");
                            let count = group.len();
                            let group = (!no_element).then_some(group);
                            group_info::object(name, count, group, components)
                        })
                        .collect();
                    return Ok(Some(outputs));
                }
                let mut groups: Vec<(Vec<u8>, String, Vec<Value>)> = Vec::new();
                for item in &items {
                    let (key, name) = (group_key(item)?, item.to_string());
                    if let Some((_, _, members)) =
                        groups.iter_mut().find(|(group, _, _)| group == &key)
                    {
                        members.push(item.clone());
                    } else {
                        groups.push((key, name, vec![item.clone()]));
                    }
                }
                groups.sort_by(|left, right| left.0.cmp(&right.0));
                if as_hashtable {
                    let mut entries: Vec<(String, Value)> = groups
                        .into_iter()
                        .map(|(_, name, group)| (name, Value::array(group)))
                        .collect();
                    entries.push((
                        "__TypeName".to_owned(),
                        Value::String("System.Collections.Hashtable".into()),
                    ));
                    return Ok(Some(vec![Value::object(entries)]));
                }
                let outputs = groups
                    .into_iter()
                    .map(|(_, name, group)| {
                        let count = group.len();
                        let values = vec![group.first().cloned().unwrap_or(Value::Null)];
                        let group = (!no_element).then_some(group);
                        group_info::object(name, count, group, values)
                    })
                    .collect();
                Ok(Some(outputs))
            }
            "get-culture" | "get-uiculture" => Ok(Some(vec![globalization::current_culture()])),
            "get-verb" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let named_values = |name: &str| {
                    named
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(name))
                        .map(|(_, value)| flatten_value(value.clone()))
                };
                let verbs: Vec<String> = named_values("verb")
                    .or_else(|| positional.first().map(|value| flatten_value(value.clone())))
                    .unwrap_or_default()
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                let groups: Vec<String> = named_values("group")
                    .or_else(|| positional.get(1).map(|value| flatten_value(value.clone())))
                    .unwrap_or_default()
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                let mut filters = Vec::new();
                if input.is_empty() {
                    filters.push((verbs, groups));
                } else {
                    for item in input {
                        let verbs = if verbs.is_empty() {
                            pipeline_parameter(item, "Verb")
                        } else {
                            verbs.clone()
                        };
                        let groups = if groups.is_empty() {
                            pipeline_parameter(item, "Group")
                        } else {
                            groups.clone()
                        };
                        filters.push((verbs, groups));
                    }
                }
                if filters.is_empty() {
                    filters.push((Vec::new(), Vec::new()));
                }
                let mut outputs = Vec::new();
                for (verbs, groups) in filters {
                    if let Some(group) = groups.iter().find(|group| {
                        !rpsh_commands::verbs::GROUPS
                            .iter()
                            .any(|valid| valid.eq_ignore_ascii_case(group))
                    }) {
                        let message = format!(
                            "Cannot validate argument on parameter 'Group'. The argument \"{group}\" does not belong to the set \"{}\" specified by the ValidateSet attribute. Supply an argument that is in the set and then try the command again.",
                            rpsh_commands::verbs::GROUPS.join(",")
                        );
                        let record = error_record(
                            "ParameterArgumentValidationError,Microsoft.PowerShell.Commands.GetVerbCommand",
                            "InvalidData: (:) [Get-Verb], ParameterBindingValidationException",
                            "System.Management.Automation.ParameterBindingValidationException",
                            &message,
                            &message,
                        );
                        return Err(EngineError::Script(errors::ScriptException::new(record)));
                    }
                    for verb in rpsh_commands::verbs::all() {
                        if !verbs.is_empty()
                            && !verbs
                                .iter()
                                .any(|pattern| ops::wildcard_match(verb.verb, pattern, false))
                        {
                            continue;
                        }
                        if !groups.is_empty()
                            && !groups
                                .iter()
                                .any(|group| group.eq_ignore_ascii_case(verb.group))
                        {
                            continue;
                        }
                        outputs.push(Value::object(vec![
                            (
                                "__TypeName".to_owned(),
                                Value::String(verb.type_name().into()),
                            ),
                            ("__Text".to_owned(), Value::String(verb.type_name().into())),
                            ("Verb".to_owned(), Value::String(verb.verb.into())),
                            (
                                "AliasPrefix".to_owned(),
                                Value::String(verb.alias_prefix.into()),
                            ),
                            ("Group".to_owned(), Value::String(verb.group.into())),
                            (
                                "Description".to_owned(),
                                Value::String(verb.description.into()),
                            ),
                        ]));
                    }
                }
                Ok(Some(outputs))
            }
            "new-guid" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let empty = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("empty") && ops::is_true(value));
                let input_value = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map(|(_, value)| value)
                    .or_else(|| positional.first());
                let text = if empty {
                    "00000000-0000-0000-0000-000000000000".to_owned()
                } else if let Some(value) = input_value {
                    let text = value.to_string();
                    parse_guid_text(&text).ok_or_else(|| {
                        let message = "Unrecognized Guid format.".to_owned();
                        let record = error_record(
                            "UnrecognizedGuidFormat,Microsoft.PowerShell.Commands.NewGuidCommand",
                            "InvalidArgument: (:) [New-Guid], ParameterBindingException",
                            "System.Management.Automation.ParameterBindingException",
                            &message,
                            &message,
                        );
                        EngineError::Script(errors::ScriptException::new(record))
                    })?
                } else {
                    new_guid_v7()
                };
                Ok(Some(vec![Value::object(vec![
                    ("__TypeName".to_owned(), Value::String("System.Guid".into())),
                    ("__Text".to_owned(), Value::String(text.as_str().into())),
                    ("Guid".to_owned(), Value::String(text.as_str().into())),
                ])]))
            }
            "get-uptime" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let seconds = system_uptime_seconds()?;
                let since = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("since") && ops::is_true(value));
                if since {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |duration| duration.as_secs() as i64);
                    let boot = now - seconds as i64;
                    let days = boot.div_euclid(86_400);
                    let time = boot.rem_euclid(86_400);
                    let (year, month, day) = civil_from_days(days);
                    Ok(Some(vec![datetime_value(
                        year,
                        month,
                        day,
                        (time / 3600) as i32,
                        (time % 3600 / 60) as i32,
                        (time % 60) as i32,
                    )]))
                } else {
                    Ok(Some(vec![timespan_value((seconds as i64) * 10_000_000)]))
                }
            }
            "new-temporarydirectory" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                if named.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("whatif") || name.eq_ignore_ascii_case("confirm")
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-TemporaryDirectory WhatIf and Confirm",
                    }
                    .into());
                }
                let prefix = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("prefix"))
                    .map_or_else(String::new, |(_, value)| value.to_string());
                let directory = std::env::temp_dir();
                let _ = std::fs::create_dir_all(&directory);
                for _ in 0..16 {
                    let path = directory.join(format!("{prefix}{}", random_suffix(6)));
                    match std::fs::create_dir(&path) {
                        Ok(()) => {
                            return Ok(Some(vec![item_value(&path.to_string_lossy())]));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(_) => break,
                    }
                }
                Err(RuntimeError::NotImplemented {
                    feature: "New-TemporaryDirectory cannot create a directory here",
                }
                .into())
            }
            "new-temporaryfile" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                if named.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("whatif") || name.eq_ignore_ascii_case("confirm")
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-TemporaryFile WhatIf and Confirm",
                    }
                    .into());
                }
                let directory = std::env::temp_dir();
                let _ = std::fs::create_dir_all(&directory);
                for _ in 0..16 {
                    let path = directory.join(format!("tmp{}.tmp", random_suffix(6)));
                    match std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&path)
                    {
                        Ok(_) => {
                            return Ok(Some(vec![item_value(&path.to_string_lossy())]));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                        Err(_) => break,
                    }
                }
                Err(RuntimeError::NotImplemented {
                    feature: "New-TemporaryFile cannot create a file here",
                }
                .into())
            }
            "resolve-path" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(path) = path else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Resolve-Path without a path",
                    }
                    .into());
                };
                if path.contains(['*', '?']) {
                    let mut matches: Vec<Value> = expand_glob(&path)
                        .into_iter()
                        .map(|path| {
                            let path = std::fs::canonicalize(&path)
                                .map_or(path, |path| path.to_string_lossy().into_owned());
                            Value::object(vec![("Path".to_owned(), Value::String(path.into()))])
                        })
                        .collect();
                    matches.sort_by_key(ToString::to_string);
                    return Ok(Some(matches));
                }
                let Ok(resolved) = std::fs::canonicalize(&path) else {
                    self.report_missing_path("Resolve-Path", &path)?;
                    return Ok(Some(Vec::new()));
                };
                Ok(Some(vec![Value::object(vec![(
                    "Path".to_owned(),
                    Value::String(resolved.to_string_lossy().to_string().into()),
                )])]))
            }
            "set-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::SET_ITEM, &positional, &mut named)?;
                let named_path = function_drive::option(&named, &["Path", "LiteralPath"]);
                let paths = string_parameter(
                    positional.get(..1).unwrap_or_default(),
                    &named,
                    &["Path", "LiteralPath"],
                );
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Set-Item without a path",
                    }
                    .into());
                }
                let supplied = function_drive::option(&named, &["Value"])
                    .or_else(|| positional.get(usize::from(named_path.is_none())));
                let passthru = function_drive::switch(&named, "PassThru");
                let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                let mut output = Vec::new();
                for path in paths {
                    if let Some(name) = function_drive::name(&path) {
                        let op = ProviderCommand::SetItem;
                        let values = self.provider_input(supplied, input, op, &named)?;
                        for value in values {
                            for name in self.function_names(name, literal) {
                                let result = self
                                    .set_drive_function(&name, value, op, &named)
                                    .map(|f| f.filter(|_| passthru).map(FunctionDef::info));
                                output.extend(self.cmdlet_result(result, &named)?.flatten());
                            }
                        }
                        continue;
                    }
                    let value = supplied.unwrap_or(&Value::Null);
                    let Some((provider, name)) = path.split_once(':') else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Set-Item outside a provider",
                        }
                        .into());
                    };
                    let name = name.trim_start_matches('\\');
                    if provider.eq_ignore_ascii_case("env") {
                        environment::set(&mut self.variables, name, value);
                    } else if provider.eq_ignore_ascii_case("variable") {
                        let key = strip_scope(name);
                        let key = encoding::variable_name(key).unwrap_or(key).to_owned();
                        self.variables.insert_scoped(name, key, value.clone());
                    } else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Set-Item for this provider",
                        }
                        .into());
                    }
                }
                Ok(Some(output))
            }
            "clear-item" => {
                let (positional, named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                let op = ProviderCommand::ClearItem;
                op.check_parameters(&named)?;
                let paths = string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Clear-Item without a path",
                    }
                    .into());
                }
                let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                for path in paths {
                    if let Some((drive, name)) = path.split_once(':')
                        && drive.eq_ignore_ascii_case("env")
                        && !name.contains(['*', '?', '['])
                        && environment::get(&self.variables, name).is_some()
                        && named.iter().all(|(key, _)| {
                            key.eq_ignore_ascii_case("path")
                                || key.eq_ignore_ascii_case("literalpath")
                        })
                    {
                        environment::set(&mut self.variables, name, &Value::Null);
                        continue;
                    }
                    let Some(name) = function_drive::name(&path) else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Clear-Item for this provider",
                        }
                        .into());
                    };
                    for name in self.function_names(name, literal) {
                        let result = self.clear_drive_function(&name, op, &named);
                        self.cmdlet_result(result, &named)?;
                    }
                }
                Ok(Some(Vec::new()))
            }
            "set-itemproperty" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let paths = string_parameter(
                    positional.get(..1).unwrap_or_default(),
                    &named,
                    &["Path", "LiteralPath"],
                );
                let name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| value.to_string());
                let value = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                    .map(|(_, value)| value.clone())
                    .or_else(|| positional.get(1).cloned());
                let (Some(name), Some(value)) = (name, value) else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Set-ItemProperty without a name and value",
                    }
                    .into());
                };
                if !name.eq_ignore_ascii_case("IsReadOnly") {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Set-ItemProperty with this property",
                    }
                    .into());
                }
                let readonly = ops::is_true(&value);
                for path in paths {
                    let Ok(metadata) = std::fs::metadata(&path) else {
                        self.report_missing_path("Set-ItemProperty", &path)?;
                        continue;
                    };
                    let mut permissions = metadata.permissions();
                    permissions.set_readonly(readonly);
                    std::fs::set_permissions(&path, permissions).map_err(|_| {
                        RuntimeError::NotImplemented {
                            feature: "Set-ItemProperty cannot write this file",
                        }
                    })?;
                }
                Ok(Some(Vec::new()))
            }
            "get-itemproperty" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-ItemProperty without a path",
                    }
                    .into());
                }
                let names: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut outputs = Vec::new();
                for path in paths {
                    let path = expand_home(&path);
                    let matched = if path.contains(['*', '?']) {
                        expand_glob(&path)
                    } else {
                        vec![path]
                    };
                    for path in matched {
                        if !std::path::Path::new(&path).exists() {
                            self.report_missing_path("Get-ItemProperty", &path)?;
                            continue;
                        }
                        let value = item_value(&path);
                        if !names.is_empty()
                            && let Value::Object(entries) = &value
                        {
                            outputs.push(Value::object(
                                entries
                                    .entries()
                                    .iter()
                                    .filter(|(key, _)| {
                                        key == "__TypeName"
                                            || names
                                                .iter()
                                                .any(|name| name.eq_ignore_ascii_case(key))
                                    })
                                    .map(|(key, value)| (key.clone(), value.clone()))
                                    .collect(),
                            ));
                            continue;
                        }
                        outputs.push(value);
                    }
                }
                Ok(Some(outputs))
            }
            "get-itempropertyvalue" => self.get_item_property_value(arguments).map(Some),
            "import-powershelldatafile" => self.import_powershell_data_file(arguments).map(Some),
            "write-progress" => self.write_progress(arguments).map(Some),
            "import-localizeddata" => self.import_localized_data(arguments).map(Some),
            "convert-path" => self
                .convert_path(arguments, input, pipeline.is_some())
                .map(Some),
            "new-itemproperty" => self
                .change_item_property(Change::New, arguments, pipeline.is_some())
                .map(Some),
            "remove-itemproperty" => self
                .change_item_property(Change::Remove, arguments, pipeline.is_some())
                .map(Some),
            "clear-itemproperty" => self
                .change_item_property(Change::Clear, arguments, pipeline.is_some())
                .map(Some),
            "copy-itemproperty" => self
                .change_item_property(Change::Copy, arguments, pipeline.is_some())
                .map(Some),
            "move-itemproperty" => self
                .change_item_property(Change::Move, arguments, pipeline.is_some())
                .map(Some),
            "rename-itemproperty" => self
                .change_item_property(Change::Rename, arguments, pipeline.is_some())
                .map(Some),
            "start-process" => self.start_process(arguments, pipeline.is_some()).map(Some),
            "wait-process" => self
                .control_process(Control::Wait, arguments, input, pipeline.is_some())
                .map(Some),
            "stop-process" => self
                .control_process(Control::Stop, arguments, input, pipeline.is_some())
                .map(Some),
            "get-executionpolicy" => self
                .get_execution_policy(arguments, pipeline.is_some())
                .map(Some),
            "set-executionpolicy" => self
                .set_execution_policy(arguments, pipeline.is_some())
                .map(Some),
            "convertto-securestring" => self
                .convert_to_secure_string(arguments, input, pipeline.is_some())
                .map(Some),
            "convertfrom-securestring" => self
                .convert_from_secure_string(arguments, input, pipeline.is_some())
                .map(Some),
            "test-connection" => self
                .test_connection(arguments, input, pipeline.is_some())
                .map(Some),
            "format-hex" => self.format_hex(arguments, pipeline).map(Some),
            "convertto-xml" => self.convert_to_xml(arguments, pipeline).map(Some),
            "format-custom" => self.format_custom(arguments, pipeline).map(Some),
            "convertto-clixml" => self.convert_to_clixml(arguments, pipeline).map(Some),
            "convertfrom-clixml" => self.convert_from_clixml(arguments, pipeline).map(Some),
            "export-clixml" => self.export_clixml(arguments, pipeline).map(Some),
            "import-clixml" => self.import_clixml(arguments, pipeline).map(Some),
            "format-wide" => self.format_wide(arguments, pipeline).map(Some),
            "set-strictmode" => self.set_strict_mode(arguments, input).map(Some),
            "get-history" | "add-history" | "clear-history" => {
                self.history_cmdlet(&lower, arguments, pipeline).map(Some)
            }
            "invoke-history" => self.invoke_history(arguments, pipeline).map(Some),
            "read-host" => self.read_host(arguments, input).map(Some),
            "set-psdebug" => self.set_ps_debug(arguments, input).map(Some),
            "get-item" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Item without a path",
                    }
                    .into());
                }
                let patterns = |wanted: &str| -> Vec<String> {
                    function_drive::option(&named, &[wanted]).map_or_else(Vec::new, |value| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                };
                let (include, exclude, filter) =
                    (patterns("include"), patterns("exclude"), patterns("filter"));
                if !(include.is_empty() && exclude.is_empty() && filter.is_empty())
                    && !paths
                        .iter()
                        .all(|path| path.contains(['*', '?']) && !path.contains(':'))
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Item filters without a wildcard file path",
                    }
                    .into());
                }
                let kept = |path: &str| {
                    let leaf = path.rsplit('/').next().unwrap_or(path);
                    let matches = |pattern: &String| ops::wildcard_match(leaf, pattern, false);
                    (include.is_empty() || include.iter().any(matches))
                        && !exclude.iter().any(matches)
                        && (filter.is_empty() || filter.iter().any(matches))
                };
                let mut outputs = Vec::new();
                for path in paths {
                    if path.contains(['*', '?'])
                        && let Some(items) = self.provider_children(&path, false, None)
                    {
                        outputs.extend(items);
                        continue;
                    }
                    if let Some(item) = self.provider_item(&path) {
                        match item {
                            Ok(item) => outputs.push(item),
                            Err(RuntimeError::Script { id, .. })
                                if id.starts_with("PathNotFound,") =>
                            {
                                self.report_missing_path("Get-Item", &path)?;
                            }
                            Err(error) => return Err(error.into()),
                        }
                        continue;
                    }
                    let path = expand_home(&path);
                    if path.contains(['*', '?']) {
                        let mut matched = expand_glob(&path);
                        matched.sort_by_key(|path| {
                            (!std::path::Path::new(path).is_dir(), path.to_lowercase())
                        });
                        for matched in matched.iter().filter(|path| kept(path)) {
                            outputs.push(item_value(matched));
                        }
                        continue;
                    }
                    if !std::path::Path::new(&path).exists() {
                        self.report_missing_path("Get-Item", &path)?;
                        continue;
                    }
                    outputs.push(item_value(&path));
                }
                Ok(Some(outputs))
            }
            "rename-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::RENAME_ITEM, &positional, &mut named)?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let new_name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("newname"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.get(1).map(ToString::to_string));
                let (Some(path), Some(new_name)) = (path, new_name) else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Rename-Item without a path and new name",
                    }
                    .into());
                };
                let target = std::path::Path::new(&path).parent().map_or_else(
                    || std::path::PathBuf::from(&new_name),
                    |parent| parent.join(&new_name),
                );
                if !self.may_place(&file_guard::RENAME_ITEM, &path, &target, &named)? {
                    return Ok(Some(Vec::new()));
                }
                if std::fs::rename(&path, &target).is_err() {
                    self.report_missing_path("Rename-Item", &path)?;
                }
                Ok(Some(Vec::new()))
            }
            "new-object" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let type_name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("typename"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(type_name) = type_name else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Object without a type name",
                    }
                    .into());
                };
                if type_name.eq_ignore_ascii_case("PSObject")
                    || type_name.eq_ignore_ascii_case("PSCustomObject")
                    || type_name.eq_ignore_ascii_case("System.Management.Automation.PSCustomObject")
                {
                    if let Some((_, property)) = named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                        && let Value::Object(entries) = property
                    {
                        return Ok(Some(vec![Value::object(
                            visible_entries(&entries.entries())
                                .iter()
                                .map(|(name, value)| ((*name).clone(), (*value).clone()))
                                .collect(),
                        )]));
                    }
                    return Ok(Some(vec![Value::object(Vec::new())]));
                }
                // `New-Object Version 1,2` passes the arguments by position.
                let by_position = positional.get(usize::from(
                    function_drive::option(&named, &["typename"]).is_none(),
                ));
                if positional.len() > 2 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Object with more positional arguments",
                    }
                    .into());
                }
                let arguments = function_drive::option(&named, &["argumentlist"])
                    .or(by_position)
                    .map(|value| flatten_value(value.clone()))
                    .unwrap_or_default();
                let constructor_failed = || RuntimeError::NotImplemented {
                    feature: "New-Object with this constructor",
                };
                match type_name.to_ascii_lowercase().as_str() {
                    "system.collections.arraylist" | "collections.arraylist" => {
                        let empty = match arguments.as_slice() {
                            [] => true,
                            [value] => is_numeric_value(value),
                            _ => false,
                        };
                        if !empty {
                            return Err(constructor_failed().into());
                        }
                        return Ok(Some(vec![Value::ArrayList(
                            rpsh_runtime::ArrayList::from_values(Vec::new()),
                        )]));
                    }
                    "system.collections.hashtable" | "collections.hashtable" => {
                        let empty = match arguments.as_slice() {
                            [] => true,
                            [value] => is_numeric_value(value),
                            _ => false,
                        };
                        if !empty {
                            return Err(constructor_failed().into());
                        }
                        return Ok(Some(vec![environment::table(Vec::new())]));
                    }
                    "system.collections.generic.list[object]"
                    | "system.collections.generic.list[system.object]" => {
                        let empty = match arguments.as_slice() {
                            [] => true,
                            [value] => is_numeric_value(value),
                            _ => false,
                        };
                        if !empty {
                            return Err(constructor_failed().into());
                        }
                        return Ok(Some(vec![Value::ObjectList(
                            rpsh_runtime::ArrayList::from_values(Vec::new()),
                        )]));
                    }
                    "system.version" | "version" => {
                        let text = match arguments.as_slice() {
                            [] => "0.0".to_owned(),
                            [value] => value.to_string(),
                            values => values
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join("."),
                        };
                        return Ok(Some(vec![version_value(text)]));
                    }
                    "system.object" | "object" => {
                        return Ok(Some(vec![Value::object(vec![(
                            "__TypeName".to_owned(),
                            Value::String("System.Object".into()),
                        )])]));
                    }
                    _ => {}
                }
                Err(RuntimeError::NotImplemented {
                    feature: "New-Object with this type",
                }
                .into())
            }
            "new-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::NEW_ITEM, &positional, &mut named)?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(path) = path else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Item without a path",
                    }
                    .into());
                };
                let provider_path = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| value.to_string())
                    .filter(|_| path.ends_with(':'))
                    .map_or_else(|| path.clone(), |name| format!("{path}{name}"));
                if let Some(name) = function_drive::name(&provider_path) {
                    let op = ProviderCommand::NewItem;
                    let path_named =
                        function_drive::option(&named, &["Path", "LiteralPath"]).is_some();
                    if let Some(extra) = positional.get(usize::from(!path_named)) {
                        return Err(op.extra_positional(extra));
                    }
                    let mut output = Vec::new();
                    let values = self.provider_input(
                        function_drive::option(&named, &["Value"]),
                        input,
                        op,
                        &named,
                    )?;
                    for value in values {
                        let result = self
                            .set_drive_function(name, value, op, &named)
                            .map(|f| f.map(FunctionDef::info));
                        output.extend(self.cmdlet_result(result, &named)?.flatten());
                    }
                    return Ok(Some(output));
                }
                if let Some((provider, name)) = provider_path.split_once(':') {
                    let name = name.trim_start_matches("\\");
                    if !name.is_empty() && provider.eq_ignore_ascii_case("alias") {
                        let value = named
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                            .map(|(_, value)| value.clone())
                            .unwrap_or(Value::Null);
                        let definition = value.to_string();
                        if self.aliases.get(name).is_some()
                            && !named.iter().any(|(key, value)| {
                                key.eq_ignore_ascii_case("force") && ops::is_true(value)
                            })
                        {
                            return Err(RuntimeError::NotImplemented {
                                feature: "New-Item on an existing alias without Force",
                            }
                            .into());
                        }
                        let alias = self.aliases.set(name.to_owned(), definition, String::new());
                        return Ok(Some(vec![alias.value()]));
                    }
                    if !name.is_empty()
                        && (provider.eq_ignore_ascii_case("env")
                            || provider.eq_ignore_ascii_case("variable"))
                    {
                        let value = named
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                            .map(|(_, value)| value.clone())
                            .unwrap_or(Value::Null);
                        let value = if provider.eq_ignore_ascii_case("env") {
                            environment::set(&mut self.variables, name, &value);
                            environment::get(&self.variables, name).unwrap_or(Value::Null)
                        } else {
                            self.variables
                                .insert(strip_scope(name).to_owned(), value.clone());
                            value
                        };
                        return Ok(Some(vec![Value::object(vec![
                            ("Name".to_owned(), Value::String(name.into())),
                            ("Value".to_owned(), value),
                        ])]));
                    }
                }
                let item_type = item_kind(function_drive::option(&named, &["ItemType"]))?;
                let path = match named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| value.to_string())
                {
                    Some(name) => format!("{path}/{name}"),
                    None => path,
                };
                let target = std::path::Path::new(&path);
                let directory = item_type == "directory";
                if item_type != "symboliclink" && !self.may_create(&path, directory, &named)? {
                    return Ok(Some(Vec::new()));
                }
                if item_type == "symboliclink" {
                    let Some(link_target) = named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("target"))
                        .map(|(_, value)| value.to_string())
                    else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "New-Item SymbolicLink without -Target",
                        }
                        .into());
                    };
                    #[cfg(unix)]
                    {
                        std::os::unix::fs::symlink(&link_target, target).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "New-Item cannot create this symlink",
                            }
                        })?;
                        return Ok(Some(Vec::new()));
                    }
                    #[cfg(not(unix))]
                    {
                        let _ = link_target;
                        return Err(RuntimeError::NotImplemented {
                            feature: "New-Item SymbolicLink on this platform",
                        }
                        .into());
                    }
                }
                if directory {
                    std::fs::create_dir_all(target).map_err(|_| RuntimeError::NotImplemented {
                        feature: "New-Item cannot create this directory",
                    })?;
                } else {
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let value = match (function_drive::option(&named, &["value"]), input) {
                        (Some(value), []) => value.to_string(),
                        (None, []) => String::new(),
                        (None, [piped]) => piped.to_string(),
                        _ => {
                            return Err(RuntimeError::NotImplemented {
                                feature: "New-Item with this pipeline input",
                            }
                            .into());
                        }
                    };
                    std::fs::write(target, value.as_bytes()).map_err(|_| {
                        RuntimeError::NotImplemented {
                            feature: "New-Item cannot create this file",
                        }
                    })?;
                }
                Ok(Some(vec![Value::object(vec![
                    (
                        "__TypeName".to_owned(),
                        Value::String(
                            if directory {
                                "System.IO.DirectoryInfo"
                            } else {
                                "System.IO.FileInfo"
                            }
                            .into(),
                        ),
                    ),
                    (
                        "FullName".to_owned(),
                        Value::String(fs_paths::full_path(&path).into()),
                    ),
                ])]))
            }
            "remove-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::REMOVE_ITEM, &positional, &mut named)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Remove-Item without a path",
                    }
                    .into());
                }
                let mut targets = Vec::new();
                for path in paths {
                    let provider_path = path.split_once(':').is_some_and(|(provider, _)| {
                        matches!(
                            provider.to_ascii_lowercase().as_str(),
                            "env" | "variable" | "alias" | "function"
                        )
                    });
                    if path.contains(['*', '?']) && !provider_path {
                        let force = function_drive::switch(&named, "Force");
                        targets.extend(file_guard::matches(&path, force));
                    } else {
                        targets.push(path);
                    }
                }
                for path in targets {
                    if let Some((provider, name)) = path.split_once(':') {
                        let name = name.trim_start_matches("\\");
                        let wildcard = name.contains(['*', '?']);
                        match provider.to_ascii_lowercase().as_str() {
                            "env" => {
                                if wildcard {
                                    for key in environment::entries(&self.variables)
                                        .keys()
                                        .filter(|key| ops::wildcard_match(key, name, false))
                                    {
                                        environment::set(&mut self.variables, key, &Value::Null);
                                    }
                                } else {
                                    environment::set(&mut self.variables, name, &Value::Null);
                                }
                                continue;
                            }
                            "variable" => {
                                if wildcard {
                                    let keys: Vec<String> = self
                                        .variables
                                        .keys()
                                        .filter(|key| ops::wildcard_match(key, name, false))
                                        .cloned()
                                        .collect();
                                    for key in keys {
                                        self.variables.remove(&key);
                                    }
                                } else {
                                    let key = strip_scope(name);
                                    self.variables.remove_scoped(name, key);
                                }
                                continue;
                            }
                            "alias" => {
                                let force = named.iter().any(|(key, value)| {
                                    key.eq_ignore_ascii_case("force") && ops::is_true(value)
                                });
                                let keys: Vec<String> = if wildcard {
                                    self.aliases
                                        .iter()
                                        .filter(|alias| {
                                            ops::wildcard_match(alias.name, name, false)
                                        })
                                        .map(|alias| alias.name.to_owned())
                                        .collect()
                                } else {
                                    vec![name.to_owned()]
                                };
                                if !force
                                    && keys.iter().any(|key| {
                                        self.aliases
                                            .get(key)
                                            .is_some_and(|alias| alias.options.read_only())
                                    })
                                {
                                    return Err(RuntimeError::NotImplemented {
                                        feature: "removing a read-only alias without Force",
                                    }
                                    .into());
                                }
                                for key in keys {
                                    self.aliases.remove(&key);
                                }
                                continue;
                            }
                            "function" => {
                                let name = function_drive::name(&path).expect("Function drive");
                                if name.is_empty() {
                                    return Err(RuntimeError::NotImplemented {
                                        feature: "Remove-Item on the Function drive root",
                                    }
                                    .into());
                                }
                                let literal =
                                    function_drive::option(&named, &["LiteralPath"]).is_some();
                                for name in self.function_names(name, literal) {
                                    let result = self.clear_drive_function(
                                        &name,
                                        ProviderCommand::RemoveItem,
                                        &named,
                                    );
                                    self.cmdlet_result(result, &named)?;
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    let Some(target) = self.may_remove(&path, &named)? else {
                        continue;
                    };
                    if target.symlink_metadata().is_ok_and(|item| item.is_dir()) {
                        std::fs::remove_dir_all(target).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Remove-Item cannot remove this directory",
                            }
                        })?;
                    } else if target.exists() {
                        std::fs::remove_file(target).map_err(|_| RuntimeError::NotImplemented {
                            feature: "Remove-Item cannot remove this file",
                        })?;
                    }
                }
                Ok(Some(Vec::new()))
            }
            "copy-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::COPY_ITEM, &positional, &mut named)?;
                let destination_named = named
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("destination"));
                let mut paths: Vec<String> = string_parameter(
                    if destination_named {
                        &positional
                    } else {
                        positional.get(..1).unwrap_or_default()
                    },
                    &named,
                    &["Path", "LiteralPath"],
                );
                let destination = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("destination"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.get(1).map(ToString::to_string));
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Copy-Item without source and destination",
                    }
                    .into());
                }
                let Some(destination) = destination else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Copy-Item without source and destination",
                    }
                    .into());
                };
                let recurse = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("recurse") && ops::is_true(value)
                });
                let mut sources = Vec::new();
                for path in paths.drain(..) {
                    if path.contains(['*', '?']) {
                        let force = function_drive::switch(&named, "Force");
                        sources.extend(file_guard::matches(&path, force));
                    } else {
                        sources.push(path);
                    }
                }
                for source in sources {
                    let target = if std::path::Path::new(&destination).is_dir() {
                        let name = std::path::Path::new(&source)
                            .file_name()
                            .map_or_else(String::new, |name| name.to_string_lossy().to_string());
                        format!("{destination}/{name}")
                    } else {
                        destination.clone()
                    };
                    if !self.may_copy(&source, &target, &named)? {
                        continue;
                    }
                    if std::path::Path::new(&source).is_dir() && recurse {
                        copy_directory(&source, &target).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Copy-Item cannot copy this directory",
                            }
                        })?;
                    } else {
                        std::fs::copy(&source, &target).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Copy-Item cannot copy this file",
                            }
                        })?;
                    }
                }
                Ok(Some(Vec::new()))
            }
            "move-item" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::MOVE_ITEM, &positional, &mut named)?;
                let destination_named = named
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("destination"));
                let paths: Vec<String> = string_parameter(
                    if destination_named {
                        &positional
                    } else {
                        positional.get(..1).unwrap_or_default()
                    },
                    &named,
                    &["Path", "LiteralPath"],
                );
                let destination = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("destination"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.get(1).map(ToString::to_string));
                let Some(destination) = destination else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Move-Item without source and destination",
                    }
                    .into());
                };
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Move-Item without source and destination",
                    }
                    .into());
                }
                let mut sources = Vec::new();
                for path in paths {
                    if path.contains(['*', '?']) {
                        let force = function_drive::switch(&named, "Force");
                        sources.extend(file_guard::matches(&path, force));
                    } else {
                        sources.push(path);
                    }
                }
                for source in sources {
                    let target = if std::path::Path::new(&destination).is_dir() {
                        let name = std::path::Path::new(&source)
                            .file_name()
                            .map_or_else(String::new, |name| name.to_string_lossy().to_string());
                        format!("{destination}/{name}")
                    } else {
                        destination.clone()
                    };
                    let to = std::path::Path::new(&target);
                    if !self.may_place(&file_guard::MOVE_ITEM, &source, to, &named)? {
                        continue;
                    }
                    std::fs::rename(&source, &target).map_err(|_| {
                        RuntimeError::NotImplemented {
                            feature: "Move-Item cannot move this file",
                        }
                    })?;
                }
                Ok(Some(Vec::new()))
            }
            "get-childitem" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let mut paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    paths.push(".".to_owned());
                }
                let recurse = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("recurse") && ops::is_true(value)
                });
                let files_only = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("file") && ops::is_true(value));
                let directories_only = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("directory") && ops::is_true(value)
                });
                let names_only = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("name") && ops::is_true(value));
                let filter = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("filter"))
                    .map(|(_, value)| value.to_string());
                let force = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("force") && ops::is_true(value));
                let attributes: Vec<(bool, String)> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("attributes"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(|value| {
                                let text = value.to_string();
                                match text.strip_prefix('!') {
                                    Some(rest) => (true, rest.to_ascii_lowercase()),
                                    None => (false, text.to_ascii_lowercase()),
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                for (_, attribute) in &attributes {
                    if attribute != "directory"
                        && attribute != "hidden"
                        && attribute != "readonly"
                        && attribute != "reparsepoint"
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Get-ChildItem with this attribute",
                        }
                        .into());
                    }
                }
                if paths.len() == 1
                    && let Some(items) =
                        self.provider_children(&paths[0], names_only, filter.as_deref())
                {
                    return Ok(Some(items));
                }
                let exclude: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("exclude"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let include: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("include"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let depth = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("depth"))
                    .map(|(_, value)| convert_int32(value))
                    .transpose()?;
                let recurse = recurse || depth.is_some();
                let wildcard_path = paths.iter().any(|path| path.contains(['*', '?']));
                let metadata_base = if paths.len() == 1 && !wildcard_path {
                    Some(expand_home(&paths[0]))
                } else {
                    None
                };
                let mut entries: Vec<(String, bool, u64, String)> = Vec::new();
                let filtered = !include.is_empty() || !exclude.is_empty();
                for path in &paths {
                    let path = expand_home(path);
                    // Without `-Recurse`, `-Include` is matched against the
                    // directory asked for, not what is in it.
                    if !include.is_empty()
                        && !recurse
                        && !path.contains(['*', '?'])
                        && std::path::Path::new(&path).is_dir()
                    {
                        let leaf = std::path::absolute(&path).ok().and_then(|full| {
                            full.file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                        });
                        if leaf.is_some_and(|leaf| {
                            include
                                .iter()
                                .any(|pattern| ops::wildcard_match(&leaf, pattern, false))
                        }) {
                            return Err(RuntimeError::NotImplemented {
                                feature: "Get-ChildItem -Include of the directory itself",
                            }
                            .into());
                        }
                        continue;
                    }
                    let first = entries.len();
                    let globbed = path.contains(['*', '?']);
                    if globbed {
                        for matched in expand_glob(&path) {
                            let target = std::path::Path::new(&matched);
                            let is_dir = target.is_dir();
                            let length = target.metadata().map_or(0, |meta| meta.len());
                            let full = fs_paths::full_path(&matched);
                            entries.push((matched, is_dir, length, full));
                        }
                    } else if std::path::Path::new(&path).is_file() {
                        let length = std::fs::metadata(&path).map_or(0, |meta| meta.len());
                        let full = fs_paths::full_path(&path);
                        let name = if names_only {
                            path.rsplit('/').next().unwrap_or(&path).to_owned()
                        } else {
                            path
                        };
                        entries.push((name, false, length, full));
                    } else {
                        let include_hidden = force
                            || attributes
                                .iter()
                                .any(|(negated, attribute)| !negated && attribute == "hidden");
                        collect_children(
                            &path,
                            recurse,
                            include_hidden,
                            filtered,
                            "",
                            &mut entries,
                        );
                    }
                    // Matches of a wildcard list directories first.
                    if globbed {
                        entries[first..]
                            .sort_by_key(|(name, is_dir, _, _)| (!*is_dir, name.to_lowercase()));
                    }
                }
                if let Some(depth) = depth {
                    let depth = depth.max(0) as usize;
                    entries.retain(|(name, _, _, _)| name.matches('/').count() <= depth);
                }
                entries.retain(|(name, is_dir, _, _)| {
                    let leaf = name.rsplit('/').next().unwrap_or(name);
                    for (negated, attribute) in &attributes {
                        let metadata_path = metadata_base.as_ref().map_or_else(
                            || name.clone(),
                            |base| {
                                format!(
                                    "{}/{}",
                                    base.trim_end_matches('/'),
                                    name.trim_start_matches('/')
                                )
                            },
                        );
                        let value = if attribute == "directory" {
                            *is_dir
                        } else if attribute == "readonly" {
                            std::fs::metadata(name)
                                .map(|meta| meta.permissions().readonly())
                                .unwrap_or(false)
                        } else if attribute == "reparsepoint" {
                            std::fs::symlink_metadata(&metadata_path)
                                .map(|meta| meta.file_type().is_symlink())
                                .unwrap_or(false)
                        } else {
                            leaf.starts_with('.')
                        };
                        if value == *negated {
                            return false;
                        }
                    }
                    if files_only && *is_dir {
                        return false;
                    }
                    if directories_only && !*is_dir {
                        return false;
                    }
                    let leaf = name.rsplit('/').next().unwrap_or(name);
                    if exclude
                        .iter()
                        .any(|pattern| ops::wildcard_match(leaf, pattern, false))
                    {
                        return false;
                    }
                    if !include.is_empty()
                        && !include
                            .iter()
                            .any(|pattern| ops::wildcard_match(leaf, pattern, false))
                    {
                        return false;
                    }
                    match &filter {
                        Some(filter) => ops::wildcard_match(leaf, filter, false),
                        None => true,
                    }
                });
                Ok(Some(
                    entries
                        .into_iter()
                        .map(|(name, is_dir, length, full)| {
                            if names_only {
                                let leaf = if wildcard_path {
                                    name.rsplit('/').next().unwrap_or(&name).to_owned()
                                } else {
                                    name.clone()
                                };
                                Value::String(leaf.into())
                            } else {
                                let leaf = name.rsplit('/').next().unwrap_or(&name).to_owned();
                                let mut entries = vec![
                                    (
                                        "__TypeName".to_owned(),
                                        Value::String(
                                            if is_dir {
                                                "System.IO.DirectoryInfo"
                                            } else {
                                                "System.IO.FileInfo"
                                            }
                                            .into(),
                                        ),
                                    ),
                                    ("Name".to_owned(), Value::String(leaf.clone().into())),
                                    ("FullName".to_owned(), Value::String(full.into())),
                                    ("PSIsContainer".to_owned(), Value::Bool(is_dir)),
                                    (
                                        "Mode".to_owned(),
                                        Value::String(
                                            if is_dir { "d----" } else { "-----" }.into(),
                                        ),
                                    ),
                                    ("Length".to_owned(), Value::Int64(length as i64)),
                                ];
                                let metadata_path = metadata_base.as_ref().map_or_else(
                                    || name.clone(),
                                    |base| {
                                        format!(
                                            "{}/{}",
                                            base.trim_end_matches('/'),
                                            name.trim_start_matches('/')
                                        )
                                    },
                                );
                                if let Ok(metadata) = std::fs::symlink_metadata(&metadata_path)
                                    && metadata.file_type().is_symlink()
                                {
                                    entries.push((
                                        "LinkType".to_owned(),
                                        Value::String("SymbolicLink".into()),
                                    ));
                                    entries.push((
                                        "Target".to_owned(),
                                        Value::String(
                                            std::fs::read_link(&metadata_path)
                                                .map_or_else(
                                                    |_| String::new(),
                                                    |path| path.to_string_lossy().into_owned(),
                                                )
                                                .into(),
                                        ),
                                    ));
                                }
                                if !is_dir {
                                    let (base, extension) = fs_item::split_name(&leaf);
                                    entries
                                        .push(("BaseName".to_owned(), Value::String(base.into())));
                                    entries.push((
                                        "Extension".to_owned(),
                                        Value::String(extension.into()),
                                    ));
                                }
                                Value::object(entries)
                            }
                        })
                        .collect(),
                ))
            }
            "out-null" => Ok(Some(Vec::new())),
            "out-host" | "out-default" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let values = match function_drive::option(&named, &["inputobject"]) {
                    Some(value) if input.is_empty() => vec![value.clone()],
                    _ => input.to_vec(),
                };
                if self.capture.is_none() && self.collecting == 0 {
                    return Ok(Some(values));
                }
                // Inside an assignment or a function whose output is kept,
                // the text still goes to the host and nothing is returned.
                let objects = values.iter().any(|value| matches!(value, Value::Object(_)));
                let text = if objects {
                    format_host_stream(&values)
                } else {
                    values
                        .iter()
                        .flat_map(|value| flatten_value(value.clone()))
                        .map(|value| format!("{value}\n"))
                        .collect()
                };
                if !text.is_empty() {
                    self.show_host(text)?;
                }
                Ok(Some(Vec::new()))
            }
            "join-string" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let parameter = |wanted: &str| function_drive::option(&named, &[wanted]);
                let input_object = parameter("inputobject");
                let format_string = parameter("formatstring").map(ToString::to_string);
                let double_quote = parameter("doublequote").is_some_and(ops::is_true);
                let single_quote = parameter("singlequote").is_some_and(ops::is_true);
                let property = parameter("property").or_else(|| positional.first());
                if (input_object.is_some() && !input.is_empty())
                    || positional.len() > 1
                    || (format_string.is_some() && (double_quote || single_quote))
                    || (double_quote && single_quote)
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Join-String with these parameters together",
                    }
                    .into());
                }
                // A null item is left out; a null property is an empty one.
                let items: Vec<Value> = input_object
                    .map_or_else(|| input.to_vec(), |value| vec![value.clone()])
                    .into_iter()
                    .flat_map(flatten_value)
                    .filter(|item| !matches!(item, Value::Null | Value::AutomationNull))
                    .collect();
                let property = property.cloned();
                let separator = parameter("separator").map_or_else(
                    || {
                        self.variables
                            .get("OFS")
                            .filter(|ofs| !ofs.is_null_like())
                            .map_or_else(String::new, |ofs| ofs.to_string())
                    },
                    ToString::to_string,
                );
                let prefix =
                    parameter("outputprefix").map_or_else(String::new, ToString::to_string);
                let suffix =
                    parameter("outputsuffix").map_or_else(String::new, ToString::to_string);
                let mut values = Vec::new();
                for item in &items {
                    let value = match &property {
                        Some(Value::ScriptBlock(block)) => {
                            calculated_property_value(self, block, item)?
                        }
                        Some(property) => {
                            member(item, &property.to_string()).unwrap_or(Value::Null)
                        }
                        None => item.clone(),
                    };
                    let value = match &format_string {
                        Some(format) => {
                            ops::format(&Value::String(format.as_str().into()), &value)?.to_string()
                        }
                        None => value.to_string(),
                    };
                    values.push(if double_quote {
                        format!("\"{value}\"")
                    } else if single_quote {
                        format!("'{value}'")
                    } else {
                        value
                    });
                }
                Ok(Some(vec![Value::String(
                    format!("{prefix}{}{suffix}", values.join(&separator)).into(),
                )]))
            }
            "clear-content" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::CLEAR_CONTENT, &positional, &mut named)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.iter().any(|path| {
                    path.split_once(':').is_some_and(|(provider, name)| {
                        !name.is_empty()
                            && matches!(
                                provider.to_ascii_lowercase().as_str(),
                                "env" | "variable" | "alias"
                            )
                    })
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Clear-Content for this provider",
                    }
                    .into());
                }
                for path in paths {
                    if let Some(name) = function_drive::name(&path) {
                        let op = ProviderCommand::ClearContent;
                        op.check_parameters(&named)?;
                        let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                        for name in self.function_names(name, literal) {
                            let result = self.clear_drive_function(&name, op, &named);
                            self.cmdlet_result(result, &named)?;
                        }
                        continue;
                    }
                    let files = if path.contains(['*', '?']) {
                        file_guard::matches(&path, function_drive::switch(&named, "Force"))
                    } else {
                        vec![path]
                    };
                    for path in files {
                        if !std::path::Path::new(&path).exists() {
                            self.report_missing_path("Clear-Content", &path)?;
                            continue;
                        }
                        std::fs::write(&path, b"").map_err(|_| RuntimeError::NotImplemented {
                            feature: "Clear-Content cannot write this file",
                        })?;
                    }
                }
                Ok(Some(Vec::new()))
            }
            "add-member" => {
                let (mut positional, mut named) = self.evaluate_arguments(arguments)?;
                // `NoteProperty name value`, or the name and value alone.
                if !positional.is_empty() {
                    let taken = |wanted: &[&str]| function_drive::option(&named, wanted).is_some();
                    let typed = !taken(&["membertype"])
                        && positional.len() == 3
                        && !taken(&["name", "notepropertyname"]);
                    let expected = if typed { 3 } else { 2 };
                    if positional.len() != expected
                        || taken(&["name", "notepropertyname", "value", "notepropertyvalue"])
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Add-Member with these positional arguments",
                        }
                        .into());
                    }
                    let mut words = positional.drain(..);
                    if typed && let Some(kind) = words.next() {
                        named.push(("membertype".to_owned(), kind));
                    }
                    for (name, value) in ["name", "value"].into_iter().zip(words) {
                        named.push((name.to_owned(), value));
                    }
                }
                let member_type = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("membertype"))
                    .map(|(_, value)| value.to_string())
                    .unwrap_or_else(|| "NoteProperty".to_owned());
                if !member_type.eq_ignore_ascii_case("NoteProperty") {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Add-Member with a member type other than NoteProperty",
                    }
                    .into());
                }
                let mut additions: Vec<(String, Value)> = Vec::new();
                if let Some((_, members)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("notepropertymembers"))
                {
                    let Value::Object(entries) = members else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Add-Member -NotePropertyMembers with a non-hashtable",
                        }
                        .into());
                    };
                    let entries = entries.entries();
                    for (name, value) in visible_entries(&entries) {
                        additions.push((name.clone(), value.clone()));
                    }
                }
                let name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("notepropertyname"))
                    .or_else(|| {
                        named
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    })
                    .map(|(_, value)| value.to_string());
                if let Some(name) = name {
                    let value = named
                        .iter()
                        .find(|(key, _)| {
                            key.eq_ignore_ascii_case("notepropertyvalue")
                                || key.eq_ignore_ascii_case("value")
                        })
                        .map_or(Value::Null, |(_, value)| value.clone());
                    additions.push((name, value));
                }
                let force = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("force") && ops::is_true(value));
                let pass_thru = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("passthru") && ops::is_true(value)
                });
                let type_name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("typename"))
                    .map(|(_, value)| value.to_string())
                    .filter(|name| !name.is_empty());
                if additions.is_empty() && type_name.is_none() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Add-Member without a note property",
                    }
                    .into());
                }
                let items: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| vec![value.clone()]);
                let mut outputs = Vec::new();
                for item in &items {
                    let Value::Object(object) = item else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Add-Member on a value that is not an object",
                        }
                        .into());
                    };
                    let mut entries = object.entries().as_ref().clone();
                    for (name, value) in &additions {
                        if let Some(entry) = entries
                            .iter_mut()
                            .find(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(name))
                        {
                            if !force {
                                return Err(RuntimeError::Script {
                                    id: "MemberAlreadyExists,Microsoft.PowerShell.Commands.AddMemberCommand",
                                    category: "InvalidOperation: (:) [Add-Member], PSArgumentException".into(),
                                    exception_type: "System.Management.Automation.PSArgumentException",
                                    message: rpsh_messages::format(
                                        "AddMember/MemberAlreadyExists",
                                        &[name],
                                    ),
                                }
                                .into());
                            }
                            entry.1 = value.clone();
                        } else {
                            entries.push((name.clone(), value.clone()));
                        }
                    }
                    if let Some(type_name) = &type_name {
                        let mut names: Vec<Value> =
                            match entries.iter().find(|(key, _)| key == "__PSTypeNames") {
                                Some((_, Value::Array(names))) => names.as_ref().clone(),
                                Some((_, Value::StringArray(names))) => names.as_ref().clone(),
                                _ => match pstypenames(&entries) {
                                    Value::Array(names) => names.as_ref().clone(),
                                    Value::StringArray(names) => names.as_ref().clone(),
                                    _ => Vec::new(),
                                },
                            };
                        names.insert(0, Value::String(type_name.clone().into()));
                        entries.retain(|(key, _)| key != "__PSTypeNames");
                        entries.push(("__PSTypeNames".to_owned(), Value::array(names)));
                    }
                    object.update(|current| *current = entries);
                    if pass_thru {
                        outputs.push(item.clone());
                    }
                }
                Ok(Some(outputs))
            }
            "add-content" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::ADD_CONTENT, &positional, &mut named)?;
                let path_named = named.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("path") || name.eq_ignore_ascii_case("literalpath")
                });
                let paths = string_parameter(
                    positional.get(..1).unwrap_or_default(),
                    &named,
                    &["Path", "LiteralPath"],
                );
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Add-Content without a path",
                    }
                    .into());
                }
                if paths.iter().any(|path| {
                    path.split_once(':').is_some_and(|(provider, name)| {
                        !name.is_empty()
                            && matches!(
                                provider.to_ascii_lowercase().as_str(),
                                "env" | "variable" | "alias"
                            )
                    })
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Add-Content for this provider",
                    }
                    .into());
                }
                let values: Vec<Value> = if !input.is_empty() {
                    input.to_vec()
                } else {
                    let named_values: Vec<Value> = named
                        .iter()
                        .filter(|(name, _)| name.eq_ignore_ascii_case("value"))
                        .map(|(_, value)| value.clone())
                        .collect();
                    if named_values.is_empty() {
                        let skip = usize::from(!path_named);
                        positional
                            .iter()
                            .skip(skip)
                            .flat_map(|value| flatten_value(value.clone()))
                            .collect()
                    } else {
                        named_values
                    }
                };
                let no_newline = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("nonewline") && ops::is_true(value)
                });
                let mut text = String::new();
                for value in flatten_values(values) {
                    text.push_str(&value.to_string());
                    if !no_newline {
                        text.push('\n');
                    }
                }
                use std::io::Write as _;
                for path in paths {
                    if let Some(name) = function_drive::name(&path) {
                        let op = ProviderCommand::AddContent;
                        op.check_parameters(&named)?;
                        let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                        for name in self.function_names(name, literal) {
                            if !self.drive_should_process(op, &name, &Value::Null, &named)? {
                                continue;
                            }
                            let result = Err::<(), _>(op.unsupported_content());
                            self.cmdlet_result(result, &named)?;
                        }
                        continue;
                    }
                    let files = if path.contains(['*', '?']) {
                        file_guard::matches(&path, function_drive::switch(&named, "Force"))
                    } else {
                        vec![path]
                    };
                    for path in files {
                        let mut file = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .map_err(|_| RuntimeError::NotImplemented {
                                feature: "Add-Content cannot open this file",
                            })?;
                        file.write_all(text.as_bytes()).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Add-Content cannot write this file",
                            }
                        })?;
                    }
                }
                Ok(Some(Vec::new()))
            }
            "out-file" => {
                let (positional, named) =
                    self.evaluate_arguments_matching(arguments, out_file_binding)?;
                let named_path = function_drive::option(
                    &named,
                    &["FilePath", "Path", "LiteralPath", "PSPath", "LP"],
                );
                let (path_value, positional_encoding) = if let Some(value) = named_path {
                    (Some(value), positional.first())
                } else {
                    (positional.first(), positional.get(1))
                };
                let path = path_value
                    .filter(|value| !value.is_null_like())
                    .map(ToString::to_string);
                let Some(path) = path else {
                    let error = out_file_error(
                        "ArgumentNull",
                        "InvalidArgument: (:) [Out-File], PSArgumentNullException",
                        "System.Management.Automation.PSArgumentNullException",
                        "Cannot process argument because the value of argument \"path\" is null. Change the value of argument \"path\" to a non-null value.",
                        Value::Null,
                    );
                    self.cmdlet_result::<()>(Err(error), &named)?;
                    return Ok(Some(Vec::new()));
                };
                let append = function_drive::switch(&named, "Append");
                let force = function_drive::switch(&named, "Force");
                let no_clobber = function_drive::option(&named, &["NoClobber", "NoOverwrite"])
                    .is_some_and(ops::is_true);
                let no_newline = function_drive::switch(&named, "NoNewline");
                if function_drive::switch(&named, "Confirm") {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Out-File -Confirm",
                    }
                    .into());
                }
                let what_if = function_drive::switch(&named, "WhatIf")
                    || self
                        .variables
                        .get("WhatIfPreference")
                        .is_some_and(|value| ops::is_true(&value));
                if what_if {
                    let action = rpsh_messages::format("FormatAndOut_out_xxx/OutFile_Action", &[]);
                    let message = rpsh_messages::format(
                        "CommandBaseStrings/ShouldProcessMessage",
                        &[&action, &path],
                    );
                    self.host_notices.push(
                        rpsh_messages::format(
                            "CommandBaseStrings/ShouldProcessWhatIfMessage",
                            &[&message],
                        ) + "\n",
                    );
                    return Ok(Some(Vec::new()));
                }
                if no_clobber && !append && Path::new(&path).is_file() {
                    let full_path = std::path::absolute(&path)
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_else(|_| path.clone());
                    let message = format!("The file '{full_path}' already exists.");
                    let error = out_file_error(
                        "NoClobber",
                        &format!("ResourceExists: ({full_path}:String) [Out-File], IOException"),
                        "System.IO.IOException",
                        &message,
                        Value::String(full_path.clone().into()),
                    );
                    self.cmdlet_result::<()>(Err(error), &named)?;
                    return Ok(Some(Vec::new()));
                }
                let items: Vec<Value> = function_drive::option(&named, &["InputObject"])
                    .map_or_else(|| input.to_vec(), |value| flatten_value(value.clone()));
                let width = function_drive::option(&named, &["Width"])
                    .map(convert_int32)
                    .transpose()?
                    .unwrap_or(80);
                if width < 2 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Out-File Width below two columns",
                    }
                    .into());
                }
                let given = function_drive::option(&named, &["Width"]).is_some();
                let mut text =
                    format_views::sized(given, || format_out_string(&items, width as usize));
                if no_newline {
                    text.retain(|ch| ch != '\n' && ch != '\r');
                }
                let encoding = if let Some((_, value)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("encoding"))
                {
                    out_file_encoding(value)?
                } else if let Some(value) = positional_encoding {
                    out_file_encoding(value)?
                } else {
                    encoding::UTF8
                };
                let mut bytes = Vec::new();
                let existing_len = std::fs::metadata(&path).map_or(0, |metadata| metadata.len());
                if !append || existing_len == 0 {
                    bytes.extend_from_slice(encoding.preamble());
                }
                encoding.encode(&text, &mut bytes);
                let mut restore = None;
                if force && let Ok(metadata) = std::fs::metadata(&path) {
                    let permissions = metadata.permissions();
                    if permissions.readonly() {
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
                }
                let result = (|| -> Result<(), RuntimeError> {
                    if append {
                        let mut file = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .map_err(|_| RuntimeError::NotImplemented {
                                feature: "Out-File cannot open this file",
                            })?;
                        file.write_all(&bytes)
                            .map_err(|_| RuntimeError::NotImplemented {
                                feature: "Out-File cannot write this file",
                            })?;
                    } else {
                        std::fs::write(&path, &bytes).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Out-File cannot write this file",
                            }
                        })?;
                    }
                    Ok(())
                })();
                if let Some(permissions) = restore {
                    let _ = std::fs::set_permissions(&path, permissions);
                }
                result?;
                Ok(Some(Vec::new()))
            }
            "get-content" => {
                let (positional, named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Content without a path",
                    }
                    .into());
                }
                let mut output = Vec::new();
                let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                for group in paths.chunk_by(|a, b| {
                    function_drive::name(a).is_some() == function_drive::name(b).is_some()
                }) {
                    if function_drive::name(&group[0]).is_none() {
                        output.extend(self.read_plain_content(group, &named)?);
                        continue;
                    }
                    ProviderCommand::GetContent.check_parameters(&named)?;
                    for path in group {
                        for name in
                            self.function_names(function_drive::name(path).unwrap(), literal)
                        {
                            let result = self.read_drive_function(&name, &named);
                            output.extend(self.cmdlet_result(result, &named)?.flatten());
                        }
                    }
                }
                Ok(Some(output))
            }
            "test-path" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let mut paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty()
                    && let Some((_, value)) = named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("isvalid"))
                    && let Value::String(text) = value
                {
                    paths.push(text.to_string_lossy());
                }
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Test-Path without a path",
                    }
                    .into());
                }
                let is_valid = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("isvalid") && ops::is_true(value)
                });
                let path_type = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("pathtype"))
                    .map(|(_, value)| value.to_string());
                let mut outputs = Vec::new();
                for path in paths {
                    let path_text = expand_home(&path);
                    if is_valid {
                        let valid = !path_text.is_empty()
                            && !path_text.contains('\0')
                            && !path_text.contains(':');
                        outputs.push(Value::Bool(valid));
                        continue;
                    }
                    if let Some(found) = self.provider_path_exists(&path_text) {
                        outputs.push(Value::Bool(found));
                        continue;
                    }
                    let matches = if path_text.contains(['*', '?']) {
                        expand_glob(&path_text).into_iter().any(|path| {
                            let target = std::path::Path::new(&path);
                            match path_type.as_deref() {
                                Some(kind) if kind.eq_ignore_ascii_case("leaf") => target.is_file(),
                                Some(kind) if kind.eq_ignore_ascii_case("container") => {
                                    target.is_dir()
                                }
                                _ => target.exists(),
                            }
                        })
                    } else {
                        let target = std::path::Path::new(&path_text);
                        match path_type.as_deref() {
                            Some(kind) if kind.eq_ignore_ascii_case("leaf") => target.is_file(),
                            Some(kind) if kind.eq_ignore_ascii_case("container") => target.is_dir(),
                            _ => target.exists(),
                        }
                    };
                    outputs.push(Value::Bool(matches));
                }
                Ok(Some(outputs))
            }
            "join-path" => self
                .join_path(arguments, input, pipeline.is_some())
                .map(Some),
            "split-path" => {
                let (positional, named) = self.evaluate_arguments_matching(arguments, |name| {
                    match name.to_ascii_lowercase().as_str() {
                        "leaf" | "leafbase" | "parent" | "qualifier" | "noqualifier"
                        | "extension" | "isabsolute" | "resolve" => ArgumentBinding::Switch,
                        _ => ArgumentBinding::Named,
                    }
                })?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(path) = path else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Split-Path without a path",
                    }
                    .into());
                };
                if named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("noqualifier") && ops::is_true(value)
                }) {
                    return Ok(Some(vec![Value::String(path.into())]));
                }
                let path = std::path::Path::new(&path);
                if named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("isabsolute") && ops::is_true(value)
                }) {
                    return Ok(Some(vec![Value::Bool(path.is_absolute())]));
                }
                if named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("extension") && ops::is_true(value)
                }) {
                    let extension = path
                        .extension()
                        .map(|value| format!(".{}", value.to_string_lossy()))
                        .unwrap_or_default();
                    return Ok(Some(vec![Value::String(extension.into())]));
                }
                if named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("leafbase") && ops::is_true(value)
                }) {
                    let base = path
                        .file_stem()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    return Ok(Some(vec![Value::String(base.into())]));
                }
                if named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("leaf") && ops::is_true(value))
                {
                    let leaf = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Ok(Some(vec![Value::String(leaf.into())]))
                } else {
                    let parent = path
                        .parent()
                        .map(|parent| parent.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    Ok(Some(vec![Value::String(parent.into())]))
                }
            }
            "set-content" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, function_drive::binding)?;
                self.check_file_command(&file_guard::SET_CONTENT, &positional, &mut named)?;
                let path_named = named.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("path") || name.eq_ignore_ascii_case("literalpath")
                });
                let paths = string_parameter(
                    positional.get(..1).unwrap_or_default(),
                    &named,
                    &["Path", "LiteralPath"],
                );
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Set-Content without a path",
                    }
                    .into());
                }
                let supplied = function_drive::option(&named, &["Value"])
                    .or_else(|| positional.get(usize::from(!path_named)));
                let records = if let Some(value) = supplied {
                    std::slice::from_ref(value)
                } else {
                    input
                };
                let values = flatten_values(records.to_vec());
                let mut output = Vec::new();
                let literal = function_drive::option(&named, &["LiteralPath"]).is_some();
                let passthru = function_drive::switch(&named, "PassThru");
                for group in paths.chunk_by(|a, b| {
                    function_drive::name(a).is_some() == function_drive::name(b).is_some()
                }) {
                    if function_drive::name(&group[0]).is_none() {
                        self.write_plain_content(group, &values, &named)?;
                        continue;
                    }
                    let op = ProviderCommand::SetContent;
                    op.check_parameters(&named)?;
                    let records = self.provider_input(supplied, input, op, &named)?;
                    let mut names = Vec::new();
                    for path in group {
                        for name in
                            self.function_names(function_drive::name(path).unwrap(), literal)
                        {
                            if self.drive_should_process(op, &name, &Value::Null, &named)? {
                                names.push(name);
                            }
                        }
                    }
                    for record in records {
                        // A null bound to the cmdlet's Object[] parameter becomes
                        // an empty write. A null inside a one-element array is
                        // passed to the provider and removes the item.
                        let empty = Value::array(Vec::new());
                        let record = if record.is_null_like() {
                            &empty
                        } else {
                            record
                        };
                        let items = record.sequence();
                        let values: &[Value] = items
                            .as_deref()
                            .unwrap_or_else(|| std::slice::from_ref(record));
                        let value = if let [only] = values { only } else { record };
                        for name in &names {
                            let result =
                                self.set_drive_function(name, value, op, &named).map(|_| ());
                            if self.cmdlet_result(result, &named)?.is_some() && passthru {
                                output.push(Value::array(values.to_vec()));
                            }
                        }
                    }
                }
                Ok(Some(output))
            }
            "remove-module" => self.remove_module(arguments, pipeline).map(Some),
            "import-module" => self.import_module(arguments, pipeline).map(Some),
            "new-module" => self.new_module(arguments).map(Some),
            "new-event" => self.new_event(arguments).map(Some),
            "get-event" => self.get_event(arguments).map(Some),
            "remove-event" => self.remove_event(arguments, pipeline).map(Some),
            "wait-event" => self.wait_event(arguments).map(Some),
            "register-engineevent" => self.register_engine_event(arguments).map(Some),
            "get-eventsubscriber" => self.get_event_subscriber(arguments).map(Some),
            "unregister-event" => self.unregister_event(arguments, pipeline).map(Some),
            "get-job" => self.get_job(arguments).map(Some),
            "start-job" => self.start_job(arguments, pipeline).map(Some),
            "wait-job" => self.wait_job(arguments, pipeline).map(Some),
            "stop-job" => self.stop_job(arguments, pipeline).map(Some),
            "remove-job" => self.remove_job(arguments, pipeline).map(Some),
            "receive-job" => self.receive_job(arguments, pipeline).map(Some),
            "new-modulemanifest" => self.new_module_manifest(arguments).map(Some),
            "test-modulemanifest" => self.test_module_manifest(arguments, pipeline).map(Some),
            "export-modulemember" => self.export_module_member(arguments).map(Some),
            "new-psrolecapabilityfile" => self.new_session_file(true, arguments).map(Some),
            "new-pssessionconfigurationfile" => self.new_session_file(false, arguments).map(Some),
            "invoke-expression" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let mut sources = string_parameter(&positional, &named, &["Command"]);
                if sources.is_empty() {
                    sources = input.iter().map(ToString::to_string).collect();
                }
                if sources.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Invoke-Expression without a script",
                    }
                    .into());
                }
                let mut outputs = Vec::new();
                for source in sources {
                    let script = parse(&source)?;
                    let saved = self.capture.take();
                    self.capture = Some(Vec::new());
                    let flow = self.exec_block(&script.statements, &mut capture_sink());
                    outputs.extend(self.capture.take().unwrap_or_default());
                    self.capture = saved;
                    flow?;
                }
                Ok(Some(outputs))
            }
            "get-variable" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let wanted: Vec<String> = string_parameter(&positional, &named, &["name"]);
                let value_only = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("valueonly") && ops::is_true(value)
                });
                let mut names = Vec::new();
                if wanted.is_empty() {
                    names.extend(
                        self.variables
                            .visible_names()
                            .into_iter()
                            .map(str::to_owned),
                    );
                } else {
                    for name in wanted {
                        if name.contains(['*', '?']) {
                            names.extend(
                                self.variables
                                    .visible_names()
                                    .into_iter()
                                    .filter(|key| ops::wildcard_match(key, &name, false))
                                    .map(str::to_owned),
                            );
                        } else {
                            names.push(name)
                        }
                    }
                }
                // A name written out must exist.
                let mut found = Vec::with_capacity(names.len());
                for name in names {
                    let key = strip_scope(&name);
                    if key.eq_ignore_ascii_case("Error")
                        || preferences::variable_name(key).is_some()
                        || lookup(&name, &self.variables, !self.last_failed, &self.functions)
                            .is_some()
                    {
                        found.push(name);
                    } else if AUTOMATIC_VARIABLES
                        .iter()
                        .any(|known| known.eq_ignore_ascii_case(key))
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Get-Variable of this automatic variable",
                        }
                        .into());
                    } else {
                        self.report_missing_variable("Get-Variable", key)?;
                    }
                }
                let names = found;
                let mut get = |name: &str| {
                    let key = strip_scope(name);
                    if key.eq_ignore_ascii_case("Error") {
                        let global = is_global_scope(name);
                        let value = self.variables.error_value(global);
                        if value_only {
                            return Some(value);
                        }
                        let options = if global || !self.variables.contains_key("Error") {
                            "Constant"
                        } else {
                            "None"
                        };
                        return Some(ps_variable::with_options(
                            "Error",
                            value,
                            options,
                            if options == "Constant" { 2 } else { 0 },
                        ));
                    }
                    let value = lookup(name, &self.variables, !self.last_failed, &self.functions)?;
                    Some(if value_only {
                        value
                    } else if let Some((_, constant)) = self.variables.protection(name, key) {
                        let (label, bits) = if constant {
                            ("Constant", 2)
                        } else {
                            ("ReadOnly", 1)
                        };
                        ps_variable::with_options(key, value, label, bits)
                    } else if let Some(canonical) = preferences::variable_name(key) {
                        preferences::variable_info(canonical, value)
                    } else {
                        self.variables
                            .expose(name, key)
                            .unwrap_or_else(|| ps_variable::make(key, value, false))
                    })
                };
                let found: Vec<_> = names.iter().map(|name| get(name)).collect();
                let mut outputs = Vec::with_capacity(names.len());
                for (name, found) in names.iter().zip(found) {
                    match found {
                        Some(variable) => outputs.push(variable),
                        None => self.report_missing_variable(name)?,
                    }
                }
                Ok(Some(outputs))
            }
            "set-variable" | "new-variable" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let value_named = named
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("value"));
                let names = string_parameter(
                    if value_named {
                        &positional
                    } else {
                        positional.get(..1).unwrap_or_default()
                    },
                    &named,
                    &["Name"],
                );
                let given = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                    .map(|(_, value)| value.clone())
                    .or_else(|| positional.get(1).cloned());
                // Without a value, the pipeline's objects are the value.
                let value = match (given, pipeline) {
                    (Some(_), Some(_)) => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Set-Variable with a value and pipeline input",
                        }
                        .into());
                    }
                    (Some(value), None) => value,
                    (None, _) => match input {
                        [] => Value::Null,
                        [one] => one.clone(),
                        many => Value::array(many.to_vec()),
                    },
                };
                if names.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Set-Variable without a name",
                    }
                    .into());
                }
                let pass_thru = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("passthru") && ops::is_true(value)
                });
                let mut outputs = Vec::new();
                for name in names {
                    self.check_error_variable(&lower, &name, &named)?;

                    let verb = if lower == "set-variable" {
                        "Set"
                    } else {
                        "New"
                    };
                    if !self.variable_should_process(verb, &name, Some(&value), &named)? {
                        continue;
                    }
                    let force =
                        function_drive::option(&named, &["force"]).is_some_and(ops::is_true);
                    let exists = if name.contains(':') {
                        self.variables
                            .get_scoped(&name, strip_scope(&name))
                            .is_some()
                    } else {
                        self.variables.is_local(&name)
                    };
                    if lower == "new-variable" && !force && exists {
                        let message = format!("A variable with name '{name}' already exists.");
                        let record = errors::error_record(
                            "VariableAlreadyExists,Microsoft.PowerShell.Commands.NewVariableCommand",
                            &format!(
                                "ResourceExists: ({name}:String) [New-Variable], SessionStateException"
                            ),
                            "System.Management.Automation.SessionStateException",
                            &message,
                            &message,
                        );
                        self.report_record(record)?;
                        continue;
                    }
                    let option = protected_variables::requested(&named)?;
                    if !self.allow_variable_change(verb, &name, &named)?
                        || option == Some(true) && !self.allow_constant(verb, &name)?
                    {
                        continue;
                    }
                    // `-Force` writes a read-only variable, which stays so.
                    let key = strip_scope(&name).to_owned();
                    let kept = self.variables.protection(&name, &key).map(|(_, c)| c);
                    self.variables.protect(&name, &key, None);
                    let named_object = self.variables.cmdlet_object(&name, strip_scope(&name));
                    let assignment = if let Some(object) = &named_object {
                        ps_variable::set_value(object, value.clone()).map_err(EngineError::from)
                    } else {
                        self.assign_variable(&name, value.clone())
                    };
                    assignment.map_err(|err| match err {
                        EngineError::Runtime(RuntimeError::Script {
                            id: "RuntimeException",
                            category,
                            exception_type,
                            message,
                        }) => {
                            let id = if lower == "set-variable" {
                                "RuntimeException,Microsoft.PowerShell.Commands.SetVariableCommand"
                            } else {
                                "RuntimeException,Microsoft.PowerShell.Commands.NewVariableCommand"
                            };
                            EngineError::Runtime(RuntimeError::Script {
                                id,
                                category,
                                exception_type,
                                message,
                            })
                        }
                        other => other,
                    })?;
                    let options_given = named
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case("Option"));
                    let protect = if options_given { option } else { kept };
                    self.variables.protect(&name, &key, protect);
                    if pass_thru {
                        let key = strip_scope(&name);
                        let key = encoding::variable_name(key).unwrap_or(key);
                        outputs.push(
                            self.variables
                                .expose(&name, key)
                                .unwrap_or_else(|| ps_variable::make(key, value.clone(), false)),
                        );
                    }
                }
                Ok(Some(outputs))
            }
            "clear-variable" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let names: Vec<String> = string_parameter(&positional, &named, &["name"]);
                if names.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Clear-Variable without a name",
                    }
                    .into());
                }
                for name in names {
                    self.check_error_variable(&lower, &name, &named)?;

                    if name.contains(['*', '?']) {
                        let mut keys: Vec<String> = self
                            .variables
                            .keys()
                            .filter(|key| ops::wildcard_match(key, &name, false))
                            .cloned()
                            .collect();
                        keys.sort_by_key(|key| key.to_ascii_lowercase());
                        for key in keys {
                            if self.variable_should_process("Clear", &key, None, &named)?
                                && self.allow_variable_change("Clear", &key, &named)?
                            {
                                self.variables.insert(key, Value::Null);
                            }
                        }
                    } else if self.variable_should_process("Clear", &name, None, &named)?
                        && self.allow_variable_change("Clear", &name, &named)?
                    {
                        let key = strip_scope(&name);
                        if preferences::variable_name(key).is_none()
                            && !self.variables.contains_key(key)
                        {
                            self.report_missing_variable("Clear-Variable", key)?;
                            continue;
                        }
                        self.variables.insert(key.to_owned(), Value::Null);
                    }
                }
                Ok(Some(Vec::new()))
            }
            "remove-variable" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let names: Vec<String> = string_parameter(&positional, &named, &["name"]);
                for name in names {
                    self.check_error_variable(&lower, &name, &named)?;

                    if name.contains(['*', '?']) {
                        let mut keys: Vec<String> = self
                            .variables
                            .keys()
                            .filter(|key| ops::wildcard_match(key, &name, false))
                            .cloned()
                            .collect();
                        keys.sort_by_key(|key| key.to_ascii_lowercase());
                        for key in keys {
                            if self.variable_should_process("Remove", &key, None, &named)?
                                && self.allow_variable_change("Remove", &key, &named)?
                            {
                                self.variables.remove(&key);
                            }
                        }
                    } else if self.variable_should_process("Remove", &name, None, &named)?
                        && self.allow_variable_change("Remove", &name, &named)?
                    {
                        let key = strip_scope(&name);
                        // Only the scope named, or the current one.
                        if self.variables.remove_scoped(&name, key).is_none()
                            && preferences::variable_name(key).is_none()
                        {
                            self.report_missing_variable("Remove-Variable", key)?;
                        }
                    }
                }
                Ok(Some(Vec::new()))
            }
            "tee-object" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, file_guard::writer_binding)?;
                self.check_file_command(&file_guard::TEE_OBJECT, &positional, &mut named)?;
                let items: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| flatten_value(value.clone()));
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("filepath")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                if let Some(path) = path {
                    let text = format_out_string(&items, 80);
                    let encoding = named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("encoding"))
                        .map(|(_, value)| {
                            encoding::Encoding::by_name(value)
                                .or_else(|| encoding::Encoding::from_value(value))
                                .ok_or(RuntimeError::NotImplemented {
                                    feature: "Tee-Object cannot convert this encoding",
                                })
                        })
                        .transpose()?
                        .unwrap_or(encoding::UTF8);
                    let append = named.iter().any(|(name, value)| {
                        name.eq_ignore_ascii_case("append") && ops::is_true(value)
                    });
                    let mut bytes = Vec::new();
                    if !append {
                        bytes.extend_from_slice(encoding.preamble());
                    }
                    encoding.encode(&text, &mut bytes);
                    if append {
                        use std::io::Write as _;
                        let mut file = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .map_err(|_| RuntimeError::NotImplemented {
                                feature: "Tee-Object cannot open this file",
                            })?;
                        file.write_all(&bytes)
                            .map_err(|_| RuntimeError::NotImplemented {
                                feature: "Tee-Object cannot write this file",
                            })?;
                    } else {
                        std::fs::write(&path, bytes).map_err(|_| RuntimeError::NotImplemented {
                            feature: "Tee-Object cannot write this file",
                        })?;
                    }
                }
                if let Some((_, variable)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("variable"))
                {
                    let variable = variable.to_string();
                    self.variables.insert(
                        strip_scope(&variable).to_owned(),
                        scalar_or_array(items.clone().into_iter()),
                    );
                }
                Ok(Some(items))
            }
            "update-list" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let list_parameter = |wanted: &str| {
                    named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                        .map(|(_, value)| flatten_value(value.clone()))
                        .unwrap_or_default()
                };
                let add = list_parameter("add");
                let remove = list_parameter("remove");
                let replace = list_parameter("replace");
                let property = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| value.to_string());
                let input_object = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map(|(_, value)| value)
                    .or_else(|| input.first());
                if let Some(property) = property {
                    let Some(item) = input_object else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Update-List without an input object",
                        }
                        .into());
                    };
                    let current =
                        member(item, &property).map_err(|_| RuntimeError::NotImplemented {
                            feature: "Update-List on a missing property",
                        })?;
                    match &current {
                        Value::ArrayList(list) | Value::ObjectList(list) => {
                            let mut items = list.items_mut();
                            if !replace.is_empty() {
                                items.clear();
                                items.extend(replace.iter().cloned());
                            } else {
                                if !add.is_empty() {
                                    items.extend(add.iter().cloned());
                                }
                                if !remove.is_empty() {
                                    items.retain(|candidate| {
                                        !remove.iter().any(|removed| {
                                            candidate.to_string() == removed.to_string()
                                        })
                                    });
                                }
                            }
                        }
                        _ => {
                            return Err(RuntimeError::NotImplemented {
                                feature: "Update-List on a fixed-size list property",
                            }
                            .into());
                        }
                    }
                    return Ok(Some(vec![item.clone()]));
                }
                if input_object.is_some() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Update-List on an input object without -Property",
                    }
                    .into());
                }
                let mut entries = Vec::new();
                if !add.is_empty() {
                    entries.push(("Add".to_owned(), Value::array(add)));
                }
                if !remove.is_empty() {
                    entries.push(("Remove".to_owned(), Value::array(remove)));
                }
                if !replace.is_empty() {
                    entries.push(("Replace".to_owned(), Value::array(replace)));
                }
                entries.push((
                    "__TypeName".to_owned(),
                    Value::String("System.Collections.Hashtable".into()),
                ));
                Ok(Some(vec![Value::object(entries)]))
            }
            "convertto-csv" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let format = csv_format(&named)?;
                let delimiter = format.delimiter.to_string();
                let mut outputs: Vec<Value> = Vec::new();
                let mut columns: Vec<String> = Vec::new();
                for item in input {
                    if let Value::Object(entries) = item {
                        let entries = entries.entries();
                        if columns.is_empty() {
                            columns = visible_entries(&entries)
                                .iter()
                                .map(|(name, _)| (*name).clone())
                                .collect();
                            if !format.no_header {
                                if format.include_type_information {
                                    outputs.push(Value::String(
                                        format!("#TYPE {}", csv_type_name(&entries)).into(),
                                    ));
                                }
                                outputs.push(Value::String(
                                    columns
                                        .iter()
                                        .map(|name| {
                                            csv_format_field(name, Some(name.as_str()), &format)
                                        })
                                        .collect::<Vec<_>>()
                                        .join(&delimiter)
                                        .into(),
                                ));
                            }
                        }
                        let cells: Vec<String> = columns
                            .iter()
                            .map(|column| {
                                let value = entries
                                    .iter()
                                    .find(|(key, _)| {
                                        !is_hidden(key) && key.eq_ignore_ascii_case(column)
                                    })
                                    .map_or_else(String::new, |(_, value)| value.to_string());
                                csv_format_field(&value, Some(column.as_str()), &format)
                            })
                            .collect();
                        outputs.push(Value::String(cells.join(&delimiter).into()));
                    }
                }
                Ok(Some(outputs))
            }
            "export-csv" => {
                let (positional, mut named) =
                    self.evaluate_arguments_matching(arguments, file_guard::writer_binding)?;
                self.check_file_command(&file_guard::EXPORT_CSV, &positional, &mut named)?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(path) = path else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Export-Csv without a path",
                    }
                    .into());
                };
                let format = csv_format(&named)?;
                let delimiter = format.delimiter.to_string();
                let mut lines: Vec<String> = Vec::new();
                let mut columns: Vec<String> = Vec::new();
                let mut header_lines = 0usize;
                for item in input {
                    if let Value::Object(entries) = item {
                        let entries = entries.entries();
                        if columns.is_empty() {
                            columns = visible_entries(&entries)
                                .iter()
                                .map(|(name, _)| (*name).clone())
                                .collect();
                            if !format.no_header {
                                if format.include_type_information {
                                    lines.push(format!("#TYPE {}", csv_type_name(&entries)));
                                }
                                lines.push(
                                    columns
                                        .iter()
                                        .map(|name| {
                                            csv_format_field(name, Some(name.as_str()), &format)
                                        })
                                        .collect::<Vec<_>>()
                                        .join(&delimiter),
                                );
                                header_lines = lines.len();
                            }
                        }
                        let cells: Vec<String> = columns
                            .iter()
                            .map(|column| {
                                let value = entries
                                    .iter()
                                    .find(|(key, _)| {
                                        !is_hidden(key) && key.eq_ignore_ascii_case(column)
                                    })
                                    .map_or_else(String::new, |(_, value)| value.to_string());
                                csv_format_field(&value, Some(column.as_str()), &format)
                            })
                            .collect();
                        lines.push(cells.join(&delimiter));
                    }
                }
                let append = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("append") && ops::is_true(value)
                });
                if append {
                    let exists = std::fs::metadata(&path)
                        .map(|meta| meta.len() > 0)
                        .unwrap_or(false);
                    if exists
                        && !format.no_header
                        && header_lines > 0
                        && lines.len() >= header_lines
                    {
                        lines.drain(..header_lines);
                    }
                    use std::io::Write as _;
                    let mut file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)
                        .map_err(|_| RuntimeError::NotImplemented {
                            feature: "Export-Csv cannot open this file",
                        })?;
                    let mut text = lines.join("\n");
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    file.write_all(text.as_bytes())
                        .map_err(|_| RuntimeError::NotImplemented {
                            feature: "Export-Csv cannot write this file",
                        })?;
                    return Ok(Some(Vec::new()));
                }
                let mut text = lines.join("\n");
                if !text.is_empty() {
                    text.push('\n');
                }
                std::fs::write(&path, text).map_err(|_| RuntimeError::NotImplemented {
                    feature: "Export-Csv cannot write this file",
                })?;
                Ok(Some(Vec::new()))
            }
            "import-csv" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Import-Csv without a path",
                    }
                    .into());
                }
                let delimiter = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("delimiter"))
                    .map_or(',', |(_, value)| {
                        value.to_string().chars().next().unwrap_or(',')
                    });
                let custom_header: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("header"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let mut outputs = Vec::new();
                for path in paths {
                    let files = if path.contains(['*', '?']) {
                        expand_glob(&path)
                    } else {
                        vec![path]
                    };
                    for path in files {
                        let text = std::fs::read_to_string(&path).map_err(|_| {
                            RuntimeError::NotImplemented {
                                feature: "Import-Csv of a missing file",
                            }
                        })?;
                        let mut lines = text.lines();
                        let columns = if custom_header.is_empty() {
                            let Some(header) = lines.next() else {
                                continue;
                            };
                            parse_csv_line_with(header, delimiter)
                        } else {
                            custom_header.clone()
                        };
                        for line in lines {
                            if line.trim().is_empty() {
                                continue;
                            }
                            let cells = parse_csv_line_with(line, delimiter);
                            let mut entries = Vec::new();
                            for (index, column) in columns.iter().enumerate() {
                                let value = cells.get(index).cloned().unwrap_or_default();
                                entries.push((column.clone(), Value::String(value.into())));
                            }
                            outputs.push(Value::object(entries));
                        }
                    }
                }
                Ok(Some(outputs))
            }
            "convertfrom-csv" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let mut lines: Vec<String> = Vec::new();
                for item in input {
                    if let Value::Array(items) | Value::StringArray(items) = item {
                        lines.extend(items.iter().map(ToString::to_string));
                    } else {
                        lines.push(item.to_string());
                    }
                }
                let delimiter = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("delimiter"))
                    .map_or(',', |(_, value)| {
                        value.to_string().chars().next().unwrap_or(',')
                    });
                let custom_header = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("header"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                    });
                let columns = if let Some(header) = custom_header {
                    header
                } else {
                    let Some(header) = lines.first() else {
                        return Ok(Some(Vec::new()));
                    };
                    let columns = parse_csv_line_with(header, delimiter);
                    lines.remove(0);
                    columns
                };
                let mut outputs = Vec::new();
                for line in &lines {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let cells = parse_csv_line_with(line, delimiter);
                    let mut entries = Vec::new();
                    for (index, column) in columns.iter().enumerate() {
                        let value = cells.get(index).cloned().unwrap_or_default();
                        entries.push((column.clone(), Value::String(value.into())));
                    }
                    outputs.push(Value::object(entries));
                }
                Ok(Some(outputs))
            }
            "get-member" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let items: Vec<Value> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| vec![value.clone()]);
                let Some(item) = items.first() else {
                    return Ok(Some(Vec::new()));
                };
                // The members of a .NET type are not known here.
                let custom = |item: &Value| match item {
                    Value::Object(entries) => !entries.entries().iter().any(|(key, value)| {
                        key == "__TypeName"
                            && value.to_string().starts_with("System.")
                            && value.to_string() != "System.Management.Automation.PSCustomObject"
                    }),
                    _ => false,
                };
                let Value::Object(entries) = item else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Member of this value",
                    }
                    .into());
                };
                if !items.iter().all(custom) || positional.len() > 1 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Member of this value",
                    }
                    .into());
                }
                let entries = entries.entries();
                if named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("static") && ops::is_true(value))
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Member -Static",
                    }
                    .into());
                }
                let view = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("view"))
                    .map(|(_, value)| value.to_string().to_ascii_lowercase());
                let (methods, note_properties) = match view.as_deref() {
                    Some("extended") => (false, true),
                    Some("base") | Some("adapted") => (true, false),
                    _ => (true, true),
                };
                let member_filter: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("membertype"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let all_types = member_filter.is_empty()
                    || member_filter
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case("all"));
                let want_methods = methods
                    && (all_types
                        || member_filter
                            .iter()
                            .any(|wanted| wanted.eq_ignore_ascii_case("method")));
                let want_note = note_properties
                    && (all_types
                        || member_filter.iter().any(|wanted| {
                            wanted.eq_ignore_ascii_case("noteproperty")
                                || wanted.eq_ignore_ascii_case("properties")
                        }));
                let name_filter: Vec<String> = function_drive::option(&named, &["name"])
                    .or_else(|| positional.first())
                    .map_or_else(Vec::new, |value| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    });
                let type_name = hidden_type(item)
                    .unwrap_or_else(|| "System.Management.Automation.PSCustomObject".to_owned());
                let mut outputs = Vec::new();
                let mut push = |name: &str, member_type: &str, definition: String| {
                    if !name_filter.is_empty()
                        && !name_filter
                            .iter()
                            .any(|filter| ops::wildcard_match(name, filter, false))
                    {
                        return;
                    }
                    outputs.push(Value::object(vec![
                        ("Name".to_owned(), Value::String(name.into())),
                        ("MemberType".to_owned(), Value::String(member_type.into())),
                        ("Definition".to_owned(), Value::String(definition.into())),
                        (
                            "TypeName".to_owned(),
                            Value::String(type_name.clone().into()),
                        ),
                    ]));
                };
                if want_methods {
                    push("Equals", "Method", "bool Equals(System.Object obj)".into());
                    push("GetHashCode", "Method", "int GetHashCode()".into());
                    push("GetType", "Method", "type GetType()".into());
                    push("ToString", "Method", "string ToString()".into());
                }
                if want_note {
                    let mut members = visible_entries(&entries);
                    members.sort_by(|left, right| {
                        left.0
                            .to_ascii_lowercase()
                            .cmp(&right.0.to_ascii_lowercase())
                    });
                    for (name, value) in members {
                        push(
                            name,
                            "NoteProperty",
                            format!(
                                "{} {}={}",
                                member_definition_type(value),
                                name,
                                member_definition_value(value)
                            ),
                        );
                    }
                }
                Ok(Some(outputs))
            }
            "format-table" => {
                let (positional, named) =
                    self.evaluate_arguments_matching(arguments, format_switches)?;
                let input = format_input(input, &named)?;
                let property = expand_property_value(
                    &input,
                    function_drive::option(&named, &["property"])
                        .cloned()
                        .or_else(|| positional.first().cloned()),
                );
                let (input, property) = self.calculated_columns(&input, property)?;
                let hide_headers = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("hidetableheaders") && ops::is_true(value)
                });
                let auto_size = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("autosize") && ops::is_true(value)
                });
                script_module::check_default_view(&input, property.is_none())?;
                Ok(Some(mark_format(
                    &input,
                    "Table",
                    property,
                    hide_headers,
                    auto_size,
                )))
            }
            "format-list" => {
                let (positional, named) =
                    self.evaluate_arguments_matching(arguments, format_switches)?;
                let input = format_input(input, &named)?;
                let property = expand_property_value(
                    &input,
                    function_drive::option(&named, &["property"])
                        .cloned()
                        .or_else(|| positional.first().cloned()),
                );
                let (input, property) = self.calculated_columns(&input, property)?;
                script_module::check_default_view(&input, property.is_none())?;
                Ok(Some(mark_format(&input, "List", property, false, false)))
            }
            "compare-object" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let exclude_different = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("excludedifferent") && ops::is_true(value)
                });
                let include_equal = if exclude_different {
                    named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("includeequal"))
                        .is_none_or(|(_, value)| ops::is_true(value))
                } else {
                    named.iter().any(|(name, value)| {
                        name.eq_ignore_ascii_case("includeequal") && ops::is_true(value)
                    })
                };
                let case_sensitive = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("casesensitive") && ops::is_true(value)
                });
                let culture = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("culture"))
                    .map(|(_, value)| value.to_string());
                let sync_window = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("syncwindow"))
                    .map(|(_, value)| convert_int32(value))
                    .transpose()?
                    .unwrap_or(i32::MAX)
                    .max(0) as usize;
                let reference = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("referenceobject"))
                    .map(|(_, value)| value)
                    .or_else(|| positional.first());
                let difference = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("differenceobject"))
                    .map(|(_, value)| value)
                    .or_else(|| positional.get(1));
                let (Some(reference), Some(difference)) = (reference, difference) else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Compare-Object without two collections",
                    }
                    .into());
                };
                let pass_thru = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("passthru") && ops::is_true(value)
                });
                let properties: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let entry_key = |value: &Value| -> Result<Vec<u8>, RuntimeError> {
                    let text = value.to_string();
                    // A null property is not the empty string, even though both
                    // render as no text.
                    let mut key = vec![u8::from(!matches!(
                        value.base_value(),
                        Value::Null | Value::AutomationNull
                    ))];
                    if let Some(locale) = &culture {
                        key.extend(rpsh_runtime::culture::sort_key(
                            &PsString::from(text),
                            locale,
                            case_sensitive,
                        )?);
                    } else if case_sensitive {
                        key.extend(text.into_bytes());
                    } else {
                        key.extend(text.to_lowercase().into_bytes());
                    }
                    Ok(key)
                };
                let make_entry = |item: &Value| -> Result<CompareObjectEntry, RuntimeError> {
                    let mut fields = Vec::new();
                    let mut key = Vec::new();
                    if properties.is_empty() {
                        let bytes = entry_key(item)?;
                        key.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                        key.extend_from_slice(&bytes);
                    } else {
                        for property in &properties {
                            let (present, value) = match item.base_value() {
                                Value::Object(entries) => {
                                    let entries = entries.entries();
                                    entries
                                        .iter()
                                        .find(|(key, _)| {
                                            !is_hidden(key) && key.eq_ignore_ascii_case(property)
                                        })
                                        .map_or_else(
                                            || match member(item, property) {
                                                Ok(value) if !value.is_null_like() => (true, value),
                                                _ => (false, Value::Null),
                                            },
                                            |(_, value)| (true, value.clone()),
                                        )
                                }
                                _ => match member(item, property) {
                                    Ok(value) => (true, value),
                                    Err(_) => (false, Value::Null),
                                },
                            };
                            key.push(u8::from(present));
                            if present {
                                let bytes = entry_key(&value)?;
                                key.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
                                key.extend_from_slice(&bytes);
                            }
                            fields.push((property.clone(), value));
                        }
                    }
                    Ok(CompareObjectEntry {
                        item: item.clone(),
                        key,
                        fields,
                    })
                };
                let mut state = CompareObjectState {
                    reference: flatten_value(reference.clone())
                        .iter()
                        .map(&make_entry)
                        .collect::<Result<Vec<_>, _>>()?,
                    reference_index: 0,
                    reference_backlog: Vec::new(),
                    difference_backlog: Vec::new(),
                    sync_window,
                    include_equal,
                    exclude_different,
                    pass_thru,
                    has_properties: !properties.is_empty(),
                    outputs: Vec::new(),
                };
                for item in flatten_value(difference.clone()) {
                    state.process(Some(make_entry(&item)?));
                }
                state.finish();
                Ok(Some(state.outputs))
            }
            "get-filehash" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let paths: Vec<String> =
                    string_parameter(&positional, &named, &["Path", "LiteralPath"]);
                if paths.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-FileHash without a path",
                    }
                    .into());
                }
                let mut targets = Vec::new();
                for path in paths {
                    if path.contains(['*', '?']) {
                        targets.extend(expand_glob(&path));
                    } else {
                        targets.push(path);
                    }
                }
                let mut outputs = Vec::new();
                for path in targets {
                    let bytes = std::fs::read(&path).map_err(|_| RuntimeError::Script {
                        id: "FileNotFoundException",
                        category: format!(
                            "ObjectNotFound: ({path}:String) [Get-FileHash], FileNotFoundException"
                        ),
                        exception_type: "System.IO.FileNotFoundException",
                        message: format!("Cannot find path '{path}' because it does not exist."),
                    })?;
                    let algorithm = named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("algorithm"))
                        .map_or_else(
                            || "SHA256".to_owned(),
                            |(_, value)| value.to_string().to_ascii_uppercase(),
                        );
                    let digest: Vec<u8> = match algorithm.as_str() {
                        "SHA256" => sha256(&bytes).to_vec(),
                        "SHA1" => sha1(&bytes).to_vec(),
                        "MD5" => md5(&bytes).to_vec(),
                        _ => {
                            return Err(RuntimeError::NotImplemented {
                                feature: "Get-FileHash with this algorithm",
                            }
                            .into());
                        }
                    };
                    let hash = digest
                        .iter()
                        .map(|byte| format!("{byte:02X}"))
                        .collect::<String>();
                    outputs.push(Value::object(vec![
                        ("Hash".to_owned(), Value::String(hash.into())),
                        ("Algorithm".to_owned(), Value::String(algorithm.into())),
                        ("Path".to_owned(), Value::String(path.into())),
                    ]));
                }
                Ok(Some(outputs))
            }
            "select-string" => Ok(Some(self.select_string(arguments, input)?)),
            "get-date" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                // Ignoring a parameter would answer with another date.
                if named.iter().any(|(name, _)| {
                    ![
                        "date", "format", "year", "month", "day", "hour", "minute", "second",
                    ]
                    .iter()
                    .any(|known| name.eq_ignore_ascii_case(known))
                }) || positional.len() > 1
                {
                    return Err(RuntimeError::NotImplemented {
                        feature: "this Get-Date parameter",
                    }
                    .into());
                }
                let date = function_drive::option(&named, &["date"])
                    .or_else(|| positional.first())
                    .cloned();
                // `$date | Get-Date` formats the date it is given.
                let date = match (date, pipeline) {
                    (date, None) => date,
                    (None, Some([one])) => Some(one.clone()),
                    _ => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Get-Date with this pipeline input",
                        }
                        .into());
                    }
                };
                let (year, month, day, hour, minute, second) = match date {
                    Some(date) => datetime_fields(&date)
                        .map(|[year, month, day, hour, minute, second]| {
                            (year, month, day, hour, minute, second)
                        })
                        .or_else(|| parse_datetime_text(&date.to_string()))
                        .ok_or(RuntimeError::NotImplemented {
                            feature: "this Get-Date input",
                        })?,
                    None => current_datetime_fields(),
                };
                let (year, month, day, hour, minute, second) =
                    replace_date_fields((year, month, day, hour, minute, second), &named)?;
                let format = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("format"))
                    .map(|(_, value)| value.to_string());
                match format {
                    Some(format) => Ok(Some(vec![Value::String(
                        format_datetime([year, month, day, hour, minute, second], &format)?.into(),
                    )])),
                    None => {
                        const WEEKDAYS: [&str; 7] = [
                            "Sunday",
                            "Monday",
                            "Tuesday",
                            "Wednesday",
                            "Thursday",
                            "Friday",
                            "Saturday",
                        ];
                        const MONTHS: [&str; 12] = [
                            "January",
                            "February",
                            "March",
                            "April",
                            "May",
                            "June",
                            "July",
                            "August",
                            "September",
                            "October",
                            "November",
                            "December",
                        ];
                        let (hour12, ampm) = if hour == 0 {
                            (12, "AM")
                        } else if hour < 12 {
                            (hour, "AM")
                        } else if hour == 12 {
                            (12, "PM")
                        } else {
                            (hour - 12, "PM")
                        };
                        let host_text = format!(
                            "{}, {} {}, {} {hour12}:{minute:02}:{second:02}\u{202F}{ampm}",
                            WEEKDAYS[weekday(year, month, day) as usize % 7],
                            MONTHS[(month as usize).clamp(1, 12) - 1],
                            day,
                            year
                        );
                        let mut value = datetime_value(year, month, day, hour, minute, second);
                        if let Value::Object(entries) = &value {
                            let entries = entries.entries();
                            let mut entries = entries.as_ref().clone();
                            entries
                                .push(("__HostText".to_owned(), Value::String(host_text.into())));
                            value = Value::object(entries);
                        }
                        Ok(Some(vec![value]))
                    }
                }
            }
            "get-host" => Ok(Some(vec![
                automatic_variable("Host").unwrap_or(Value::Null),
            ])),
            "get-module" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let wanted: Vec<String> = string_parameter(&positional, &named, &["name"]);
                let mut outputs = Vec::new();
                let mut modules: Vec<_> = self.modules.iter().collect();
                modules.sort_by_cached_key(|module| module.name().to_ascii_lowercase());
                for module in modules {
                    let matches = wanted.is_empty()
                        || wanted
                            .iter()
                            .any(|wanted| ops::wildcard_match(module.name(), wanted, false));
                    if matches {
                        outputs.push(module.value());
                    }
                }
                Ok(Some(outputs))
            }
            "get-alias" => {
                let (mut positional, named) = self.evaluate_arguments(arguments)?;
                // Names may come from the pipeline.
                if pipeline.is_some() {
                    if !positional.is_empty()
                        || function_drive::option(&named, &["name"]).is_some()
                        || function_drive::option(&named, &["definition"]).is_some()
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Get-Alias with names and pipeline input",
                        }
                        .into());
                    }
                    if input.is_empty() {
                        return Ok(Some(Vec::new()));
                    }
                    positional = vec![Value::array(input.to_vec())];
                }
                Ok(Some(self.aliases.query(positional, &named)?))
            }
            "export-alias" => self.export_alias(arguments).map(Some),
            "import-alias" => self.import_alias(arguments).map(Some),
            "set-alias" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let value = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.get(1).map(ToString::to_string));
                if let (Some(name), Some(value)) = (name, value) {
                    let force = named.iter().any(|(key, value)| {
                        key.eq_ignore_ascii_case("force") && ops::is_true(value)
                    });
                    if named.iter().any(|(key, value)| {
                        key.eq_ignore_ascii_case("option")
                            && !value.to_string().eq_ignore_ascii_case("none")
                    }) {
                        return Err(RuntimeError::NotImplemented {
                            feature: "setting alias options",
                        }
                        .into());
                    }
                    if let Some(alias) = self.aliases.get(&name)
                        && (alias.options.all_scope() || (!force && alias.options.read_only()))
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "changing a protected alias",
                        }
                        .into());
                    }
                    let description = function_drive::option(&named, &["Description"])
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    self.aliases.set(name, value, description);
                }
                Ok(Some(Vec::new()))
            }
            "new-alias" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let name = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let value = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("value"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.get(1).map(ToString::to_string));
                let (Some(name), Some(value)) = (name, value) else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Alias without a name and value",
                    }
                    .into());
                };
                if named.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("option") || name.eq_ignore_ascii_case("scope")
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Alias options and scope",
                    }
                    .into());
                }
                let force = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("force") && ops::is_true(value));
                if !force && self.aliases.get(&name).is_some() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-Alias for an existing alias without -Force",
                    }
                    .into());
                }
                let description = function_drive::option(&named, &["Description"])
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let alias = self.aliases.set(name, value, description).value();
                let pass_thru = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("passthru") && ops::is_true(value)
                });
                Ok(Some(if pass_thru { vec![alias] } else { Vec::new() }))
            }
            "remove-alias" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let names = if let Some((_, value)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("name"))
                {
                    flatten_value(value.clone())
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                } else {
                    flatten_values(positional)
                        .iter()
                        .map(ToString::to_string)
                        .collect()
                };
                if names.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Remove-Alias without a name",
                    }
                    .into());
                }
                let force = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("force") && ops::is_true(value));
                for name in names {
                    if self.aliases.get(&name).is_none() {
                        if force {
                            continue;
                        }
                        return Err(RuntimeError::NotImplemented {
                            feature: "Remove-Alias of a missing alias",
                        }
                        .into());
                    }
                    self.aliases.remove(&name);
                }
                Ok(Some(Vec::new()))
            }
            "get-command" => self.get_command(arguments).map(Some),
            "get-help" => self.get_help(arguments, pipeline).map(Some),
            "get-unique" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let flag = |wanted: &str| {
                    named.iter().any(|(name, value)| {
                        name.eq_ignore_ascii_case(wanted) && ops::is_true(value)
                    })
                };
                let as_string = flag("asstring");
                let on_type = flag("ontype");
                let case_insensitive = flag("caseinsensitive");
                if as_string && on_type {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Get-Unique -AsString with -OnType",
                    }
                    .into());
                }
                let items: Vec<Value> = match named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                {
                    Some((_, value)) => vec![value.clone()],
                    None => input.to_vec(),
                };
                let mut outputs = Vec::new();
                let mut previous: Option<String> = None;
                for item in &items {
                    let key = if on_type {
                        item.type_name().to_owned()
                    } else if is_custom_object(item) && !as_string {
                        String::new()
                    } else if case_insensitive {
                        item.to_string().to_lowercase()
                    } else {
                        item.to_string()
                    };
                    if previous.as_deref() != Some(key.as_str()) {
                        outputs.push(item.clone());
                        previous = Some(key);
                    }
                }
                Ok(Some(outputs))
            }
            "get-psdrive" => {
                Stage::Providers.enter();
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let wanted = string_parameter(&positional, &named, &["Name", "LiteralName"]);
                let providers = string_parameter(&[], &named, &["PSProvider"]);
                if named.iter().any(|(name, _)| {
                    !["name", "literalname", "psprovider"]
                        .iter()
                        .any(|known| name.eq_ignore_ascii_case(known))
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "this Get-PSDrive parameter",
                    }
                    .into());
                }
                let drives = [
                    ("/", "FileSystem", "FileSystem"),
                    ("Alias", "Alias", "Alias"),
                    ("Env", "Environment", "Environment"),
                    ("Function", "Function", "Function"),
                    ("Temp", "/tmp", "FileSystem"),
                    ("Variable", "Variable", "Variable"),
                ];
                let mut outputs = Vec::new();
                for (name, root, provider) in drives {
                    let matches = |patterns: &[String], text: &str| {
                        patterns.is_empty()
                            || patterns
                                .iter()
                                .any(|pattern| ops::wildcard_match(text, pattern, false))
                    };
                    if !matches(&wanted, name) || !matches(&providers, provider) {
                        continue;
                    }
                    outputs.push(Value::object(vec![
                        ("Name".to_owned(), Value::String(name.into())),
                        ("Root".to_owned(), Value::String(root.into())),
                        (
                            "Provider".to_owned(),
                            Value::object(vec![(
                                "Name".to_owned(),
                                Value::String(provider.into()),
                            )]),
                        ),
                    ]));
                }
                Ok(Some(outputs))
            }
            "get-psprovider" => {
                Stage::Providers.enter();
                let providers = [
                    ("Alias", "Alias"),
                    ("Environment", "Env"),
                    ("FileSystem", "FileSystem"),
                    ("Function", "Function"),
                    ("Variable", "Variable"),
                ];
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let wanted = string_parameter(&positional, &named, &["PSProvider"]);
                Ok(Some(
                    providers
                        .into_iter()
                        .filter(|(name, _)| {
                            wanted.is_empty()
                                || wanted
                                    .iter()
                                    .any(|pattern| ops::wildcard_match(name, pattern, false))
                        })
                        .map(|(name, drive)| {
                            Value::object(vec![
                                ("Name".to_owned(), Value::String(name.into())),
                                ("Drives".to_owned(), Value::String(drive.into())),
                            ])
                        })
                        .collect(),
                ))
            }
            "get-location" => Ok(Some(vec![location::current()])),
            "set-location" => {
                self.command_paths.remember_process_directory();
                let (positional, named) = self.evaluate_arguments(arguments)?;
                // Moving anyway would ignore -WhatIf or drop -PassThru.
                if named.iter().any(|(name, _)| {
                    ["whatif", "confirm", "passthru", "stackname"]
                        .iter()
                        .any(|other| name.eq_ignore_ascii_case(other))
                }) {
                    return Err(RuntimeError::NotImplemented {
                        feature: "this Set-Location parameter",
                    }
                    .into());
                }
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                if let Some(path) = path
                    && std::env::set_current_dir(&path).is_err()
                {
                    self.report_missing_path("Set-Location", &path)?;
                }
                Ok(Some(Vec::new()))
            }
            "push-location" => {
                self.command_paths.remember_process_directory();
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let path = named
                    .iter()
                    .find(|(name, _)| {
                        name.eq_ignore_ascii_case("path")
                            || name.eq_ignore_ascii_case("literalpath")
                    })
                    .map(|(_, value)| value.to_string())
                    .or_else(|| positional.first().map(ToString::to_string));
                let Ok(current) = std::env::current_dir() else {
                    return Ok(Some(Vec::new()));
                };
                self.locations.push(current);
                if let Some(path) = path {
                    let _ = std::env::set_current_dir(path);
                }
                Ok(Some(Vec::new()))
            }
            "pop-location" => {
                if let Some(path) = self.locations.pop() {
                    let _ = std::env::set_current_dir(path);
                }
                Ok(Some(Vec::new()))
            }
            "new-timespan" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                if positional.len() > 2 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "New-TimeSpan with more positional arguments",
                    }
                    .into());
                }
                let mut positional = positional.into_iter();
                let start = function_drive::option(&named, &["start"])
                    .cloned()
                    .or_else(|| positional.next());
                let end = function_drive::option(&named, &["end"])
                    .cloned()
                    .or_else(|| positional.next());
                if start.is_some() || end.is_some() {
                    let fields = |value: &Value| -> Option<[i32; 6]> {
                        datetime_fields(value).or_else(|| {
                            parse_datetime_text(&value.to_string())
                                .map(|parts| [parts.0, parts.1, parts.2, parts.3, parts.4, parts.5])
                        })
                    };
                    let (Some(start), Some(end)) = (start.as_ref(), end.as_ref()) else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "New-TimeSpan with only one endpoint",
                        }
                        .into());
                    };
                    let (Some(start), Some(end)) = (fields(start), fields(end)) else {
                        return Err(RuntimeError::NotImplemented {
                            feature: "New-TimeSpan with this endpoint",
                        }
                        .into());
                    };
                    return Ok(Some(vec![timespan_value(
                        datetime_ticks(end) - datetime_ticks(start),
                    )]));
                }
                let amount = |wanted: &str| -> Result<f64, RuntimeError> {
                    named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                        .map_or(Ok(0.0), |(_, value)| convert_double(value))
                };
                let ticks = (amount("days")? * TICKS_PER_DAY as f64
                    + amount("hours")? * TICKS_PER_HOUR as f64
                    + amount("minutes")? * TICKS_PER_MINUTE as f64
                    + amount("seconds")? * TICKS_PER_SECOND as f64
                    + amount("milliseconds")? * TICKS_PER_MILLISECOND as f64)
                    .round() as i64;
                Ok(Some(vec![timespan_value(ticks)]))
            }
            "start-sleep" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let seconds = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("seconds"))
                    .map(|(_, value)| convert_double(value))
                    .transpose()?
                    .or_else(|| {
                        named
                            .iter()
                            .find(|(name, _)| name.eq_ignore_ascii_case("milliseconds"))
                            .map(|(_, value)| convert_double(value).map(|ms| ms / 1000.0))
                            .transpose()
                            .ok()
                            .flatten()
                    })
                    .or_else(|| {
                        positional
                            .first()
                            .map(convert_double)
                            .transpose()
                            .ok()
                            .flatten()
                    })
                    .unwrap_or(0.0);
                if seconds > 0.0 {
                    std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                }
                Ok(Some(Vec::new()))
            }
            "measure-command" => {
                let expression = arguments.source.iter().find_map(|argument| match argument {
                    CommandArgument::Parameter { name, value, .. }
                        if name.eq_ignore_ascii_case("expression") =>
                    {
                        value.as_ref().and_then(|expr| match &expr.kind {
                            ExprKind::ScriptBlock { block, .. } => Some(block.as_ref()),
                            _ => None,
                        })
                    }
                    _ => None,
                });
                let Some(expression) =
                    expression.or_else(|| script_block_argument(arguments.source))
                else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Measure-Command without a script block",
                    }
                    .into());
                };
                let body = invocation::single_clause(expression, "Measure-Command")?;
                let (_, named) = self.evaluate_arguments(arguments)?;
                let mut items = input.to_vec();
                if let Some(value) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map(|(_, value)| value.clone())
                {
                    items = flatten_value(value);
                }
                let start = std::time::Instant::now();
                let input = if items.is_empty() {
                    None
                } else {
                    Some(items.as_slice())
                };
                self.foreach_blocks(None, Some(body), None, input)?;
                let ticks = start.elapsed().as_nanos() as i64 / 100;
                Ok(Some(vec![timespan_value(ticks)]))
            }
            "get-random" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                if let Some((_, seed)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("setseed"))
                {
                    self.random = Some(RandomGenerator::new(convert_int32(seed)?));
                }
                if self.random.is_none() {
                    let seed = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |duration| duration.subsec_nanos() as i32);
                    self.random = Some(RandomGenerator::new(seed));
                }
                let generator = self.random.as_mut().unwrap();
                Ok(Some(random_result(generator, &positional, &named, input)?))
            }
            "get-securerandom" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let bytes = guid_random_bytes();
                let mut generator = RandomGenerator::new(i32::from_le_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3],
                ]));
                Ok(Some(random_result(
                    &mut generator,
                    &positional,
                    &named,
                    input,
                )?))
            }
            "oss" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let width = if let Some((_, value)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("width"))
                {
                    convert_int32(value)?
                } else if let Some(value) = positional.first() {
                    convert_int32(value)?
                } else {
                    redirection::text_output_width() as i32
                };
                if width < 2 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "oss Width below two columns",
                    }
                    .into());
                }
                let items: Vec<Value> = if let Some((_, value)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                {
                    flatten_value(value.clone())
                } else {
                    input.to_vec()
                };
                let given = !positional.is_empty()
                    || named
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case("width"));
                let text = format_views::sized(given, || format_out_string(&items, width as usize));
                let mut lines: Vec<String> = text.split('\n').map(ToOwned::to_owned).collect();
                if text.ends_with('\n') {
                    lines.pop();
                }
                Ok(Some(
                    lines
                        .into_iter()
                        .map(|line| Value::String(line.into()))
                        .collect(),
                ))
            }
            "out-string" => {
                let (_, named) = self.evaluate_arguments(arguments)?;
                let given_input = function_drive::option(&named, &["inputobject"])
                    .filter(|_| input.is_empty())
                    .map(|value| flatten_value(value.clone()));
                let input = given_input.as_deref().unwrap_or(input);
                for value in input {
                    events::check_view(value)?;
                }
                let width = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("width"))
                    .map_or(Ok(redirection::text_output_width() as i32), |(_, value)| {
                        convert_int32(value)
                    })?;
                if width < 2 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Out-String Width below two columns",
                    }
                    .into());
                }
                let given = named
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case("width"));
                let mut text =
                    format_views::sized(given, || format_out_string(input, width as usize));
                if function_drive::option(&named, &["nonewline"]).is_some_and(ops::is_true) {
                    // Strings keep their own line breaks; views lose theirs.
                    text = if input.iter().all(|value| !matches!(value, Value::Object(_))) {
                        input.iter().map(ToString::to_string).collect()
                    } else {
                        text.replace('\n', "")
                    };
                }
                let stream = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("stream") && ops::is_true(value)
                });
                if stream {
                    let mut lines: Vec<String> = text.split('\n').map(ToOwned::to_owned).collect();
                    if text.ends_with('\n') {
                        lines.pop();
                    }
                    return Ok(Some(
                        lines
                            .into_iter()
                            .map(|line| Value::String(line.into()))
                            .collect(),
                    ));
                }
                Ok(Some(vec![Value::String(text.into())]))
            }
            "convertto-html" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                if positional.len() > 1 {
                    return Err(RuntimeError::NotImplemented {
                        feature: "ConvertTo-Html with extra positional arguments",
                    }
                    .into());
                }
                for (name, _) in &named {
                    let unsupported = match name.to_ascii_lowercase().as_str() {
                        "head" => Some("ConvertTo-Html -Head"),
                        "title" => Some("ConvertTo-Html -Title"),
                        "body" => Some("ConvertTo-Html -Body"),
                        "cssuri" | "cu" | "uri" => Some("ConvertTo-Html -CssUri"),
                        "meta" => Some("ConvertTo-Html -Meta"),
                        "charset" => Some("ConvertTo-Html -Charset"),
                        "transitional" => Some("ConvertTo-Html -Transitional"),
                        "precontent" => Some("ConvertTo-Html -PreContent"),
                        "postcontent" => Some("ConvertTo-Html -PostContent"),
                        _ => None,
                    };
                    if let Some(feature) = unsupported {
                        return Err(RuntimeError::NotImplemented { feature }.into());
                    }
                }
                let fragment = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("fragment") && ops::is_true(value)
                });
                let as_list = match named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("as"))
                {
                    None => false,
                    Some((_, value)) => match value.to_string().to_ascii_lowercase().as_str() {
                        "table" => false,
                        "list" => true,
                        _ => {
                            return Err(RuntimeError::NotImplemented {
                                feature: "ConvertTo-Html -As value",
                            }
                            .into());
                        }
                    },
                };
                let property_value = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| value)
                    .or_else(|| positional.first());
                let property = match property_value {
                    None => None,
                    Some(value) if value.is_null_like() => None,
                    Some(value) => {
                        let values = flatten_value(value.clone());
                        if values.is_empty() {
                            return Err(RuntimeError::NotImplemented {
                                feature: "ConvertTo-Html with an empty -Property list",
                            }
                            .into());
                        }
                        let mut specs = Vec::with_capacity(values.len());
                        for value in values {
                            let Value::String(text) = value else {
                                let feature = if calculated_property(&value).is_some()
                                    || hidden_type(&value).is_some_and(|ty| {
                                        ty.contains("Hashtable") || ty.contains("Dictionary")
                                    }) {
                                    "ConvertTo-Html calculated properties"
                                } else {
                                    "ConvertTo-Html property argument"
                                };
                                return Err(RuntimeError::NotImplemented { feature }.into());
                            };
                            specs.push(text.to_string_lossy());
                        }
                        Some(specs)
                    }
                };
                let input_object = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map(|(_, value)| value.clone());
                let objects: Vec<Value> = match input_object {
                    Some(_) if !input.is_empty() => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "ConvertTo-Html with pipeline input and -InputObject",
                        }
                        .into());
                    }
                    Some(value) if value.sequence().is_some() => {
                        return Err(RuntimeError::NotImplemented {
                            feature: "ConvertTo-Html -InputObject array",
                        }
                        .into());
                    }
                    Some(value) => vec![value],
                    None => input.to_vec(),
                };
                for item in &objects {
                    if matches!(
                        item,
                        Value::Array(_)
                            | Value::StringArray(_)
                            | Value::ArrayList(_)
                            | Value::ObjectList(_)
                            | Value::Collection(_)
                            | Value::InputEnumerator(_)
                            | Value::ScriptBlock(_)
                            | Value::Module(_)
                            | Value::Type(_)
                    ) || matches!(item, Value::Object(entries)
                        if entries.entries().iter().any(|(key, _)| key == "__Text"))
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "ConvertTo-Html for this object type",
                        }
                        .into());
                    }
                }
                let lines = html_table_lines(&objects, property.as_deref(), as_list, fragment);
                Ok(Some(
                    lines
                        .into_iter()
                        .map(|line| Value::String(line.into()))
                        .collect(),
                ))
            }
            "convertto-json" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let option = |wanted: &str| function_drive::option(&named, &[wanted]);
                let depth = match option("depth") {
                    None => 2,
                    Some(value) => convert_int32(value)
                        .ok()
                        .and_then(|depth| usize::try_from(depth).ok())
                        .filter(|depth| *depth <= 100)
                        .ok_or(RuntimeError::NotImplemented {
                            feature: "ConvertTo-Json -Depth outside 0 to 100",
                        })?,
                };
                let escape = match option("escapehandling") {
                    None => json_write::Escape::Default,
                    Some(value) => json_write::Escape::named(&value.to_string()).ok_or(
                        RuntimeError::NotImplemented {
                            feature: "this ConvertTo-Json -EscapeHandling",
                        },
                    )?,
                };
                let flag = |wanted: &str| option(wanted).is_some_and(ops::is_true);
                let values = if input.len() > 1 {
                    vec![Value::array(input.to_vec())]
                } else if !input.is_empty() {
                    input.to_vec()
                } else if let Some(value) = option("inputobject") {
                    vec![value.clone()]
                } else {
                    positional.clone()
                };
                let values = if flag("asarray") {
                    vec![match values.as_slice() {
                        [value] if value.sequence().is_some() => value.clone(),
                        _ => Value::array(values),
                    }]
                } else {
                    values
                };
                let mut writer = json_write::Writer::new(depth, flag("compress"), escape);
                let mut outputs = Vec::new();
                for value in values {
                    outputs.push(Value::String(writer.text(&value)?.into()));
                }
                if writer.truncated {
                    self.cmdlet_warning(
                        &named,
                        &format!(
                            "Resulting JSON is truncated as serialization has exceeded the set depth of {depth}."
                        ),
                    )?;
                }
                Ok(Some(outputs))
            }
            "test-json" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                for unsupported in ["schema", "schemafile", "options", "fetchexternalreference"] {
                    if named
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(unsupported))
                    {
                        return Err(RuntimeError::NotImplemented {
                            feature: "Test-Json with a schema",
                        }
                        .into());
                    }
                }
                let input_text = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("json"))
                    .map(|(_, value)| value.to_string())
                    .or_else(|| {
                        named
                            .iter()
                            .find(|(name, _)| {
                                name.eq_ignore_ascii_case("path")
                                    || name.eq_ignore_ascii_case("literalpath")
                            })
                            .and_then(|(_, value)| std::fs::read_to_string(value.to_string()).ok())
                    })
                    .or_else(|| positional.first().map(ToString::to_string));
                let Some(text) = input_text else {
                    return Err(RuntimeError::NotImplemented {
                        feature: "Test-Json without JSON",
                    }
                    .into());
                };
                let valid = match json_parse(&text) {
                    Ok(_) => true,
                    Err(RuntimeError::NotImplemented { feature })
                        if feature.contains("JSON") || feature.contains("json") =>
                    {
                        false
                    }
                    Err(error) => return Err(error.into()),
                };
                Ok(Some(vec![Value::Bool(valid)]))
            }
            "convertfrom-stringdata" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let delimiter = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("delimiter"))
                    .map(|(_, value)| value.to_string())
                    .and_then(|text| text.chars().next())
                    .unwrap_or('=');
                let texts: Vec<String> = if input.is_empty() {
                    named
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case("stringdata"))
                        .map(|(_, value)| vec![value.to_string()])
                        .or_else(|| positional.first().map(|value| vec![value.to_string()]))
                        .unwrap_or_default()
                } else {
                    input.iter().map(ToString::to_string).collect()
                };
                if texts.is_empty() {
                    return Err(RuntimeError::NotImplemented {
                        feature: "ConvertFrom-StringData without a string",
                    }
                    .into());
                }
                let mut outputs = Vec::new();
                for text in texts {
                    let mut entries: Vec<(String, Value)> = Vec::new();
                    for line in text.split('\n') {
                        let line = line.trim();
                        if line.is_empty() || line.starts_with('#') {
                            continue;
                        }
                        let Some((name, value)) = line.split_once(delimiter) else {
                            return Err(RuntimeError::NotImplemented {
                                feature: "ConvertFrom-StringData line without a delimiter",
                            }
                            .into());
                        };
                        let name = unescape_string_data(name.trim());
                        if entries
                            .iter()
                            .any(|(key, _)| key.eq_ignore_ascii_case(&name))
                        {
                            continue;
                        }
                        let value = unescape_string_data(value.trim());
                        entries.push((name, Value::String(value.into())));
                    }
                    entries.push((
                        "__TypeName".to_owned(),
                        Value::String("System.Collections.Hashtable".into()),
                    ));
                    outputs.push(Value::object(entries));
                }
                Ok(Some(outputs))
            }
            "convertfrom-json" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                let option = |wanted: &str| function_drive::option(&named, &[wanted]);
                let flag = |wanted: &str| option(wanted).is_some_and(ops::is_true);
                let values: Vec<Value> = if !input.is_empty() {
                    input.to_vec()
                } else if let Some(value) = option("inputobject") {
                    vec![value.clone()]
                } else {
                    positional.clone()
                };
                let texts: Vec<String> = values
                    .iter()
                    .map(|value| value.to_ps_string().to_string_lossy())
                    .collect();
                // Several strings are one document each when the first one is
                // a document by itself, and otherwise the lines of one.
                let documents = if texts.len() > 1
                    && matches!(json_parse(&texts[0]), Ok(value) if !value.is_null_like())
                {
                    texts
                } else if texts.len() > 1 {
                    vec![texts.join("\n")]
                } else {
                    texts
                };
                let mut outputs = Vec::new();
                for document in documents {
                    let value = json_parse(&document)?;
                    let value = if flag("ashashtable") {
                        mark_json_hashtables(value)
                    } else {
                        value
                    };
                    match value.sequence() {
                        Some(items) if !flag("noenumerate") => {
                            outputs.extend(items.iter().cloned());
                            continue;
                        }
                        _ => {}
                    }
                    outputs.push(value);
                }
                Ok(Some(outputs))
            }
            "select-object" => {
                let (positional, named) = self.evaluate_arguments(arguments)?;
                // The engine buffers a whole pipeline before running
                // Select-Object, so -Wait's "read all input first" already
                // holds and the switch needs no separate handling.
                let mut items = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("inputobject"))
                    .map_or_else(|| input.to_vec(), |(_, value)| vec![value.clone()]);
                let unique = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("unique") && ops::is_true(value)
                });
                let case_insensitive = named.iter().any(|(name, value)| {
                    name.eq_ignore_ascii_case("caseinsensitive") && ops::is_true(value)
                });
                let property = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("property"))
                    .map(|(_, value)| value.clone())
                    .or_else(|| positional.first().cloned());
                let expand = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("expandproperty"))
                    .map(|(_, value)| value.clone());
                let exclude: Vec<String> = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("excludeproperty"))
                    .map(|(_, value)| {
                        flatten_value(value.clone())
                            .iter()
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let selected = property.clone().or(expand.clone());
                if selected.is_some() || !exclude.is_empty() {
                    let mut names = selected.map(flatten_value).unwrap_or_default();
                    if expand.is_none()
                        && names.iter().any(|name| {
                            let text = name.to_string();
                            text != "*" && text.contains(['*', '?'])
                        })
                        && let Some(Value::Object(entries)) = items.first()
                    {
                        let entries = entries.entries();
                        let first_names = visible_entries(&entries);
                        let mut expanded = Vec::new();
                        for name in names {
                            let text = name.to_string();
                            if text != "*" && text.contains(['*', '?']) {
                                for (candidate, _) in &first_names {
                                    if ops::wildcard_match(candidate, &text, false) {
                                        expanded.push(Value::String((*candidate).clone().into()));
                                    }
                                }
                            } else {
                                expanded.push(name);
                            }
                        }
                        names = expanded;
                    }
                    let mut projected = Vec::new();
                    for item in items {
                        if expand.is_some() {
                            if let Some(value) = names.first().and_then(|name| {
                                member(&item, &name.to_string())
                                    .ok()
                                    .filter(|value| !value.is_null_like())
                            }) {
                                projected.push(value);
                            }
                        } else {
                            let visible: Vec<Value> = match &item {
                                Value::Object(entries) => {
                                    let entries = entries.entries();
                                    visible_entries(&entries)
                                        .into_iter()
                                        .map(|(name, _)| Value::String(name.clone().into()))
                                        .collect()
                                }
                                _ => Vec::new(),
                            };
                            let mut candidates = if names.is_empty() {
                                visible
                            } else if names.iter().any(|name| name.to_string() == "*") {
                                let mut candidates = visible;
                                candidates.extend(
                                    names.iter().filter(|name| name.to_string() != "*").cloned(),
                                );
                                candidates
                            } else {
                                names.clone()
                            };
                            let mut seen_names: Vec<String> = Vec::new();
                            candidates.retain(|name| {
                                let key = calculated_property(name)
                                    .map_or_else(|| name.to_string(), |(key, _)| key);
                                if seen_names
                                    .iter()
                                    .any(|seen| seen.eq_ignore_ascii_case(&key))
                                {
                                    false
                                } else {
                                    seen_names.push(key);
                                    true
                                }
                            });
                            let mut entries = Vec::new();
                            for name in &candidates {
                                let key_text = calculated_property(name)
                                    .map_or_else(|| name.to_string(), |(key, _)| key);
                                if exclude
                                    .iter()
                                    .any(|pattern| ops::wildcard_match(&key_text, pattern, false))
                                {
                                    continue;
                                }
                                if let Some((key, expression)) = calculated_property(name) {
                                    let value = match expression {
                                        Expression::Block(block) => {
                                            calculated_property_value(self, &block, &item)?
                                        }
                                        Expression::Property(name) => {
                                            member(&item, &name).unwrap_or(Value::Null)
                                        }
                                    };
                                    entries.push((key, value));
                                } else {
                                    let key = name.to_string();
                                    if let Ok(value) = member(&item, &key) {
                                        entries.push((key, value));
                                    }
                                }
                            }
                            projected.push(Value::object(entries));
                        }
                    }
                    items = projected;
                }
                let count = |wanted: &str| -> Result<Option<usize>, EngineError> {
                    function_drive::option(&named, &[wanted])
                        .map(|value| {
                            usize::try_from(convert_int32(value)?).map_err(|_| {
                                RuntimeError::NotImplemented {
                                    feature: "a negative Select-Object count",
                                }
                                .into()
                            })
                        })
                        .transpose()
                };
                let (skip, first, last) = (count("skip")?, count("first")?, count("last")?);
                let given = |wanted: &str| function_drive::option(&named, &[wanted]).is_some();
                if (first.is_some() || last.is_some())
                    && (given("skiplast") || given("index") || given("skipindex"))
                    || given("index") && (skip.is_some() || given("skipindex"))
                {
                    // pwsh cannot resolve a parameter set for these.
                    return Err(RuntimeError::NotImplemented {
                        feature: "Select-Object with these parameters together",
                    }
                    .into());
                }
                match (skip, first, last) {
                    // With `-Last` alone, `-Skip` counts from the end.
                    (Some(skip), None, Some(last)) => {
                        items.truncate(items.len().saturating_sub(skip));
                        items = items.split_off(items.len().saturating_sub(last));
                    }
                    (skip, first, last) => {
                        items = items.split_off(skip.unwrap_or(0).min(items.len()));
                        match (first, last) {
                            (Some(first), Some(last)) => {
                                let mut rest = items.split_off(first.min(items.len()));
                                rest = rest.split_off(rest.len().saturating_sub(last));
                                items.append(&mut rest);
                            }
                            (Some(first), None) => items.truncate(first),
                            (None, Some(last)) => {
                                items = items.split_off(items.len().saturating_sub(last));
                            }
                            (None, None) => {}
                        }
                    }
                }
                if let Some((_, index)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("index"))
                {
                    let mut indices: Vec<usize> = flatten_value(index.clone())
                        .iter()
                        .filter_map(|value| convert_int32(value).ok())
                        .filter_map(|index| usize::try_from(index).ok())
                        .collect();
                    indices.sort_unstable();
                    indices.dedup();
                    items = indices
                        .into_iter()
                        .filter_map(|index| items.get(index).cloned())
                        .collect();
                }
                if let Some((_, skip_index)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("skipindex"))
                {
                    let skip_indices: Vec<usize> = flatten_value(skip_index.clone())
                        .iter()
                        .filter_map(|value| convert_int32(value).ok())
                        .filter_map(|index| usize::try_from(index).ok())
                        .collect();
                    items = items
                        .into_iter()
                        .enumerate()
                        .filter(|(index, _)| !skip_indices.contains(index))
                        .map(|(_, value)| value)
                        .collect();
                }
                if let Some((_, skip_last)) = named
                    .iter()
                    .find(|(name, _)| name.eq_ignore_ascii_case("skiplast"))
                {
                    let skip_last = convert_int32(skip_last)?.max(0) as usize;
                    if skip_last >= items.len() {
                        items.clear();
                    } else {
                        items.truncate(items.len() - skip_last);
                    }
                }
                // `-Unique` looks at what the counts above let through.
                if unique {
                    let projected = property.is_some() || expand.is_some() || !exclude.is_empty();
                    let mut seen: Vec<String> = Vec::new();
                    items.retain(|item| {
                        // Without a property, pwsh takes custom objects to be
                        // equal to one another.
                        let key = if !projected && is_custom_object(item) {
                            String::new()
                        } else if case_insensitive {
                            item.to_string().to_lowercase()
                        } else {
                            item.to_string()
                        };
                        if seen.contains(&key) {
                            false
                        } else {
                            seen.push(key);
                            true
                        }
                    });
                }
                Ok(Some(items))
            }
            _ if module.is_some() => Err(RuntimeError::NotImplemented {
                feature: "invoking an unimplemented built-in module cmdlet",
            }
            .into()),
            _ => Ok(None),
        }
    }

    fn provider_children(
        &self,
        path: &str,
        names_only: bool,
        filter: Option<&str>,
    ) -> Option<Vec<Value>> {
        let (provider, name) = path.split_once(':')?;
        Stage::Providers.enter();
        let pattern = if name.is_empty() { "*" } else { name };
        let matches = |candidate: &str| {
            ops::wildcard_match(candidate, pattern, false)
                && filter.is_none_or(|filter| ops::wildcard_match(candidate, filter, false))
        };
        let mut outputs = Vec::new();
        match provider.to_ascii_lowercase().as_str() {
            "env" => {
                let entries = environment::entries(&self.variables);
                for (name, value) in entries {
                    if !matches(&name) {
                        continue;
                    }
                    outputs.push(if names_only {
                        Value::String(name.into())
                    } else {
                        Value::object(vec![
                            ("Name".to_owned(), Value::String(name.into())),
                            ("Value".to_owned(), value),
                        ])
                    });
                }
            }
            "variable" => {
                for name in self.variables.visible_names() {
                    if !matches(name) {
                        continue;
                    }
                    outputs.push(if names_only {
                        Value::String(name.into())
                    } else {
                        Value::object(vec![
                            ("Name".into(), Value::String(name.into())),
                            (
                                "Value".into(),
                                lookup(name, &self.variables, !self.last_failed, &self.functions)
                                    .unwrap_or(Value::Null),
                            ),
                        ])
                    });
                }
            }
            "alias" => {
                let mut entries: Vec<_> = self
                    .aliases
                    .iter()
                    .filter(|alias| matches(alias.name))
                    .collect();
                entries.sort_by_cached_key(aliases::name_sort_key);
                outputs.extend(entries.into_iter().map(|alias| {
                    if names_only {
                        Value::String(alias.name.into())
                    } else {
                        alias.value()
                    }
                }));
            }
            "function" => {
                let mut functions: Vec<&FunctionDef> = self.functions.values().collect();
                functions.sort_by_key(|function| function.name.to_lowercase());
                for function in functions {
                    if !matches(&function.name) {
                        continue;
                    }
                    outputs.push(if names_only {
                        Value::String(function.name.clone().into())
                    } else {
                        function.info()
                    });
                }
            }
            _ => return None,
        }
        Some(outputs)
    }

    fn provider_item(&self, path: &str) -> Option<Result<Value, RuntimeError>> {
        let (provider, name) = path.split_once(':')?;
        Stage::Providers.enter();
        let name = name.trim_start_matches("\\");
        let missing = |path: &str| {
            Err(RuntimeError::Script {
                id: "PathNotFound,Microsoft.PowerShell.Commands.GetItemCommand",
                category: format!(
                    "ObjectNotFound: ({path}:String) [Get-Item], ItemNotFoundException"
                ),
                exception_type: "System.Management.Automation.ItemNotFoundException",
                message: format!("Cannot find path '{path}' because it does not exist."),
            })
        };
        match provider.to_ascii_lowercase().as_str() {
            "env" => Some(match environment::get(&self.variables, name) {
                Some(value) => Ok(Value::object(vec![
                    ("Name".to_owned(), Value::String(name.into())),
                    ("Value".to_owned(), value),
                ])),
                None => missing(path),
            }),
            "variable" => {
                let key = strip_scope(name).to_owned();
                Some(
                    match self
                        .variables
                        .get(&key)
                        .or_else(|| automatic_variable(&key))
                    {
                        Some(value) => Ok(Value::object(vec![
                            ("Name".to_owned(), Value::String(key.into())),
                            ("Value".to_owned(), value),
                        ])),
                        None => missing(path),
                    },
                )
            }
            "alias" => Some(match self.aliases.get(name) {
                Some(alias) => Ok(alias.value()),
                None => missing(path),
            }),
            "function" => {
                let key = name.to_ascii_lowercase();
                Some(if self.functions.contains_key(&key) {
                    Ok(self
                        .functions
                        .info(&key)
                        .map_or(Value::AutomationNull, FunctionDef::info))
                } else {
                    missing(path)
                })
            }
            _ => None,
        }
    }

    fn provider_path_exists(&self, path: &str) -> Option<bool> {
        let (provider, name) = path.split_once(':')?;
        Stage::Providers.enter();
        let name = name.trim_start_matches("\\");
        if name.is_empty()
            && matches!(
                provider.to_ascii_lowercase().as_str(),
                "env" | "variable" | "function" | "alias"
            )
        {
            return Some(true);
        }
        let wildcard = name.contains(['*', '?']);
        match provider.to_ascii_lowercase().as_str() {
            "env" => Some(if wildcard {
                environment::entries(&self.variables)
                    .keys()
                    .any(|candidate| ops::wildcard_match(candidate, name, false))
            } else {
                environment::get(&self.variables, name).is_some()
            }),
            "variable" => {
                if wildcard {
                    return Some(
                        self.variables
                            .keys()
                            .any(|candidate| ops::wildcard_match(candidate, name, false)),
                    );
                }
                let key = strip_scope(name);
                Some(
                    self.variables.get_scoped(name, key).is_some()
                        || automatic_variable(key).is_some(),
                )
            }
            "function" => Some(if wildcard {
                self.functions
                    .values()
                    .any(|function| ops::wildcard_match(&function.name, name, false))
            } else {
                self.functions.contains_key(&name.to_ascii_lowercase())
            }),
            "alias" => Some(if wildcard {
                self.aliases
                    .iter()
                    .any(|alias| ops::wildcard_match(alias.name, name, false))
            } else {
                self.aliases.get(name).is_some()
            }),
            _ => None,
        }
    }

    fn function(&self, name: &str) -> Result<FunctionDef, EngineError> {
        self.functions
            .get(&name.to_ascii_lowercase())
            .cloned()
            .ok_or_else(|| command_not_found(name).into())
    }

    fn eval_pipeline_expression(&mut self, expr: &Expr) -> Result<Value, EngineError> {
        let value = self.eval_expression(expr)?;
        let mut root = expr;
        while let ExprKind::Paren(inner) | ExprKind::Subexpression(inner) = &root.kind {
            root = inner;
        }
        if !matches!(root.kind, ExprKind::Group(_)) {
            self.last_failed = false;
        }
        Ok(value)
    }

    fn eval_group(&mut self, statements: &[Statement]) -> Result<Value, EngineError> {
        self.eval_collected(statements, false)
    }

    /// `$( )` holds statements, so one that fails does not stop the next.
    fn eval_statement_list(&mut self, expr: &Expr) -> Result<Value, EngineError> {
        match &expr.kind {
            ExprKind::Group(statements) => self.eval_collected(statements, true),
            _ => {
                let result = self.eval_expression(expr);
                let Err(error) = result else {
                    return result;
                };
                match self.record_exception(error, self.statement_span.unwrap_or(expr.span)) {
                    EngineError::Script(mut error) => {
                        if self.report_statement_error(&mut error)? {
                            Ok(Value::AutomationNull)
                        } else {
                            Err(EngineError::Script(error))
                        }
                    }
                    other => Err(other),
                }
            }
        }
    }

    fn eval_collected(
        &mut self,
        statements: &[Statement],
        continues: bool,
    ) -> Result<Value, EngineError> {
        let mut outputs = self.collect_statements(statements, continues)?;
        Ok(match outputs.len() {
            0 => Value::AutomationNull,
            1 => outputs.pop().unwrap_or(Value::Null),
            _ => Value::array(outputs),
        })
    }

    fn collect_statements(
        &mut self,
        statements: &[Statement],
        continues: bool,
    ) -> Result<Vec<Value>, EngineError> {
        let saved = self.capture.replace(Vec::new());
        let flow = self.exec_statements(statements, &mut capture_sink(), continues);
        let outputs = std::mem::replace(&mut self.capture, saved).unwrap_or_default();
        flow?;
        Ok(outputs)
    }

    fn evaluate_arguments(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<BoundArguments, EngineError> {
        self.evaluate_arguments_matching(arguments, |_| ArgumentBinding::Named)
    }

    fn evaluate_arguments_matching(
        &mut self,
        arguments: &PreparedArguments<'_>,
        binding: impl Fn(&str) -> ArgumentBinding,
    ) -> Result<BoundArguments, EngineError> {
        let mut positional = Vec::new();
        let mut named = Vec::new();
        let mut splatted = Vec::new();
        let mut args = arguments.for_binding().peekable();
        while let Some(arg) = args.next() {
            let CallArgument::Parameter {
                name,
                text,
                mut value,
                separator,
                from_hashtable,
            } = arg
            else {
                if let CallArgument::Positional(value) = arg {
                    positional.push(value);
                }
                continue;
            };
            let binding = binding(&name);
            if binding == ArgumentBinding::Unbound {
                positional.push(Value::String(PsString::command_parameter(&text, &name)));
                positional.extend(value);
                continue;
            }
            if binding == ArgumentBinding::Switch
                && separator == rpsh_syntax::ArgumentSeparator::Space
            {
                positional.extend(value.take());
            } else if value.is_none()
                && matches!(args.peek(), Some(CallArgument::Positional(_)))
                && let Some(CallArgument::Positional(next)) = args.next()
            {
                value = Some(next);
            }
            let value = value.unwrap_or(Value::Bool(true));
            if from_hashtable {
                splatted.push((name, value));
            } else {
                named.push((name, value));
            }
        }
        splatted.retain(|(key, _)| !named.iter().any(|(name, _)| name.eq_ignore_ascii_case(key)));
        named.extend(splatted);
        Ok((positional, named))
    }

    /// Install supplied parameters and evaluate defaults in declaration order.
    fn bind_parameters(
        &mut self,
        parameters: &[Parameter],
        unbound: &[Value],
        named: &[(String, Value)],
        command: &str,
    ) -> Result<(), EngineError> {
        for parameter in parameters {
            let given = named
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&parameter.name));
            let value = if let Some((_, value)) = given {
                value.clone()
            } else if let Some(default) = &parameter.default {
                self.eval_expression(default)?
            } else {
                Value::Null
            };
            let value = self.convert_argument(command, parameter, value)?;
            // Only what a caller passes is validated, not a default.
            if given.is_some() {
                self.validate_argument(command, parameter, &value)?;
            }
            self.variables.insert(parameter.name.clone(), value);
            let constrained = parameter
                .type_name
                .clone()
                .filter(|type_name| constraint::supported(type_name));
            self.variables.set_type("", &parameter.name, constrained);
        }
        let mut bound = Vec::with_capacity(named.len() + 1);
        for (name, value) in named {
            let common = command_arguments::COMMON.iter().find(|(full, ..)| {
                full == name && !parameters.iter().any(|p| p.name.eq_ignore_ascii_case(name))
            });
            let value = match common {
                Some((_, _, preference, switch)) => {
                    let set = if *switch {
                        let on = ops::is_true(value);
                        Value::String(if on { "Continue" } else { "SilentlyContinue" }.into())
                    } else {
                        value.clone()
                    };
                    self.assign_variable(preference, set)?;
                    value.clone()
                }
                None => self.variables.get(name).expect("installed parameter"),
            };
            bound.push((name.clone(), value));
        }
        bound.push((
            "__TypeName".into(),
            Value::String("System.Management.Automation.PSBoundParametersDictionary".into()),
        ));
        self.variables
            .insert("PSBoundParameters".into(), Value::object(bound));
        self.variables
            .insert("args".to_owned(), Value::array(unbound.to_vec()));
        Ok(())
    }

    /// Sets `$foreach` or `$switch` to the enumerator of a loop that reads
    /// it, and returns what the name held before.
    fn expose_enumerator(
        &mut self,
        name: &'static str,
        body: &[Statement],
        items: &mut input::Iteration,
    ) -> Option<Option<Value>> {
        rpsh_syntax::mentions_variable(body, name)
            .then(|| self.variables.insert(name.to_owned(), items.share()))
    }

    fn withdraw_enumerator(&mut self, name: &str, previous: Option<Option<Value>>) {
        if let Some(previous) = previous {
            self.variables.restore_local(name, previous);
        }
    }

    fn exec_loop(
        &mut self,
        label: &Option<String>,
        condition: Option<&Expr>,
        step: Option<&Statement>,
        body: &[Statement],
        out: &mut dyn Write,
    ) -> Result<Flow, EngineError> {
        loop {
            if self.events.has_pending() {
                self.run_event_actions()?;
            }
            if let Some(condition) = condition {
                let value = self.eval_expression(condition)?;
                if !ops::is_true(&value) {
                    break;
                }
            }
            match self.exec_block(body, out)? {
                Flow::Normal => {}
                Flow::Break(None) => break,
                Flow::Break(Some(target)) if label.as_deref() == Some(target.as_str()) => break,
                Flow::Continue(None) => {}
                Flow::Continue(Some(target)) if label.as_deref() == Some(target.as_str()) => {}
                other => return Ok(other),
            }
            if let Some(step) = step {
                // What the step evaluates to is thrown away.
                let outer = self.capture.replace(Vec::new());
                let flow = self.exec_statement(step, &mut capture_sink());
                self.capture = outer;
                let flow = flow?;
                if !matches!(flow, Flow::Normal) {
                    return Ok(flow);
                }
            }
        }
        Ok(Flow::Normal)
    }

    fn write_host(&mut self, out: &mut dyn Write, text: fmt::Arguments<'_>) -> io::Result<()> {
        let encoding = self.host_encoding.get_or_insert_with(|| {
            Stage::HostWriter.enter();
            encoding::console()
        });
        encoding::write_host(*encoding, out, text)
    }

    fn flush_host(&mut self, out: &mut dyn Write) -> Result<(), EngineError> {
        // Text written while a custom object's table waits comes before it.
        if streams::delayed_view(self.host_objects.first()) {
            self.flush_notices(out)?;
        }
        self.flush_host_objects(out)?;
        self.flush_notices(out)
    }

    fn flush_notices(&mut self, out: &mut dyn Write) -> Result<(), EngineError> {
        if !self.host_notices.is_empty()
            && streams::delayed_view(self.host_objects.first())
            && !std::mem::replace(&mut self.table_opened, true)
        {
            self.write_host(out, format_args!("\n"))?;
        }
        for notice in std::mem::take(&mut self.host_notices) {
            self.write_host(out, format_args!("{notice}"))?;
        }
        Ok(())
    }

    fn flush_host_objects(&mut self, out: &mut dyn Write) -> Result<(), EngineError> {
        if self.host_objects.is_empty() {
            return Ok(());
        }
        let text = format_host_stream(&self.host_objects);
        let first = &self.host_objects[0];
        let list = matches!(first, Value::Object(entries) if visible_entries(&entries.entries()).len() > 4)
            && !is_command_info(first)
            && !ps_variable::is_instance(first)
            && !history::is_instance(first)
            && !help::format::supported(first)
            && !format_views::supported(first)
            && datetime_fields(first).is_none()
            && format_marker(first).is_none();
        let continuation = list && self.host_list_started;
        self.host_list_started = list;
        self.host_objects.clear();
        let opened = std::mem::take(&mut self.table_opened);
        let text = if continuation || opened {
            text.strip_prefix('\n').unwrap_or(&text)
        } else {
            &text
        };
        self.write_host(out, format_args!("{text}"))?;
        Ok(())
    }

    /// Cmdlets and pipeline stages have already enumerated their output.
    /// A record can itself be an array, for example Get-Content -ReadCount.
    fn write_record(&mut self, value: Value, out: &mut dyn Write) -> Result<(), EngineError> {
        // A plain error record does not enter the pipeline or a capture: it
        // is displayed and remembered, the way the error stream works.
        if is_error_record(&value) {
            return self.emit_error(value, true);
        }
        if let Some(capture) = &mut self.capture {
            if !matches!(value, Value::AutomationNull) {
                capture.push(value);
            }
            Ok(())
        } else if self.job_host && native::error_prefix(&value).is_none() {
            self.send_job_value(&value, out)
        } else {
            self.write_value(value, out)
        }
    }

    fn write_value(&mut self, value: Value, out: &mut dyn Write) -> Result<(), EngineError> {
        if let Value::InputEnumerator(input) = value {
            input::check(&input)?;
            return self.write_value(Value::array(input.take_remaining().to_vec()), out);
        }
        if let Value::Collection(ref c) = value {
            return self.write_value(Value::array(c.items.items().to_vec()), out);
        }
        if let Value::ArrayList(list) | Value::ObjectList(list) = value {
            return self.write_value(Value::array(list.items().to_vec()), out);
        }
        if let Some(capture) = &mut self.capture {
            match value {
                Value::Array(items) | Value::StringArray(items) => {
                    capture.extend(items.iter().cloned())
                }
                Value::AutomationNull => {}
                value => capture.push(value),
            }
            return Ok(());
        }
        if self.job_host && native::error_prefix(&value).is_none() {
            return match value {
                Value::Array(items) | Value::StringArray(items) => items
                    .iter()
                    .try_for_each(|item| self.send_job_value(item, out)),
                value => self.send_job_value(&value, out),
            };
        }
        if !self.host_notices.is_empty() {
            if streams::delayed_view(self.host_objects.first()) {
                self.flush_notices(out)?;
            } else {
                self.flush_host(out)?;
            }
        }
        if let Some(prefix) = native::error_prefix(&value) {
            self.flush_host(out)?;
            if prefix.is_empty() {
                self.write_host(out, format_args!("{value}\n"))?;
            } else {
                self.write_host(&mut io::stderr().lock(), format_args!("{prefix}{value}\n"))?;
            }
            return Ok(());
        }
        // The matches of a search are shown as they come, between one blank
        // line before the first and one after the last of the script.
        if select_string::is_match_info(&value) {
            self.flush_host(out)?;
            if !std::mem::replace(&mut self.host_text, true) {
                self.write_host(out, format_args!("\n"))?;
            }
            let shown = select_string::view(&value);
            self.write_host(out, format_args!("{shown}\n"))?;
            return Ok(());
        }
        if let Value::Array(items) | Value::StringArray(items) = &value
            && items
                .iter()
                .any(|v| native::error_prefix(v).is_some() || select_string::is_match_info(v))
        {
            for item in items.iter().cloned() {
                self.write_value(item, out)?;
            }
            return Ok(());
        }
        // A dictionary view is for dictionaries alone.
        if matches!(value, Value::Object(_))
            && !dictionary_view::is_dictionary(&value)
            && self
                .host_objects
                .first()
                .is_some_and(dictionary_view::is_dictionary)
        {
            self.flush_host(out)?;
        }
        if history::ends_table(&self.host_objects, &value) {
            self.flush_host(out)?;
        }
        if self.host_objects.first().is_some_and(|first| {
            joins_table(first, &value)
                || uses_command_table(first)
                || help::topics::short(first)
                || ps_variable::is_instance(first)
                || history::joins_table(first)
        }) {
            self.check_module_mix(&value)?;
            let items = flatten_value(value).into_iter().map(events::snapshot);
            self.host_objects.extend(items);
            return Ok(());
        }
        if (script_module::is_module(&value) || events::view_type(&value).is_some())
            && uses_command_table(&value)
        {
            self.check_module_mix(&value)?;
            self.host_objects.push(events::snapshot(value));
            return Ok(());
        }
        if let Value::Object(entries) = &value {
            let entries = entries.entries();
            if let Some(prefix) = record_prefix(&value) {
                self.flush_host(out)?;
                self.write_host(out, format_args!("{prefix}{value}\n"))?;
                return Ok(());
            }
            if help::topics::short(&value)
                || ps_variable::is_instance(&value)
                || history::joins_table(&value)
            {
                self.host_objects.push(value);
                return Ok(());
            }
            let host_text = entries
                .iter()
                .find(|(key, _)| key == "__HostText")
                .and_then(|(_, value)| match value {
                    Value::String(text) => Some(text.clone()),
                    _ => None,
                });
            if let Some(text) = host_text {
                self.flush_host(out)?;
                self.write_host(out, format_args!("\n{text}\n"))?;
                self.host_text = true;
                return Ok(());
            }
            if datetime_fields(&value).is_some()
                || is_command_info(&value)
                || hidden_type(&value).as_deref()
                    == Some("System.Management.Automation.ErrorCategoryInfo")
                || hidden_type(&value).as_deref() == Some("System.Management.Automation.VerbInfo")
                || hidden_type(&value).as_deref() == Some("System.Guid")
            {
                self.host_objects.push(value);
                return Ok(());
            }
            let text = entries
                .iter()
                .find(|(key, _)| key == "__Text")
                .filter(|_| !clixml::has_to_string(&entries))
                .and_then(|(_, value)| match value {
                    Value::String(text) => Some(text.clone()),
                    _ => None,
                });
            // A formatted HistoryInfo is not its string form.
            if let Some(text) = text.filter(|_| !history::is_instance(&value)) {
                self.flush_host(out)?;
                self.write_host(out, format_args!("{text}\n"))?;
                return Ok(());
            }
            self.host_objects.push(value);
            return Ok(());
        }
        if let Value::Array(items) | Value::StringArray(items) = &value
            && items.iter().any(|item| matches!(item, Value::Object(_)))
        {
            self.host_objects.extend(items.iter().cloned());
            return Ok(());
        }
        match value {
            Value::Array(items) | Value::StringArray(items) => {
                self.flush_host(out)?;
                for item in items.iter() {
                    if !item.is_null_like() {
                        self.write_host(out, format_args!("{item}\n"))?;
                    }
                }
            }
            Value::Null | Value::AutomationNull => {}
            value => {
                self.flush_host(out)?;
                self.write_host(out, format_args!("{value}\n"))?;
            }
        }
        Ok(())
    }
}

/// Strings and other scalars are written out of band: they join an open table
/// without closing it.
fn joins_table(first: &Value, value: &Value) -> bool {
    let object = |value: &Value| matches!(value, Value::Object(_));
    if object(value)
        || value
            .sequence()
            .is_some_and(|items| items.iter().any(object))
    {
        return false;
    }
    let Value::Object(entries) = first else {
        return false;
    };
    let entries = entries.entries();
    dictionary_view::is_dictionary(first)
        || datetime_fields(first).is_some()
        || (visible_entries(&entries).len() <= 4
            && format_marker(first).is_none()
            && !help::format::supported(first))
}

/// How a statement finishes. Only `Normal` continues with the next statement;
/// the rest is consumed by the nearest construct that understands it.
#[derive(Debug)]
enum Flow {
    Normal,
    Break(Option<String>),
    Continue(Option<String>),
    Return(Option<Value>),
    Exit(i32),
}

fn index_value(target: &Value, index: &Value) -> Result<Value, RuntimeError> {
    if let Some(text) = extended_string(target) {
        return index_value(&Value::String(text.clone()), index);
    }
    if let Value::Collection(c) = target
        && c.sync_root.is_some()
    {
        let at = |index: &Value| -> Result<Value, RuntimeError> {
            Ok(if matches!(convert_int32(index)?, 0 | -1) {
                target.clone()
            } else {
                Value::Null
            })
        };
        return match index.sequence() {
            Some(indices) => Ok(Value::array(
                indices.iter().map(at).collect::<Result<_, _>>()?,
            )),
            None => at(index),
        };
    }
    if let Some(items) = target.sequence() {
        let at = |index: &Value| -> Result<Option<Value>, RuntimeError> {
            let index = convert_int32(index)?;
            Ok(array_list::position(index, items.len()).map(|at| items[at].clone()))
        };
        return match index.sequence() {
            // A slice leaves out the indexes past either end.
            Some(indices) => {
                let mut found = Vec::new();
                for index in indices.iter() {
                    found.extend(at(index)?);
                }
                Ok(Value::array(found))
            }
            None => Ok(at(index)?.unwrap_or(Value::Null)),
        };
    }
    match (target, index) {
        (Value::InputEnumerator(_), Value::Int32(i)) => Ok(if matches!(*i, 0 | -1) {
            target.clone()
        } else {
            Value::Null
        }),
        (Value::String(text), Value::Int32(at)) => {
            let at = if *at < 0 {
                text.len() as i32 + *at
            } else {
                *at
            };
            usize::try_from(at)
                .ok()
                .and_then(|at| text.unit(at))
                .map(Value::Char)
                .ok_or(RuntimeError::NotImplemented {
                    feature: "index out of range",
                })
        }
        (Value::Object(entries), Value::String(key)) => {
            let key = key.to_string_lossy();
            if let Some(table) = environment::table_entries(&entries.entries()) {
                return Ok(table
                    .iter()
                    .find(|(name, _)| name == &key)
                    .map_or(Value::Null, |(_, v)| v.clone()));
            }
            Ok(entries
                .entries()
                .iter()
                .find(|(entry, _)| entry.eq_ignore_ascii_case(&key))
                .map_or(Value::Null, |(_, value)| value.clone()))
        }
        (Value::Object(entries), Value::Int32(index)) => {
            let key = index.to_string();
            entries
                .entries()
                .iter()
                .find(|(name, _)| name == &key)
                .map(|(_, value)| value.clone())
                .ok_or(RuntimeError::NotImplemented {
                    feature: "missing object key",
                })
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "indexing other than arrays",
        }),
    }
}

#[derive(Clone)]
struct CompareObjectEntry {
    item: Value,
    key: Vec<u8>,
    fields: Vec<(String, Value)>,
}

struct CompareObjectState {
    reference: Vec<CompareObjectEntry>,
    reference_index: usize,
    reference_backlog: Vec<CompareObjectEntry>,
    difference_backlog: Vec<CompareObjectEntry>,
    sync_window: usize,
    include_equal: bool,
    exclude_different: bool,
    pass_thru: bool,
    has_properties: bool,
    outputs: Vec<Value>,
}

impl CompareObjectState {
    fn same(left: &CompareObjectEntry, right: &CompareObjectEntry) -> bool {
        left.key == right.key
    }

    fn matching_backlog(
        candidate: Option<&CompareObjectEntry>,
        backlog: &mut Vec<CompareObjectEntry>,
    ) -> Option<CompareObjectEntry> {
        let candidate = candidate?;
        let index = backlog
            .iter()
            .position(|entry| Self::same(candidate, entry))?;
        Some(backlog.remove(index))
    }

    fn emit(&mut self, entry: &CompareObjectEntry, indicator: &str) {
        let output = if self.pass_thru {
            comparison_output(&entry.item, indicator, true)
        } else if self.has_properties {
            let mut entries = entry.fields.clone();
            entries.push(("SideIndicator".to_owned(), Value::String(indicator.into())));
            Value::object(entries)
        } else {
            comparison_output(&entry.item, indicator, false)
        };
        self.outputs.push(output);
    }

    fn emit_match(&mut self, entry: &CompareObjectEntry) {
        if self.include_equal {
            self.emit(entry, "==");
        }
    }

    fn emit_difference_only(&mut self, entry: &CompareObjectEntry) {
        if !self.exclude_different {
            self.emit(entry, "=>");
        }
    }

    fn emit_reference_only(&mut self, entry: &CompareObjectEntry) {
        if !self.exclude_different {
            self.emit(entry, "<=");
        }
    }

    fn process(&mut self, mut difference: Option<CompareObjectEntry>) {
        let mut reference = if self.reference_index < self.reference.len() {
            let entry = self.reference[self.reference_index].clone();
            self.reference_index += 1;
            Some(entry)
        } else {
            None
        };

        if let (Some(reference), Some(difference)) = (&reference, &difference)
            && Self::same(reference, difference)
        {
            self.emit_match(reference);
            return;
        }

        if let Some(found) =
            Self::matching_backlog(difference.as_ref(), &mut self.reference_backlog)
        {
            self.emit_match(&found);
            difference = None;
        }

        if let Some(entry) = reference.as_ref()
            && Self::matching_backlog(Some(entry), &mut self.difference_backlog).is_some()
        {
            self.emit_match(entry);
            reference = None;
        }

        if let Some(entry) = difference {
            if self.sync_window > 0 {
                while self.difference_backlog.len() >= self.sync_window {
                    let oldest = self.difference_backlog.remove(0);
                    self.emit_difference_only(&oldest);
                }
                self.difference_backlog.push(entry);
            } else {
                self.emit_difference_only(&entry);
            }
        }

        if let Some(entry) = reference {
            if self.sync_window > 0 {
                while self.reference_backlog.len() >= self.sync_window {
                    let oldest = self.reference_backlog.remove(0);
                    self.emit_reference_only(&oldest);
                }
                self.reference_backlog.push(entry);
            } else {
                self.emit_reference_only(&entry);
            }
        }
    }

    fn finish(&mut self) {
        while self.reference_index < self.reference.len() {
            self.process(None);
        }
        for entry in std::mem::take(&mut self.difference_backlog) {
            self.emit_difference_only(&entry);
        }
        for entry in std::mem::take(&mut self.reference_backlog) {
            self.emit_reference_only(&entry);
        }
    }
}

fn comparison_output(item: &Value, indicator: &str, pass_thru: bool) -> Value {
    if pass_thru {
        match item {
            Value::Object(entries) => {
                let entries = entries.entries();
                let mut entries = entries.as_ref().clone();
                entries.push(("SideIndicator".to_owned(), Value::String(indicator.into())));
                Value::object(entries)
            }
            other => Value::object(vec![
                (
                    "__TypeName".to_owned(),
                    Value::String(other.type_name().into()),
                ),
                ("__Text".to_owned(), Value::String(other.to_string().into())),
                ("SideIndicator".to_owned(), Value::String(indicator.into())),
            ]),
        }
    } else {
        Value::object(vec![
            ("InputObject".to_owned(), item.clone()),
            ("SideIndicator".to_owned(), Value::String(indicator.into())),
        ])
    }
}

fn unescape_string_data(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            result.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => result.push('\n'),
            Some('r') => result.push('\r'),
            Some('t') => result.push('\t'),
            Some('\\') => result.push('\\'),
            Some(other) => {
                result.push('\\');
                result.push(other);
            }
            None => result.push('\\'),
        }
    }
    result
}

fn script_block_argument(arguments: &[CommandArgument]) -> Option<&ScriptBlockAst> {
    arguments.iter().find_map(|argument| match argument {
        CommandArgument::Value(Expr {
            kind: ExprKind::ScriptBlock { block, .. },
            ..
        }) => Some(block.as_ref()),
        _ => None,
    })
}

fn extended_string(value: &Value) -> Option<PsString> {
    let Value::Object(object) = value else {
        return None;
    };
    let entries = object.entries();
    if !entries.iter().any(|(key, v)| {
        key == "__TypeName" && matches!(v,Value::String(s) if s.as_ascii()==Some("System.String"))
    }) {
        return None;
    }
    entries.iter().find_map(|(key, v)| {
        if key == "__Text"
            && let Value::String(text) = v
        {
            Some(text.clone())
        } else {
            None
        }
    })
}

fn mark_json_hashtables(value: Value) -> Value {
    match value {
        Value::Object(entries) => {
            let entries = entries.entries();
            let mut entries: Vec<(String, Value)> = entries
                .as_ref()
                .iter()
                .map(|(name, value)| (name.clone(), mark_json_hashtables(value.clone())))
                .collect();
            entries.push((
                "__TypeName".to_owned(),
                Value::String("System.Management.Automation.OrderedHashtable".into()),
            ));
            Value::object(entries)
        }
        Value::Array(items) | Value::StringArray(items) => Value::array(
            items
                .as_ref()
                .iter()
                .map(|item| mark_json_hashtables(item.clone()))
                .collect(),
        ),
        other => other,
    }
}

fn json_parse(text: &str) -> Result<Value, RuntimeError> {
    let mut parser = JsonParser {
        chars: text.chars().collect(),
        at: 0,
    };
    let value = parser.value()?;
    parser.whitespace();
    if parser.at != parser.chars.len() {
        return Err(RuntimeError::NotImplemented {
            feature: "trailing JSON input",
        });
    }
    Ok(value)
}

struct JsonParser {
    chars: Vec<char>,
    at: usize,
}

impl JsonParser {
    fn whitespace(&mut self) {
        while self
            .chars
            .get(self.at)
            .is_some_and(|ch| ch.is_ascii_whitespace())
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn expect(&mut self, expected: char) -> Result<(), RuntimeError> {
        self.whitespace();
        if self.peek() == Some(expected) {
            self.at += 1;
            Ok(())
        } else {
            Err(RuntimeError::NotImplemented {
                feature: "invalid JSON",
            })
        }
    }

    fn value(&mut self) -> Result<Value, RuntimeError> {
        self.whitespace();
        match self.peek() {
            Some('"') => self.string(),
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('t') => self.literal("true", Value::Bool(true)),
            Some('f') => self.literal("false", Value::Bool(false)),
            Some('n') => self.literal("null", Value::Null),
            Some(ch) if ch == '-' || ch.is_ascii_digit() => self.number(),
            _ => Err(RuntimeError::NotImplemented {
                feature: "invalid JSON",
            }),
        }
    }

    fn literal(&mut self, text: &str, value: Value) -> Result<Value, RuntimeError> {
        for expected in text.chars() {
            if self.peek() != Some(expected) {
                return Err(RuntimeError::NotImplemented {
                    feature: "invalid JSON",
                });
            }
            self.at += 1;
        }
        Ok(value)
    }

    fn string(&mut self) -> Result<Value, RuntimeError> {
        self.expect('"')?;
        let mut text = String::new();
        while let Some(ch) = self.peek() {
            self.at += 1;
            match ch {
                '"' => return Ok(Value::String(text.into())),
                '\\' => {
                    let Some(escaped) = self.peek() else {
                        break;
                    };
                    self.at += 1;
                    match escaped {
                        '"' => text.push('"'),
                        '\\' => text.push('\\'),
                        '/' => text.push('/'),
                        'b' => text.push('\u{8}'),
                        'f' => text.push('\u{c}'),
                        'n' => text.push('\n'),
                        'r' => text.push('\r'),
                        't' => text.push('\t'),
                        'u' => {
                            let hex: String = self.chars[self.at..self.at + 4].iter().collect();
                            self.at += 4;
                            if let Ok(code) = u32::from_str_radix(&hex, 16)
                                && let Some(ch) = char::from_u32(code)
                            {
                                text.push(ch);
                            }
                        }
                        _ => {
                            return Err(RuntimeError::NotImplemented {
                                feature: "invalid JSON escape",
                            });
                        }
                    }
                }
                ch => text.push(ch),
            }
        }
        Err(RuntimeError::NotImplemented {
            feature: "invalid JSON",
        })
    }

    fn number(&mut self) -> Result<Value, RuntimeError> {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|ch| ch.is_ascii_digit() || matches!(ch, '-' | '+' | '.' | 'e' | 'E'))
        {
            self.at += 1;
        }
        let text: String = self.chars[start..self.at].iter().collect();
        if let Ok(value) = text.parse::<i64>() {
            Ok(Value::Int64(value))
        } else if let Ok(value) = text.parse::<f64>() {
            Ok(Value::Double(value))
        } else {
            Err(RuntimeError::NotImplemented {
                feature: "invalid JSON number",
            })
        }
    }

    fn array(&mut self) -> Result<Value, RuntimeError> {
        self.expect('[')?;
        let mut items = Vec::new();
        self.whitespace();
        if self.peek() == Some(']') {
            self.at += 1;
            return Ok(Value::array(items));
        }
        loop {
            items.push(self.value()?);
            self.whitespace();
            match self.peek() {
                Some(',') => {
                    self.at += 1;
                }
                Some(']') => {
                    self.at += 1;
                    return Ok(Value::array(items));
                }
                _ => {
                    return Err(RuntimeError::NotImplemented {
                        feature: "invalid JSON",
                    });
                }
            }
        }
    }

    fn object(&mut self) -> Result<Value, RuntimeError> {
        self.expect('{')?;
        let mut entries = Vec::new();
        self.whitespace();
        if self.peek() == Some('}') {
            self.at += 1;
            return Ok(Value::object(entries));
        }
        loop {
            let Value::String(key) = self.string()? else {
                unreachable!()
            };
            self.expect(':')?;
            let value = self.value()?;
            let key = key.to_string_lossy();
            match entries
                .iter_mut()
                .find(|(name, _): &&mut (String, Value)| name.to_lowercase() == key.to_lowercase())
            {
                Some((name, old)) if *name == key => *old = value,
                Some(_) => {
                    return Err(RuntimeError::NotImplemented {
                        feature: "JSON names that differ only in case",
                    });
                }
                None => entries.push((key, value)),
            }
            self.whitespace();
            match self.peek() {
                Some(',') => {
                    self.at += 1;
                }
                Some('}') => {
                    self.at += 1;
                    return Ok(Value::object(entries));
                }
                _ => {
                    return Err(RuntimeError::NotImplemented {
                        feature: "invalid JSON",
                    });
                }
            }
        }
    }
}

/// The filesystem provider's home directory for `~` and `~/path`.
fn expand_home(path: &str) -> String {
    if path == "~"
        && let Ok(home) = std::env::var("HOME")
    {
        return home;
    }
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return format!("{home}/{rest}");
    }
    path.to_owned()
}

/// The New-Item type, which pwsh lets a script abbreviate.
fn item_kind(value: Option<&Value>) -> Result<&'static str, EngineError> {
    let typed = value.map(ToString::to_string).unwrap_or_default();
    let typed = typed.to_ascii_lowercase();
    [
        ("file", "file"),
        ("leaf", "file"),
        ("directory", "directory"),
        ("container", "directory"),
        ("symboliclink", "symboliclink"),
    ]
    .iter()
    .find(|(name, _)| name.starts_with(&typed))
    .map(|(_, kind)| *kind)
    .ok_or_else(|| {
        RuntimeError::NotImplemented {
            feature: "this New-Item type",
        }
        .into()
    })
}

fn expand_glob(pattern: &str) -> Vec<String> {
    let path = Path::new(pattern);
    let Some(file) = path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let directory = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    let mut matches = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&directory) {
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                continue;
            };
            if !ops::wildcard_match(&name, file, false) {
                continue;
            }
            let prefix = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            match prefix {
                Some(prefix) => matches.push(format!("{}/{}", prefix.display(), name)),
                None => matches.push(name),
            }
        }
    }
    matches.sort();
    matches
}

/// Whether PowerShell ships a command of this name on Linux.
fn ships_with_powershell(name: &str) -> bool {
    include_str!("../../../inventory/commands.tsv")
        .lines()
        .filter_map(|line| line.split('\t').nth(1))
        .any(|command| command.eq_ignore_ascii_case(name))
}

/// Year, month, day, hour, minute, second.
type DateFields = (i32, i32, i32, i32, i32, i32);

/// `-Year`, `-Month`, `-Day`, `-Hour`, `-Minute` and `-Second` of Get-Date.
/// Like `AddYears` and `AddMonths`, a new year or month keeps the day inside
/// its month, and a day past the end runs into the next one.
fn replace_date_fields(
    (mut year, mut month, mut day, mut hour, mut minute, mut second): DateFields,
    named: &[(String, Value)],
) -> Result<DateFields, EngineError> {
    let field = |name: &str, low: i32, high: i32| -> Result<Option<i32>, EngineError> {
        let Some(value) = function_drive::option(named, &[name]) else {
            return Ok(None);
        };
        let number = convert_int32(value)?;
        if number < low || number > high {
            return Err(RuntimeError::NotImplemented {
                feature: "a Get-Date field out of range",
            }
            .into());
        }
        Ok(Some(number))
    };
    let length = |year: i32, month: i32| match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if let Some(new) = field("year", 1, 9999)? {
        year = new;
        day = day.min(length(year, month));
    }
    if let Some(new) = field("month", 1, 12)? {
        month = new;
        day = day.min(length(year, month));
    }
    if let Some(new) = field("day", 1, 31)? {
        day = new;
        while day > length(year, month) {
            day -= length(year, month);
            month = month % 12 + 1;
            year += i32::from(month == 1);
        }
    }
    if let Some(new) = field("hour", 0, 23)? {
        hour = new;
    }
    if let Some(new) = field("minute", 0, 59)? {
        minute = new;
    }
    if let Some(new) = field("second", 0, 59)? {
        second = new;
    }
    Ok((year, month, day, hour, minute, second))
}

fn command_not_found(name: &str) -> RuntimeError {
    // Going on past a command rpsh lacks would skip its effect, and a keyword
    // rpsh does not parse reaches here as a command name.
    const KEYWORDS: [&str; 8] = [
        "data",
        "using",
        "configuration",
        "dynamicparam",
        "workflow",
        "define",
        "from",
        "var",
    ];
    if KEYWORDS.iter().any(|k| name.eq_ignore_ascii_case(k)) {
        return RuntimeError::NotImplemented {
            feature: "this keyword",
        };
    }
    if ships_with_powershell(name) {
        return RuntimeError::NotImplemented {
            feature: "a PowerShell command rpsh does not have yet",
        };
    }
    RuntimeError::Script {
        id: "CommandNotFoundException",
        category: format!("ObjectNotFound: ({name}:String) [], CommandNotFoundException"),
        exception_type: "System.Management.Automation.CommandNotFoundException",
        message: format!(
            "The term '{name}' is not recognized as a name of a cmdlet, function, script file, or executable program.\nCheck the spelling of the name, or if a path was included, verify that the path is correct and try again."
        ),
    }
}

/// Splits `+name`, which appends, from the variable a common parameter names.
fn capture_name(name: Option<String>) -> Option<(bool, String)> {
    name.map(|name| match name.strip_prefix('+') {
        Some(rest) => (true, rest.to_owned()),
        None => (false, name),
    })
}

/// `.GetType()` reports a hidden type name when an object carries one.
/// The declared type Get-Member shows in a note property's Definition.
fn member_definition_type(value: &Value) -> String {
    match value.base_value() {
        Value::Null | Value::AutomationNull => "object".to_owned(),
        Value::Bool(_) => "bool".to_owned(),
        Value::Char(_) => "char".to_owned(),
        Value::Int32(_) => "int".to_owned(),
        Value::Int64(_) => "long".to_owned(),
        Value::UInt32(_) => "uint".to_owned(),
        Value::UInt64(_) => "ulong".to_owned(),
        Value::Int16(_) => "short".to_owned(),
        Value::UInt16(_) => "ushort".to_owned(),
        Value::Byte(_) => "byte".to_owned(),
        Value::SByte(_) => "sbyte".to_owned(),
        Value::Double(_) => "double".to_owned(),
        Value::Decimal(_) => "decimal".to_owned(),
        Value::String(_) => "string".to_owned(),
        Value::Array(_) | Value::StringArray(_) => "Object[]".to_owned(),
        Value::Object(_) => get_type(value).to_string(),
        other => other.type_name().to_owned(),
    }
}

/// The literal Get-Member prints after `=` in a note property's Definition.
fn member_definition_value(value: &Value) -> String {
    match value.base_value() {
        Value::Null | Value::AutomationNull => "null".to_owned(),
        Value::Array(_) | Value::StringArray(_) | Value::ArrayList(_) | Value::ObjectList(_) => {
            value.type_name().to_owned()
        }
        _ => value.to_string(),
    }
}

fn get_type(value: &Value) -> Value {
    if let Value::Object(entries) = value
        && let Some((_, Value::String(name))) = entries
            .entries()
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("__TypeName"))
    {
        return Value::Type(name.clone());
    }
    Value::Type(value.type_name().to_owned().into())
}

/// An enum value that knows its type's names.
fn is_named_enum(value: &Value) -> bool {
    matches!(value.base_value(), Value::Object(entries) if entries.entries().iter().any(|(key, _)| key == "__EnumNames"))
}

fn is_numeric_value(value: &Value) -> bool {
    let value = value.base_value();
    // Enum columns align right like the numbers behind them.
    if is_named_enum(value) {
        return true;
    }
    matches!(
        value,
        Value::Int32(_)
            | Value::Int64(_)
            | Value::UInt32(_)
            | Value::UInt64(_)
            | Value::Int16(_)
            | Value::UInt16(_)
            | Value::Byte(_)
            | Value::SByte(_)
            | Value::Double(_)
            | Value::Decimal(_)
    )
}

fn visible_entries(entries: &[(String, Value)]) -> Vec<(&String, &Value)> {
    entries
        .iter()
        .filter(|(key, _)| !is_hidden(key))
        .map(|(key, value)| (key, value))
        .collect()
}

fn object_class(entries: &[(String, Value)]) -> Option<String> {
    entries.iter().find_map(|(key, value)| {
        if key == "__Class" {
            match value {
                Value::String(text) => Some(text.to_string_lossy()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn hidden_type(value: &Value) -> Option<String> {
    if matches!(value, Value::Module(_)) {
        return Some(rpsh_runtime::ScriptModule::TYPE.into());
    }
    let Value::Object(entries) = value else {
        return None;
    };
    let entries = entries.entries();
    entries.iter().find_map(|(key, value)| {
        if key == "__TypeName" {
            match value {
                Value::String(text) => Some(text.to_string_lossy()),
                _ => None,
            }
        } else {
            None
        }
    })
}

/// The text `Out-String` returns for one pipeline, following the host's
/// default table and list views for the shapes the conformance cases use.
fn mark_format(
    input: &[Value],
    kind: &str,
    properties: Option<Value>,
    hide_headers: bool,
    auto_size: bool,
) -> Vec<Value> {
    // The output of one format cmdlet is one view, apart from the next one's.
    static SESSIONS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let session = SESSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    input
        .iter()
        // A module object is formatted through its properties.
        .map(|item| match item {
            Value::Module(_) if properties.is_some() => item.base_value(),
            other => other,
        })
        .map(|item| match item {
            Value::Object(entries) => {
                let entries = entries.entries();
                let mut entries = entries.as_ref().clone();
                events::freeze_job(&mut entries);
                if ps_variable::is_instance(item) {
                    for (key, slot) in &mut entries {
                        if matches!(key.as_str(), "Value" | "Attributes") {
                            let value = member(item, key).unwrap_or(Value::Null);
                            *slot = Value::String(ps_variable::field_text(&value).into());
                        }
                    }
                }
                entries.push(("__Format".to_owned(), Value::String(kind.into())));
                entries.retain(|(key, _)| key != VIEW_SESSION);
                entries.push((VIEW_SESSION.to_owned(), Value::Int64(session)));
                if properties.is_some()
                    && (script_module::is_module(item) || events::view_type(item).is_some())
                {
                    // The selected properties replace the module's own text.
                    entries.retain(|(key, _)| key != "__Text");
                }
                if let Some(properties) = &properties {
                    entries.push(("__TableProperty".to_owned(), properties.clone()));
                }
                if auto_size {
                    entries.push(("__AutoSize".to_owned(), Value::Bool(true)));
                }
                if hide_headers {
                    entries.push(("__HideHeaders".to_owned(), Value::Bool(true)));
                }
                Value::object(entries)
            }
            other => other.clone(),
        })
        .collect()
}

fn expand_property_value(input: &[Value], property: Option<Value>) -> Option<Value> {
    let property = property?;
    let names = flatten_value(property.clone());
    if !names
        .iter()
        .any(|name| name.to_string().contains(['*', '?']))
    {
        return Some(property);
    }
    let Some(Value::Object(entries)) = input.first() else {
        return Some(property);
    };
    let entries = entries.entries();
    let visible = visible_entries(&entries);
    let mut expanded = Vec::new();
    for name in names {
        let text = name.to_string();
        if text.contains(['*', '?']) {
            for (candidate, _) in &visible {
                if ops::wildcard_match(candidate, &text, false) {
                    expanded.push(Value::String((*candidate).clone().into()));
                }
            }
        } else {
            expanded.push(name);
        }
    }
    if expanded.is_empty() {
        Some(property)
    } else {
        Some(Value::array(expanded))
    }
}

/// The `Expression` of a calculated property.
enum Expression {
    Block(rpsh_runtime::ScriptBlock),
    Property(String),
}

fn calculated_property(value: &Value) -> Option<(String, Expression)> {
    let Value::Object(entries) = value else {
        return None;
    };
    let entries = entries.entries();
    let field = |names: &[&str]| {
        entries
            .iter()
            .find(|(key, _)| names.iter().any(|name| key.eq_ignore_ascii_case(name)))
            .map(|(_, value)| value)
    };
    let name = field(&["Name", "n", "Label", "l"])?.to_string();
    let expression = match field(&["Expression", "e"])? {
        Value::ScriptBlock(block) => Expression::Block(block.clone()),
        Value::String(property) => Expression::Property(property.to_string_lossy()),
        _ => return None,
    };
    Some((name, expression))
}

fn calculated_property_value(
    engine: &mut Engine,
    block: &rpsh_runtime::ScriptBlock,
    item: &Value,
) -> Result<Value, EngineError> {
    let ast = block.syntax().map_err(|_| RuntimeError::NotImplemented {
        feature: "Select-Object calculated property source",
    })?;
    let body = invocation::single_clause(ast, "Select-Object")?;
    engine.error_propagates += 1;
    let outputs = engine.foreach_blocks(None, Some(body), None, Some(std::slice::from_ref(item)));
    engine.error_propagates -= 1;
    let outputs = outputs?;
    Ok(match outputs.len() {
        0 => Value::Null,
        1 => outputs.into_iter().next().unwrap(),
        _ => Value::array(outputs),
    })
}

impl Engine {
    /// Replaces each object by its columns when a format cmdlet is given a
    /// calculated property. Plain names are returned as they were.
    fn calculated_columns(
        &mut self,
        input: &[Value],
        property: Option<Value>,
    ) -> Result<(Vec<Value>, Option<Value>), EngineError> {
        let specs = property.clone().map(flatten_value).unwrap_or_default();
        if !specs
            .iter()
            .any(|spec| matches!(spec, Value::Object(_) | Value::ScriptBlock(_)))
        {
            return Ok((input.to_vec(), property));
        }
        let refuse = || -> EngineError {
            RuntimeError::NotImplemented {
                feature: "this calculated format property",
            }
            .into()
        };
        let mut columns: Vec<(String, Expression)> = Vec::with_capacity(specs.len());
        for spec in &specs {
            let column = match spec {
                Value::String(name) => {
                    let name = name.to_string_lossy();
                    (name.clone(), Expression::Property(name))
                }
                Value::Object(entries) => {
                    // Width, alignment and format strings are not applied.
                    let only_name_and_expression = entries.entries().iter().all(|(key, _)| {
                        key.starts_with("__")
                            || ["name", "n", "label", "l", "expression", "e"]
                                .iter()
                                .any(|known| key.eq_ignore_ascii_case(known))
                    });
                    if !only_name_and_expression {
                        return Err(refuse());
                    }
                    calculated_property(spec).ok_or_else(refuse)?
                }
                _ => return Err(refuse()),
            };
            if columns
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(&column.0))
            {
                return Err(refuse());
            }
            columns.push(column);
        }
        let mut rows = Vec::with_capacity(input.len());
        for item in input {
            let mut entries = Vec::with_capacity(columns.len());
            for (name, expression) in &columns {
                let value = match expression {
                    Expression::Block(block) => calculated_property_value(self, block, item)?,
                    Expression::Property(property) => member(item, property).unwrap_or(Value::Null),
                };
                entries.push((name.clone(), value));
            }
            rows.push(Value::object(entries));
        }
        let names = columns
            .into_iter()
            .map(|(name, _)| Value::String(name.into()))
            .collect();
        Ok((rows, Some(Value::array(names))))
    }
}

/// An object made by `[pscustomobject]` or `Select-Object`, with no .NET type.
fn is_custom_object(value: &Value) -> bool {
    matches!(value, Value::Object(_))
        && hidden_type(value)
            .is_none_or(|name| name == "System.Management.Automation.PSCustomObject")
}

/// Variables pwsh always has; one missing here is not reported as missing.
const AUTOMATIC_VARIABLES: &[&str] = &[
    "$",
    "?",
    "^",
    "args",
    "ConsoleFileName",
    "EnabledExperimentalFeatures",
    "ErrorView",
    "ExecutionContext",
    "false",
    "FormatEnumerationLimit",
    "HOME",
    "Host",
    "input",
    "IsCoreCLR",
    "IsLinux",
    "IsMacOS",
    "IsWindows",
    "MaximumHistoryCount",
    "MyInvocation",
    "NestedPromptLevel",
    "null",
    "OutputEncoding",
    "PID",
    "PSCulture",
    "PSDefaultParameterValues",
    "PSEdition",
    "PSEmailServer",
    "PSHOME",
    "PSModuleAutoLoadingPreference",
    "PSNativeCommandArgumentPassing",
    "PSSessionApplicationName",
    "PSSessionConfigurationName",
    "PSSessionOption",
    "PSStyle",
    "PSUICulture",
    "PSVersionTable",
    "PWD",
    "ShellId",
    "StackTrace",
    "true",
];

/// The switches of `Format-Table` and `Format-List`, which take no value.
fn format_switches(name: &str) -> ArgumentBinding {
    match name.to_ascii_lowercase().as_str() {
        "autosize" | "hidetableheaders" | "wrap" | "force" | "repeatheader" => {
            ArgumentBinding::Switch
        }
        _ => ArgumentBinding::Named,
    }
}

fn format_table_properties(value: &Value) -> Vec<String> {
    let Value::Object(entries) = value else {
        return Vec::new();
    };
    let entries = entries.entries();
    let Some((_, property)) = entries.iter().find(|(key, _)| key == "__TableProperty") else {
        return Vec::new();
    };
    match property {
        Value::Array(values) | Value::StringArray(values) => {
            values.iter().map(ToString::to_string).collect()
        }
        other => vec![other.to_string()],
    }
}

fn format_marker(value: &Value) -> Option<String> {
    let Value::Object(entries) = value else {
        return None;
    };
    let entries = entries.entries();
    entries.iter().find_map(|(key, value)| {
        if key == "__Format" {
            match value {
                Value::String(text) => Some(text.to_string_lossy()),
                _ => None,
            }
        } else {
            None
        }
    })
}

fn is_command_info(value: &Value) -> bool {
    matches!(
        hidden_type(value).as_deref(),
        Some(
            aliases::TYPE_NAME
                | native::APPLICATION_TYPE
                | invocation::EXTERNAL_SCRIPT
                | functions::FILTER
                | functions::FUNCTION
                | functions::CMDLET
        )
    )
}

fn uses_command_table(first: &Value) -> bool {
    (is_command_info(first)
        || script_module::is_module(first)
        || events::view_type(first).is_some())
        && format_marker(first).as_deref() != Some("List")
        && format_table_properties(first).is_empty()
}

fn format_command_table(first: &Value, input: &[Value], width: usize) -> String {
    if script_module::is_module(first) {
        return script_module::table(input, width);
    }
    if events::view_type(first).is_some() {
        return events::format_view(input, width);
    }
    let flag = |name| matches!(first, Value::Object(entries) if entries.entries().iter().any(|(key, value)| key == name && ops::is_true(value)));
    let items: Vec<_> = input
        .iter()
        .filter(|value| !value.is_null_like())
        .map(|value| {
            let Value::Object(entries) = value else {
                return CommandTableItem::Text(value.to_string());
            };
            let entries = entries.entries();
            let property = |name: &str| {
                entries
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.to_string())
                    .unwrap_or_default()
            };
            let kind = property("CommandType");
            let name = if kind == "Alias" {
                property("DisplayName")
            } else {
                property("Name")
            };
            CommandTableItem::Command([kind, name, property("Version"), property("Source")])
        })
        .collect();
    command_table(&items, width, flag("__AutoSize"), flag("__HideHeaders"))
}

fn out_file_binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "append" | "force" | "noclobber" | "nooverwrite" | "nonewline" | "whatif" | "confirm"
        | "verbose" | "debug" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn out_file_encoding(value: &Value) -> Result<Encoding, RuntimeError> {
    if let Some(encoding) = Encoding::from_value(value) {
        return Ok(encoding);
    }
    if let Value::String(text) = value {
        let lower = text.to_string_lossy().to_ascii_lowercase();
        let encoding = match lower.as_str() {
            "utf8" | "utf8nobom" | "default" | "oem" => Some(encoding::UTF8),
            "utf8bom" => Some(Encoding::new_utf8(true)),
            "ascii" => Encoding::property("ascii"),
            "unicode" => Encoding::property("unicode"),
            "bigendianunicode" => Encoding::property("bigendianunicode"),
            "utf32" => Encoding::property("utf32"),
            _ => Encoding::by_name(value),
        };
        return encoding.ok_or(RuntimeError::NotImplemented {
            feature: "Out-File cannot convert this encoding",
        });
    }
    Encoding::by_name(value).ok_or(RuntimeError::NotImplemented {
        feature: "Out-File cannot convert this encoding",
    })
}

fn out_file_error(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},Microsoft.PowerShell.Commands.OutFileCommand"),
        category,
        exception,
        message,
        target,
    )))
}

fn format_out_string(input: &[Value], width: usize) -> String {
    let mut first = 0;
    let mut text = String::new();
    for (index, value) in input.iter().enumerate() {
        if let Some(prefix) = native::error_prefix(value) {
            text.push_str(&format_value_group(&input[first..index], width));
            text.push_str(prefix);
            text.push_str(&value.to_string());
            text.push('\n');
            first = index + 1;
        }
    }
    if first == 0 {
        return format_value_group(input, width);
    }
    text.push_str(&format_value_group(&input[first..], width));
    text
}

/// One object of a list view: its `name : value` lines and a blank one.
fn list_entry(entries: &[(String, Value)], selected: &[String], text: &mut String) {
    let visible = visible_entries(entries);
    let rows: Vec<(String, String)> = if selected.is_empty() {
        visible
            .iter()
            .map(|(name, value)| ((*name).clone(), dictionary_view::display_text(value)))
            .collect()
    } else {
        selected
            .iter()
            .map(|name| {
                let value = visible
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map_or_else(String::new, |(_, value)| {
                        dictionary_view::display_text(value)
                    });
                (name.clone(), value)
            })
            .collect()
    };
    let width = rows
        .iter()
        .map(|(name, _)| name.chars().count())
        .max()
        .unwrap_or(0);
    for (name, value) in &rows {
        text.push_str(&format!("{name:<width$} : {value}\n"));
    }
    text.push('\n');
}

/// The pipeline, or else the one object given to `-InputObject`.
fn format_input(input: &[Value], named: &[(String, Value)]) -> Result<Vec<Value>, EngineError> {
    match function_drive::option(named, &["inputobject"]) {
        Some(value) if input.is_empty() => {
            if value.sequence().is_some() {
                return Err(RuntimeError::NotImplemented {
                    feature: "formatting a collection given to -InputObject",
                }
                .into());
            }
            Ok(vec![value.clone()])
        }
        _ => Ok(input.to_vec()),
    }
}

const VIEW_SESSION: &str = "__ViewSession";

fn view_session(value: &Value) -> Option<i64> {
    let Value::Object(entries) = value else {
        return None;
    };
    entries
        .entries()
        .iter()
        .find_map(|(key, value)| match value {
            Value::Int64(session) if key == VIEW_SESSION => Some(*session),
            _ => None,
        })
}

fn format_value_group(input: &[Value], width: usize) -> String {
    let Some(first) = input.first() else {
        return String::new();
    };
    let session = view_session(first);
    if let Some(end) = input
        .iter()
        .position(|value| view_session(value) != session)
    {
        let mut text = format_value_group(&input[..end], width);
        text.push_str(&format_value_group(&input[end..], width));
        return text;
    }
    if let Some(text) = select_string::group(input) {
        return text;
    }
    if let Some(text) = help::format::group(input, width) {
        return text;
    }
    if let Some(text) = format_views::group(input, width) {
        return text;
    }
    if let Some(text) = ps_variable::table(input, width) {
        return text;
    }
    if let Some(text) = dictionary_view::view(input, width) {
        return text;
    }
    if let Some(text) = group_info::table(input, width) {
        return text;
    }
    if let Some(text) = history::table(input, width) {
        return text;
    }
    if uses_command_table(first) {
        return format_command_table(first, input, width);
    }
    if record_prefix(first).is_some() {
        return input.iter().map(|value| format!("{value}\n")).collect();
    }
    let Value::Object(entries) = first else {
        let mut text = String::new();
        for value in input {
            text.push_str(&value.to_string());
            text.push('\n');
        }
        return text;
    };
    let entries = entries.entries();
    let force_list = format_marker(first).as_deref() == Some("List");
    let force_table = format_marker(first).as_deref() == Some("Table");
    let visible = visible_entries(&entries);
    if !force_table && (force_list || visible.len() > 4) {
        let selected = format_table_properties(first);
        let selected: &[String] = if force_list { &selected } else { &[] };
        let mut text = String::from("\n");
        for item in input {
            match item {
                Value::Object(entries) => list_entry(&entries.entries(), selected, &mut text),
                other => text.push_str(&format!("{other}\n")),
            }
        }
        return text;
    }
    let selected = format_table_properties(first);
    let columns: Vec<String> = if force_table && !selected.is_empty() {
        selected
    } else {
        visible.iter().map(|(name, _)| (*name).clone()).collect()
    };
    // `Err` is text written among the rows.
    let rows: Vec<Result<Vec<String>, String>> = input
        .iter()
        .map(|item| {
            let Value::Object(entries) = item else {
                return Err(item.to_string());
            };
            let entries = entries.entries();
            Ok(columns
                .iter()
                .map(|column| {
                    entries
                        .iter()
                        .find(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(column))
                        .map_or_else(String::new, |(_, value)| {
                            dictionary_view::display_text(value)
                        })
                })
                .collect())
        })
        .collect();
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            rows.iter()
                .filter_map(|row| row.as_ref().ok())
                .map(|row| row[index].chars().count())
                .chain(std::iter::once(column.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let mut layout: Vec<(usize, usize, bool)> = Vec::new();
    let mut used = 0;
    for (index, natural) in widths.iter().enumerate() {
        let separator = usize::from(!layout.is_empty());
        let remaining = width.saturating_sub(used + separator);
        if *natural <= remaining {
            layout.push((index, *natural, false));
            used += separator + *natural;
        } else {
            if remaining >= 2 {
                layout.push((index, remaining, true));
            }
            break;
        }
    }
    let truncated = |text: &str, slot: usize| -> String {
        if text.chars().count() <= slot {
            text.to_owned()
        } else {
            let mut text: String = text.chars().take(slot.saturating_sub(1)).collect();
            text.push('…');
            text
        }
    };
    let hide_headers = matches!(
        first,
        Value::Object(entries)
            if entries.entries().iter().any(|(key, value)| key == "__HideHeaders" && ops::is_true(value))
    );
    let mut text = String::from("\n");
    if !hide_headers {
        // The headers of policy enum columns sit on the right, like their values.
        let head = |index: usize, text: String, slot: usize| {
            let right = matches!(input.first(), Some(Value::Object(entries)) if entries.entries().iter().any(
                |(key, value)| key.eq_ignore_ascii_case(&columns[index]) && is_named_enum(value)
            ));
            if right {
                format!("{text:>slot$}")
            } else {
                format!("{text:<slot$}")
            }
        };
        text.push_str(
            layout
                .iter()
                .map(|&(index, slot, cut)| {
                    let cell = if cut {
                        truncated(&columns[index], slot)
                    } else {
                        columns[index].clone()
                    };
                    head(index, cell, slot)
                })
                .collect::<Vec<_>>()
                .join(" ")
                .trim_end(),
        );
        text.push('\n');
        text.push_str(
            layout
                .iter()
                .map(|&(index, slot, _)| {
                    let length = columns[index].chars().count().min(slot);
                    head(index, "-".repeat(length), slot)
                })
                .collect::<Vec<_>>()
                .join(" ")
                .trim_end(),
        );
        text.push('\n');
    }
    for (row, fields) in rows.iter().enumerate() {
        let fields = match fields {
            Ok(fields) => fields,
            Err(line) => {
                text.push_str(line);
                text.push('\n');
                continue;
            }
        };
        let cells: Vec<String> = layout
            .iter()
            .enumerate()
            .map(|(position, &(index, slot, cut))| {
                let mut cell = dictionary_view::one_line(&fields[index]);
                if cut {
                    cell = truncated(&cell, slot);
                }
                let aligns_right = input
                    .get(row)
                    .and_then(|item| match item {
                        Value::Object(entries) => {
                            let entries = entries.entries();
                            entries
                                .iter()
                                .find(|(key, _)| {
                                    !is_hidden(key) && key.eq_ignore_ascii_case(&columns[index])
                                })
                                .map(|(_, value)| is_numeric_value(value))
                        }
                        _ => None,
                    })
                    .unwrap_or(false);
                if aligns_right {
                    format!("{cell:>slot$}")
                } else if position + 1 == layout.len() {
                    // Never padded, though its separator stays when empty.
                    cell
                } else {
                    format!("{cell:<slot$}")
                }
            })
            .collect();
        text.push_str(&cells.join(" "));
        text.push('\n');
    }
    text.push('\n');
    text
}

/// .NET's `Hashtable` walks integer keys by descending bucket. For small
/// tables it uses the next prime at least twice the entry count.
fn order_hashtable(mut entries: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let capacity = next_prime((entries.len() * 2).max(3));
    entries.sort_by_key(|(key, _)| {
        let value = key.parse::<i64>().unwrap_or(0) as u64 & 0x7fff_ffff;
        std::cmp::Reverse(value % capacity as u64)
    });
    entries
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn format_datetime_long(fields: [i32; 6]) -> String {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let [year, month, day, hour, minute, second] = fields;
    let (hour12, ampm) = if hour == 0 {
        (12, "AM")
    } else if hour < 12 {
        (hour, "AM")
    } else if hour == 12 {
        (12, "PM")
    } else {
        (hour - 12, "PM")
    };
    let weekday = (weekday(year, month, day).rem_euclid(7)) as usize;
    format!(
        "{}, {} {}, {} {hour12}:{minute:02}:{second:02}\u{202F}{ampm}",
        WEEKDAYS[weekday],
        MONTHS[(month as usize).clamp(1, 12) - 1],
        day,
        year
    )
}

fn weekday(year: i32, month: i32, day: i32) -> i32 {
    // Sakamoto's algorithm; 0 = Sunday.
    const OFFSETS: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let mut year = year;
    if month < 3 {
        year -= 1;
    }
    (year + year / 4 - year / 100 + year / 400 + OFFSETS[(month as usize).clamp(1, 12) - 1] + day)
        % 7
}

fn next_prime(mut value: usize) -> usize {
    loop {
        if (2..value).all(|factor| !value.is_multiple_of(factor)) {
            return value;
        }
        value += 1;
    }
}

fn format_host_stream(objects: &[Value]) -> String {
    Stage::Format.enter();
    let Some(first) = objects.first() else {
        return String::new();
    };
    if let Some(text) = help::format::group(objects, 79) {
        return text;
    }
    if let Some(text) = format_views::group(objects, 79) {
        return text;
    }
    // ConsoleHost reserves the last column of the reference 80-column
    // buffer when emitting newlines.
    if let Some(text) = ps_variable::table(objects, 79) {
        return text;
    }
    if let Some(text) = dictionary_view::view(objects, 79) {
        return text;
    }
    if let Some(text) = group_info::table(objects, 79) {
        return text;
    }
    if let Some(text) = history::table(objects, 79) {
        return text;
    }
    if uses_command_table(first) {
        return format_command_table(first, objects, 79);
    }
    if format_marker(first).is_some() {
        return format_out_string(objects, 79);
    }
    if datetime_fields(first).is_some() {
        let mut text = String::from("\n");
        for object in objects {
            match datetime_fields(object) {
                Some(fields) => text.push_str(&format_datetime_long(fields)),
                None => text.push_str(&object.to_string()),
            }
            text.push('\n');
        }
        text.push('\n');
        return text;
    }
    let columns: Vec<String> = match first {
        Value::Object(entries) => {
            let entries = entries.entries();
            let visible = visible_entries(&entries);
            if visible.len() > 4 {
                let width = visible
                    .iter()
                    .map(|(name, _)| name.chars().count())
                    .max()
                    .unwrap_or(0);
                let mut text = String::from("\n");
                for object in objects {
                    let Value::Object(entries) = object else {
                        text.push_str(&format!("{object}\n"));
                        continue;
                    };
                    let entries = entries.entries();
                    for (name, value) in visible_entries(&entries) {
                        let value = dictionary_view::display_text(value);
                        text.push_str(&format!("{:<width$} : {}", name, value, width = width));
                        text.push('\n');
                    }
                    text.push('\n');
                }
                return text;
            }
            visible.iter().map(|(name, _)| (*name).clone()).collect()
        }
        _ => return String::new(),
    };
    // `Err` is text written among the rows.
    let mut rows: Vec<Result<Vec<(String, bool)>, String>> = Vec::new();
    for object in objects {
        let Value::Object(entries) = object else {
            rows.push(Err(object.to_string()));
            continue;
        };
        let entries = entries.entries();
        // Columns are measured before the text is cut to a line.
        let field = |value: &Value| {
            (
                dictionary_view::display_text(value),
                is_numeric_value(value),
            )
        };
        // A dictionary is enumerated here: each entry has a Name and a Value.
        if dictionary_view::is_dictionary(object) {
            for (key, value) in visible_entries(&entries) {
                rows.push(Ok(columns
                    .iter()
                    .map(|column| {
                        if column.eq_ignore_ascii_case("Name") {
                            ((*key).clone(), false)
                        } else if column.eq_ignore_ascii_case("Value") {
                            field(value)
                        } else {
                            (String::new(), false)
                        }
                    })
                    .collect()));
            }
            continue;
        }
        rows.push(Ok(columns
            .iter()
            .map(|column| {
                entries
                    .iter()
                    .find(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(column))
                    .map_or((String::new(), false), |(_, value)| field(value))
            })
            .collect()));
    }
    let widths: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            rows.iter()
                .filter_map(|row| row.as_ref().ok())
                .map(|row| row[index].0.chars().count())
                .chain(std::iter::once(column.chars().count()))
                .max()
                .unwrap_or(0)
        })
        .collect();
    // A column of numbers, as the first row decides, pads its empty cells too.
    let numbers: Vec<bool> = rows.iter().find_map(|row| row.as_ref().ok()).map_or_else(
        || vec![false; columns.len()],
        |row| row.iter().map(|(_, numeric)| *numeric).collect(),
    );
    // The headers of policy enum columns sit on the right, like their values.
    let head = |column: &String, header: String, width: usize| {
        let right = matches!(first, Value::Object(entries) if entries.entries().iter().any(
            |(key, value)| key.eq_ignore_ascii_case(column) && is_named_enum(value)
        ));
        if right {
            format!("{header:>width$}")
        } else {
            format!("{header:<width$}")
        }
    };
    let mut text = String::from("\n");
    // The last column is never padded.
    let line = |cells: Vec<String>| format!("{}\n", cells.join(" ").trim_end());
    text.push_str(&line(
        columns
            .iter()
            .zip(&widths)
            .map(|(column, width)| head(column, column.clone(), *width))
            .collect(),
    ));
    text.push_str(&line(
        columns
            .iter()
            .zip(&widths)
            .map(|(column, width)| head(column, "-".repeat(column.chars().count()), *width))
            .collect(),
    ));
    for row in &rows {
        let row = match row {
            Ok(row) => row,
            Err(line) => {
                text.push_str(line);
                text.push('\n');
                continue;
            }
        };
        let cells: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(index, (value, numeric))| {
                let value = dictionary_view::one_line(value);
                if *numeric || (value.is_empty() && numbers[index]) {
                    format!("{:>width$}", value, width = widths[index])
                } else if index + 1 == columns.len() {
                    // The last column is never padded.
                    value
                } else {
                    format!("{:<width$}", value, width = widths[index])
                }
            })
            .collect();
        text.push_str(&cells.join(" "));
        text.push('\n');
    }
    text.push('\n');
    text
}

/// The operator a `Where-Object` switch such as `-Match` names.
fn where_operator(name: &str) -> Option<BinaryOp> {
    let lower = name.to_ascii_lowercase();
    // `-IEQ` is another spelling of `-EQ`.
    let name = match lower.strip_prefix('i') {
        Some(rest) if !matches!(rest, "n" | "s" | "snot") => rest,
        _ => &lower,
    };
    Some(match name {
        "eq" => BinaryOp::Eq,
        "ne" => BinaryOp::Ne,
        "gt" => BinaryOp::Gt,
        "ge" => BinaryOp::Ge,
        "lt" => BinaryOp::Lt,
        "le" => BinaryOp::Le,
        "ceq" => BinaryOp::CEq,
        "cne" => BinaryOp::CNe,
        "cgt" => BinaryOp::CGt,
        "cge" => BinaryOp::CGe,
        "clt" => BinaryOp::CLt,
        "cle" => BinaryOp::CLe,
        "like" => BinaryOp::Like,
        "notlike" => BinaryOp::NotLike,
        "clike" => BinaryOp::CLike,
        "cnotlike" => BinaryOp::CNotLike,
        "match" => BinaryOp::Match,
        "notmatch" => BinaryOp::NotMatch,
        "cmatch" => BinaryOp::CMatch,
        "cnotmatch" => BinaryOp::CNotMatch,
        "contains" => BinaryOp::Contains,
        "notcontains" => BinaryOp::NotContains,
        "ccontains" => BinaryOp::CContains,
        "cnotcontains" => BinaryOp::CNotContains,
        "in" => BinaryOp::In,
        "notin" => BinaryOp::NotIn,
        "cin" => BinaryOp::CIn,
        "cnotin" => BinaryOp::CNotIn,
        "is" => BinaryOp::Is,
        "isnot" => BinaryOp::IsNot,
        _ => return None,
    })
}

fn copy_directory(source: &str, destination: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = std::path::Path::new(destination).join(entry.file_name());
        if path.is_dir() {
            copy_directory(&path.to_string_lossy(), &target.to_string_lossy())?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

fn unix_mode_string(path: &std::path::Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return String::new();
        };
        let kind = if metadata.file_type().is_symlink() {
            'l'
        } else if metadata.is_dir() {
            'd'
        } else {
            '-'
        };
        let mode = metadata.permissions().mode();
        let mut text = String::new();
        text.push(kind);
        for shift in [6, 3, 0] {
            let bits = (mode >> shift) & 0o7;
            text.push(if bits & 0o4 != 0 { 'r' } else { '-' });
            text.push(if bits & 0o2 != 0 { 'w' } else { '-' });
            text.push(if bits & 0o1 != 0 { 'x' } else { '-' });
        }
        text
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        String::new()
    }
}

fn item_value(text: &str) -> Value {
    let full = fs_paths::full_path(text);
    let target = std::path::Path::new(&full);
    let leaf = target
        .file_name()
        .map_or_else(|| full.clone(), |name| name.to_string_lossy().into_owned());
    let mut entries = vec![
        (
            "__TypeName".to_owned(),
            Value::String(
                if target.is_dir() {
                    "System.IO.DirectoryInfo"
                } else {
                    "System.IO.FileInfo"
                }
                .into(),
            ),
        ),
        ("FullName".to_owned(), Value::String(full.as_str().into())),
        ("PSIsContainer".to_owned(), Value::Bool(target.is_dir())),
        (
            "Mode".to_owned(),
            Value::String(if target.is_dir() { "d----" } else { "-----" }.into()),
        ),
        (
            "UnixMode".to_owned(),
            Value::String(unix_mode_string(target).into()),
        ),
        (
            "Attributes".to_owned(),
            Value::String(
                if target
                    .metadata()
                    .map(|meta| meta.permissions().readonly())
                    .unwrap_or(false)
                {
                    "ReadOnly"
                } else if target.is_dir() {
                    "Directory"
                } else {
                    "Normal"
                }
                .into(),
            ),
        ),
        (
            "IsReadOnly".to_owned(),
            Value::Bool(
                target
                    .metadata()
                    .map(|meta| meta.permissions().readonly())
                    .unwrap_or(false),
            ),
        ),
        ("Name".to_owned(), Value::String(leaf.as_str().into())),
    ];
    if let Ok(metadata) = std::fs::symlink_metadata(target)
        && metadata.file_type().is_symlink()
    {
        entries.push(("LinkType".to_owned(), Value::String("SymbolicLink".into())));
        entries.push((
            "Target".to_owned(),
            Value::String(
                std::fs::read_link(target)
                    .map_or_else(
                        |_| String::new(),
                        |path| path.to_string_lossy().into_owned(),
                    )
                    .into(),
            ),
        ));
    }
    if target.is_file() {
        entries.push((
            "Length".to_owned(),
            Value::Int64(target.metadata().map_or(0, |meta| meta.len()) as i64),
        ));
        let (base, extension) = fs_item::split_name(&leaf);
        entries.push(("BaseName".to_owned(), Value::String(base.into())));
        entries.push(("Extension".to_owned(), Value::String(extension.into())));
    }
    Value::object(entries)
}

/// Lists a directory in pwsh's order: directories first, then files, each by
/// name. With `-Include` or `-Exclude` (`filtered`) a directory's contents
/// come right after it; otherwise after the whole of its parent's listing.
fn collect_children(
    path: &str,
    recurse: bool,
    force: bool,
    filtered: bool,
    prefix: &str,
    entries: &mut Vec<(String, bool, u64, String)>,
) {
    let Ok(read) = std::fs::read_dir(path) else {
        return;
    };
    let mut children = Vec::new();
    for entry in read.flatten() {
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
        let length = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
        if let Some(name) = entry.file_name().to_str()
            && (force || !name.starts_with('.'))
        {
            children.push((name.to_owned(), is_dir, length, entry.path()));
        }
    }
    children.sort_by_key(|(name, is_dir, _, _)| (!*is_dir, name.to_lowercase()));
    let mut deferred = Vec::new();
    for (name, is_dir, length, child) in children {
        let relative = format!("{prefix}{name}");
        let child = child.to_string_lossy().into_owned();
        let full = fs_paths::full_path(&child);
        entries.push((relative.clone(), is_dir, length, full));
        if recurse && is_dir {
            if filtered {
                let prefix = format!("{relative}/");
                collect_children(&child, recurse, force, filtered, &prefix, entries);
            } else {
                deferred.push((child, format!("{relative}/")));
            }
        }
    }
    for (child, prefix) in deferred {
        collect_children(&child, recurse, force, filtered, &prefix, entries);
    }
}

const BUILTIN_COMMANDS: &[&str] = &[
    #[cfg(unix)]
    "Switch-Process",
    "Add-Content",
    "Clear-Item",
    "ConvertFrom-Json",
    "ConvertFrom-StringData",
    "New-Object",
    "New-TimeSpan",
    "ConvertTo-Html",
    "ConvertTo-Json",
    "Copy-Item",
    "Import-LocalizedData",
    "Export-ModuleMember",
    "New-Module",
    "New-ModuleManifest",
    "New-Event",
    "Get-Event",
    "Remove-Event",
    "Wait-Event",
    "Register-EngineEvent",
    "Get-EventSubscriber",
    "Unregister-Event",
    "Get-Job",
    "Receive-Job",
    "Start-Job",
    "Wait-Job",
    "Stop-Job",
    "Remove-Job",
    "Test-ModuleManifest",
    "New-PSRoleCapabilityFile",
    "New-PSSessionConfigurationFile",
    "ConvertTo-SecureString",
    "ConvertFrom-SecureString",
    "Test-Connection",
    "Get-ExecutionPolicy",
    "Set-ExecutionPolicy",
    "Start-Process",
    "Wait-Process",
    "Stop-Process",
    "New-ItemProperty",
    "Remove-ItemProperty",
    "Clear-ItemProperty",
    "Copy-ItemProperty",
    "Move-ItemProperty",
    "Rename-ItemProperty",
    "Convert-Path",
    "Format-Hex",
    "ConvertTo-Xml",
    "Format-Custom",
    "ConvertTo-CliXml",
    "ConvertFrom-CliXml",
    "Export-Clixml",
    "Import-Clixml",
    "Format-Wide",
    "Export-Alias",
    "ForEach-Object",
    "Get-Alias",
    "Get-ChildItem",
    "Get-Command",
    "Get-Help",
    "Get-ItemProperty",
    "Get-ItemPropertyValue",
    "Get-PSDrive",
    "Get-Process",
    "Get-PSProvider",
    "Remove-Module",
    "Set-ItemProperty",
    "Set-Item",
    "Set-StrictMode",
    "Get-History",
    "Add-History",
    "Clear-History",
    "Invoke-History",
    "Read-Host",
    "Set-PSDebug",
    "Get-Content",
    "Get-Culture",
    "Get-Item",
    "Get-Location",
    "Get-Random",
    "Get-SecureRandom",
    "Get-Unique",
    "Get-UICulture",
    "Get-Uptime",
    "Get-Variable",
    "Get-Verb",
    "Import-Alias",
    "Import-PowerShellDataFile",
    "Import-Module",
    "Invoke-Expression",
    "Join-Path",
    "Measure-Command",
    "Measure-Object",
    "Move-Item",
    "New-Alias",
    "New-Guid",
    "New-Item",
    "New-TemporaryDirectory",
    "New-TemporaryFile",
    "Out-File",
    "Out-Null",
    "Out-String",
    "Remove-Alias",
    "Remove-Item",
    "Remove-Variable",
    "Select-Object",
    "Set-Alias",
    "Set-Content",
    "Set-Location",
    "Set-Variable",
    "Sort-Object",
    "Split-Path",
    "Start-Sleep",
    "Test-Json",
    "Test-Path",
    "Where-Object",
    "Write-Debug",
    "Write-Progress",
    "Write-Error",
    "Write-Host",
    "Write-Information",
    "Write-Output",
    "Write-Verbose",
    "Write-Warning",
    "Compare-Object",
    "Get-FileHash",
    "Get-Member",
    "Join-String",
    "Select-String",
    "Tee-Object",
];

const BUILTIN_FUNCTIONS: &[&str] = &["oss"];

fn guid_random_bytes() -> [u8; 10] {
    use std::io::Read as _;
    let mut bytes = [0u8; 10];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes));
    if read.is_ok() {
        return bytes;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let mut state = nanos ^ (u64::from(std::process::id()) << 32);
    for byte in &mut bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    bytes
}

fn random_suffix(length: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut bytes = guid_random_bytes().to_vec();
    while bytes.len() < length {
        bytes.extend_from_slice(&guid_random_bytes());
    }
    bytes[..length]
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(*byte) % ALPHABET.len()]))
        .collect()
}

fn new_guid_v7() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64);
    let random = guid_random_bytes();
    let mut bytes = [0u8; 16];
    for (index, byte) in bytes.iter_mut().take(6).enumerate() {
        *byte = (millis >> (8 * (5 - index))) as u8;
    }
    bytes[6] = 0x70 | (random[0] & 0x0f);
    bytes[7] = random[1];
    bytes[8] = 0x80 | (random[2] & 0x3f);
    bytes[9..].copy_from_slice(&random[3..]);
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

fn parse_guid_text(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text
        .strip_prefix('{')
        .and_then(|inner| inner.strip_suffix('}'))
        .unwrap_or(text);
    let hex: String = text.chars().filter(|ch| *ch != '-').collect();
    if !text.chars().all(|ch| ch == '-' || ch.is_ascii_hexdigit()) || hex.len() != 32 {
        return None;
    }
    let canonical = text.contains('-');
    if canonical {
        let groups: Vec<&str> = text.split('-').collect();
        if groups.iter().map(|group| group.len()).collect::<Vec<_>>() != [8, 4, 4, 4, 12] {
            return None;
        }
    }
    let hex = hex.to_ascii_lowercase();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..80 {
            w[index] = (w[index - 3] ^ w[index - 8] ^ w[index - 14] ^ w[index - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (index, word) in w.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut digest = [0u8; 20];
    for (index, word) in h.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn md5(data: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let mut h: [u32; 4] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            m[index] = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        }
        let (mut a, mut b, mut c, mut d) = (h[0], h[1], h[2], h[3]);
        for (index, shift) in SHIFTS.iter().enumerate() {
            let (f, g) = match index {
                0..=15 => ((b & c) | (!b & d), index),
                16..=31 => ((d & b) | (!d & c), (5 * index + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * index + 5) % 16),
                _ => (c ^ (b | !d), (7 * index) % 16),
            };
            let k = ((index + 1) as f64).sin().abs() * 4_294_967_296.0;
            let k = k as u32;
            let temp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(k)
                    .wrapping_add(m[g])
                    .rotate_left(*shift),
            );
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
    }
    let mut digest = [0u8; 16];
    for (index, word) in h.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    digest
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (index, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let mut a = h;
        for index in 0..64 {
            let s1 = a[4].rotate_right(6) ^ a[4].rotate_right(11) ^ a[4].rotate_right(25);
            let ch = (a[4] & a[5]) ^ (!a[4] & a[6]);
            let temp1 = a[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a[0].rotate_right(2) ^ a[0].rotate_right(13) ^ a[0].rotate_right(22);
            let maj = (a[0] & a[1]) ^ (a[0] & a[2]) ^ (a[1] & a[2]);
            let temp2 = s0.wrapping_add(maj);
            a[7] = a[6];
            a[6] = a[5];
            a[5] = a[4];
            a[4] = a[3].wrapping_add(temp1);
            a[3] = a[2];
            a[2] = a[1];
            a[1] = a[0];
            a[0] = temp1.wrapping_add(temp2);
        }
        for index in 0..8 {
            h[index] = h[index].wrapping_add(a[index]);
        }
    }
    let mut digest = [0u8; 32];
    for (index, word) in h.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CsvUseQuotes {
    Always,
    AsNeeded,
    Never,
}

struct CsvFormat {
    delimiter: char,
    use_quotes: CsvUseQuotes,
    quote_fields: Option<Vec<String>>,
    include_type_information: bool,
    no_header: bool,
}

fn csv_format(named: &[(String, Value)]) -> Result<CsvFormat, RuntimeError> {
    let delimiter = named
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("delimiter"))
        .and_then(|(_, value)| value.to_string().chars().next())
        .unwrap_or(',');
    let no_header = named
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("noheader") && ops::is_true(value));
    let include_type_information = named.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("includetypeinformation") && ops::is_true(value)
    });
    let use_quotes = named
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("usequotes"))
        .map(|(_, value)| value.to_string());
    let quote_fields = named
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("quotefields"))
        .map(|(_, value)| {
            flatten_value(value.clone())
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        });
    if use_quotes.is_some() && quote_fields.is_some() {
        return Err(RuntimeError::NotImplemented {
            feature: "CSV with both -UseQuotes and -QuoteFields",
        });
    }
    let mode = match use_quotes {
        None => CsvUseQuotes::Always,
        Some(value) => match value.to_ascii_lowercase().as_str() {
            "always" => CsvUseQuotes::Always,
            "asneeded" => CsvUseQuotes::AsNeeded,
            "never" => CsvUseQuotes::Never,
            _ => {
                return Err(RuntimeError::NotImplemented {
                    feature: "CSV -UseQuotes value",
                });
            }
        },
    };
    Ok(CsvFormat {
        delimiter,
        use_quotes: mode,
        quote_fields,
        include_type_information,
        no_header,
    })
}

fn csv_format_field(text: &str, column: Option<&str>, format: &CsvFormat) -> String {
    let quote = if let Some(fields) = &format.quote_fields {
        column.is_some_and(|name| fields.iter().any(|field| field.eq_ignore_ascii_case(name)))
    } else {
        match format.use_quotes {
            CsvUseQuotes::Always => true,
            CsvUseQuotes::Never => false,
            CsvUseQuotes::AsNeeded => {
                text.contains(format.delimiter) || text.contains('"') || text.contains('\n')
            }
        }
    };
    if quote {
        csv_quote(text)
    } else {
        text.to_owned()
    }
}

fn html_property_names(item: &Value) -> Vec<String> {
    match item {
        Value::Object(entries) => {
            let entries = entries.entries();
            visible_entries(&entries)
                .into_iter()
                .map(|(name, _)| name.clone())
                .collect()
        }
        Value::String(_) => vec!["Length".to_owned()],
        _ => Vec::new(),
    }
}

fn html_object_property(item: &Value, name: &str) -> Option<Value> {
    match item {
        Value::Object(entries) => {
            let entries = entries.entries();
            visible_entries(&entries)
                .into_iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
                .map(|(_, value)| value.clone())
        }
        Value::String(text) if name.eq_ignore_ascii_case("Length") => {
            Some(Value::Int32(text.units().count() as i32))
        }
        _ => None,
    }
}

fn html_properties_for(item: &Value, property: Option<&[String]>) -> Vec<String> {
    let actual = html_property_names(item);
    let Some(property) = property else {
        return actual;
    };
    let mut selected = Vec::new();
    for spec in property {
        if spec.contains(['*', '?']) {
            for name in &actual {
                if ops::wildcard_match(name, spec, false) {
                    selected.push(name.clone());
                }
            }
        } else if let Some(name) = actual.iter().find(|name| name.eq_ignore_ascii_case(spec)) {
            selected.push(name.clone());
        }
    }
    selected
}

fn html_text(value: &Value) -> String {
    match value {
        Value::Null | Value::AutomationNull => String::new(),
        Value::Array(_) => "System.Object[]".to_owned(),
        Value::StringArray(_) => "System.String[]".to_owned(),
        Value::ArrayList(_) => rpsh_runtime::ArrayList::TYPE.to_owned(),
        Value::ObjectList(_) => rpsh_runtime::ArrayList::OBJECT_LIST_DISPLAY.to_owned(),
        Value::Collection(collection) => collection.ty.display_name.to_owned(),
        other => other.to_string(),
    }
}

fn html_encode(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            character => {
                let code = character as u32;
                if (0xA0..=0xFF).contains(&code) || code > 0xFFFF {
                    output.push_str(&format!("&#{code};"));
                } else {
                    output.push(character);
                }
            }
        }
    }
    output
}

fn html_table_lines(
    objects: &[Value],
    property: Option<&[String]>,
    as_list: bool,
    fragment: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    if !fragment {
        lines.push(
            "<!DOCTYPE html PUBLIC \"-//W3C//DTD XHTML 1.0 Strict//EN\"  \"http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd\">".to_owned(),
        );
        lines.push("<html xmlns=\"http://www.w3.org/1999/xhtml\">".to_owned());
        lines.push("<head>".to_owned());
        lines.push("<title>HTML TABLE</title>".to_owned());
        lines.push("</head><body>".to_owned());
    }
    lines.push("<table>".to_owned());
    if as_list {
        for (index, item) in objects.iter().enumerate() {
            let names = html_properties_for(item, property);
            if names.is_empty() {
                continue;
            }
            if index > 0 {
                lines.push("<tr><td><hr></td></tr>".to_owned());
            }
            for name in names {
                let text = html_object_property(item, &name)
                    .map(|value| html_text(&value))
                    .unwrap_or_default();
                lines.push(format!(
                    "<tr><td>{name}:</td><td>{}</td></tr>",
                    html_encode(&text)
                ));
            }
        }
    } else {
        let mut columns = Vec::new();
        let mut start = objects.len();
        for (index, item) in objects.iter().enumerate() {
            let names = html_properties_for(item, property);
            if !names.is_empty() {
                columns = names;
                start = index;
                break;
            }
        }
        if !columns.is_empty() {
            lines.push(format!(
                "<colgroup>{}</colgroup>",
                "<col/>".repeat(columns.len())
            ));
            lines.push(format!(
                "<tr>{}</tr>",
                columns
                    .iter()
                    .map(|name| format!("<th>{name}</th>"))
                    .collect::<Vec<_>>()
                    .join("")
            ));
            for item in &objects[start..] {
                let cells: String = columns
                    .iter()
                    .map(|name| {
                        let text = html_object_property(item, name)
                            .map(|value| html_text(&value))
                            .unwrap_or_default();
                        format!("<td>{}</td>", html_encode(&text))
                    })
                    .collect();
                lines.push(format!("<tr>{cells}</tr>"));
            }
        }
    }
    lines.push("</table>".to_owned());
    if !fragment {
        lines.push("</body></html>".to_owned());
    }
    lines
}

fn csv_type_name(entries: &[(String, Value)]) -> String {
    if let Some((_, names)) = entries.iter().find(|(key, _)| key == "__PSTypeNames")
        && let Value::Array(items) | Value::StringArray(items) = names
        && let Some(first) = items.first()
    {
        return first.to_string();
    }
    entries
        .iter()
        .find_map(|(key, value)| {
            if key == "__TypeName" {
                match value {
                    Value::String(text) => Some(text.to_string_lossy()),
                    _ => None,
                }
            } else {
                None
            }
        })
        .unwrap_or_else(|| "System.Management.Automation.PSCustomObject".to_owned())
}

fn csv_quote(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn parse_csv_line_with(line: &str, delimiter: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => {
                if quoted && chars.peek() == Some(&'"') {
                    cell.push('"');
                    chars.next();
                } else {
                    quoted = !quoted;
                }
            }
            ch if ch == delimiter && !quoted => cells.push(std::mem::take(&mut cell)),
            other => cell.push(other),
        }
    }
    cells.push(cell);
    cells
}

/// Bind one string-array parameter from either a named argument or the
/// positional arguments used by this cmdlet. A literal array is a single
/// argument until the parameter's element conversion runs here.
fn string_parameter(
    positional: &[Value],
    named: &[(String, Value)],
    names: &[&str],
) -> Vec<String> {
    let values = named
        .iter()
        .find(|(key, _)| names.iter().any(|name| name.eq_ignore_ascii_case(key)))
        .map_or(positional, |(_, value)| std::slice::from_ref(value));
    let mut strings = Vec::new();
    for value in values {
        if let Some(items) = value.sequence() {
            strings.extend(items.iter().map(ToString::to_string));
        } else {
            strings.push(value.to_string());
        }
    }
    strings
}

fn pipeline_parameter(item: &Value, name: &str) -> Vec<String> {
    if item.is_null_like() {
        return Vec::new();
    }
    if let Value::Object(entries) = item
        && let Some((_, value)) = visible_entries(&entries.entries())
            .into_iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
    {
        return flatten_value(value.clone())
            .iter()
            .map(ToString::to_string)
            .collect();
    }
    flatten_value(item.clone())
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn flatten_values(values: Vec<Value>) -> Vec<Value> {
    values.into_iter().flat_map(flatten_value).collect()
}

fn expansion_text(value: &Value, variables: &Variables) -> PsString {
    let value = value.base_value();
    if let Some(ofs) = variables.get("OFS").filter(|ofs| !ofs.is_null_like()) {
        value.to_ps_string_with_separator(&ofs.to_ps_string())
    } else {
        value.to_ps_string()
    }
}

fn join_values(left: &Value, right: &Value, variables: &Variables) -> Result<Value, RuntimeError> {
    if matches!(left, Value::InputEnumerator(_)) {
        return Ok(Value::String(expansion_text(left, variables)));
    }
    ops::join(left, right)
}

fn flatten_value(value: Value) -> Vec<Value> {
    match value {
        Value::InputEnumerator(input) => input.take_remaining().to_vec(),
        Value::Array(items) | Value::StringArray(items) => items.as_ref().clone(),
        Value::ArrayList(list) | Value::ObjectList(list) => list.items().to_vec(),
        Value::Collection(c) => c.items.items().to_vec(),
        Value::Null | Value::AutomationNull => Vec::new(),
        value => vec![value],
    }
}

fn scalar_or_array(mut values: std::vec::IntoIter<Value>) -> Value {
    match values.len() {
        0 | 1 => values.next().unwrap_or(Value::AutomationNull),
        _ => Value::array(values.collect()),
    }
}

fn native_exit_code(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(1)
}

fn capture_sink() -> io::Sink {
    io::sink()
}

/// A hashtable, custom object or class instance: what a script builds itself.
fn is_data_object(object: &Object) -> bool {
    let entries = object.entries();
    entries.iter().any(|(key, _)| key == "__Class")
        || matches!(
            hidden_type(&Value::Object(object.clone())).as_deref(),
            Some(
                "System.Collections.Hashtable" | "System.Collections.Specialized.OrderedDictionary"
            )
        )
        || entries
            .iter()
            .all(|(key, _)| !is_hidden(key) || key == "__PSTypeNames" || key == OPEN)
}

fn is_global_scope(name: &str) -> bool {
    name.split_once(':').is_some_and(|(scope, _)| {
        scope.eq_ignore_ascii_case("global") || scope.eq_ignore_ascii_case("script")
    })
}

fn strip_scope(name: &str) -> &str {
    if let Some((scope, key)) = name.split_once(':')
        && ["global", "script", "local", "private", "using"]
            .iter()
            .any(|s| scope.eq_ignore_ascii_case(s))
    {
        return key;
    }
    name
}

// These two automatic bindings participate in string conversion and enumeration.
fn automatic_spelling(key: &str) -> &str {
    if key.eq_ignore_ascii_case("input") {
        "input"
    } else if key.eq_ignore_ascii_case("OFS") {
        "OFS"
    } else {
        key
    }
}

fn lookup(
    name: &str,
    variables: &Variables,
    last_success: bool,
    functions: &functions::Functions,
) -> Option<Value> {
    if let Some(name) = function_drive::name(name) {
        return Some(
            functions
                .get(&name.to_ascii_lowercase())
                .map_or(Value::Null, FunctionDef::script_block),
        );
    }
    match name {
        _ if name.eq_ignore_ascii_case("null") => return Some(Value::Null),
        _ if name.eq_ignore_ascii_case("true") => return Some(Value::Bool(true)),
        _ if name.eq_ignore_ascii_case("false") => return Some(Value::Bool(false)),
        "?" => return Some(Value::Bool(last_success)),
        "_" => return variables.get("_").or(Some(Value::Null)),
        _ if name.eq_ignore_ascii_case("PSItem") => {
            return variables.get("_").or(Some(Value::Null));
        }
        _ => {}
    }
    if let Some(rest) = environment::drive_name(name) {
        return Some(environment::get(variables, rest).unwrap_or(Value::Null));
    }
    let key = automatic_spelling(strip_scope(name));
    if key.eq_ignore_ascii_case("Error") {
        return Some(variables.error_value(is_global_scope(name)));
    }
    let key = preferences::variable_name(key).unwrap_or(key);
    let key = encoding::variable_name(key).unwrap_or(key);
    if let Some(value) = variables.get_scoped(name, key) {
        return Some(value);
    }
    automatic_variable(key)
}

fn bitwise_values(left: &Value, right: &Value, op: &str) -> Result<Value, RuntimeError> {
    if let Some(bits) = wildcards::typed_options(left) {
        let right = wildcards::typed_options(right).map_or_else(|| convert_int32(right), Ok)?;
        let result = ops::bitwise(&Value::Int32(bits), &Value::Int32(right), op)?;
        if let Value::Int32(bits) = result {
            return Ok(wildcards::options_value(bits));
        }
        return Ok(result);
    }
    if let Some(bits) = wildcards::typed_options(right) {
        return ops::bitwise(left, &Value::Int32(bits), op);
    }
    ops::bitwise(left, right, op)
}

fn typed_scalar(type_name: &str, text: &str) -> Value {
    Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String(type_name.to_owned().into()),
        ),
        ("__Text".to_owned(), Value::String(text.to_owned().into())),
    ])
}

/// `$PSVersionTable.PSVersion`, whose parts scripts compare.
fn semantic_version() -> Value {
    let mut version = typed_scalar("System.Management.Automation.SemanticVersion", "7.7.1");
    if let Value::Object(created) = &mut version {
        created.update(|entries| {
            for (name, part) in [("Major", 7), ("Minor", 7), ("Patch", 1)] {
                entries.push((name.to_owned(), Value::Int32(part)));
            }
            for name in ["PreReleaseLabel", "BuildLabel"] {
                entries.push((name.to_owned(), Value::Null));
            }
        });
    }
    version
}

/// .NET's `OSDescription`: the distribution's name, or else the kernel's.
fn os_description() -> String {
    let release = ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("PRETTY_NAME="))
                .map(|name| name.trim_matches(['"', '\'']).to_owned())
        });
    release.unwrap_or_else(|| {
        std::process::Command::new("/usr/bin/uname")
            .arg("-srv")
            .output()
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .unwrap_or_default()
    })
}

fn ps_version_table() -> Value {
    let mut entries = vec![
        ("PSVersion".to_owned(), semantic_version()),
        ("PSEdition".to_owned(), Value::String("Core".into())),
        ("GitCommitId".to_owned(), Value::String("7.7.1".into())),
        ("OS".to_owned(), Value::String(os_description().into())),
        ("Platform".to_owned(), Value::String("Unix".into())),
        (
            "PSCompatibleVersions".to_owned(),
            typed_scalar("System.Version[]", "1.0 2.0 3.0 4.0 5.0 5.1 6.0 7.0"),
        ),
        (
            "PSRemotingProtocolVersion".to_owned(),
            typed_scalar("System.Version", "2.4"),
        ),
        (
            "SerializationVersion".to_owned(),
            typed_scalar("System.Version", "1.1.0.1"),
        ),
        (
            "WSManStackVersion".to_owned(),
            typed_scalar("System.Version", "3.0"),
        ),
    ];
    entries.push((
        "__TypeName".to_owned(),
        Value::String("System.Management.Automation.PSVersionHashTable".into()),
    ));
    Value::object(entries)
}

fn automatic_variable(name: &str) -> Option<Value> {
    // Variable names are case-insensitive; match on the upstream spelling.
    const SPELLINGS: &[&str] = &[
        "PSStyle",
        "ErrorView",
        "OutputEncoding",
        "PSApplicationOutputEncoding",
        "Host",
        "WhatIfPreference",
        "PSVersionTable",
        "IsLinux",
        "IsWindows",
        "IsMacOS",
        "IsCoreCLR",
        "PSEdition",
        "PID",
        "HOME",
        "MaximumHistoryCount",
        "PWD",
    ];
    let name = SPELLINGS
        .iter()
        .find(|spelling| name.eq_ignore_ascii_case(spelling))
        .copied()
        .unwrap_or(name);
    match name {
        key if key.eq_ignore_ascii_case("PSHOME") => Some(Value::String(
            environment::ps_home().to_string_lossy().as_ref().into(),
        )),
        key if key.eq_ignore_ascii_case("PSCulture") || key.eq_ignore_ascii_case("PSUICulture") => {
            Some(Value::String(globalization::current_name().into()))
        }
        "PSStyle" => Some(Value::object(vec![(
            "OutputRendering".to_owned(),
            Value::String("PlainText".into()),
        )])),
        "ErrorView" => Some(Value::String("ConciseView".into())),
        "OutputEncoding" => Some(encoding::UTF8.value()),
        "MaximumHistoryCount" => Some(Value::Int32(4096)),
        "PWD" => Some(location::current()),
        "PSApplicationOutputEncoding" => Some(Value::Null),
        "Host" => Some(Value::object(vec![
            ("Name".to_owned(), Value::String("ConsoleHost".into())),
            ("Version".to_owned(), Value::String("7.7.1".into())),
            (
                "UI".to_owned(),
                Value::object(vec![(
                    "RawUI".to_owned(),
                    Value::object(vec![(
                        "WindowSize".to_owned(),
                        Value::object(vec![
                            ("Width".to_owned(), Value::Int32(80)),
                            ("Height".to_owned(), Value::Int32(40)),
                        ]),
                    )]),
                )]),
            ),
        ])),
        "WhatIfPreference" => Some(Value::Bool(false)),
        "PSVersionTable" => Some(ps_version_table()),
        "IsLinux" => Some(Value::Bool(true)),
        "IsWindows" | "IsMacOS" => Some(Value::Bool(false)),
        "IsCoreCLR" => Some(Value::Bool(true)),
        "PSEdition" => Some(Value::String("Core".into())),
        key if let Some(value) = preferences::default_value(key) => Some(value),
        "PID" => Some(Value::Int32(std::process::id() as i32)),
        "HOME" => std::env::var("HOME")
            .ok()
            .map(|value| Value::String(value.into())),
        _ => None,
    }
}

fn type_full_name(name: &str) -> String {
    Stage::Types.enter();
    if let Some(element) = name.strip_suffix("[]") {
        return format!("{}[]", type_full_name(element));
    }
    match name.to_ascii_lowercase().as_str() {
        name if ps_variable::is_type(name) => ps_variable::TYPE.into(),
        name if ps_variable::is_list(name) => metadata::VARIABLE_LIST.full_name.into(),
        "psmoduleinfo"
        | "management.automation.psmoduleinfo"
        | "system.management.automation.psmoduleinfo" => rpsh_runtime::ScriptModule::TYPE.into(),
        "void" | "system.void" => "System.Void".to_owned(),
        "object" => "System.Object".to_owned(),
        "scriptblock" | "system.management.automation.scriptblock" => {
            script_methods::TYPE.to_owned()
        }
        "array" => "System.Array".to_owned(),
        "int" | "int32" => "System.Int32".to_owned(),
        "long" | "int64" => "System.Int64".to_owned(),
        "uint" | "uint32" => "System.UInt32".to_owned(),
        "ulong" | "uint64" => "System.UInt64".to_owned(),
        "short" | "int16" => "System.Int16".to_owned(),
        "ushort" | "uint16" => "System.UInt16".to_owned(),
        "byte" => "System.Byte".to_owned(),
        "sbyte" => "System.SByte".to_owned(),
        "string" => "System.String".to_owned(),
        "bool" | "boolean" => "System.Boolean".to_owned(),
        "double" => "System.Double".to_owned(),
        "decimal" => "System.Decimal".to_owned(),
        "biginteger" => "System.Numerics.BigInteger".to_owned(),
        "collections.arraylist" | "system.collections.arraylist" => {
            rpsh_runtime::ArrayList::TYPE.into()
        }
        name if array_list::is_object_list_type(name) => {
            rpsh_runtime::ArrayList::OBJECT_LIST_TYPE.into()
        }
        "collections.ilist" | "system.collections.ilist" => "System.Collections.IList".into(),
        "collections.icollection" | "system.collections.icollection" => {
            "System.Collections.ICollection".into()
        }
        "collections.ienumerable" | "system.collections.ienumerable" => {
            "System.Collections.IEnumerable".into()
        }
        "cultureinfo" | "globalization.cultureinfo" => globalization::CULTURE_TYPE.to_owned(),
        "text.normalizationform" => globalization::FORM_TYPE.to_owned(),
        "management.automation.actionpreference"
        | "system.management.automation.actionpreference" => preferences::TYPE.into(),
        "management.automation.nativeargumentpassingstyle"
        | "system.management.automation.nativeargumentpassingstyle" => {
            preferences::ARGUMENT_TYPE.into()
        }
        "stringcomparison" => globalization::COMPARISON_TYPE.to_owned(),
        "pscustomobject" => "System.Management.Automation.PSCustomObject".to_owned(),
        _ => accelerated(name).unwrap_or(name).to_owned(),
    }
}

/// The type a PowerShell accelerator stands for, or a full name it gives, in
/// .NET's spelling.
fn accelerated(name: &str) -> Option<&'static str> {
    include_str!("../../../inventory/type-accelerators.tsv")
        .lines()
        .skip(1)
        .find_map(|line| {
            let mut columns = line.split('\t');
            let (short, full) = (columns.next()?, columns.next()?);
            (short.eq_ignore_ascii_case(name) || full.eq_ignore_ascii_case(name)).then_some(full)
        })
}

fn normalize_type(type_name: &str) -> String {
    let lower = type_name.to_ascii_lowercase();
    lower
        .strip_prefix("system.")
        .map_or(lower.clone(), ToOwned::to_owned)
}

fn parse_datetime_text(text: &str) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let text = text.trim();
    let (date, time) = text.split_once(' ').unwrap_or((text, "00:00:00"));
    let mut date_parts = date.split(['-', '/']);
    let year = date_parts.next()?.parse().ok()?;
    let month = date_parts.next()?.parse().ok()?;
    let day = date_parts.next()?.parse().ok()?;
    let mut time_parts = time.split(':');
    let hour = time_parts
        .next()
        .map_or(Some(0), |value| value.parse().ok())?;
    let minute = time_parts
        .next()
        .map_or(Some(0), |value| value.parse().ok())?;
    let second = time_parts
        .next()
        .map_or(Some(0), |value| value.parse().ok())?;
    Some((year, month, day, hour, minute, second))
}

/// .NET's date format strings in the en-US culture: one letter names a
/// standard pattern, anything longer is a custom one.
fn format_datetime(fields: [i32; 6], format: &str) -> Result<String, RuntimeError> {
    if format.chars().nth(1).is_some() {
        return custom_datetime(fields, format);
    }
    let pattern = match format {
        "d" => "M/d/yyyy",
        "D" => "dddd, MMMM d, yyyy",
        "t" => "h:mm\u{202F}tt",
        "T" => "h:mm:ss\u{202F}tt",
        "f" => "dddd, MMMM d, yyyy h:mm\u{202F}tt",
        "F" => "dddd, MMMM d, yyyy h:mm:ss\u{202F}tt",
        "g" => "M/d/yyyy h:mm\u{202F}tt",
        "G" => "M/d/yyyy h:mm:ss\u{202F}tt",
        "M" | "m" => "MMMM d",
        "Y" | "y" => "MMMM yyyy",
        "s" => "yyyy-MM-ddTHH:mm:ss",
        "u" => "yyyy-MM-dd HH:mm:ss'Z'",
        "r" | "R" => "ddd, dd MMM yyyy HH:mm:ss 'GMT'",
        _ => {
            return Err(RuntimeError::NotImplemented {
                feature: "this date format",
            });
        }
    };
    custom_datetime(fields, pattern)
}

fn custom_datetime(fields: [i32; 6], format: &str) -> Result<String, RuntimeError> {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let refused = RuntimeError::NotImplemented {
        feature: "this date format",
    };
    let [year, month, day, hour, minute, second] = fields;
    let month_name = MONTHS[(month as usize).clamp(1, 12) - 1];
    let weekday = WEEKDAYS[weekday(year, month, day).rem_euclid(7) as usize];
    let hour12 = match hour % 12 {
        0 => 12,
        hour => hour,
    };
    let ampm = if hour < 12 { "AM" } else { "PM" };
    let mut out = String::new();
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' | '"' => loop {
                match chars.next() {
                    Some(next) if next == ch => break,
                    Some(next) => out.push(next),
                    None => return Err(refused),
                }
            },
            '\\' => out.push(chars.next().ok_or(refused.clone())?),
            // `%d` is the custom `d`, where `d` alone would be standard.
            '%' if chars.peek().is_some_and(|next| *next != '%') => {}
            '%' | 'f' | 'F' | 'z' | 'K' | 'g' => return Err(refused),
            'y' | 'M' | 'd' | 'H' | 'h' | 'm' | 's' | 't' => {
                let mut count = 1;
                while chars.next_if_eq(&ch).is_some() {
                    count += 1;
                }
                let number = |value: i32, width: usize| format!("{value:0width$}");
                out.push_str(&match (ch, count) {
                    ('y', 1) => (year % 100).to_string(),
                    ('y', 2) => number(year % 100, 2),
                    ('y', _) => number(year, count),
                    ('M', 1 | 2) => number(month, count),
                    ('M', 3) => month_name[..3].to_owned(),
                    ('M', _) => month_name.to_owned(),
                    ('d', 1 | 2) => number(day, count),
                    ('d', 3) => weekday[..3].to_owned(),
                    ('d', _) => weekday.to_owned(),
                    ('t', 1) => ampm[..1].to_owned(),
                    ('t', _) => ampm.to_owned(),
                    ('H', _) => number(hour, count.min(2)),
                    ('h', _) => number(hour12, count.min(2)),
                    ('m', _) => number(minute, count.min(2)),
                    _ => number(second, count.min(2)),
                });
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

fn add_days_to_date(year: i32, month: i32, day: i32, days: i64) -> (i32, i32, i32) {
    let (mut year, mut month, mut day) = (year, month.max(1), day.max(1));
    let mut leftover = days;
    while leftover > 0 {
        let remaining = i64::from(days_in_month(year, month) - day);
        if leftover <= remaining {
            day += leftover as i32;
            break;
        }
        leftover -= remaining + 1;
        day = 1;
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    while leftover < 0 {
        let available = i64::from(day - 1);
        if -leftover <= available {
            day += leftover as i32;
            break;
        }
        leftover += available + 1;
        month -= 1;
        if month < 1 {
            month = 12;
            year -= 1;
        }
        day = days_in_month(year, month);
    }
    (year, month, day)
}

const TICKS_PER_MILLISECOND: i64 = 10_000;
const TICKS_PER_SECOND: i64 = 10_000_000;
const TICKS_PER_MINUTE: i64 = 60 * TICKS_PER_SECOND;
const TICKS_PER_HOUR: i64 = 60 * TICKS_PER_MINUTE;
const TICKS_PER_DAY: i64 = 24 * TICKS_PER_HOUR;

fn timespan_value(ticks: i64) -> Value {
    let total_seconds = ticks / TICKS_PER_SECOND;
    let total_minutes = ticks / TICKS_PER_MINUTE;
    let total_hours = ticks / TICKS_PER_HOUR;
    let days = total_hours / 24;
    Value::object(vec![
        ("Days".to_owned(), Value::Int32(days as i32)),
        ("Hours".to_owned(), Value::Int32((total_hours % 24) as i32)),
        (
            "Minutes".to_owned(),
            Value::Int32((total_minutes % 60) as i32),
        ),
        (
            "Seconds".to_owned(),
            Value::Int32((total_seconds % 60) as i32),
        ),
        (
            "Milliseconds".to_owned(),
            Value::Int32(((ticks / TICKS_PER_MILLISECOND) % 1000) as i32),
        ),
        ("Ticks".to_owned(), Value::Int64(ticks)),
        (
            "TotalDays".to_owned(),
            Value::Double(ticks as f64 / TICKS_PER_DAY as f64),
        ),
        (
            "TotalHours".to_owned(),
            Value::Double(ticks as f64 / TICKS_PER_HOUR as f64),
        ),
        (
            "TotalMinutes".to_owned(),
            Value::Double(ticks as f64 / TICKS_PER_MINUTE as f64),
        ),
        (
            "TotalSeconds".to_owned(),
            Value::Double(ticks as f64 / TICKS_PER_SECOND as f64),
        ),
        (
            "TotalMilliseconds".to_owned(),
            Value::Double(ticks as f64 / TICKS_PER_MILLISECOND as f64),
        ),
        (
            "__TypeName".to_owned(),
            Value::String("System.TimeSpan".into()),
        ),
    ])
}

// macOS has no /proc: the boot time comes from sysctl, and unsafe code is
// denied, so through the system tool rather than the C call.
#[cfg(target_os = "macos")]
fn system_uptime_seconds() -> Result<f64, RuntimeError> {
    let unavailable = || RuntimeError::NotImplemented {
        feature: "Get-Uptime without kern.boottime",
    };
    let output = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.boottime"])
        .output()
        .map_err(|_| unavailable())?;
    // { sec = 1700000000, usec = 0 } Tue Nov 14 22:13:20 2023
    let boot = String::from_utf8_lossy(&output.stdout)
        .split_once("sec = ")
        .and_then(|(_, rest)| rest.split(',').next()?.trim().parse::<u64>().ok())
        .ok_or_else(unavailable)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| unavailable())?;
    Ok((now.as_secs_f64() - boot as f64).max(0.0))
}

#[cfg(not(target_os = "macos"))]
fn system_uptime_seconds() -> Result<f64, RuntimeError> {
    let text =
        std::fs::read_to_string("/proc/uptime").map_err(|_| RuntimeError::NotImplemented {
            feature: "Get-Uptime without /proc/uptime",
        })?;
    text.split_whitespace()
        .next()
        .and_then(|seconds| seconds.parse().ok())
        .ok_or(RuntimeError::NotImplemented {
            feature: "Get-Uptime with this /proc/uptime",
        })
}

fn current_datetime_fields() -> (i32, i32, i32, i32, i32, i32) {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64);
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    (
        year,
        month,
        day,
        (time / 3600) as i32,
        (time % 3600 / 60) as i32,
        (time % 60) as i32,
    )
}

fn civil_from_days(days: i64) -> (i32, i32, i32) {
    let days = days + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    (
        if month <= 2 { year + 1 } else { year } as i32,
        month as i32,
        day as i32,
    )
}

fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn timespan_ticks(value: &Value) -> Option<i64> {
    let Value::Object(entries) = value else {
        return None;
    };
    let entries = entries.entries();
    let is_timespan = entries.iter().any(|(key, value)| {
        key == "__TypeName"
            && matches!(value, Value::String(text) if text.to_string_lossy() == "System.TimeSpan")
    });
    if !is_timespan {
        return None;
    }
    entries
        .iter()
        .find(|(key, _)| key == "Ticks")
        .and_then(|(_, value)| convert_int64(value).ok())
}

fn datetime_fields(value: &Value) -> Option<[i32; 6]> {
    match value {
        Value::Object(entries) => datetime_fields_of(&entries.entries()),
        _ => None,
    }
}

fn datetime_fields_of(entries: &[(String, Value)]) -> Option<[i32; 6]> {
    let is_datetime = entries.iter().any(|(key, value)| {
        key == "__TypeName"
            && matches!(value, Value::String(text) if text.to_string_lossy() == "System.DateTime")
    });
    if !is_datetime {
        return None;
    }
    let field = |name: &str| -> i32 {
        entries
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| convert_int32(value).ok())
            .unwrap_or(0)
    };
    Some([
        field("__Year"),
        field("__Month"),
        field("__Day"),
        field("__Hour"),
        field("__Minute"),
        field("__Second"),
    ])
}

fn datetime_ticks(fields: [i32; 6]) -> i64 {
    days_from_civil(fields[0], fields[1], fields[2]) * TICKS_PER_DAY
        + i64::from(fields[3]) * TICKS_PER_HOUR
        + i64::from(fields[4]) * TICKS_PER_MINUTE
        + i64::from(fields[5]) * TICKS_PER_SECOND
}

fn add_ticks_to_datetime(fields: [i32; 6], ticks: i64) -> Value {
    let days = ticks.div_euclid(TICKS_PER_DAY);
    let rest = ticks.rem_euclid(TICKS_PER_DAY);
    let seconds = i64::from(fields[3]) * 3600 + i64::from(fields[4]) * 60 + i64::from(fields[5]);
    let total = seconds + rest / TICKS_PER_SECOND;
    let extra_days = total.div_euclid(86_400);
    let time = total.rem_euclid(86_400);
    let (year, month, day) = add_days_to_date(fields[0], fields[1], fields[2], days + extra_days);
    datetime_value(
        year,
        month,
        day,
        (time / 3600) as i32,
        (time % 3600 / 60) as i32,
        (time % 60) as i32,
    )
}

fn add_values(left: &Value, right: &Value) -> Result<Value, RuntimeError> {
    if let (Some(left), Some(right)) = (timespan_ticks(left), timespan_ticks(right)) {
        return Ok(timespan_value(left + right));
    }
    if let (Some(datetime), Some(ticks)) = (datetime_fields(left), timespan_ticks(right)) {
        return Ok(add_ticks_to_datetime(datetime, ticks));
    }
    ops::add(left, right)
}

fn subtract_values(left: &Value, right: &Value) -> Result<Value, RuntimeError> {
    if let (Some(left), Some(right)) = (timespan_ticks(left), timespan_ticks(right)) {
        return Ok(timespan_value(left - right));
    }
    if let (Some(datetime), Some(ticks)) = (datetime_fields(left), timespan_ticks(right)) {
        return Ok(add_ticks_to_datetime(datetime, -ticks));
    }
    if let (Some(left), Some(right)) = (datetime_fields(left), datetime_fields(right)) {
        return Ok(timespan_value(datetime_ticks(left) - datetime_ticks(right)));
    }
    ops::subtract(left, right)
}

fn compare_values(
    left: &Value,
    right: &Value,
    comparison: ops::Comparison,
    case_sensitive: bool,
) -> Result<Value, RuntimeError> {
    let ordering =
        if let (Some(left), Some(right)) = (datetime_fields(left), datetime_fields(right)) {
            Some(datetime_ticks(left).cmp(&datetime_ticks(right)))
        } else if let (Some(left), Some(right)) = (timespan_ticks(left), timespan_ticks(right)) {
            Some(left.cmp(&right))
        } else {
            None
        };
    if let Some(ordering) = ordering {
        let result = match comparison {
            ops::Comparison::Eq => Some(ordering == std::cmp::Ordering::Equal),
            ops::Comparison::Ne => Some(ordering != std::cmp::Ordering::Equal),
            ops::Comparison::Gt => Some(ordering == std::cmp::Ordering::Greater),
            ops::Comparison::Ge => Some(ordering != std::cmp::Ordering::Less),
            ops::Comparison::Lt => Some(ordering == std::cmp::Ordering::Less),
            ops::Comparison::Le => Some(ordering != std::cmp::Ordering::Greater),
            _ => None,
        };
        if let Some(result) = result {
            return Ok(Value::Bool(result));
        }
    }
    ops::compare(left, right, comparison, case_sensitive)
}

fn negate_value(value: &Value) -> Result<Value, RuntimeError> {
    if let Some(ticks) = timespan_ticks(value) {
        return Ok(timespan_value(-ticks));
    }
    ops::negate(value)
}

fn datetime_value(year: i32, month: i32, day: i32, hour: i32, minute: i32, second: i32) -> Value {
    let text = format!("{month:02}/{day:02}/{year:04} {hour:02}:{minute:02}:{second:02}");
    Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String("System.DateTime".into()),
        ),
        ("__Year".to_owned(), Value::Int32(year)),
        ("__Month".to_owned(), Value::Int32(month)),
        ("__Day".to_owned(), Value::Int32(day)),
        ("__Hour".to_owned(), Value::Int32(hour)),
        ("__Minute".to_owned(), Value::Int32(minute)),
        ("__Second".to_owned(), Value::Int32(second)),
        ("__Text".to_owned(), Value::String(text.into())),
    ])
}

fn parse_timespan_text(text: &str) -> Option<i64> {
    let text = text.trim();
    let negative = text.starts_with('-');
    let body = text.trim_start_matches('-');
    let (days, rest) = match body.split_once('.') {
        Some((days, rest)) if days.chars().all(|ch| ch.is_ascii_digit()) => {
            (days.parse::<i64>().ok()?, rest)
        }
        _ => (0, body),
    };
    let mut parts = rest.split(':');
    let hours = parts.next()?.parse::<i64>().ok()?;
    let minutes = parts.next()?.parse::<i64>().ok()?;
    let seconds_text = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (seconds, fraction) = match seconds_text.split_once('.') {
        Some((seconds, fraction)) => (seconds, fraction),
        None => (seconds_text, ""),
    };
    let seconds = seconds.parse::<i64>().ok()?;
    let ticks = if fraction.is_empty() {
        0
    } else {
        let mut fraction_text = fraction.chars().take(7).collect::<String>();
        while fraction_text.len() < 7 {
            fraction_text.push('0');
        }
        fraction_text.parse::<i64>().ok()?
    };
    let total = days * TICKS_PER_DAY
        + hours * TICKS_PER_HOUR
        + minutes * TICKS_PER_MINUTE
        + seconds * TICKS_PER_SECOND
        + ticks;
    Some(if negative { -total } else { total })
}

fn static_member(
    type_name: &str,
    name: &str,
    variables: &Variables,
) -> Result<Value, RuntimeError> {
    Stage::Types.enter();
    let enum_key = format!("__enum::{type_name}::{name}");
    if let Some(value) = variables.get(&enum_key) {
        return Ok(value.clone());
    }
    let kind = normalize_type(type_name);
    if kind == "environmentvariabletarget"
        && let Some(value) = environment::target_member(name)
    {
        return Ok(value);
    }
    let name = name.to_ascii_lowercase();
    let integer = match &kind[..] {
        "int32" | "int" => Some(("int32", i64::from(i32::MAX), i64::from(i32::MIN))),
        "int64" | "long" => Some(("int64", i64::MAX, i64::MIN)),
        "uint32" | "uint" => Some(("uint32", i64::from(u32::MAX), 0)),
        "int16" | "short" => Some(("int16", i64::from(i16::MAX), i64::from(i16::MIN))),
        "uint16" | "ushort" => Some(("uint16", i64::from(u16::MAX), 0)),
        "byte" => Some(("byte", i64::from(u8::MAX), 0)),
        "sbyte" => Some(("sbyte", i64::from(i8::MAX), i64::from(i8::MIN))),
        _ => None,
    };
    if let Some((kind, max, min)) = integer {
        return match name.as_str() {
            "maxvalue" => match kind {
                "int32" => Ok(Value::Int32(i32::MAX)),
                "int64" => Ok(Value::Int64(i64::MAX)),
                "uint32" => Ok(Value::UInt32(u32::MAX)),
                "int16" => Ok(Value::Int16(i16::MAX)),
                "uint16" => Ok(Value::UInt16(u16::MAX)),
                "byte" => Ok(Value::Byte(u8::MAX)),
                "sbyte" => Ok(Value::SByte(i8::MAX)),
                _ => Ok(Value::Int64(max)),
            },
            "minvalue" => match kind {
                "int32" => Ok(Value::Int32(i32::MIN)),
                "int64" => Ok(Value::Int64(i64::MIN)),
                "uint32" => Ok(Value::UInt32(0)),
                "int16" => Ok(Value::Int16(i16::MIN)),
                "uint16" => Ok(Value::UInt16(0)),
                "byte" => Ok(Value::Byte(0)),
                "sbyte" => Ok(Value::SByte(i8::MIN)),
                _ => Ok(Value::Int64(min)),
            },
            _ => Err(RuntimeError::NotImplemented {
                feature: "this static member",
            }),
        };
    }
    match (kind.as_str(), name.as_str()) {
        ("cultureinfo" | "globalization.cultureinfo", "currentculture" | "currentuiculture") => {
            Ok(globalization::current_culture())
        }
        ("cultureinfo" | "globalization.cultureinfo", "invariantculture") => {
            Ok(globalization::invariant_culture())
        }
        ("stringcomparison", mode) => {
            Ok(globalization::comparison_member(mode).unwrap_or(Value::Null))
        }
        ("text.normalizationform", form) => {
            Ok(globalization::form_member(form).unwrap_or(Value::Null))
        }
        ("management.automation.actionpreference", name) => {
            Ok(preferences::member(name).unwrap_or(Value::Null))
        }
        ("management.automation.nativeargumentpassingstyle", name) => {
            Ok(preferences::argument_member(name).unwrap_or(Value::Null))
        }
        ("datetimekind", "utc") => Ok(Value::Int32(1)),
        ("datetimekind", "local") => Ok(Value::Int32(2)),
        ("datetimekind", "unspecified") => Ok(Value::Int32(0)),
        ("console", "isoutputredirected") => Ok(Value::Bool(true)),
        ("console", "windowwidth") => Ok(Value::Int32(0)),
        ("nullstring" | "management.automation.language.nullstring", "value") => Ok(typed_scalar(
            "System.Management.Automation.Language.NullString",
            "",
        )),
        ("management.automation.wildcardoptions", name) => wildcards::option_member(name),
        ("console", "outputencoding") => Ok(encoding::console().value()),
        ("text.encoding", name) => {
            Encoding::property(name)
                .map(Encoding::value)
                .ok_or(RuntimeError::NotImplemented {
                    feature: "this Encoding property",
                })
        }
        ("double", "maxvalue") => Ok(Value::Double(f64::MAX)),
        ("double", "minvalue") => Ok(Value::Double(f64::MIN)),
        ("double", "epsilon") => Ok(Value::Double(f64::EPSILON)),
        ("string", "empty") => Ok(Value::String("".into())),
        ("timespan", "zero") => Ok(timespan_value(0)),
        ("math", "pi") => Ok(Value::Double(std::f64::consts::PI)),
        ("math", "e") => Ok(Value::Double(std::f64::consts::E)),
        _ => Err(RuntimeError::NotImplemented {
            feature: "this static member",
        }),
    }
}

fn to_radix(value: i64, base: i32) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    let mut number = value.unsigned_abs();
    let base = base as u32;
    let mut digits = Vec::new();
    while number > 0 {
        let digit = (number % base as u64) as u32;
        digits.push(std::char::from_digit(digit, base).unwrap_or('0'));
        number /= base as u64;
    }
    if value < 0 {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

fn is_null_string(value: &Value) -> bool {
    hidden_type(value).as_deref() == Some("System.Management.Automation.Language.NullString")
}

fn dotnet_string_argument(value: &Value) -> Option<PsString> {
    if is_null_string(value) {
        None
    } else {
        Some(value.to_ps_string())
    }
}

fn invoke_static(
    type_name: &str,
    name: &str,
    arguments: &[Value],
    variables: &mut Variables,
) -> Result<Value, RuntimeError> {
    Stage::Types.enter();
    let kind = normalize_type(type_name);
    let name = name.to_ascii_lowercase();
    match (kind.as_str(), name.as_str()) {
        ("management.automation.commandmetadata", "new") => metadata::construct(arguments),
        ("management.automation.proxycommand", _) => proxy_command::invoke(&name, arguments),
        ("object", "referenceequals")
            if let [a, b] = arguments
                && (a.is_null_like() || b.is_null_like()) =>
        {
            Ok(Value::Bool(a.is_null_like() && b.is_null_like()))
        }
        ("object", "referenceequals") if let [Value::Module(a), Value::Module(b)] = arguments => {
            Ok(Value::Bool(a == b))
        }
        ("object", "referenceequals") if let [Value::Object(a), Value::Object(b)] = arguments => {
            Ok(Value::Bool(a.same(b)))
        }
        ("object", "referenceequals")
            if let [Value::ScriptBlock(a), Value::ScriptBlock(b)] = arguments =>
        {
            Ok(Value::Bool(a == b))
        }
        ("object", "referenceequals")
            if let [Value::Collection(a), Value::Collection(b)] = arguments =>
        {
            Ok(Value::Bool(a.same_instance(b)))
        }
        ("object", "referenceequals")
            if let [a, b] = arguments
                && (matches!(a, Value::InputEnumerator(_))
                    || matches!(b, Value::InputEnumerator(_))) =>
        {
            Ok(Value::Bool(a == b))
        }
        ("collections.arraylist", "new") => {
            array_list::construct(array_list::Kind::ArrayList, arguments)
        }
        (kind, "new") if ps_variable::is_type(kind) => ps_variable::construct(arguments),
        (kind, "new") if ps_variable::is_list(kind) => ps_variable::list_new(arguments),
        (kind, "new") if array_list::is_object_list_type(kind) => {
            array_list::construct(array_list::Kind::ObjectList, arguments)
        }
        ("cultureinfo" | "globalization.cultureinfo", method @ ("new" | "getcultureinfo")) => {
            globalization::culture_method(method, arguments)
        }
        (
            "environment",
            method @ ("getenvironmentvariable"
            | "setenvironmentvariable"
            | "getenvironmentvariables"),
        ) => environment::invoke(method, arguments, variables),
        ("wildcardpattern" | "management.automation.wildcardpattern", method) => {
            wildcards::static_method(method, arguments)
        }
        ("text.encoding", "getencoding") if arguments.len() == 1 => {
            Encoding::by_name(&arguments[0]).map(Encoding::value).ok_or(
                RuntimeError::NotImplemented {
                    feature: "this encoding name or code page",
                },
            )
        }
        ("text.utf8encoding", "new")
            if arguments.len() <= 2 && !arguments.get(1).is_some_and(ops::is_true) =>
        {
            Ok(Encoding::new_utf8(arguments.first().is_some_and(ops::is_true)).value())
        }

        ("datetime", "new") => {
            let number = |index: usize| -> Result<i32, RuntimeError> {
                arguments.get(index).map_or(Ok(0), convert_int32)
            };
            let year = number(0)?;
            let month = number(1)?;
            let day = number(2)?;
            let hour = number(3)?;
            let minute = number(4)?;
            let second = number(5)?;
            let text = format!("{month:02}/{day:02}/{year:04} {hour:02}:{minute:02}:{second:02}");
            Ok(Value::object(vec![
                (
                    "__TypeName".to_owned(),
                    Value::String("System.DateTime".into()),
                ),
                ("__Year".to_owned(), Value::Int32(year)),
                ("__Month".to_owned(), Value::Int32(month)),
                ("__Day".to_owned(), Value::Int32(day)),
                ("__Hour".to_owned(), Value::Int32(hour)),
                ("__Minute".to_owned(), Value::Int32(minute)),
                ("__Second".to_owned(), Value::Int32(second)),
                ("__Text".to_owned(), Value::String(text.into())),
            ]))
        }
        ("timespan", "fromdays")
        | ("timespan", "fromhours")
        | ("timespan", "fromminutes")
        | ("timespan", "fromseconds")
        | ("timespan", "frommilliseconds")
        | ("timespan", "fromticks") => {
            let value = arguments.first().unwrap_or(&Value::Null);
            let ticks = match name.as_str() {
                "fromticks" => convert_int64(value)?,
                "frommilliseconds" => {
                    (convert_double(value)? * TICKS_PER_MILLISECOND as f64).round() as i64
                }
                "fromseconds" => (convert_double(value)? * TICKS_PER_SECOND as f64).round() as i64,
                "fromminutes" => (convert_double(value)? * TICKS_PER_MINUTE as f64).round() as i64,
                "fromhours" => (convert_double(value)? * TICKS_PER_HOUR as f64).round() as i64,
                _ => (convert_double(value)? * TICKS_PER_DAY as f64).round() as i64,
            };
            Ok(timespan_value(ticks))
        }
        ("timespan", "new") => {
            let number = |index: usize| -> Result<i64, RuntimeError> {
                arguments.get(index).map_or(Ok(0), convert_int64)
            };
            let ticks = number(0)? * TICKS_PER_DAY
                + number(1)? * TICKS_PER_HOUR
                + number(2)? * TICKS_PER_MINUTE
                + number(3)? * TICKS_PER_SECOND
                + number(4)? * TICKS_PER_MILLISECOND;
            Ok(timespan_value(ticks))
        }
        ("timespan", "parse") => {
            let text = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            parse_timespan_text(&text)
                .map(timespan_value)
                .ok_or(RuntimeError::NotImplemented {
                    feature: "this TimeSpan input",
                })
        }
        ("version", "parse") => {
            let value = arguments.first().cloned().unwrap_or(Value::Null);
            cast_to("version", value)
        }
        ("datetime", "parse") => {
            let value = arguments.first().cloned().unwrap_or(Value::Null);
            cast_to("datetime", value)
        }
        ("char", "isdigit")
        | ("char", "isletter")
        | ("char", "iswhitespace")
        | ("char", "isupper")
        | ("char", "islower") => {
            let text = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            let ch = text.chars().next().unwrap_or('\0');
            let result = if name == "isdigit" {
                ch.is_ascii_digit()
            } else if name == "isletter" {
                ch.is_alphabetic()
            } else if name == "isupper" {
                ch.is_uppercase()
            } else if name == "islower" {
                ch.is_lowercase()
            } else {
                ch.is_whitespace()
            };
            Ok(Value::Bool(result))
        }
        ("char", "toupper") | ("char", "tolower") => {
            let text = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            let ch = text.chars().next().unwrap_or('\0');
            let result = if name == "toupper" {
                ch.to_uppercase().next().unwrap_or(ch)
            } else {
                ch.to_lowercase().next().unwrap_or(ch)
            };
            Ok(Value::Char(u32::from(result) as u16))
        }
        ("convert", "toint32") | ("convert", "toint64") => {
            let Some(value) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Convert without a value",
                });
            };
            let text = value.to_string();
            let parsed = match arguments.get(1) {
                Some(base) => {
                    let base = convert_int32(base)?;
                    i64::from_str_radix(text.trim(), base as u32).ok()
                }
                None => parse_integer_text(text.trim()).and_then(|value| i64::try_from(value).ok()),
            };
            let Some(parsed) = parsed else {
                return Err(RuntimeError::Script {
                    id: "FormatException",
                    category: "NotSpecified: (:) [], MethodInvocationException".to_owned(),
                    exception_type: "System.Management.Automation.MethodInvocationException",
                    message: format!(
                        "Exception calling \"ToInt32\" with \"1\" argument(s): \"The input string '{text}' was not in a correct format.\""
                    ),
                });
            };
            if kind == "convert" && name == "toint32" {
                i32::try_from(parsed)
                    .map(Value::Int32)
                    .map_err(|_| RuntimeError::NotImplemented {
                        feature: "integer conversion overflow",
                    })
            } else {
                Ok(Value::Int64(parsed))
            }
        }
        ("convert", "todouble") => Ok(Value::Double(convert_double(
            arguments.first().unwrap_or(&Value::Null),
        )?)),
        ("convert", "toboolean") => Ok(Value::Bool(convert_bool(
            arguments.first().unwrap_or(&Value::Null),
        ))),
        ("convert", "tostring") => {
            let Some(value) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Convert.ToString without a value",
                });
            };
            match arguments.get(1) {
                Some(base) => {
                    let base = convert_int32(base)?;
                    let number = convert_int64(value)?;
                    Ok(Value::String(to_radix(number, base).into()))
                }
                None => Ok(Value::String(value.to_string().into())),
            }
        }
        ("io.path", "combine") => {
            let mut path = std::path::PathBuf::new();
            for argument in arguments {
                path.push(argument.to_string());
            }
            Ok(Value::String(path.to_string_lossy().into_owned().into()))
        }
        ("io.path", "getfilename") => {
            let path = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            Ok(Value::String(
                std::path::Path::new(&path)
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
                    .into(),
            ))
        }
        ("io.path", "getdirectoryname") => {
            let path = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            Ok(Value::String(
                std::path::Path::new(&path)
                    .parent()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
                    .into(),
            ))
        }
        ("io.path", "getextension") => {
            let path = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            Ok(Value::String(
                std::path::Path::new(&path)
                    .extension()
                    .map_or_else(String::new, |name| format!(".{}", name.to_string_lossy()))
                    .into(),
            ))
        }
        ("io.path", "getfilenamewithoutextension") => {
            let path = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            Ok(Value::String(
                std::path::Path::new(&path)
                    .file_stem()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
                    .into(),
            ))
        }
        ("io.file", "readalltext") => {
            let Some(value) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "ReadAllText with no path",
                });
            };
            let path = value.to_string();
            match std::fs::read_to_string(&path) {
                Ok(text) => Ok(Value::String(text.into())),
                Err(_) => Err(RuntimeError::Script {
                    id: "DirectoryNotFoundException",
                    category: "NotSpecified: (:) [], MethodInvocationException".to_owned(),
                    exception_type: "System.Management.Automation.MethodInvocationException",
                    message: format!(
                        "Exception calling \"ReadAllText\" with \"1\" argument(s): \"Could not find a part of the path '{path}'.\""
                    ),
                }),
            }
        }
        (kind, "new") if kind.starts_with("collections.generic.hashset") => {
            let values = arguments
                .first()
                .map_or_else(Vec::new, |value| flatten_value(value.clone()));
            let mut unique: Vec<Value> = Vec::new();
            for value in values {
                if !unique.iter().any(|existing| existing == &value) {
                    unique.push(value);
                }
            }
            Ok(Value::array(unique))
        }
        (kind, "new") if kind.starts_with("collections.generic.dictionary") => {
            // Unlike a custom object, a dictionary takes new members.
            Ok(Value::object(vec![(OPEN.to_owned(), Value::Bool(true))]))
        }
        ("random", "new") => {
            let seed = match arguments.first() {
                Some(value) if !value.is_null_like() => convert_int32(value)?,
                _ => 0,
            };
            let mut generator = RandomGenerator::new(seed);
            let value = generator.sample();
            Ok(Value::object(vec![
                (
                    "__TypeName".to_owned(),
                    Value::String("System.Random".into()),
                ),
                ("__Next".to_owned(), Value::Int32(value)),
            ]))
        }
        ("math", "abs") => match arguments.first() {
            Some(Value::Int32(value)) => Ok(Value::Int32(value.abs())),
            Some(Value::Int64(value)) => Ok(Value::Int64(value.abs())),
            Some(value) => Ok(Value::Double(convert_double(value)?.abs())),
            None => Err(RuntimeError::NotImplemented {
                feature: "math with no argument",
            }),
        },
        ("math", "max") | ("math", "min") => {
            let (Some(left), Some(right)) = (arguments.first(), arguments.get(1)) else {
                return Err(RuntimeError::NotImplemented {
                    feature: "math with fewer than two arguments",
                });
            };
            let want_max = name == "max";
            if let (Value::Int32(a), Value::Int32(b)) = (left, right) {
                return Ok(Value::Int32(if want_max { *a.max(b) } else { *a.min(b) }));
            }
            let a = convert_double(left)?;
            let b = convert_double(right)?;
            Ok(Value::Double(if want_max { a.max(b) } else { a.min(b) }))
        }
        ("math", "sign") => match arguments.first() {
            Some(Value::Int32(value)) => Ok(Value::Int32(value.signum())),
            Some(Value::Int64(value)) => Ok(Value::Int32(value.signum() as i32)),
            Some(value) => {
                let value = convert_double(value)?;
                Ok(Value::Int32(if value > 0.0 {
                    1
                } else if value < 0.0 {
                    -1
                } else {
                    0
                }))
            }
            None => Err(RuntimeError::NotImplemented {
                feature: "Sign with no argument",
            }),
        },
        ("math", "clamp") => {
            let (Some(value), Some(minimum), Some(maximum)) =
                (arguments.first(), arguments.get(1), arguments.get(2))
            else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Clamp with fewer than three arguments",
                });
            };
            if let (Value::Int32(value), Value::Int32(minimum), Value::Int32(maximum)) =
                (value, minimum, maximum)
            {
                Ok(Value::Int32((*value).clamp(*minimum, *maximum)))
            } else {
                Ok(Value::Double(
                    convert_double(value)?
                        .clamp(convert_double(minimum)?, convert_double(maximum)?),
                ))
            }
        }
        ("math", "exp") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.exp(),
        )),
        ("math", "log") => {
            let value = convert_double(arguments.first().unwrap_or(&Value::Null))?;
            let result = match arguments.get(1) {
                Some(base) => value.log(convert_double(base)?),
                None => value.ln(),
            };
            Ok(Value::Double(result))
        }
        ("math", "log10") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.log10(),
        )),
        ("math", "sin") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.sin(),
        )),
        ("math", "cos") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.cos(),
        )),
        ("math", "tan") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.tan(),
        )),
        ("math", "asin") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.asin(),
        )),
        ("math", "acos") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.acos(),
        )),
        ("math", "atan") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.atan(),
        )),
        ("math", "atan2") => {
            let y = convert_double(arguments.first().unwrap_or(&Value::Null))?;
            let x = convert_double(arguments.get(1).unwrap_or(&Value::Null))?;
            Ok(Value::Double(y.atan2(x)))
        }
        ("math", "sinh") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.sinh(),
        )),
        ("math", "cosh") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.cosh(),
        )),
        ("math", "tanh") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.tanh(),
        )),
        ("math", "sqrt") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.sqrt(),
        )),
        ("math", "round") => {
            let value = convert_double(arguments.first().unwrap_or(&Value::Null))?;
            match arguments.get(1) {
                Some(digits) => {
                    let digits = convert_int32(digits)?.clamp(0, 15);
                    let scale = 10f64.powi(digits);
                    Ok(Value::Double((value * scale).round_ties_even() / scale))
                }
                None => Ok(Value::Double(value.round_ties_even())),
            }
        }
        ("math", "floor") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.floor(),
        )),
        ("math", "ceiling") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.ceil(),
        )),
        ("math", "truncate") => Ok(Value::Double(
            convert_double(arguments.first().unwrap_or(&Value::Null))?.trunc(),
        )),
        ("string", "compare") => string_compare::compare(arguments, false),
        ("string", "compareordinal") => string_compare::compare(arguments, true),
        ("string", "equals") => string_compare::static_equals(arguments),
        ("string", "format") => {
            let Some(template) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Format with no template",
                });
            };
            let values = Value::array(arguments[1..].to_vec());
            Ok(ops::format(template, &values)?)
        }
        ("math", "pow") => {
            let a = convert_double(arguments.first().unwrap_or(&Value::Null))?;
            let b = convert_double(arguments.get(1).unwrap_or(&Value::Null))?;
            Ok(Value::Double(a.powf(b)))
        }
        ("double", "parse") => {
            let value = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            convert_double(&Value::String(value.into())).map(Value::Double)
        }
        ("bool" | "boolean", "parse") => {
            let value = arguments
                .first()
                .map_or_else(String::new, ToString::to_string);
            Ok(Value::Bool(value.trim().eq_ignore_ascii_case("true")))
        }
        ("int32" | "int", "parse") | ("int64" | "long", "parse") => {
            let Some(value) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Parse with no argument",
                });
            };
            let text = value.to_string();
            let Some(parsed) = parse_integer_text(text.trim()) else {
                return Err(RuntimeError::Script {
                    id: "FormatException",
                    category: "NotSpecified: (:) [], MethodInvocationException".to_owned(),
                    exception_type: "System.Management.Automation.MethodInvocationException",
                    message: format!(
                        "Exception calling \"Parse\" with \"1\" argument(s): \"The input string '{text}' was not in a correct format.\""
                    ),
                });
            };
            if kind.starts_with("int32") || kind == "int" {
                i32::try_from(parsed)
                    .map(Value::Int32)
                    .map_err(|_| RuntimeError::NotImplemented {
                        feature: "integer conversion overflow",
                    })
            } else {
                i64::try_from(parsed)
                    .map(Value::Int64)
                    .map_err(|_| RuntimeError::NotImplemented {
                        feature: "integer conversion overflow",
                    })
            }
        }
        ("string", "isnullorempty") => {
            let empty = arguments
                .first()
                .is_none_or(|value| matches!(value, Value::Null | Value::AutomationNull))
                || arguments
                    .first()
                    .is_some_and(|value| value.to_string().is_empty());
            Ok(Value::Bool(empty))
        }
        ("string", "isnullorwhitespace") => {
            let empty = arguments
                .first()
                .is_none_or(|value| value.is_null_like() || value.to_string().trim().is_empty());
            Ok(Value::Bool(empty))
        }
        ("string", "concat") => Ok(Value::String(
            arguments
                .iter()
                .map(ToString::to_string)
                .collect::<String>()
                .into(),
        )),
        ("string", "join") => {
            let Some(separator) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "Join with no separator",
                });
            };
            let separator = separator.to_string();
            let values: Vec<Value> = if arguments.len() == 2 {
                flatten_value(arguments[1].clone())
            } else {
                arguments[1..].to_vec()
            };
            Ok(Value::String(
                values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(&separator)
                    .into(),
            ))
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "this static method",
        }),
    }
}

fn mark_hashtable(value: Value, type_name: &str) -> Value {
    if let Value::Object(entries) = value {
        let entries = entries.entries();
        let mut entries = entries.as_ref().clone();
        entries.retain(|(key, _)| key != "__TypeName");
        entries.push((
            "__TypeName".to_owned(),
            Value::String(type_name.to_owned().into()),
        ));
        Value::object(entries)
    } else {
        value
    }
}

/// Whether .NET gives this scalar no property or method of that name, so
/// reading it is `$null`.
fn lacks_member(value: &Value, name: &str) -> bool {
    const COMMON: &[&str] = &[
        "CompareTo",
        "Equals",
        "GetHashCode",
        "GetType",
        "GetTypeCode",
        "ToString",
        "psobject",
        "pstypenames",
        "psbase",
        "psadapted",
        "psextended",
    ];
    let own: &[&str] = match value {
        Value::String(_) => &[
            "Chars",
            "Clone",
            "Contains",
            "CopyTo",
            "EndsWith",
            "EnumerateRunes",
            "GetEnumerator",
            "GetPinnableReference",
            "IndexOf",
            "IndexOfAny",
            "Insert",
            "IsNormalized",
            "LastIndexOf",
            "LastIndexOfAny",
            "Length",
            "Normalize",
            "PadLeft",
            "PadRight",
            "Remove",
            "Replace",
            "ReplaceLineEndings",
            "Split",
            "StartsWith",
            "Substring",
            "ToCharArray",
            "ToLower",
            "ToLowerInvariant",
            "ToUpper",
            "ToUpperInvariant",
            "Trim",
            "TrimEnd",
            "TrimStart",
            "TryCopyTo",
        ],
        Value::Int32(_) | Value::Int64(_) | Value::Double(_) | Value::Bool(_) => &["TryFormat"],
        _ => return false,
    };
    // `IConvertible` shows its methods too.
    let converts = name.len() > 2 && name[..2].eq_ignore_ascii_case("To");
    !converts
        && !COMMON
            .iter()
            .chain(own)
            .any(|known| known.eq_ignore_ascii_case(name))
}

/// Marks an object that takes members it does not have yet.
const OPEN: &str = "__Open";

fn is_hidden(key: &str) -> bool {
    key.starts_with("__")
}

fn version_value(text: String) -> Value {
    let parts: Vec<i32> = text
        .split('.')
        .map(|part| part.parse::<i32>().unwrap_or(0))
        .collect();
    Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String("System.Version".into()),
        ),
        (
            "Major".to_owned(),
            Value::Int32(parts.first().copied().unwrap_or(0)),
        ),
        (
            "Minor".to_owned(),
            Value::Int32(parts.get(1).copied().unwrap_or(0)),
        ),
        (
            "Build".to_owned(),
            Value::Int32(parts.get(2).copied().unwrap_or(-1)),
        ),
        (
            "Revision".to_owned(),
            Value::Int32(parts.get(3).copied().unwrap_or(-1)),
        ),
        ("__Text".to_owned(), Value::String(text.into())),
    ])
}

/// `[type]value`, the subset of `LanguagePrimitives.ConvertTo` the skeleton
/// needs. Failing conversions are refused rather than approximated.
fn cast_in_scope(
    type_name: &str,
    value: Value,
    variables: &Variables,
) -> Result<Value, RuntimeError> {
    if (type_name.eq_ignore_ascii_case("string") || type_name.eq_ignore_ascii_case("system.string"))
        && let Some(ofs) = variables.get("OFS").filter(|v| !v.is_null_like())
    {
        return Ok(Value::String(
            value.to_ps_string_with_separator(&ofs.to_ps_string()),
        ));
    }
    cast_to(type_name, value)
}

fn cast_to(type_name: &str, value: Value) -> Result<Value, RuntimeError> {
    Stage::Types.enter();
    if type_name.eq_ignore_ascii_case("string[]")
        || type_name.eq_ignore_ascii_case("system.string[]")
    {
        if value.is_null_like() || matches!(&value, Value::StringArray(_)) {
            return Ok(value);
        }
        let sequence = value.sequence();
        let items = sequence
            .as_deref()
            .unwrap_or_else(|| std::slice::from_ref(&value));
        return Ok(Value::string_array(
            items.iter().map(|v| Some(v.to_ps_string())),
        ));
    }
    if type_name.eq_ignore_ascii_case("byte[]") || type_name.eq_ignore_ascii_case("System.Byte[]") {
        let items = flatten_value(value).into_iter();
        return Ok(Value::array(
            items
                .map(|item| cast_to("byte", item))
                .collect::<Result<_, _>>()?,
        ));
    }
    if type_name.ends_with("[]") {
        return Ok(match value {
            Value::Array(_) | Value::StringArray(_) => value,
            Value::ArrayList(list) | Value::ObjectList(list) => Value::array(list.items().to_vec()),
            Value::Collection(c) => Value::array(c.items.items().to_vec()),
            other => Value::array(vec![other]),
        });
    }
    match type_name.to_ascii_lowercase().as_str() {
        "management.automation.actionpreference"
        | "system.management.automation.actionpreference" => preferences::cast(&value),
        "management.automation.nativeargumentpassingstyle"
        | "system.management.automation.nativeargumentpassingstyle" => {
            preferences::argument_cast(&value)
        }
        "collections.arraylist" | "system.collections.arraylist" => array_list::cast(value),
        "void" | "system.void" => Ok(Value::AutomationNull),
        "scriptblock" | "system.management.automation.scriptblock" => script_methods::cast(value),
        kind if ps_variable::is_type(kind) => ps_variable::cast(value),
        kind if ps_variable::is_list(kind) => ps_variable::list_cast(&value),
        kind if array_list::is_object_list_type(kind) => Ok(array_list::cast_object_list(value)),
        "cultureinfo" | "globalization.cultureinfo" | "system.globalization.cultureinfo" => {
            globalization::cast_culture(&value)
        }
        "stringcomparison" | "system.stringcomparison" => globalization::cast_comparison(&value),
        "text.normalizationform" | "system.text.normalizationform" => {
            globalization::cast_form(&value)
        }
        "pscustomobject" | "system.management.automation.pscustomobject" => {
            if let Value::Object(entries) = &value
                && hidden_type(&value)
                    .is_some_and(|ty| ty.contains("Hashtable") || ty.contains("Dictionary"))
            {
                let entries = entries.entries();
                return Ok(Value::object(
                    entries
                        .iter()
                        .filter(|(k, _)| !is_hidden(k))
                        .cloned()
                        .collect(),
                ));
            }
            Ok(value)
        }
        "ordered" | "ordereddictionary" | "system.collections.specialized.ordereddictionary" => Ok(
            mark_hashtable(value, "System.Collections.Specialized.OrderedDictionary"),
        ),
        "hashtable" | "system.collections.hashtable" => {
            // A hashtable cast to its own type is still the same object.
            if hidden_type(&value).as_deref() == Some("System.Collections.Hashtable") {
                return Ok(value);
            }
            Ok(mark_hashtable(value, "System.Collections.Hashtable"))
        }
        "int" | "int32" | "system.int32" => Ok(Value::Int32(convert_int32(&value)?)),
        "long" | "int64" | "system.int64" => Ok(Value::Int64(convert_int64(&value)?)),
        "byte" | "system.byte" => u8::try_from(convert_int64(&value)?)
            .map(Value::Byte)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "sbyte" | "system.sbyte" => i8::try_from(convert_int64(&value)?)
            .map(Value::SByte)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "int16" | "short" | "system.int16" => i16::try_from(convert_int64(&value)?)
            .map(Value::Int16)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "uint16" | "ushort" | "system.uint16" => u16::try_from(convert_int64(&value)?)
            .map(Value::UInt16)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "uint32" | "uint" | "system.uint32" => u32::try_from(convert_int64(&value)?)
            .map(Value::UInt32)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "uint64" | "ulong" | "system.uint64" => u64::try_from(convert_int64(&value)?)
            .map(Value::UInt64)
            .map_err(|_| RuntimeError::NotImplemented {
                feature: "integer conversion overflow",
            }),
        "double" | "system.double" => Ok(Value::Double(convert_double(&value)?)),
        "string" | "system.string" => Ok(Value::String(value.to_ps_string())),
        "bool" | "boolean" | "system.boolean" => Ok(Value::Bool(convert_bool(&value))),
        "char" | "system.char" => convert_char(&value),
        "datetime" | "system.datetime" => {
            let text = value.to_string();
            let (year, month, day, hour, minute, second) =
                parse_datetime_text(&text).ok_or(RuntimeError::NotImplemented {
                    feature: "this DateTime input",
                })?;
            Ok(datetime_value(year, month, day, hour, minute, second))
        }
        "version" | "system.version" => Ok(version_value(value.to_string())),
        "switch" | "system.management.automation.switchparameter" => {
            Ok(Value::Bool(convert_bool(&value)))
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "type casts other than to numbers, bool, char, string and pscustomobject",
        }),
    }
}

fn convert_int64(value: &Value) -> Result<i64, RuntimeError> {
    let value = value.base_value();
    match value {
        Value::Null | Value::AutomationNull => Ok(0),
        Value::Bool(value) => Ok(i64::from(*value)),
        Value::Char(unit) => Ok(i64::from(*unit)),
        Value::Int32(value) => Ok(i64::from(*value)),
        Value::Int64(value) => Ok(*value),
        Value::UInt32(value) => Ok(i64::from(*value)),
        Value::Int16(value) => Ok(i64::from(*value)),
        Value::UInt16(value) => Ok(i64::from(*value)),
        Value::Byte(value) => Ok(i64::from(*value)),
        Value::SByte(value) => Ok(i64::from(*value)),
        Value::UInt64(value) => i64::try_from(*value).map_err(|_| RuntimeError::NotImplemented {
            feature: "integer conversion overflow",
        }),
        Value::Double(value) => {
            let rounded = value.round_ties_even();
            if rounded >= i64::MIN as f64 && rounded <= i64::MAX as f64 {
                Ok(rounded as i64)
            } else {
                Err(RuntimeError::NotImplemented {
                    feature: "integer conversion overflow",
                })
            }
        }
        Value::Object(entries) => {
            let entries = entries.entries();
            entries
                .iter()
                .find(|(key, _)| key == "__EnumValue")
                .and_then(|(_, value)| match value {
                    Value::Int64(value) => Some(*value),
                    Value::Int32(value) => Some(i64::from(*value)),
                    _ => None,
                })
                .ok_or(RuntimeError::NotImplemented {
                    feature: "conversion to an integer",
                })
        }
        Value::String(text) => {
            let lossy = text.to_string_lossy();
            match parse_integer_text(&lossy) {
                Some(value) => i64::try_from(value).map_err(|_| RuntimeError::NotImplemented {
                    feature: "integer conversion overflow",
                }),
                None => Err(RuntimeError::Script {
                    id: "InvalidCastFromStringToInteger",
                    category: "InvalidArgument: (:) [], RuntimeException".to_owned(),
                    exception_type: "System.Management.Automation.RuntimeException",
                    message: format!(
                        "Cannot convert value \"{lossy}\" to type \"System.Int32\". Error: \"The input string '{lossy}' was not in a correct format.\""
                    ),
                }),
            }
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "conversion to an integer",
        }),
    }
}

fn convert_int32(value: &Value) -> Result<i32, RuntimeError> {
    i32::try_from(convert_int64(value)?).map_err(|_| RuntimeError::NotImplemented {
        feature: "integer conversion overflow",
    })
}

fn convert_double(value: &Value) -> Result<f64, RuntimeError> {
    let value = value.base_value();
    match value {
        Value::Null | Value::AutomationNull => Ok(0.0),
        Value::Bool(value) => Ok(if *value { 1.0 } else { 0.0 }),
        Value::Char(unit) => Ok(f64::from(*unit)),
        Value::Int32(value) => Ok(f64::from(*value)),
        Value::Int64(value) => Ok(*value as f64),
        Value::UInt32(value) => Ok(f64::from(*value)),
        Value::UInt64(value) => Ok(*value as f64),
        Value::Int16(value) => Ok(f64::from(*value)),
        Value::UInt16(value) => Ok(f64::from(*value)),
        Value::Byte(value) => Ok(f64::from(*value)),
        Value::SByte(value) => Ok(f64::from(*value)),
        Value::Double(value) => Ok(*value),
        Value::String(text) => {
            text.to_string_lossy()
                .trim()
                .parse()
                .map_err(|_| RuntimeError::NotImplemented {
                    feature: "cannot convert a string to a double",
                })
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "conversion to a double",
        }),
    }
}

/// The numeric value Measure-Object uses: numbers, booleans, chars, and
/// numeric strings, with an empty or whitespace-only string counted as zero.
fn measure_number(value: &Value) -> Option<f64> {
    if value.is_null_like() {
        return Some(0.0);
    }
    match value.base_value() {
        Value::String(text) => {
            let text = text.to_string_lossy();
            let text = text.trim();
            if text.is_empty() {
                Some(0.0)
            } else {
                text.parse().ok()
            }
        }
        Value::Decimal(text) | Value::BigInteger(text) => {
            text.to_string_lossy().trim().parse().ok()
        }
        _ => convert_double(value).ok(),
    }
}

/// `[bool]`: an empty string or zero is false, a one-element array uses that
/// element, and any longer array is true.
fn convert_bool(value: &Value) -> bool {
    let value = value.base_value();
    match value {
        Value::Null | Value::AutomationNull => false,
        Value::Bool(value) => *value,
        Value::Char(unit) => *unit != 0,
        Value::Int32(value) => *value != 0,
        Value::Int64(value) => *value != 0,
        Value::UInt32(value) => *value != 0,
        Value::UInt64(value) => *value != 0,
        Value::Int16(value) => *value != 0,
        Value::UInt16(value) => *value != 0,
        Value::Byte(value) => *value != 0,
        Value::SByte(value) => *value != 0,
        Value::Double(value) => *value != 0.0,
        Value::String(text) => !text.is_empty(),
        Value::Array(_)
        | Value::StringArray(_)
        | Value::ArrayList(_)
        | Value::ObjectList(_)
        | Value::Collection(_) => ops::is_true(value),
        Value::Decimal(_)
        | Value::BigInteger(_)
        | Value::ScriptBlock(_)
        | Value::Object(_)
        | Value::Type(_) => true,
        _ => true,
    }
}

fn convert_char(value: &Value) -> Result<Value, RuntimeError> {
    let value = value.base_value();
    match value {
        Value::Char(unit) => Ok(Value::Char(*unit)),
        Value::Int32(value) => {
            u16::try_from(*value)
                .map(Value::Char)
                .map_err(|_| RuntimeError::NotImplemented {
                    feature: "integer out of the char range",
                })
        }
        Value::String(text) if text.len() == 1 => Ok(Value::Char(text.unit(0).unwrap_or_default())),
        _ => Err(RuntimeError::NotImplemented {
            feature: "conversion to a char",
        }),
    }
}

fn parse_integer_text(text: &str) -> Option<i128> {
    let text = text.trim();
    let (negative, body) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let parsed = if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        i128::from_str_radix(hex, 16).ok()?
    } else if let Some(binary) = body.strip_prefix("0b").or_else(|| body.strip_prefix("0B")) {
        i128::from_str_radix(binary, 2).ok()?
    } else {
        body.parse::<i128>().ok()?
    };
    Some(if negative { -parsed } else { parsed })
}

/// `-as` converts when it can and yields `$null` when it cannot; it never
/// raises a conversion error.
fn as_operator(value: &Value, type_value: &Value) -> Result<Value, RuntimeError> {
    let Value::Type(name) = type_value else {
        return Err(RuntimeError::NotImplemented {
            feature: "-as with a non-type right operand",
        });
    };
    let name = name.to_string_lossy();
    match cast_to(&name, value.clone()) {
        Ok(converted) => Ok(converted),
        // `$null` means the value does not convert, not that rpsh cannot tell.
        Err(error @ RuntimeError::NotImplemented { .. }) => Err(error),
        Err(_) => Ok(Value::Null),
    }
}

fn type_is(left: &Value, right: &Value, negate: bool) -> Result<Value, RuntimeError> {
    let left = left.base_value();
    let Value::Type(full) = right else {
        return Err(RuntimeError::NotImplemented {
            feature: "-is / -as with a non-type right operand",
        });
    };
    let left_name: String = match left {
        Value::Object(entries) => {
            let entries = entries.entries();
            entries
                .iter()
                .find(|(key, _)| key == "__TypeName")
                .and_then(|(_, value)| match value {
                    Value::String(text) => Some(text.to_string_lossy()),
                    _ => None,
                })
                .unwrap_or_else(|| left.type_name().to_owned())
        }
        _ => left.type_name().to_owned(),
    };
    let mut same = !left.is_null_like()
        && full.as_ascii().is_some_and(|name| {
            name.eq_ignore_ascii_case(&left_name)
                || name == "System.Object" && !left.is_null_like()
                || name == "System.Array" && matches!(left, Value::Array(_) | Value::StringArray(_))
                || matches!(
                    name,
                    "System.Collections.IList"
                        | "System.Collections.ICollection"
                        | "System.Collections.IEnumerable"
                ) && !(name == "System.Collections.IList"
                    && matches!(left,Value::Collection(c) if c.sync_root.is_some()))
                    && matches!(
                        left,
                        Value::Array(_)
                            | Value::StringArray(_)
                            | Value::ArrayList(_)
                            | Value::ObjectList(_)
                            | Value::Collection(_)
                    )
        });
    if !same
        && let Value::Object(entries) = left
        && let Some((_, Value::Array(bases))) = entries
            .entries()
            .iter()
            .find(|(key, _)| key == "__BaseClasses")
    {
        let wanted = full.to_string_lossy();
        same = bases
            .iter()
            .any(|base| base.to_string().eq_ignore_ascii_case(&wanted));
    }
    if !same && !left.is_null_like() {
        let wanted = full.to_string_lossy();
        same = base_types(left, &left_name)
            .iter()
            .any(|base| base.eq_ignore_ascii_case(&wanted));
    }
    Ok(Value::Bool(if negate { !same } else { same }))
}

/// The base class and interfaces of the common values, beyond their own type.
fn base_types(value: &Value, type_name: &str) -> &'static [&'static str] {
    match value {
        Value::Int32(_)
        | Value::Int64(_)
        | Value::UInt32(_)
        | Value::UInt64(_)
        | Value::Int16(_)
        | Value::UInt16(_)
        | Value::Byte(_)
        | Value::SByte(_)
        | Value::Double(_)
        | Value::Decimal(_)
        | Value::Char(_) => &[
            "System.ValueType",
            "System.IComparable",
            "System.IConvertible",
            "System.IFormattable",
        ],
        Value::Bool(_) => &[
            "System.ValueType",
            "System.IComparable",
            "System.IConvertible",
        ],
        Value::String(_) => &[
            "System.IComparable",
            "System.IConvertible",
            "System.ICloneable",
            "System.Collections.IEnumerable",
        ],
        Value::Array(_) | Value::StringArray(_) => &["System.ICloneable"],
        _ if type_name == "System.Collections.Hashtable" => &[
            "System.Collections.IDictionary",
            "System.Collections.ICollection",
            "System.Collections.IEnumerable",
            "System.ICloneable",
        ],
        _ if type_name == "System.Collections.Specialized.OrderedDictionary" => &[
            "System.Collections.IDictionary",
            "System.Collections.ICollection",
            "System.Collections.IEnumerable",
        ],
        _ => &[],
    }
}

fn number_value(value: &NumberLiteral) -> Value {
    match value {
        NumberLiteral::Int32(value) => Value::Int32(*value),
        NumberLiteral::Int64(value) => Value::Int64(*value),
        NumberLiteral::UInt32(value) => Value::UInt32(*value),
        NumberLiteral::UInt64(value) => Value::UInt64(*value),
        NumberLiteral::Int16(value) => Value::Int16(*value),
        NumberLiteral::UInt16(value) => Value::UInt16(*value),
        NumberLiteral::Byte(value) => Value::Byte(*value),
        NumberLiteral::SByte(value) => Value::SByte(*value),
        NumberLiteral::Decimal(value) => Value::Decimal(value.clone().into()),
        NumberLiteral::Double(value) => Value::Double(*value),
        NumberLiteral::BigInteger(value) => Value::BigInteger(value.clone().into()),
    }
}

/// The type names of a PowerShell object, most specific first. Upstream's
/// `PSObject.TypeNames`. A `[pscustomobject]` is a `PSCustomObject` backed by
/// `System.Object`.
fn pstypenames(fields: &[(String, Value)]) -> Value {
    if let Some((_, names)) = fields.iter().find(|(key, _)| key == "__PSTypeNames") {
        return names.clone();
    }
    if let Some(slot) = help::topics::names_slot(fields) {
        return help::topics::base_names(slot);
    }
    Value::array(vec![
        Value::String("System.Management.Automation.PSCustomObject".into()),
        Value::String("System.Object".into()),
    ])
}

/// The `PSObject` view of an ordered object: `$o.psobject`.
fn psobject_view(value: &Value, entries: &[(String, Value)]) -> Value {
    let properties = entries
        .iter()
        .filter(|(name, _)| !is_hidden(name))
        .map(|(name, property)| {
            Value::object(vec![
                ("Name".to_owned(), Value::String(name.clone().into())),
                (
                    "Value".to_owned(),
                    if name == "Value" {
                        ps_variable::value(value).unwrap_or_else(|| property.clone())
                    } else {
                        property.clone()
                    },
                ),
            ])
        })
        .collect();
    let deferred = help::topics::names_slot(entries)
        .filter(|_| !entries.iter().any(|(k, _)| k == "__PSTypeNames"));
    let mut view = vec![
        (
            "TypeNames".to_owned(),
            deferred.map_or_else(|| pstypenames(entries), |_| Value::Null),
        ),
        ("BaseObject".to_owned(), value.clone()),
        ("Properties".to_owned(), Value::array(properties)),
        ("Members".to_owned(), Value::array(Vec::new())),
        ("Methods".to_owned(), Value::array(Vec::new())),
        ("ExtendedMembers".to_owned(), Value::array(Vec::new())),
        ("AdaptedMembers".to_owned(), Value::array(Vec::new())),
    ];
    if let Some(slot) = deferred {
        view.push(("__DeferredTypeNames".into(), Value::ArrayList(slot.clone())));
    }
    Value::object(view)
}

fn invoke_member(target: &Value, name: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let target = target.base_value();
    if target.is_null_like() {
        return Err(RuntimeError::Script {
            id: "InvokeMethodOnNull",
            category: "InvalidOperation: (:) [], RuntimeException".to_owned(),
            exception_type: "System.Management.Automation.RuntimeException",
            message: "You cannot call a method on a null-valued expression.".to_owned(),
        });
    }
    if name.eq_ignore_ascii_case("ToString")
        && arguments.is_empty()
        && let Value::Double(value) = target
    {
        return Ok(Value::String(rpsh_runtime::clr_double_text(*value).into()));
    }
    if name.eq_ignore_ascii_case("GetType") && arguments.is_empty() {
        return Ok(get_type(target));
    }
    if let Value::InputEnumerator(input) = target
        && let Some(result) = input::method(input, name, arguments.len())
    {
        return result;
    }
    if let Value::ArrayList(list) = target {
        return array_list::method(array_list::Kind::ArrayList, list, name, arguments);
    }
    if let Value::Collection(c) = target {
        return metadata::collection_method(c, name, arguments);
    }
    if let Value::ObjectList(list) = target {
        return array_list::method(array_list::Kind::ObjectList, list, name, arguments);
    }
    if name.eq_ignore_ascii_case("ToString")
        && !matches!(target, Value::String(_) | Value::Object(_))
    {
        return match arguments.first() {
            Some(spec) => {
                let spec = spec.to_string();
                let template = Value::String(format!("{{0:{spec}}}").into());
                Ok(ops::format(&template, target)?)
            }
            None => Ok(Value::String(target.to_string().into())),
        };
    }
    match target {
        Value::String(text) => string_method(text, name, arguments),
        value if let Some(text) = extended_string(value) => string_method(&text, name, arguments),
        Value::Object(object) => {
            if let Some(result) = hashtable::method(object, name, arguments) {
                return result;
            }
            object_method(&object.entries(), name, arguments)
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "method invocation on this type",
        }),
    }
}

fn string_method(text: &PsString, name: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    if name.eq_ignore_ascii_case("ToString") && arguments.is_empty() {
        return Ok(Value::String(text.clone()));
    }
    let units: Vec<u16> = text.units().collect();
    match name.to_ascii_lowercase().as_str() {
        "equals" => string_compare::instance_equals(text, arguments),
        "compareto" => string_compare::compare_to(text, arguments),
        "substring" => string_search::substring(text, arguments),
        "indexof" => string_search::index(text, arguments, false),
        "lastindexof" => string_search::index(text, arguments, true),
        "contains" => string_search::contains(text, arguments),
        "toupper" => globalization::case_method(text, "ToUpper", arguments),
        "toupperinvariant" => globalization::case_method(text, "ToUpperInvariant", arguments),
        "tolower" => globalization::case_method(text, "ToLower", arguments),
        "tolowerinvariant" => globalization::case_method(text, "ToLowerInvariant", arguments),
        "normalize" => globalization::normalization(text, "Normalize", arguments),
        "isnormalized" => globalization::normalization(text, "IsNormalized", arguments),
        "split" => {
            let needle = needle_units(arguments.first())?;
            let mut parts = Vec::new();
            let mut start = 0;
            if needle.is_empty() {
                parts.push(PsString::from_units(units.clone()));
            } else {
                while let Some(at) = find_units(&units[start..], &needle) {
                    parts.push(PsString::from_units(units[start..start + at].to_vec()));
                    start += at + needle.len();
                }
                parts.push(PsString::from_units(units[start..].to_vec()));
            }
            Ok(Value::array(parts.into_iter().map(Value::String).collect()))
        }
        "startswith" => string_search::affix(text, arguments, true),
        "endswith" => string_search::affix(text, arguments, false),
        "trim" | "trimstart" | "trimend" => {
            let mut start = 0;
            let mut end = units.len();
            if !name.eq_ignore_ascii_case("trimend") {
                while start < end {
                    let ch = char::from_u32(u32::from(units[start]))
                        .unwrap_or(char::REPLACEMENT_CHARACTER);
                    if !ch.is_whitespace() {
                        break;
                    }
                    start += 1;
                }
            }
            if !name.eq_ignore_ascii_case("trimstart") {
                while end > start {
                    let ch = char::from_u32(u32::from(units[end - 1]))
                        .unwrap_or(char::REPLACEMENT_CHARACTER);
                    if !ch.is_whitespace() {
                        break;
                    }
                    end -= 1;
                }
            }
            Ok(Value::String(PsString::from_units(
                units[start..end].to_vec(),
            )))
        }
        "padleft" | "padright" => {
            let width = int_argument(arguments.first())?;
            let fill = match arguments.get(1) {
                Some(Value::Char(unit)) => *unit,
                Some(Value::String(text)) => text.unit(0).unwrap_or(b' ' as u16),
                None => b' ' as u16,
                _ => {
                    return Err(RuntimeError::NotImplemented {
                        feature: "this PadLeft/PadRight fill",
                    });
                }
            };
            let width = usize::try_from(width).unwrap_or(0);
            if units.len() >= width {
                return Ok(Value::String(PsString::from_units(units)));
            }
            let padding = vec![fill; width - units.len()];
            let mut result = Vec::with_capacity(width);
            if name.eq_ignore_ascii_case("padleft") {
                result.extend(padding);
                result.extend(units);
            } else {
                result.extend(units);
                result.extend(padding);
            }
            Ok(Value::String(PsString::from_units(result)))
        }
        "insert" => {
            let at = arguments.first().map_or(Ok(0), convert_int32)? as usize;
            let insert = needle_units(arguments.get(1))?;
            let at = at.min(units.len());
            let mut result = Vec::with_capacity(units.len() + insert.len());
            result.extend_from_slice(&units[..at]);
            result.extend(insert);
            result.extend_from_slice(&units[at..]);
            Ok(Value::String(PsString::from_units(result)))
        }
        "remove" => {
            let at = arguments.first().map_or(Ok(0), convert_int32)? as usize;
            let count = match arguments.get(1) {
                Some(value) => convert_int32(value)? as usize,
                None => units.len().saturating_sub(at),
            };
            let at = at.min(units.len());
            let end = (at + count).min(units.len());
            let mut result = Vec::with_capacity(units.len() - (end - at));
            result.extend_from_slice(&units[..at]);
            result.extend_from_slice(&units[end..]);
            Ok(Value::String(PsString::from_units(result)))
        }
        "replace" => {
            let old = needle_units(arguments.first())?;
            let new = needle_units(arguments.get(1))?;
            Ok(Value::String(replace_units(&units, &old, &new)))
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "this string method",
        }),
    }
}

fn object_method(
    entries: &[(String, Value)],
    name: &str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    if let Some(result) = child_process::method(entries, name, arguments) {
        return result;
    }
    if let Some(text) = fs_item::method(entries, name, arguments) {
        return Ok(text);
    }
    if arguments.is_empty() && name.eq_ignore_ascii_case("ToString") {
        if entries.iter().any(|(key, _)| key == "__PSTypeNames") {
            return Ok(entries
                .iter()
                .find(|(key, _)| key == "__Text")
                .map_or_else(|| Value::String("".into()), |(_, v)| v.clone()));
        }
        let text_type = entries.iter().any(|(key,value)| key == "__TypeName" && matches!(value, Value::String(ty) if matches!(ty.as_ascii(), Some(
            globalization::CULTURE_TYPE | globalization::FORM_TYPE | globalization::COMPARISON_TYPE
            | preferences::TYPE | preferences::ARGUMENT_TYPE | "System.Management.Automation.ErrorRecord" | "System.Management.Automation.ErrorCategoryInfo"
            | "System.Management.Automation.ErrorCategory" | "System.Management.Automation.ScopedItemOptions"
            | "System.Guid" | "System.Management.Automation.VerbInfo" | "Microsoft.PowerShell.ExecutionPolicy" | "Microsoft.PowerShell.ExecutionPolicyScope"
        ))));
        if text_type && let Some((_, text)) = entries.iter().find(|(key, _)| key == "__Text") {
            return Ok(text.clone());
        }
    }
    if let Some(table) = environment::table_entries(entries)
        && let [key] = arguments
        && (name.eq_ignore_ascii_case("ContainsKey") || name.eq_ignore_ascii_case("Contains"))
    {
        let key = key.to_string();
        return Ok(Value::Bool(table.iter().any(|(entry, _)| entry == &key)));
    }
    if let Some(result) = wildcards::pattern_method(entries, name, arguments) {
        return result;
    }
    if let Some(encoding) = Encoding::from_entries(entries) {
        match (name.to_ascii_lowercase().as_str(), arguments) {
            ("getpreamble", []) => {
                return Ok(Value::array(
                    encoding
                        .preamble()
                        .iter()
                        .copied()
                        .map(Value::Byte)
                        .collect(),
                ));
            }
            ("getbytes", [Value::String(text)]) => {
                let mut bytes = Vec::new();
                encoding.encode(&text.to_string_lossy(), &mut bytes);
                return Ok(Value::array(bytes.into_iter().map(Value::Byte).collect()));
            }
            ("tostring", []) => return Ok(Value::String(encoding.value().to_string().into())),
            _ => {}
        }
    }
    match name.to_ascii_lowercase().as_str() {
        "tostring"
            if entries.iter().any(|(key, value)| {
                key == "__TypeName"
                    && matches!(value, Value::String(text) if text.to_string_lossy() == "System.TimeSpan")
            }) =>
        {
            let ticks = entries
                .iter()
                .find(|(key, _)| key == "Ticks")
                .and_then(|(_, value)| convert_int64(value).ok())
                .unwrap_or(0);
            Ok(Value::String(format_timespan(ticks).into()))
        }
        "tostring"
            if entries
                .iter()
                .any(|(key, value)| {
                    key == "__TypeName"
                        && matches!(value, Value::String(text) if matches!(
                            text.to_string_lossy().as_str(),
                            "System.Version" | "System.Management.Automation.SemanticVersion"
                        ))
                }) =>
        {
            let text = entries
                .iter()
                .find(|(key, _)| key == "__Text")
                .map_or_else(String::new, |(_, value)| value.to_string());
            Ok(Value::String(text.into()))
        }
        method @ ("tostring"
        | "toshortdatestring"
        | "tolongdatestring"
        | "toshorttimestring"
        | "tolongtimestring")
            if datetime_fields_of(entries).is_some() =>
        {
            let format = match (method, arguments) {
                ("tostring", []) => "G".to_owned(),
                ("tostring", [format]) => match format.to_string() {
                    format if format.is_empty() => "G".to_owned(),
                    format => format,
                },
                ("toshortdatestring", []) => "d".to_owned(),
                ("tolongdatestring", []) => "D".to_owned(),
                ("toshorttimestring", []) => "t".to_owned(),
                ("tolongtimestring", []) => "T".to_owned(),
                _ => {
                    return Err(RuntimeError::NotImplemented {
                        feature: "this object method",
                    });
                }
            };
            let fields = datetime_fields_of(entries).unwrap_or_default();
            Ok(Value::String(format_datetime(fields, &format)?.into()))
        }
        "adddays" if entries.iter().any(|(key, _)| key == "__Year") => {
            let field = |name: &str| -> i32 {
                entries
                    .iter()
                    .find(|(key, _)| key == name)
                    .and_then(|(_, value)| convert_int32(value).ok())
                    .unwrap_or(0)
            };
            let days = int_argument(arguments.first())?;
            let (year, month, day) = add_days_to_date(
                field("__Year"),
                field("__Month"),
                field("__Day"),
                i64::from(days),
            );
            Ok(datetime_value(
                year,
                month,
                day,
                field("__Hour"),
                field("__Minute"),
                field("__Second"),
            ))
        }
        "addhours" | "addminutes" | "addseconds"
            if entries.iter().any(|(key, _)| key == "__Year") =>
        {
            let field = |name: &str| -> i32 {
                entries
                    .iter()
                    .find(|(key, _)| key == name)
                    .and_then(|(_, value)| convert_int32(value).ok())
                    .unwrap_or(0)
            };
            let amount = i64::from(int_argument(arguments.first())?);
            let factor = match name.to_ascii_lowercase().as_str() {
                "addhours" => 3600,
                "addminutes" => 60,
                _ => 1,
            };
            let total = i64::from(field("__Hour")) * 3600
                + i64::from(field("__Minute")) * 60
                + i64::from(field("__Second"))
                + amount * factor;
            let day_delta = total.div_euclid(86_400);
            let seconds = total.rem_euclid(86_400);
            let (year, month, day) = add_days_to_date(
                field("__Year"),
                field("__Month"),
                field("__Day"),
                day_delta,
            );
            Ok(datetime_value(
                year,
                month,
                day,
                (seconds / 3600) as i32,
                (seconds % 3600 / 60) as i32,
                (seconds % 60) as i32,
            ))
        }
        "next" => {
            let raw = entries
                .iter()
                .find(|(key, _)| key == "__Next")
                .map(|(_, value)| value.clone())
                .ok_or(RuntimeError::NotImplemented {
                    feature: "Next on this object",
                })?;
            match arguments.first() {
                Some(maximum) => {
                    let maximum = convert_int32(maximum)?;
                    let raw = convert_int64(&raw)?;
                    Ok(Value::Int32(
                        (raw as f64 / f64::from(i32::MAX) * f64::from(maximum)) as i32,
                    ))
                }
                None => Ok(raw),
            }
        }
        "containskey" => {
            let Some(key) = arguments.first() else {
                return Err(RuntimeError::NotImplemented {
                    feature: "ContainsKey without an argument",
                });
            };
            let key = key.to_string();
            Ok(Value::Bool(
                entries
                    .iter()
                    .any(|(entry, _)| entry.eq_ignore_ascii_case(&key)),
            ))
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "this object method",
        }),
    }
}

fn int_argument(value: Option<&Value>) -> Result<i32, RuntimeError> {
    let value = value.ok_or(RuntimeError::NotImplemented {
        feature: "method argument missing",
    })?;
    convert_int32(value)
}

fn needle_units(value: Option<&Value>) -> Result<Vec<u16>, RuntimeError> {
    match value {
        Some(Value::Char(unit)) => Ok(vec![*unit]),
        Some(Value::String(text)) => Ok(text.units().collect()),
        _ => Err(RuntimeError::NotImplemented {
            feature: "string method argument",
        }),
    }
}

fn find_units(haystack: &[u16], needle: &[u16]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn replace_units(haystack: &[u16], needle: &[u16], replacement: &[u16]) -> PsString {
    if needle.is_empty() {
        return PsString::from_units(haystack.to_vec());
    }
    let mut result = Vec::new();
    let mut at = 0;
    while at < haystack.len() {
        if haystack[at..].starts_with(needle) {
            result.extend_from_slice(replacement);
            at += needle.len();
        } else {
            result.push(haystack[at]);
            at += 1;
        }
    }
    PsString::from_units(result)
}

/// Member enumeration: `$array.Name` yields `Name` from every element.
fn member_enumeration(items: &[Value], name: &str) -> Result<Value, RuntimeError> {
    let mut values = Vec::new();
    let mut found = false;
    for item in items {
        match member(item, name) {
            Ok(Value::Array(more) | Value::StringArray(more)) => {
                values.extend(more.iter().cloned());
                found = true;
            }
            Ok(value) => {
                values.push(value);
                found = true;
            }
            Err(_) => {}
        }
    }
    if found {
        Ok(Value::array(values))
    } else {
        Ok(Value::Null)
    }
}

fn member(value: &Value, name: &str) -> Result<Value, RuntimeError> {
    if name.eq_ignore_ascii_case("Value")
        && let Some(v) = ps_variable::value(value)
    {
        return Ok(v);
    }
    if name.eq_ignore_ascii_case("Value")
        && hidden_type(value).as_deref()
            == Some("System.Management.Automation.PSParameterizedProperty")
    {
        return Ok(value.clone());
    }
    if let Value::ScriptBlock(block) = value {
        if name.eq_ignore_ascii_case("File") {
            return Ok(block.file().cloned().map_or(Value::Null, Value::String));
        }
        if name.eq_ignore_ascii_case("Module") {
            return Ok(match block.environment() {
                rpsh_runtime::ScriptEnvironment::Module(m) => Value::Module(m.clone()),
                _ => Value::Null,
            });
        }
    }
    if let Some(location) = script_methods::location(value, name) {
        return Ok(location);
    }
    let value = value.base_value();
    if let Some(view) = metadata::dictionary_view(value, name) {
        return Ok(view);
    }
    if name.eq_ignore_ascii_case("Parameters")
        && let Some(parameters) = metadata::command_parameters(value)
    {
        return Ok(parameters);
    }
    if let Value::Object(entries) = value
        && (name.eq_ignore_ascii_case("Definition") || name.eq_ignore_ascii_case("ScriptBlock"))
        && let Some((_, Value::ArrayList(source))) = entries
            .entries()
            .iter()
            .find(|(k, _)| k == "__FunctionSource")
        && let Some(Value::ScriptBlock(text)) = source.items().first()
    {
        return Ok(if name.eq_ignore_ascii_case("Definition") {
            Value::String(text.source().clone())
        } else {
            Value::ScriptBlock(text.clone())
        });
    }

    if let Value::Object(entries) = value
        && let Some(result) = events::job_property(&entries.entries(), name)
    {
        return result;
    }

    if let Some(result) = globalization::culture_property(value, name) {
        return result;
    }
    if let Value::Object(entries) = value
        && let Some(table) = environment::table_entries(&entries.entries())
    {
        if let Some((_, value)) = table.iter().find(|(key, _)| key == name) {
            return Ok(value.clone());
        }
        match name.to_ascii_lowercase().as_str() {
            "count" => return Ok(Value::Int32(table.len() as i32)),
            "keys" => {
                return Ok(Value::array(
                    table
                        .iter()
                        .map(|(key, _)| Value::String(key.as_str().into()))
                        .collect(),
                ));
            }
            "values" => return Ok(Value::array(table.iter().map(|(_, v)| v.clone()).collect())),
            _ => {}
        }
    }
    if name.eq_ignore_ascii_case("GetType") {
        return Ok(get_type(value));
    }
    if (name.eq_ignore_ascii_case("Count") || name.eq_ignore_ascii_case("Length"))
        && matches!(value, Value::Null | Value::AutomationNull)
    {
        return Ok(Value::Int32(0));
    }
    match value {
        Value::Null | Value::AutomationNull => Ok(Value::Null),
        Value::Type(full) if name.eq_ignore_ascii_case("FullName") => {
            Ok(Value::String(full.clone()))
        }
        Value::Type(full)
            if name.eq_ignore_ascii_case("Name") || name.eq_ignore_ascii_case("Namespace") =>
        {
            let text = full.to_string_lossy();
            let definition = text
                .split_once("[[")
                .map_or(text.as_str(), |(outer, _)| outer);
            let (namespace, base) = definition.rsplit_once('.').unwrap_or(("", definition));
            if name.eq_ignore_ascii_case("Namespace") {
                return Ok(Value::String(namespace.into()));
            }
            Ok(Value::String(
                base.rsplit('+').next().unwrap_or(base).into(),
            ))
        }
        Value::Type(full) if name.eq_ignore_ascii_case("IsGenericType") => {
            Ok(Value::Bool(full.to_string_lossy().contains('`')))
        }
        Value::String(text) if name.eq_ignore_ascii_case("Length") => {
            Ok(Value::Int32(text.len() as i32))
        }
        Value::ArrayList(list) => array_list::property(array_list::Kind::ArrayList, list, name),
        Value::ObjectList(list) => array_list::property(array_list::Kind::ObjectList, list, name),
        Value::Collection(c) => metadata::collection_property(c, name),
        Value::InputEnumerator(input) if name.eq_ignore_ascii_case("Current") => {
            Ok(input.current().cloned().unwrap_or(Value::Null))
        }
        Value::InputEnumerator(input) => {
            input::check(input)?;
            member_enumeration(input.take_remaining(), name)
        }
        Value::Array(items) | Value::StringArray(items) if name.eq_ignore_ascii_case("Count") => {
            Ok(Value::Int32(items.len() as i32))
        }
        Value::Array(items) | Value::StringArray(items) if name.eq_ignore_ascii_case("Length") => {
            Ok(Value::Int32(items.len() as i32))
        }
        Value::Array(items) | Value::StringArray(items) => {
            member_enumeration(items.as_slice(), name)
        }
        Value::Object(entries) => {
            let entries = entries.entries();
            if let Some(result) = child_process::member(value, &entries, name) {
                return result;
            }
            if let Some(result) = fs_item::member(&entries, name) {
                return result;
            }
            if name.eq_ignore_ascii_case("psobject") || name.eq_ignore_ascii_case("pscustomobject")
            {
                return Ok(psobject_view(value, entries.as_slice()));
            }
            if name.eq_ignore_ascii_case("pstypenames") {
                return Ok(pstypenames(&entries));
            }
            if name.eq_ignore_ascii_case("TypeNames")
                && let Some((_, Value::ArrayList(slot))) =
                    entries.iter().find(|(k, _)| k == "__DeferredTypeNames")
            {
                return Ok(help::topics::base_names(slot));
            }
            if let Some((_, value)) = entries
                .iter()
                .find(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(name))
            {
                return Ok(value.clone());
            }
            let is_datetime = entries.iter().any(|(key, value)| {
                key == "__TypeName"
                    && matches!(value, Value::String(text) if text.to_string_lossy() == "System.DateTime")
            });
            if is_datetime {
                let field = |suffix: &str| -> i32 {
                    entries
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(suffix))
                        .and_then(|(_, value)| convert_int32(value).ok())
                        .unwrap_or(0)
                };
                let (year, month, day) = (field("__Year"), field("__Month"), field("__Day"));
                if name.eq_ignore_ascii_case("DayOfWeek") {
                    const WEEKDAYS: [&str; 7] = [
                        "Sunday",
                        "Monday",
                        "Tuesday",
                        "Wednesday",
                        "Thursday",
                        "Friday",
                        "Saturday",
                    ];
                    let index = (weekday(year, month, day).rem_euclid(7)) as usize;
                    return Ok(Value::String(WEEKDAYS[index].into()));
                }
                if name.eq_ignore_ascii_case("DayOfYear") {
                    let total: i32 = (1..month.max(1))
                        .map(|month| days_in_month(year, month))
                        .sum::<i32>()
                        + day;
                    return Ok(Value::Int32(total));
                }
                if name.eq_ignore_ascii_case("Date") {
                    return Ok(datetime_value(year, month, day, 0, 0, 0));
                }
                if name.eq_ignore_ascii_case("TimeOfDay") {
                    let ticks = i64::from(field("__Hour")) * TICKS_PER_HOUR
                        + i64::from(field("__Minute")) * TICKS_PER_MINUTE
                        + i64::from(field("__Second")) * TICKS_PER_SECOND;
                    return Ok(timespan_value(ticks));
                }
                if let Some((_, value)) = entries
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(&format!("__{name}")))
                {
                    return Ok(value.clone());
                }
            }
            let visible: Vec<&(String, Value)> =
                entries.iter().filter(|(key, _)| !is_hidden(key)).collect();
            if name.eq_ignore_ascii_case("Length") {
                return Ok(Value::Int32(1));
            }
            if name.eq_ignore_ascii_case("Count") {
                let is_dictionary = entries.iter().any(|(key, value)| {
                    key == OPEN
                        || key == "__TypeName"
                            && matches!(value, Value::String(text) if {
                                let name = text.to_string_lossy();
                                name.contains("Dictionary") || name.contains("Hashtable")
                            })
                });
                return Ok(Value::Int32(if is_dictionary {
                    visible.len() as i32
                } else {
                    1
                }));
            }
            if name.eq_ignore_ascii_case("Keys") {
                return Ok(Value::array(
                    visible
                        .iter()
                        .map(|(key, _)| Value::String(key.clone().into()))
                        .collect(),
                ));
            }
            if name.eq_ignore_ascii_case("Values") {
                return Ok(Value::array(
                    visible.iter().map(|(_, value)| value.clone()).collect(),
                ));
            }
            Ok(Value::Null)
        }
        _ if name.eq_ignore_ascii_case("Count") || name.eq_ignore_ascii_case("Length") => {
            Ok(Value::Int32(1))
        }
        _ if lacks_member(value, name) => Ok(Value::Null),
        _ => Err(RuntimeError::NotImplemented {
            feature: "member access other than GetType().FullName / .Name",
        }),
    }
}

#[cfg(test)]
mod tests {
    /// The bindings pwsh 7.7.1 gives the same `-File` arguments.
    #[test]
    fn script_file_arguments_bind_by_name() {
        let source = "param($Name, [int]$Count, [switch]$Sw, $Other = 'def')\n\
            \"$Name $Count $Sw $Other $($args -join ',')\"";
        for (arguments, expected) in [
            (&["-Name", "foo"][..], "foo 0 False def \n"),
            (&["-Sw", "-Name", "x"], "x 0 True def \n"),
            (&["-Name:bar", "-Sw:$false"], "bar 0 False def \n"),
            (&["-Na", "z", "-Co", "4"], "z 4 False def \n"),
            (&["a", "1", "b", "c"], "a 1 False b c\n"),
            (&["-Unknown:5", "z"], " 0 False def -Unknown,5,z\n"),
            (&["-Sw", "false"], "false 0 True def \n"),
            (&["-Name", "-x"], "-x 0 False def \n"),
        ] {
            let arguments: Vec<String> = arguments.iter().map(|a| (*a).to_owned()).collect();
            let mut out = Vec::new();
            super::Engine::new()
                .run_script_with(
                    source,
                    &arguments,
                    Some(std::path::Path::new("s.ps1")),
                    &mut out,
                )
                .unwrap();
            assert_eq!(String::from_utf8(out).unwrap(), expected, "{arguments:?}");
        }
    }

    #[test]
    fn repeated_invocations_rebind_arguments_before_or_after_first_variable_use() {
        let mut engine = super::Engine::new();
        let mut out = Vec::new();
        let path = std::path::Path::new("first.ps1");
        engine
            .run_script_with("", &["unused".into()], Some(path), &mut out)
            .unwrap();
        engine
            .run_script_with(
                "$args.Count; $args[0]; $PSCommandPath",
                &["next".into()],
                None,
                &mut out,
            )
            .unwrap();
        engine
            .run_command_text("$saved=42; $args.Count", &mut out)
            .unwrap();
        engine
            .run_script_with("$saved; $args[0]", &["last".into()], None, &mut out)
            .unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "1\nnext\n{}\n0\n42\nlast\n",
                path.canonicalize()
                    .unwrap_or_else(|_| path.to_owned())
                    .display()
            )
        );
    }

    use super::*;

    fn run(source: &str) -> (Result<i32, EngineError>, String) {
        let mut out = Vec::new();
        let result = Engine::new().run_script(source, &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn runs_an_ast_that_was_parsed_once() {
        let ast = parse("1 + 2 * 3").unwrap();
        let mut out = Vec::new();
        Engine::new().run_ast(&ast, &mut out).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "7\n");
    }

    #[test]
    fn writes_each_statement_value_on_its_own_line() {
        let (result, out) = run("1 + 1\n'a' + 'b'; (1 + 2) * 3; -5; ''");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "2\nab\n9\n-5\n\n");
    }

    #[test]
    fn exit_stops_the_script_and_sets_the_exit_code() {
        let (result, out) = run("1; exit 1 + 2; 2");
        assert_eq!(result.unwrap(), 3);
        assert_eq!(out, "1\n");

        let (result, out) = run("exit");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "");
    }

    #[test]
    fn an_unparsable_script_runs_nothing() {
        let (result, out) = run("1\n2\n1 2");
        assert_eq!(
            result.unwrap_err().missing_feature(),
            Some("syntax error reporting")
        );
        assert_eq!(out, "");
    }

    #[test]
    fn hashtables_index_assign_and_call_methods() {
        let (result, out) =
            run("$h = @{ a = 1 }; $h['a']; $h.b = 2; $h.ContainsKey('B'); $h.Keys -join ','");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "1\nTrue\na,b\n");
    }

    #[test]
    fn as_operator_converts_or_yields_null() {
        let (result, out) = run("'5' -as [int]; 'x' -as [int]; 1 -as [string]");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "5\n1\n");
    }

    #[test]
    fn compound_assignment_and_increment_work() {
        let (result, out) = run("$x = 5; $x -= 2; $x\n\
             $y = 5; $y *= 2; $y\n\
             $z = 5; $z /= 2; $z\n\
             $w = 5; $w %= 2; $w\n\
             $s = 'ab'; $s += 'cd'; $s\n\
             $a = 1, 2; $a += 3; $a\n\
             $n = $null; $n++; $n");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "3\n10\n2.5\n1\nabcd\n1\n2\n3\n1\n");
    }

    #[test]
    fn casts_convert_the_common_types() {
        let (result, out) = run(
            "[int]2.5; [int]3.5; [int]'0x10'; [bool]''; [bool]'false'; [bool]@(0); [string]12; [char]65",
        );
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "2\n4\n16\nFalse\nTrue\nFalse\n12\nA\n");
    }

    #[test]
    fn if_selects_the_first_true_branch() {
        let (result, out) =
            run("$n = 7; if ($n -gt 10) { 'big' } elseif ($n -gt 5) { 'medium' } else { 'small' }");
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "medium\n");

        let (_, out) = run("if (@()) { 'yes' } else { 'no' }; if ('0') { 'yes' } else { 'no' }");
        assert_eq!(out, "no\nyes\n");
    }

    #[test]
    fn loops_support_break_and_continue() {
        let (result, out) = run(
            "$n = 0; while ($true) { $n++; if ($n -ge 3) { break } }; $n\n\
             foreach ($x in 'a', 'b', 'c') { if ($x -eq 'b') { continue }; $x }\n\
             for ($i = 0; $i -lt 3; $i++) { $i }\n\
             do { $n-- } until ($n -le 0)\n$n",
        );
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "3\na\nc\n0\n1\n2\n0\n");
    }

    #[test]
    fn a_label_is_carried_out_of_the_inner_loop() {
        let (result, out) = run(
            ":outer foreach ($a in 1..3) { foreach ($b in 1..3) { if ($b -eq 2) { continue outer }; \"$a$b\" } }",
        );
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out, "11\n21\n31\n");
    }

    #[test]
    fn a_runtime_refusal_keeps_earlier_output() {
        let (result, out) = run("1; 1 + @(2); 3");
        assert_eq!(
            result.unwrap_err().missing_feature(),
            Some("operators on operand types other than numbers and strings")
        );
        assert_eq!(out, "1\n");
    }
}
