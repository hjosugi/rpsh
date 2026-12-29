//! A cmdlet written by hand reads the parameters it knows. Without a check in
//! front, any other one is dropped and the command answers as if it were not
//! there.

use super::command_arguments::{CallArgument, PreparedArguments};
use super::{EngineError, ScriptException, error_record};
use rpsh_runtime::{RuntimeError, Value};
use std::collections::HashMap;
use std::sync::OnceLock;

const HANDLED: &str = include_str!("handled_parameters.tsv");
const PARAMETERS: &str = include_str!("../../../inventory/parameters.tsv");
const DYNAMIC: &str = include_str!("../../../inventory/dynamic-parameters.tsv");

/// The common parameters and their aliases. Those that change no output are
/// accepted wherever they appear.
const COMMON: &[(&str, &str, bool)] = &[
    ("ErrorAction", "ea", true),
    ("WarningAction", "wa", true),
    ("InformationAction", "infa", true),
    ("ProgressAction", "proga", true),
    ("Verbose", "vb", true),
    ("Debug", "db", true),
    ("OutBuffer", "ob", true),
    ("OutVariable", "ov", true),
    ("ErrorVariable", "ev", true),
    ("WarningVariable", "wv", false),
    ("InformationVariable", "iv", false),
    ("PipelineVariable", "pv", false),
];

/// Whether `name`, written in full, is a common parameter, which a cmdlet's
/// own parameter loop passes over.
pub(super) fn is_common(name: &str) -> bool {
    COMMON
        .iter()
        .any(|(common, _, _)| common.eq_ignore_ascii_case(name))
}

struct Parameter {
    name: &'static str,
    aliases: &'static str,
}

struct Cmdlet {
    name: &'static str,
    parameters: Vec<Parameter>,
    handled: &'static str,
    verbatim: &'static str,
}

fn table() -> &'static HashMap<&'static str, Cmdlet> {
    static TABLE: OnceLock<HashMap<&'static str, Cmdlet>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table: HashMap<_, _> = HANDLED
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once('\t'))
            .map(|(lower, row)| {
                let (handled, verbatim) = row.split_once('\t').unwrap_or((row, ""));
                let cmdlet = Cmdlet {
                    name: lower,
                    parameters: Vec::new(),
                    handled,
                    verbatim,
                };
                (lower, cmdlet)
            })
            .collect();
        let rows = |text: &'static str, aliases: Option<usize>| {
            text.lines().skip(1).filter_map(move |line| {
                let columns: Vec<_> = line.split('\t').collect();
                let parameter = Parameter {
                    name: columns.get(1)?,
                    aliases: aliases.and_then(|i| columns.get(i)).copied().unwrap_or(""),
                };
                Some((*columns.first()?, parameter))
            })
        };
        for (command, parameter) in rows(PARAMETERS, Some(4)).chain(rows(DYNAMIC, None)) {
            if let Some(cmdlet) = table.get_mut(command.to_ascii_lowercase().as_str()) {
                cmdlet.name = command;
                cmdlet.parameters.push(parameter);
            }
        }
        table
    })
}

/// What a cmdlet is to be run with once its parameters have passed.
pub(super) struct Passed<'a> {
    /// The arguments, with every parameter name written out in full and the
    /// capturing common parameters taken out.
    pub arguments: PreparedArguments<'a>,
    pub out_variable: Option<String>,
    pub error_variable: Option<String>,
}

fn unknown(cmdlet: &str, name: &str) -> EngineError {
    let message =
        rpsh_messages::format("ParameterBinderStrings/NamedParameterNotFound", &["", name]);
    let class = cmdlet.replace('-', "");
    EngineError::Script(ScriptException::new(error_record(
        &format!("NamedParameterNotFound,Microsoft.PowerShell.Commands.{class}Command"),
        &format!("InvalidArgument: (:) [{cmdlet}], ParameterBindingException"),
        "System.Management.Automation.ParameterBindingException",
        &message,
        &message,
    )))
}

fn refused(feature: &'static str) -> EngineError {
    EngineError::Runtime(RuntimeError::NotImplemented { feature })
}

/// The full name of the parameter `given` names, and whether rpsh acts on it.
fn resolve(cmdlet: &Cmdlet, given: &str) -> Result<(&'static str, bool), EngineError> {
    let handled = |name: &str| cmdlet.handled.split(',').any(|known| known == name);
    let parameters = cmdlet
        .parameters
        .iter()
        .map(|p| (p.name, p.aliases, handled(p.name)))
        .chain(COMMON.iter().copied())
        // `-WhatIf` and `-Confirm` are not in the inventory's lists. A cmdlet
        // that does not act on them may not have them, so they only take part
        // in abbreviation where rpsh acts on them.
        .chain(
            ["WhatIf", "Confirm"]
                .into_iter()
                .filter(|name| handled(name) || name.eq_ignore_ascii_case(given))
                .map(|name| (name, "", handled(name))),
        );
    let exact = |name: &str, aliases: &str| {
        name.eq_ignore_ascii_case(given)
            || aliases
                .split(',')
                .any(|alias| alias.eq_ignore_ascii_case(given))
    };
    if let Some((name, _, ok)) = parameters.clone().find(|(n, a, _)| exact(n, a)) {
        return Ok((name, ok));
    }
    let mut matches = parameters.filter(|(name, _, _)| {
        name.get(..given.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(given))
    });
    match (matches.next(), matches.next()) {
        (Some((name, _, ok)), None) => Ok((name, ok)),
        (Some(_), Some(_)) => Err(refused("an ambiguous parameter name")),
        _ => Err(unknown(cmdlet.name, given)),
    }
}

/// Checks the parameters of a hand-written cmdlet. `None` for a command that
/// binds its own.
pub(super) fn check<'a>(
    lower: &str,
    arguments: &PreparedArguments<'a>,
) -> Result<Option<Passed<'a>>, EngineError> {
    let Some(cmdlet) = table().get(lower) else {
        return Ok(None);
    };
    let mut passed = Passed {
        arguments: PreparedArguments {
            source: arguments.source,
            expanded: Vec::with_capacity(arguments.expanded.len()),
        },
        out_variable: None,
        error_variable: None,
    };
    for (source, argument) in &arguments.expanded {
        let mut argument = argument.clone();
        if let CallArgument::Parameter { name, value, .. } = &mut argument
            && name != "-"
            && name != "?"
        {
            let (full, ok) = resolve(cmdlet, name)?;
            if !ok {
                // `-Switch:$false` asks for nothing.
                if matches!(value, Some(Value::Bool(false))) {
                    continue;
                }
                return Err(refused("this cmdlet parameter"));
            }
            let target = match full {
                "OutVariable" => Some(&mut passed.out_variable),
                "ErrorVariable" => Some(&mut passed.error_variable),
                _ => None,
            };
            if let Some(target) = target {
                let Some(value) = value else {
                    return Err(refused("a variable parameter without a name"));
                };
                *target = Some(value.to_string());
                continue;
            }
            if !cmdlet
                .verbatim
                .split(',')
                .any(|alias| alias.eq_ignore_ascii_case(name))
            {
                *name = full.to_owned();
            }
        }
        passed.arguments.expanded.push((*source, argument));
    }
    Ok(Some(passed))
}
