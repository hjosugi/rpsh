//! Expand a splatted variable at the invocation site. Upstream PipelineOps.Splat
//! treats IDictionary first and enumerates strings as UTF-16 characters.
use super::{
    BoundArguments, Engine, EngineError, FunctionDef, ScriptException, error_record, hidden_type,
    is_hidden, lookup, parameter_attributes,
};
use rpsh_runtime::{PsString, RuntimeError, Value};
use rpsh_syntax::{ArgumentSeparator, CommandArgument, Parameter};

#[derive(Clone)]
pub(super) enum CallArgument {
    Positional(Value),
    Parameter {
        name: String,
        text: String,
        separator: ArgumentSeparator,
        value: Option<Value>,
        from_hashtable: bool,
    },
}

/// A pipeline evaluates each command name and its arguments, in source order,
/// before it runs any of the stages. Native binding also needs the original
/// quoting, comma spacing and parameter separators.
pub(super) struct PreparedArguments<'a> {
    pub source: &'a [CommandArgument],
    pub expanded: Vec<(Option<&'a CommandArgument>, CallArgument)>,
}

impl PreparedArguments<'_> {
    /// The value given to `-ErrorAction`, if any.
    pub(super) fn error_action(&self) -> Option<String> {
        self.expanded
            .iter()
            .find_map(|(_, argument)| match argument {
                CallArgument::Parameter {
                    name,
                    value: Some(value),
                    ..
                } if name.eq_ignore_ascii_case("ErrorAction")
                    || name.eq_ignore_ascii_case("ea") =>
                {
                    Some(value.to_string())
                }
                _ => None,
            })
    }

    pub(super) fn for_binding(&self) -> impl Iterator<Item = CallArgument> + '_ {
        self.expanded.iter().filter_map(|(source, value)| {
            let end =
                matches!(source, Some(CommandArgument::Parameter { name, .. }) if name == "-");
            (!end).then(|| value.clone())
        })
    }
}

impl CallArgument {
    fn splatted_item(value: Value) -> Self {
        if let Value::String(text) = &value
            && let Some(name) = text.command_parameter_name()
        {
            return Self::Parameter {
                name: name.to_owned(),
                text: text.to_string(),
                separator: ArgumentSeparator::Space,
                value: None,
                from_hashtable: false,
            };
        }
        Self::Positional(value)
    }
}

fn dictionary_parameter_text(name: &str) -> String {
    let trimmed = name.trim_end();
    if trimmed.is_empty() || trimmed.ends_with(':') {
        format!("-{name}")
    } else {
        format!("-{trimmed}:{}", &name[trimmed.len()..])
    }
}

impl Engine {
    pub(super) fn splat(&self, name: &str) -> Vec<CallArgument> {
        let value = lookup(name, &self.variables, !self.last_failed, &self.functions)
            .unwrap_or(Value::Null);
        if let Value::Object(entries) = &value
            && hidden_type(&value)
                .is_some_and(|ty| ty.contains("Hashtable") || ty.contains("Dictionary"))
        {
            let entries = entries.entries();
            return entries
                .iter()
                .filter(|(name, _)| !is_hidden(name))
                .map(|(name, value)| CallArgument::Parameter {
                    text: dictionary_parameter_text(name),
                    name: name.clone(),
                    separator: ArgumentSeparator::Colon,
                    value: Some(value.clone()),
                    from_hashtable: true,
                })
                .collect();
        }
        if let Value::String(text) = &value {
            return text
                .units()
                .map(|unit| CallArgument::Positional(Value::Char(unit)))
                .collect();
        }
        if let Some(items) = value.sequence() {
            return items
                .iter()
                .cloned()
                .map(CallArgument::splatted_item)
                .collect();
        }
        vec![CallArgument::splatted_item(value)]
    }

    pub(super) fn prepare_arguments<'a>(
        &mut self,
        args: &'a [CommandArgument],
    ) -> Result<PreparedArguments<'a>, EngineError> {
        self.check_method_syntax(args)?;
        let mut result = Vec::with_capacity(args.len());
        for arg in args {
            let value = match arg {
                CommandArgument::Splat(name) => {
                    if self.strict_version() > 0 {
                        self.read_variable(name)?;
                    }
                    result.extend(self.splat(name).into_iter().map(|value| (None, value)));
                    continue;
                }
                CommandArgument::Value(expr) => {
                    CallArgument::Positional(self.eval_expression(expr)?)
                }
                CommandArgument::Bareword(word) => {
                    CallArgument::Positional(Value::String(word.as_str().into()))
                }
                CommandArgument::Parameter {
                    name,
                    value,
                    separator,
                } => {
                    let colon = if *separator == ArgumentSeparator::Space {
                        ""
                    } else {
                        ":"
                    };
                    CallArgument::Parameter {
                        name: name.clone(),
                        text: format!("-{name}{colon}"),
                        separator: *separator,
                        value: value
                            .as_ref()
                            .map(|expr| self.eval_expression(expr))
                            .transpose()?,
                        from_hashtable: false,
                    }
                }
            };
            result.push((Some(arg), value));
        }
        Ok(PreparedArguments {
            source: args,
            expanded: result,
        })
    }
}

