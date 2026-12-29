//! `-match`, `-replace` and `-split`. Upstream: `ParserOps` in
//! `System.Management.Automation`.

use rpsh_runtime::regex::{Match, Regex};
use rpsh_runtime::{RuntimeError, ScriptBlock, Value};

use super::{
    Engine, EngineError, Variables, calculated_property_value, convert_int32, mark_hashtable,
    order_hashtable,
};

fn refuse(feature: &'static str) -> RuntimeError {
    RuntimeError::NotImplemented { feature }
}

fn compile(pattern: &str, case_sensitive: bool) -> Result<Regex, RuntimeError> {
    Regex::new(pattern, case_sensitive).map_err(refuse)
}

/// The operands after `-replace` or `-split`: a single value or a collection.
fn arguments(right: &Value) -> Vec<Value> {
    right.sequence().map_or_else(
        || vec![right.clone()],
        |items| items.iter().cloned().collect(),
    )
}

/// On a collection `-match` keeps the matching elements and leaves `$Matches`
/// alone.
pub(super) fn regex_match(
    left: &Value,
    right: &Value,
    case_sensitive: bool,
    negate: bool,
    variables: &mut Variables,
) -> Result<Value, RuntimeError> {
    let regex = compile(&right.to_string(), case_sensitive)?;
    if let Some(items) = left.sequence() {
        let mut kept = Vec::new();
        for item in items.iter() {
            if regex.find(&item.to_string()).is_some() != negate {
                kept.push(item.clone());
            }
        }
        return Ok(Value::array(kept));
    }
    let text = left.to_string();
    let found = regex.find(&text);
    let matched = found.is_some();
    if let Some(found) = found {
        let chars: Vec<char> = text.chars().collect();
        let mut groups: Vec<(String, Value)> = found
            .groups
            .iter()
            .zip(regex.group_names())
            .filter_map(|(span, name)| {
                let (start, end) = (*span)?;
                let value: String = chars[start..end].iter().collect();
                Some((name.clone(), Value::String(value.into())))
            })
            .collect();
        // `$Matches` is a hashtable keyed by group number or name.
        let numbers: Vec<Value> = groups
            .iter()
            .filter(|(name, _)| name.parse::<u32>().is_ok())
            .map(|(name, _)| Value::String(name.as_str().into()))
            .collect();
        if numbers.len() == groups.len() {
            groups = order_hashtable(groups);
        }
        groups.push(("__NumericKeys".to_owned(), Value::array(numbers)));
        variables.insert(
            "Matches".to_owned(),
            mark_hashtable(Value::object(groups), "System.Collections.Hashtable"),
        );
    }
    Ok(Value::Bool(matched != negate))
}

/// The pattern and the replacement operand of `-replace`.
pub(super) fn replacement(right: &Value) -> Result<(String, Value), RuntimeError> {
    let mut operands = arguments(right).into_iter();
    let (Some(pattern), replacement, None) = (operands.next(), operands.next(), operands.next())
    else {
        return Err(refuse("-replace with this number of operands"));
    };
    Ok((
        pattern.to_string(),
        replacement.unwrap_or_else(|| Value::String("".into())),
    ))
}

/// Applies `edit` to a scalar, or to each element of a collection.
fn each(
    left: &Value,
    mut edit: impl FnMut(&str) -> Result<String, EngineError>,
) -> Result<Value, EngineError> {
    let mut one = |value: &Value| Ok(Value::String(edit(&value.to_string())?.into()));
    match left.sequence() {
        Some(items) => Ok(Value::array(
            items
                .iter()
                .map(one)
                .collect::<Result<Vec<_>, EngineError>>()?,
        )),
        None => one(left),
    }
}

pub(super) fn regex_replace(
    left: &Value,
    right: &Value,
    case_sensitive: bool,
) -> Result<Value, RuntimeError> {
    let (pattern, replacement) = replacement(right)?;
    if matches!(replacement, Value::ScriptBlock(_)) {
        return Err(refuse("-replace with a script block here"));
    }
    let regex = compile(&pattern, case_sensitive)?;
    let replacement = replacement.to_string();
    let one =
        |value: &Value| Value::String(regex.replace_all(&value.to_string(), &replacement).into());
    Ok(match left.sequence() {
        Some(items) => Value::array(items.iter().map(one).collect()),
        None => one(left),
    })
}

