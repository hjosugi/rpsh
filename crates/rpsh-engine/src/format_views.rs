//! The objects that have their own format view, drawn as one run, and what the
//! `Format-*` cmdlets share. Upstream:
//! `src/System.Management.Automation/FormatAndOutput`.

use std::cell::Cell;

use rpsh_runtime::{PsString, RuntimeError, ScriptBlock, Value};

use super::{
    Engine, EngineError, ScriptException, calculated_property_value, errors, format_custom,
    format_hex, format_value_group, format_wide, group_info, hidden_type, is_hidden, member,
    visible_entries,
};

const SESSION: &str = "__FormatSession";
const ENTRY: &str = "Microsoft.PowerShell.Commands.Internal.Format.FormatEntryData";
/// `$FormatEnumerationLimit` at its default.
const ENUMERATION_LIMIT: usize = 4;
const HOST_WIDTH: usize = 79;

#[derive(Clone, Copy, PartialEq)]
enum View {
    Hex,
    Wide(i64),
    Custom(i64),
}

fn entry_field(value: &Value, name: &str) -> Option<Value> {
    let Value::Object(object) = value else {
        return None;
    };
    object
        .entries()
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, value)| value.clone())
}

fn view(value: &Value) -> Option<View> {
    match hidden_type(value)?.as_str() {
        format_hex::TYPE_NAME => Some(View::Hex),
        ENTRY => {
            let session = match entry_field(value, SESSION)? {
                Value::Int64(session) => session,
                _ => return None,
            };
            if entry_field(value, format_custom::LINES).is_some() {
                return Some(View::Custom(session));
            }
            entry_field(value, format_wide::CELL).map(|_| View::Wide(session))
        }
        _ => None,
    }
}

pub(super) fn supported(value: &Value) -> bool {
    view(value).is_some()
}

/// Draw a stream that holds view objects: what precedes the first run of
/// one view, the run, then whatever follows it.
pub(super) fn group(input: &[Value], width: usize) -> Option<String> {
    let (start, kind) = input
        .iter()
        .enumerate()
        .find_map(|(index, value)| Some((index, view(value)?)))?;
    let end = input[start..]
        .iter()
        .position(|value| view(value) != Some(kind))
        .map_or(input.len(), |length| start + length);
    let mut text = format_value_group(&input[..start], width);
    text.push_str(&match kind {
        View::Hex => format_hex::render(&input[start..end], width),
        View::Wide(_) => format_wide::render(&input[start..end], width)?,
        View::Custom(_) => format_custom::render(&input[start..end], custom_width(width)),
    });
    text.push_str(&format_value_group(&input[end..], width));
    Some(text)
}

thread_local! {
    static WIDTH_GIVEN: Cell<bool> = const { Cell::new(false) };
}

/// Runs `draw`, telling it whether the user chose the width.
pub(super) fn sized<T>(given: bool, draw: impl FnOnce() -> T) -> T {
    let before = WIDTH_GIVEN.replace(given);
    let out = draw();
    WIDTH_GIVEN.set(before);
    out
}

/// The custom view wraps at the console's width and at `-Width`, not at the
/// width that text output has by default.
fn custom_width(width: usize) -> usize {
    if width == HOST_WIDTH || WIDTH_GIVEN.get() {
        width
    } else {
        usize::MAX
    }
}

/// Tells the output of one `Format-*` call from the next.
pub(super) fn next_session() -> i64 {
    thread_local! { static SESSIONS: Cell<i64> = const { Cell::new(0) }; }
    SESSIONS.with(|session| {
        session.set(session.get() + 1);
        session.get()
    })
}

/// One object of a format run, holding what its view draws.
pub(super) fn entry(session: i64, mut fields: Vec<(String, Value)>) -> Value {
    fields.push(("__TypeName".into(), Value::String(ENTRY.into())));
    fields.push((SESSION.into(), Value::Int64(session)));
    Value::object(fields)
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

pub(super) fn error(
    id: &str,
    command: &str,
    category: &str,
    exception_type: &str,
    message: &str,
) -> EngineError {
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},Microsoft.PowerShell.Commands.{command}"),
        category,
        exception,
        message,
        Value::Null,
    )))
}