impl Engine {
    pub(super) fn function_arguments(
        &mut self,
        arguments: &PreparedArguments<'_>,
        function: &FunctionDef,
    ) -> Result<BoundArguments, EngineError> {
        let mut args: Vec<_> = arguments.for_binding().collect();
        args.sort_by_key(|a| {
            matches!(
                a,
                CallArgument::Parameter {
                    from_hashtable: true,
                    ..
                }
            )
        });
        bind_arguments(
            args,
            &function.parameters,
            &function.name,
            function.advanced,
        )
    }
}

/// The arguments of `rpsh -File script.ps1 ...`, where every word that starts
/// with `-` names a parameter.
pub(super) fn script_arguments(args: &[String]) -> Result<Vec<CallArgument>, EngineError> {
    let mut result = Vec::with_capacity(args.len());
    for (index, arg) in args.iter().enumerate() {
        if arg == "--" {
            return Err(EngineError::Runtime(RuntimeError::NotImplemented {
                feature: "`--` in the arguments of a script",
            }));
        }
        let Some(word) = arg.strip_prefix('-').filter(|word| !word.is_empty()) else {
            result.push(CallArgument::Positional(Value::String(arg.as_str().into())));
            continue;
        };
        let (name, value, separator) = match word.split_once(':') {
            // pwsh drops a trailing `-Name:` without complaint.
            Some((_, "")) if index + 1 == args.len() => continue,
            Some((name, value)) => (
                name,
                Some(value).filter(|value| !value.is_empty()),
                ArgumentSeparator::Colon,
            ),
            None => (word, None, ArgumentSeparator::Space),
        };
        let value = value.map(|value| match value.to_ascii_lowercase().as_str() {
            "$true" => Value::Bool(true),
            "$false" => Value::Bool(false),
            _ => Value::String(value.into()),
        });
        result.push(CallArgument::Parameter {
            name: name.to_owned(),
            text: format!("-{name}"),
            separator,
            value,
            from_hashtable: false,
        });
    }
    Ok(result)
}

fn is_switch(parameter: &Parameter) -> bool {
    parameter.type_name.as_deref().is_some_and(|name| {
        [
            "switch",
            "SwitchParameter",
            "System.Management.Automation.SwitchParameter",
        ]
        .iter()
        .any(|switch| name.eq_ignore_ascii_case(switch))
    })
}

/// The common parameters an advanced function acts on: the name, its alias,
/// the preference variable it sets and whether it is a switch.
pub(super) const COMMON: &[(&str, &str, &str, bool)] = &[
    ("Verbose", "vb", "VerbosePreference", true),
    ("Debug", "db", "DebugPreference", true),
    ("ErrorAction", "ea", "ErrorActionPreference", false),
    ("WarningAction", "wa", "WarningPreference", false),
    ("InformationAction", "infa", "InformationPreference", false),
];

/// Common parameters that would change what comes out, and rpsh does not give
/// a function.
const UNSUPPORTED_COMMON: &[(&str, &str)] = &[
    ("ErrorVariable", "ev"),
    ("WarningVariable", "wv"),
    ("InformationVariable", "iv"),
    ("OutVariable", "ov"),
    ("OutBuffer", "ob"),
    ("PipelineVariable", "pv"),
    ("ProgressAction", "proga"),
];

#[derive(Clone, Copy, PartialEq)]
enum Found {
    Declared(usize),
    Common(usize),
    Unsupported,
}