impl Engine {
    /// `-replace` with a script block: `$_` is the match being replaced.
    pub(super) fn replace_with_block(
        &mut self,
        left: &Value,
        pattern: &str,
        block: &ScriptBlock,
        case_sensitive: bool,
    ) -> Result<Value, EngineError> {
        let regex = compile(pattern, case_sensitive)?;
        each(left, |text| {
            let chars: Vec<char> = text.chars().collect();
            let mut out = String::new();
            let mut copied = 0;
            for found in regex.matches(&chars) {
                out.extend(&chars[copied..found.start]);
                let item = match_value(&regex, &found, &chars);
                let result = calculated_property_value(self, block, &item)?;
                match result.sequence() {
                    Some(values) => {
                        let values: Vec<_> = values.iter().map(ToString::to_string).collect();
                        out.push_str(&values.join(" "));
                    }
                    None => out.push_str(&result.to_string()),
                }
                copied = found.end;
            }
            out.extend(&chars[copied..]);
            Ok(out)
        })
    }
}

/// A `System.Text.RegularExpressions.Match`, with UTF-16 positions.
fn match_value(regex: &Regex, found: &Match, chars: &[char]) -> Value {
    let group = |span: Option<(usize, usize)>, name: &str| {
        let (start, end) = span.unwrap_or_default();
        let units = |slice: &[char]| slice.iter().map(|c| c.len_utf16()).sum::<usize>();
        let value: String = chars[start..end].iter().collect();
        vec![
            ("Success".to_owned(), Value::Bool(span.is_some())),
            ("Name".to_owned(), Value::String(name.into())),
            (
                "Index".to_owned(),
                Value::Int32(units(&chars[..start]) as i32),
            ),
            (
                "Length".to_owned(),
                Value::Int32(units(&chars[start..end]) as i32),
            ),
            ("Value".to_owned(), Value::String(value.as_str().into())),
            ("__Text".to_owned(), Value::String(value.into())),
        ]
    };
    let groups = found
        .groups
        .iter()
        .zip(regex.group_names())
        .map(|(span, name)| Value::object(group(*span, name)))
        .collect();
    let mut properties = vec![("Groups".to_owned(), Value::array(groups))];
    properties.extend(group(Some((found.start, found.end)), "0"));
    Value::object(properties)
}

pub(super) fn regex_split(
    left: &Value,
    right: &Value,
    case_sensitive: bool,
) -> Result<Value, RuntimeError> {
    let operands = arguments(right);
    let Some(first) = operands.first().filter(|_| operands.len() <= 3) else {
        return Err(refuse("-split with this number of operands"));
    };
    if matches!(first, Value::ScriptBlock(_)) {
        return Err(refuse("-split with a script block"));
    }
    let limit = operands.get(1).map(convert_int32).transpose()?.unwrap_or(0);
    let mut pattern = first.to_string();
    let mut case_sensitive = case_sensitive;
    let mut options = String::new();
    let mut simple = false;
    if let Some(value) = operands.get(2) {
        for option in value.to_string().split([',', ' ']) {
            match option.to_ascii_lowercase().as_str() {
                "" | "regexmatch" => {}
                "simplematch" => simple = true,
                "ignorecase" => case_sensitive = false,
                "multiline" => options.push('m'),
                "singleline" => options.push('s'),
                _ => return Err(refuse("this -split option")),
            }
        }
    }
    if simple {
        pattern = pattern
            .chars()
            .flat_map(|ch| {
                let escape = (!ch.is_alphanumeric() && ch != '_').then_some('\\');
                escape.into_iter().chain([ch])
            })
            .collect();
    }
    if !options.is_empty() {
        pattern = format!("(?{options}){pattern}");
    }
    let regex = compile(&pattern, case_sensitive)?;
    // -1 asks for one piece from the end, which is the whole input.
    let limit = match limit {
        -1 => 1,
        negative if negative < 0 => return Err(refuse("-split from the end")),
        count => count as usize,
    };
    let mut parts = Vec::new();
    let inputs = left.sequence().map_or_else(
        || vec![left.to_string()],
        |items| items.iter().map(ToString::to_string).collect(),
    );
    for input in inputs {
        parts.extend(
            regex
                .split(&input, limit)
                .into_iter()
                .map(|text| Value::String(text.into())),
        );
    }
    Ok(Value::array(parts))
}