pub(super) fn column_range_error(column: i32) -> EngineError {
    error(
        "ParameterArgumentValidationError",
        "FormatWideCommand",
        "InvalidData: (:) [Format-Wide], ParameterBindingValidationException",
        "System.Management.Automation.ParameterBindingValidationException",
        &format!(
            "Cannot validate argument on parameter 'Column'. The {column} argument is less than the minimum allowed range of 1. Supply an argument that is greater than or equal to 1 and then try the command again."
        ),
    )
}

/// How the format system treats one input object.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// Written out of band, as itself.
    Scalar,
    /// A `[pscustomobject]` or a class instance: only its own properties.
    Custom,
    Dictionary,
    /// A .NET type that may have properties or views rpsh does not model.
    Typed,
}

pub(super) fn shape(value: &Value) -> Result<Shape, EngineError> {
    match value.base_value() {
        Value::String(_)
        | Value::Bool(_)
        | Value::Char(_)
        | Value::Int16(_)
        | Value::Int32(_)
        | Value::Int64(_)
        | Value::UInt16(_)
        | Value::UInt32(_)
        | Value::UInt64(_)
        | Value::Byte(_)
        | Value::SByte(_)
        | Value::Double(_)
        | Value::Decimal(_)
        | Value::BigInteger(_) => Ok(Shape::Scalar),
        Value::Object(entries) => {
            let entries = entries.entries();
            if entries.iter().any(|(key, _)| key == "__Class") {
                return Ok(Shape::Custom);
            }
            Ok(match hidden_type(value).as_deref() {
                None
                | Some(
                    "System.Management.Automation.PSCustomObject"
                    | group_info::TYPE_NAME
                    | group_info::NO_ELEMENT,
                ) => Shape::Custom,
                Some(
                    "System.Collections.Hashtable"
                    | "System.Collections.Specialized.OrderedDictionary",
                ) => Shape::Dictionary,
                Some(_) => Shape::Typed,
            })
        }
        _ => Err(refuse("formatting this value")),
    }
}