/// A parameter name may be shortened to any unambiguous prefix. The error
/// lists the parameters an ambiguous one could mean.
fn find_parameter(
    parameters: &[Parameter],
    advanced: bool,
    name: &str,
) -> Result<Option<Found>, String> {
    let mut names: Vec<(Found, String, String)> = Vec::new();
    for (index, parameter) in parameters.iter().enumerate() {
        let found = Found::Declared(index);
        names.push((found, parameter.name.clone(), parameter.name.clone()));
        for alias in parameter_attributes::aliases(parameter) {
            names.push((found, alias, parameter.name.clone()));
        }
    }
    if advanced {
        for (index, (full, alias, ..)) in COMMON.iter().enumerate() {
            names.push((Found::Common(index), (*full).into(), (*full).into()));
            names.push((Found::Common(index), (*alias).into(), (*full).into()));
        }
        for (full, alias) in UNSUPPORTED_COMMON {
            names.push((Found::Unsupported, (*full).into(), (*full).into()));
            names.push((Found::Unsupported, (*alias).into(), (*full).into()));
        }
    }
    let lower = name.to_lowercase();
    if let Some((found, ..)) = names.iter().find(|(_, n, _)| n.to_lowercase() == lower) {
        return Ok(Some(*found));
    }
    let mut matches: Vec<(Found, &str)> = Vec::new();
    for (found, candidate, full) in &names {
        if !lower.is_empty()
            && candidate.to_lowercase().starts_with(&lower)
            && !matches.iter().any(|(_, known)| known == full)
        {
            matches.push((*found, full));
        }
    }
    match matches[..] {
        [] => Ok(None),
        [(found, _)] => Ok(Some(found)),
        _ => Err(matches.iter().map(|(_, n)| format!(" -{n}")).collect()),
    }
}

/// The full name of a parameter's type, as binding errors give it.
fn parameter_type_name(parameter: &Parameter) -> Result<&'static str, EngineError> {
    let Some(name) = parameter.type_name.as_deref() else {
        return Ok("System.Object");
    };
    [
        ("object", "System.Object"),
        ("object[]", "System.Object[]"),
        ("string", "System.String"),
        ("string[]", "System.String[]"),
        ("char", "System.Char"),
        ("bool", "System.Boolean"),
        ("byte", "System.Byte"),
        ("int", "System.Int32"),
        ("int[]", "System.Int32[]"),
        ("long", "System.Int64"),
        ("double", "System.Double"),
        ("decimal", "System.Decimal"),
        ("datetime", "System.DateTime"),
        ("hashtable", "System.Collections.Hashtable"),
    ]
    .into_iter()
    .find(|(short, full)| name.eq_ignore_ascii_case(short) || name.eq_ignore_ascii_case(full))
    .map(|(_, full)| full)
    .ok_or(EngineError::Runtime(RuntimeError::NotImplemented {
        feature: "the missing-argument error for a parameter of this type",
    }))
}

pub(super) fn binding_error(command: &str, id: &str, key: &str, values: &[&str]) -> EngineError {
    let message = rpsh_messages::format(key, values);
    let full_id = if command.is_empty() {
        id.to_owned()
    } else {
        format!("{id},{command}")
    };
    let record = error_record(
        &full_id,
        &format!("InvalidArgument: (:) [{command}], ParameterBindingException"),
        "System.Management.Automation.ParameterBindingException",
        &message,
        &message,
    );
    EngineError::Script(ScriptException::new(record))
}

