//! Expand a splatted variable at the invocation site. Upstream PipelineOps.Splat
//! treats IDictionary first and enumerates strings as UTF-16 characters.
use super::{
    BoundArguments, Engine, EngineError, FunctionDef, ScriptException, error_record, hidden_type,
    is_hidden, lookup,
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
        bind_arguments(args, &function.parameters, &function.name)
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

/// A parameter name may be shortened to any unambiguous prefix. The error
/// lists the parameters an ambiguous one could mean.
fn find_parameter(parameters: &[Parameter], name: &str) -> Result<Option<usize>, String> {
    if let Some(index) = parameters
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
    {
        return Ok(Some(index));
    }
    let lower = name.to_lowercase();
    let matches: Vec<_> = parameters
        .iter()
        .enumerate()
        .filter(|(_, p)| !lower.is_empty() && p.name.to_lowercase().starts_with(&lower))
        .collect();
    match matches[..] {
        [] => Ok(None),
        [(index, _)] => Ok(Some(index)),
        _ => Err(matches
            .iter()
            .map(|(_, p)| format!(" -{}", p.name))
            .collect()),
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

fn binding_error(command: &str, id: &str, key: &str, values: &[&str]) -> EngineError {
    let message = rpsh_messages::format(key, values);
    let record = error_record(
        &format!("{id},{command}"),
        &format!("InvalidArgument: (:) [{command}], ParameterBindingException"),
        "System.Management.Automation.ParameterBindingException",
        &message,
        &message,
    );
    EngineError::Script(ScriptException::new(record))
}

/// Binds the arguments of a call to the declared parameters of `command`.
/// Unrecognized named arguments and their values stay in `$args`, and only
/// standalone positional arguments fill the parameters left unbound.
pub(super) fn bind_arguments(
    args: Vec<CallArgument>,
    parameters: &[Parameter],
    command: &str,
) -> Result<BoundArguments, EngineError> {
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
        let found = find_parameter(parameters, &name).map_err(|candidates| {
            binding_error(
                command,
                "AmbiguousParameter",
                "ParameterBinderStrings/AmbiguousParameter",
                &["", &name, "", "", "", "", &candidates],
            )
        })?;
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
                    }) if matches!(find_parameter(parameters, name), Ok(None)) => {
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
    let mut unbound = Vec::new();
    let mut slots = bound
        .iter_mut()
        .enumerate()
        .filter(|(index, slot)| slot.is_none() && !is_switch(&parameters[*index]));
    for (positional, value) in rest {
        if positional && let Some((index, slot)) = slots.next() {
            *slot = Some((value, true));
            order.push(index);
        } else {
            unbound.push(value);
        }
    }
    let named = order
        .into_iter()
        .map(|index| {
            (
                parameters[index].name.clone(),
                bound[index].take().expect("bound parameter").0,
            )
        })
        .collect();
    Ok((unbound, named))
}