pub(super) fn dictionary_keys(value: &Value) -> Vec<Value> {
    match value {
        Value::Object(entries) => {
            let entries = entries.entries();
            visible_entries(&entries)
                .into_iter()
                .map(|(key, _)| Value::String(key.as_str().into()))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The property a view shows when none is named: a name, id or key, else the
/// first one.
pub(super) fn default_value(item: &Value) -> Result<Value, EngineError> {
    let Value::Object(entries) = item else {
        return Err(refuse("the default property of this value"));
    };
    let entries = entries.entries();
    let names: Vec<&String> = entries
        .iter()
        .map(|(key, _)| key)
        .filter(|key| !is_hidden(key))
        .collect();
    let lower: Vec<String> = names.iter().map(|name| name.to_ascii_lowercase()).collect();
    let exact = |wanted: &str| lower.iter().position(|name| name == wanted);
    let suffix = |wanted: &str| lower.iter().position(|name| name.ends_with(wanted));
    let index = exact("name")
        .or_else(|| exact("id"))
        .or_else(|| exact("key"))
        .or_else(|| suffix("key"))
        .or_else(|| suffix("name"))
        .or_else(|| suffix("id"))
        .unwrap_or(0);
    let Some(name) = names.get(index) else {
        return Err(refuse("formatting an object without properties"));
    };
    Ok(member(item, name)?)
}

/// A value as a view's cell shows it.
pub(super) fn cell_text(value: &Value) -> Result<PsString, EngineError> {
    let scalar = |value: &Value| -> Result<PsString, EngineError> {
        match value.base_value() {
            Value::Null | Value::AutomationNull => Ok("".into()),
            Value::ScriptBlock(block) => Ok(block.source().clone()),
            Value::Object(entries) => {
                let entries = entries.entries();
                match hidden_type(value).as_deref() {
                    None | Some("System.Management.Automation.PSCustomObject")
                        if !entries.iter().any(|(key, _)| key == "__Class") =>
                    {
                        Ok(value.to_ps_string())
                    }
                    Some("System.Guid" | "System.Version" | "System.TimeSpan") => {
                        Ok(value.to_ps_string())
                    }
                    _ => Err(refuse("showing this object in a view")),
                }
            }
            Value::Array(_)
            | Value::StringArray(_)
            | Value::ArrayList(_)
            | Value::ObjectList(_)
            | Value::Collection(_)
            | Value::InputEnumerator(_)
            | Value::Module(_) => Err(refuse("showing this collection in a view")),
            _ => Ok(value.to_ps_string()),
        }
    };
    let items = match value {
        Value::Array(items) | Value::StringArray(items) => items.to_vec(),
        Value::ArrayList(list) | Value::ObjectList(list) => list.items().to_vec(),
        _ => return scalar(value),
    };
    let mut parts = Vec::new();
    for item in items.iter().take(ENUMERATION_LIMIT) {
        parts.push(if item.is_null_like() {
            "$null".to_owned()
        } else {
            scalar(item)?.to_string_lossy()
        });
    }
    let more = if items.len() > ENUMERATION_LIMIT {
        "…"
    } else {
        ""
    };
    Ok(format!("{{{}{more}}}", parts.join(", ")).into())
}

/// A `-Property` entry: a name, which may be a wildcard, or a script block.
pub(super) enum Selector {
    Name(String),
    Script(ScriptBlock),
}

impl Selector {
    pub(super) fn new(value: Value, command: &str) -> Result<Self, EngineError> {
        match value {
            Value::String(name) => Ok(Self::Name(name.to_string_lossy())),
            Value::ScriptBlock(block) => Ok(Self::Script(block)),
            Value::Array(ref items) | Value::StringArray(ref items) if items.len() == 1 => {
                Self::new(items[0].clone(), command)
            }
            Value::Array(_) | Value::StringArray(_) => {
                let type_name = "System.Object[]";
                Err(error(
                    "DictionaryKeyUnknownType",
                    command,
                    &format!(
                        "InvalidArgument: (:) [{}], NotSupportedException",
                        command_name(command)
                    ),
                    "System.NotSupportedException",
                    &format!(
                        "Cannot convert {type_name} to one of the following types {{System.String, System.Management.Automation.ScriptBlock}}."
                    ),
                ))
            }
            Value::Object(ref entries) if shape(&value)? == Shape::Dictionary => {
                let mut block = None;
                for (key, slot) in visible_entries(&entries.entries()) {
                    match (key.to_ascii_lowercase().as_str(), slot) {
                        ("e" | "expression", Value::ScriptBlock(found)) => {
                            block = Some(Self::Script(found.clone()));
                        }
                        ("e" | "expression", Value::String(name)) => {
                            block = Some(Self::Name(name.to_string_lossy()));
                        }
                        _ => return Err(refuse("this calculated property key")),
                    }
                }
                block.ok_or_else(|| refuse("a calculated property without an expression"))
            }
            _ => Err(refuse("this -Property value")),
        }
    }

    pub(super) fn value(
        &self,
        engine: &mut Engine,
        item: &Value,
        shape: Shape,
    ) -> Result<Value, EngineError> {
        let name = match self {
            Self::Script(block) => return calculated_property_value(engine, block, item),
            Self::Name(name) => name,
        };
        let Value::Object(entries) = item else {
            return Err(refuse("a property of this value"));
        };
        let entries = entries.entries();
        let wildcard = name.contains(['*', '?', '[']);
        if wildcard && shape != Shape::Custom {
            return Err(refuse("a property wildcard on this type"));
        }
        let found = visible_entries(&entries).into_iter().find(|(key, _)| {
            if wildcard {
                super::ops::wildcard_match(key, name, false)
            } else {
                key.eq_ignore_ascii_case(name)
            }
        });
        match found {
            Some((key, _)) => Ok(member(item, key)?),
            // A missing property of a .NET type may only be missing here.
            None if shape == Shape::Custom => Ok(Value::Null),
            None => Err(refuse("this property of a .NET object")),
        }
    }
}

fn command_name(class: &str) -> &'static str {
    match class {
        "FormatWideCommand" => "Format-Wide",
        _ => "Format-Custom",
    }
}