/// Binds the arguments of a call to the declared parameters of `command`.
/// Unrecognized named arguments and their values stay in `$args`, and only
/// standalone positional arguments fill the parameters left unbound. An
/// advanced function refuses both instead, and takes the common parameters,
/// which come first in what is bound.
pub(super) fn bind_arguments(
    args: Vec<CallArgument>,
    parameters: &[Parameter],
    command: &str,
    advanced: bool,
) -> Result<BoundArguments, EngineError> {
    parameter_attributes::check_supported(parameters)?;
    let settings = parameters
        .iter()
        .map(parameter_attributes::settings)
        .collect::<Result<Vec<_>, _>>()?;
    let mut common: Vec<(String, Value)> = Vec::new();
    let mut args = args.into_iter().peekable();
    let mut bound = vec![None; parameters.len()];
    let mut order = Vec::new();
    let mut rest = Vec::new();
    while let Some(arg) = args.next() {
        let (name, text, mut value, separator, from_hashtable) = match arg {
            CallArgument::Positional(value) => {
                rest.push((true, value));
                continue;
            }
            CallArgument::Parameter {
                name,
                text,
                value,
                separator,
                from_hashtable,
            } => (name, text, value, separator, from_hashtable),
        };
        let found = find_parameter(parameters, advanced, &name).map_err(|candidates| {
            binding_error(
                command,
                "AmbiguousParameter",
                "ParameterBinderStrings/AmbiguousParameter",
                &["", &name, "", "", "", "", &candidates],
            )
        })?;
        let found = match found {
            Some(Found::Declared(index)) => Some(index),
            Some(Found::Common(index)) => {
                let (full, _, _, switch) = COMMON[index];
                if switch && separator == ArgumentSeparator::Space {
                    if let Some(word) = value.take() {
                        rest.push((true, word));
                    }
                } else if !switch && value.is_none() {
                    let Some(CallArgument::Positional(next)) = args.next() else {
                        return Err(EngineError::Runtime(RuntimeError::NotImplemented {
                            feature: "a common parameter without its value",
                        }));
                    };
                    value = Some(next);
                }
                common.push((full.to_owned(), value.unwrap_or(Value::Bool(true))));
                continue;
            }
            Some(Found::Unsupported) => {
                return Err(EngineError::Runtime(RuntimeError::NotImplemented {
                    feature: "this common parameter of a function",
                }));
            }
            None if advanced => {
                return Err(binding_error(
                    command,
                    "NamedParameterNotFound",
                    "ParameterBinderStrings/NamedParameterNotFound",
                    &["", &name],
                ));
            }
            None => None,
        };
        if let Some(index) = found {
            let parameter = &parameters[index];
            if let Some((_, explicit)) = &bound[index] {
                if from_hashtable && *explicit {
                    continue;
                }
                return Err(binding_error(
                    command,
                    "ParameterAlreadyBound",
                    "ParameterBinderStrings/ParameterAlreadyBound",
                    &["", &parameter.name],
                ));
            }
            // The parser hands `-Name word` the word; a switch leaves it to
            // the positional parameters.
            if is_switch(parameter)
                && !from_hashtable
                && separator == ArgumentSeparator::Space
                && let Some(word) = value.take()
            {
                rest.push((true, word));
            }
            if value.is_none() && !is_switch(parameter) {
                value = match args.peek() {
                    Some(CallArgument::Positional(next)) => Some(next.clone()),
                    // A word that looks like a parameter but names none of
                    // them is the value.
                    Some(CallArgument::Parameter {
                        name,
                        text,
                        value: None,
                        ..
                    }) if matches!(find_parameter(parameters, advanced, name), Ok(None)) => {
                        Some(Value::String(text.as_str().into()))
                    }
                    _ => {
                        return Err(binding_error(
                            command,
                            "MissingArgument",
                            "ParameterBinderStrings/MissingArgument",
                            &["", &parameter.name, parameter_type_name(parameter)?],
                        ));
                    }
                };
                args.next();
            }
            if is_switch(parameter) && matches!(value, Some(Value::String(_))) {
                return Err(EngineError::Runtime(RuntimeError::NotImplemented {
                    feature: "a string as the value of a switch parameter",
                }));
            }
            bound[index] = Some((value.unwrap_or(Value::Bool(true)), !from_hashtable));
            order.push(index);
            continue;
        }
        rest.push((
            false,
            Value::String(PsString::command_parameter(&text, &name)),
        ));
        let take_next = value.is_none() || separator != ArgumentSeparator::Space;
        if let Some(value) = value {
            rest.push((false, value));
        }
        if take_next
            && matches!(args.peek(), Some(CallArgument::Positional(_)))
            && let Some(CallArgument::Positional(next)) = args.next()
        {
            rest.push((false, next));
        }
    }
    // Once any position is declared, only those parameters take words.
    let mut positions: Vec<usize> = (0..parameters.len())
        .filter(|&index| settings[index].position.is_some())
        .collect();
    positions.sort_by_key(|&index| settings[index].position);
    if positions.is_empty() {
        positions = (0..parameters.len())
            .filter(|&index| !is_switch(&parameters[index]) && !settings[index].remaining)
            .collect();
    }
    let mut slots = positions
        .into_iter()
        .filter(|&index| bound[index].is_none())
        .collect::<Vec<_>>()
        .into_iter();
    let mut unbound = Vec::new();
    for (positional, value) in rest {
        if positional && let Some(index) = slots.next() {
            bound[index] = Some((value, true));
            order.push(index);
        } else {
            unbound.push(value);
        }
    }
    if advanced && !unbound.is_empty() {
        let remaining = (0..parameters.len())
            .find(|&index| settings[index].remaining && bound[index].is_none());
        let Some(index) = remaining else {
            return Err(binding_error(
                command,
                "PositionalParameterNotFound",
                "ParameterBinderStrings/PositionalParameterNotFound",
                &["", &unbound[0].to_string()],
            ));
        };
        bound[index] = Some((Value::array(std::mem::take(&mut unbound)), true));
        order.push(index);
    }
    let named = common
        .into_iter()
        .chain(order.into_iter().map(|index| {
            (
                parameters[index].name.clone(),
                bound[index].take().expect("bound parameter").0,
            )
        }))
        .collect();
    Ok((unbound, named))
}
