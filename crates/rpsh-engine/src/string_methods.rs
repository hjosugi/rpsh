//! `System.String` overloads that pick their meaning from the argument types:
//! a one-character string is a `char`, a number is a `char` for a separator or
//! a trim set and a count after one.
use super::{
    convert_int32, flatten_value, globalization, hidden_type,
    method_error::{self, argument_error, nonnegative},
    overload_error,
};
use rpsh_runtime::{PsString, RuntimeError, Value, culture::StringComparison};

pub(super) const SPLIT_OPTIONS: &str = "System.StringSplitOptions";

fn refused() -> RuntimeError {
    RuntimeError::NotImplemented {
        feature: "this string method argument",
    }
}

pub(super) fn split_options(bits: i32) -> Value {
    let text = match bits {
        0 => "None",
        1 => "RemoveEmptyEntries",
        2 => "TrimEntries",
        _ => "RemoveEmptyEntries, TrimEntries",
    };
    Value::object(vec![
        ("__TypeName".into(), Value::String(SPLIT_OPTIONS.into())),
        ("__Text".into(), Value::String(text.into())),
        ("__EnumValue".into(), Value::Int32(bits)),
        ("value__".into(), Value::Int32(bits)),
    ])
}

pub(super) fn split_options_member(name: &str) -> Option<Value> {
    let bits = match name.to_ascii_lowercase().as_str() {
        "none" => 0,
        "removeemptyentries" => 1,
        "trimentries" => 2,
        _ => return None,
    };
    Some(split_options(bits))
}

/// The bits of a `StringSplitOptions` value, and of nothing else.
pub(super) fn split_bits(value: &Value) -> Option<i32> {
    let Value::Object(entries) = value else {
        return None;
    };
    if hidden_type(value).as_deref() != Some(SPLIT_OPTIONS) {
        return None;
    }
    entries
        .entries()
        .iter()
        .find(|(key, _)| key == "__EnumValue")
        .and_then(|(_, bits)| convert_int32(bits).ok())
}

/// An options argument, which also converts from a name or a number.
fn parse_options(value: &Value) -> Result<i32, RuntimeError> {
    if let Some(bits) = split_bits(value) {
        return Ok(bits);
    }
    if let Value::String(text) = value {
        let mut bits = 0;
        for word in text.to_string_lossy().split(',') {
            bits |= split_options_member(word.trim())
                .as_ref()
                .and_then(split_bits)
                .ok_or_else(refused)?;
        }
        return Ok(bits);
    }
    Err(refused())
}

fn is_integer(value: &Value) -> bool {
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
    )
}

/// The one UTF-16 unit `value` converts to, if it converts to a `char`.
fn char_of(value: &Value) -> Option<u16> {
    match value {
        Value::Char(unit) => Some(*unit),
        Value::String(text) if text.len() == 1 => text.unit(0),
        value if is_integer(value) => u16::try_from(convert_int32(value).ok()?).ok(),
        _ => None,
    }
}

fn is_white(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(char::is_whitespace)
}

fn trim_range(units: &[u16], set: &[u16], start: bool, end: bool) -> std::ops::Range<usize> {
    let drop = |unit: u16| {
        if set.is_empty() {
            is_white(unit)
        } else {
            set.contains(&unit)
        }
    };
    let mut low = 0;
    let mut high = units.len();
    if start {
        while low < high && drop(units[low]) {
            low += 1;
        }
    }
    if end {
        while high > low && drop(units[high - 1]) {
            high -= 1;
        }
    }
    low..high
}

fn owned(units: &[u16]) -> PsString {
    PsString::from_units(units.to_vec())
}

/// `Trim`, `TrimStart` and `TrimEnd`. No characters means white space.
pub(super) fn trim(
    units: &[u16],
    method: &str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    let set = match arguments {
        [] => Vec::new(),
        [value] if value.is_null_like() => Vec::new(),
        [Value::String(text)] => text.units().collect(),
        [value @ (Value::Array(_) | Value::StringArray(_))] => flatten_value(value.clone())
            .iter()
            .map(|item| char_of(item).ok_or_else(refused))
            .collect::<Result<_, _>>()?,
        values => {
            let display = match method {
                "trimstart" => "TrimStart",
                "trimend" => "TrimEnd",
                _ => "Trim",
            };
            values
                .iter()
                .map(|value| {
                    char_of(value).ok_or_else(|| {
                        let why = format!(
                            "Cannot convert value \"{value}\" to type \"System.Char\". Error: \"String must be exactly one character long.\""
                        );
                        argument_error(
                            display,
                            "trimChars",
                            "System.Char",
                            &value.to_string(),
                            &why,
                        )
                    })
                })
                .collect::<Result<_, _>>()?
        }
    };
    let range = trim_range(units, &set, method != "trimend", method != "trimstart");
    Ok(Value::String(owned(&units[range])))
}

enum Separator {
    White,
    Chars(Vec<u16>),
    /// A `string` or `string[]` separator; the flag marks the array, which has
    /// no overload without options.
    Strings(Vec<Vec<u16>>, bool),
}

impl Separator {
    fn bind(value: Option<&Value>) -> Result<Self, RuntimeError> {
        Ok(match value {
            None => Self::White,
            Some(value) if value.is_null_like() => Self::White,
            Some(Value::String(text)) if text.len() != 1 => {
                Self::Strings(vec![text.units().collect()], false)
            }
            Some(Value::Array(items)) if items.iter().all(|i| matches!(i, Value::Char(_))) => {
                if items.is_empty() {
                    Self::White
                } else {
                    Self::Chars(items.iter().filter_map(char_of).collect())
                }
            }
            Some(Value::StringArray(items)) => Self::Strings(
                items
                    .iter()
                    .map(|item| item.to_ps_string().units().collect())
                    .collect(),
                true,
            ),
            Some(value) => Self::Chars(vec![char_of(value).ok_or_else(refused)?]),
        })
    }

    /// Where the next separator at or after `from` starts, and its length.
    fn find(&self, units: &[u16], from: usize) -> Option<(usize, usize)> {
        (from..units.len()).find_map(|at| {
            let length = match self {
                Self::White => is_white(units[at]).then_some(1),
                Self::Chars(set) => set.contains(&units[at]).then_some(1),
                Self::Strings(words, _) => words
                    .iter()
                    .find(|word| !word.is_empty() && units[at..].starts_with(word))
                    .map(Vec::len),
            };
            length.map(|length| (at, length))
        })
    }
}

/// `String.Split`, returning `string[]` as .NET does.
pub(super) fn split(units: &[u16], arguments: &[Value]) -> Result<Value, RuntimeError> {
    // Several `char` arguments are `params char[]`.
    if arguments.len() > 1 && arguments.iter().all(|a| matches!(a, Value::Char(_))) {
        return split(units, &[Value::array(arguments.to_vec())]);
    }
    let separator = Separator::bind(arguments.first())?;
    let array = matches!(separator, Separator::Strings(_, true));
    let (count, bits) = match arguments {
        [] => (None, 0),
        [_] if array => return Err(refused()),
        [_] => (None, 0),
        [_, second] if array || split_bits(second).is_some() => (None, parse_options(second)?),
        [_, second] => (Some(second), 0),
        [_, second, third] => (Some(second), parse_options(third)?),
        _ => return Err(overload_error("Split", arguments.len())),
    };
    let count = match count {
        None => None,
        Some(value) => {
            let count = method_error::integer("Split", "count", value)?;
            Some(usize::try_from(count).map_err(|_| {
                method_error::invocation(
                    "ArgumentOutOfRangeException",
                    "Split",
                    arguments.len(),
                    &nonnegative("count", i64::from(count)),
                )
            })?)
        }
    };
    let remove = bits & 1 != 0;
    let piece = |range: std::ops::Range<usize>| {
        let part = &units[range];
        if bits & 2 != 0 {
            &part[trim_range(part, &[], true, true)]
        } else {
            part
        }
    };
    let mut parts: Vec<PsString> = Vec::new();
    let push = |parts: &mut Vec<PsString>, part: &[u16]| {
        if !(remove && part.is_empty()) {
            parts.push(owned(part));
        }
    };
    let limit = count.unwrap_or(usize::MAX);
    let mut start = 0;
    if limit > 0 {
        while parts.len() + 1 < limit {
            let Some((at, length)) = separator.find(units, start) else {
                break;
            };
            push(&mut parts, piece(start..at));
            start = at + length;
        }
        // The last part is the rest of the string, less any entries that are
        // to be removed from its front.
        if remove && limit > 1 && parts.len() + 1 >= limit {
            while let Some((at, length)) = separator.find(units, start) {
                if !piece(start..at).is_empty() {
                    break;
                }
                start = at + length;
            }
        }
        push(&mut parts, piece(start..units.len()));
    }
    Ok(Value::string_array(parts.into_iter().map(Some)))
}

fn upper(unit: u16) -> u16 {
    let Some(character) = char::from_u32(u32::from(unit)) else {
        return unit;
    };
    let mut mapped = character.to_uppercase();
    match (mapped.next(), mapped.next()) {
        (Some(single), None) => u16::try_from(u32::from(single)).unwrap_or(unit),
        _ => unit,
    }
}

fn replace_all(units: &[u16], old: &[u16], new: &[u16], ignore_case: bool) -> PsString {
    let matches = |at: usize| {
        units.get(at..at + old.len()).is_some_and(|window| {
            window
                .iter()
                .zip(old)
                .all(|(a, b)| a == b || ignore_case && upper(*a) == upper(*b))
        })
    };
    let mut result = Vec::new();
    let mut at = 0;
    while at < units.len() {
        if matches(at) {
            result.extend_from_slice(new);
            at += old.len();
        } else {
            result.push(units[at]);
            at += 1;
        }
    }
    PsString::from_units(result)
}

pub(super) fn replace(units: &[u16], arguments: &[Value]) -> Result<Value, RuntimeError> {
    let (old, new, comparison) = match arguments {
        [old, new] => (old, new, None),
        [old, new, comparison] => (old, new, Some(comparison)),
        [_, _, _, _] => return Err(refused()),
        _ => return Err(overload_error("Replace", arguments.len())),
    };
    // `Replace(char, char)`.
    if comparison.is_none()
        && (matches!(old, Value::Char(_)) || is_integer(old) || old.is_null_like())
    {
        let old = char_of(old).unwrap_or(0);
        let new = char_of(new).ok_or_else(refused)?;
        return Ok(Value::String(replace_all(units, &[old], &[new], false)));
    }
    let ignore_case = match comparison {
        None => false,
        Some(value) => match globalization::comparison("Replace", value)? {
            StringComparison::Ordinal => false,
            StringComparison::OrdinalIgnoreCase => true,
            _ => return Err(refused()),
        },
    };
    let old: Vec<u16> = old.to_ps_string().units().collect();
    if old.is_empty() {
        return Err(method_error::invocation(
            "ArgumentException",
            "Replace",
            arguments.len(),
            "The value cannot be an empty string. (Parameter 'oldValue')",
        ));
    }
    let new: Vec<u16> = new.to_ps_string().units().collect();
    Ok(Value::String(replace_all(units, &old, &new, ignore_case)))
}

fn out_of_range(method: &str, count: usize, detail: &str) -> RuntimeError {
    method_error::invocation("ArgumentOutOfRangeException", method, count, detail)
}

pub(super) fn insert(units: &[u16], arguments: &[Value]) -> Result<Value, RuntimeError> {
    let [at, text] = arguments else {
        return Err(overload_error("Insert", arguments.len()));
    };
    let at = method_error::integer("Insert", "startIndex", at)?;
    let Some(index) = usize::try_from(at).ok().filter(|at| *at <= units.len()) else {
        // .NET reports the index as unsigned.
        let shown = at as u32;
        return Err(out_of_range(
            "Insert",
            2,
            &format!(
                "startIndex ('{shown}') must be less than or equal to '{}'. (Parameter 'startIndex')\nActual value was {shown}.",
                units.len()
            ),
        ));
    };
    let mut result = units[..index].to_vec();
    result.extend(text.to_ps_string().units());
    result.extend_from_slice(&units[index..]);
    Ok(Value::String(PsString::from_units(result)))
}

pub(super) fn remove(units: &[u16], arguments: &[Value]) -> Result<Value, RuntimeError> {
    let length = units.len() as i64;
    let (at, count) = match arguments {
        [at] => {
            let at = i64::from(method_error::integer("Remove", "startIndex", at)?);
            if at < 0 {
                return Err(out_of_range(
                    "Remove",
                    1,
                    "StartIndex cannot be less than zero. (Parameter 'startIndex')",
                ));
            }
            if at > length {
                return Err(out_of_range(
                    "Remove",
                    1,
                    "startIndex cannot be larger than length of string. (Parameter 'startIndex')",
                ));
            }
            (at, length - at)
        }
        [at, count] => {
            let at = i64::from(method_error::integer("Remove", "startIndex", at)?);
            let count = i64::from(method_error::integer("Remove", "count", count)?);
            if at < 0 {
                return Err(out_of_range("Remove", 2, &nonnegative("startIndex", at)));
            }
            if count < 0 {
                return Err(out_of_range("Remove", 2, &nonnegative("count", count)));
            }
            if count > length - at {
                return Err(out_of_range(
                    "Remove",
                    2,
                    &format!(
                        "count ('{count}') must be less than or equal to '{}'. (Parameter 'count')\nActual value was {count}.",
                        length - at
                    ),
                ));
            }
            (at, count)
        }
        _ => return Err(overload_error("Remove", arguments.len())),
    };
    let (at, end) = (at as usize, (at + count) as usize);
    let mut result = units[..at].to_vec();
    result.extend_from_slice(&units[end..]);
    Ok(Value::String(PsString::from_units(result)))
}

pub(super) fn pad(units: &[u16], left: bool, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let method = if left { "PadLeft" } else { "PadRight" };
    let (width, fill) = match arguments {
        [width] => (width, u16::from(b' ')),
        [width, fill] => (width, char_of(fill).ok_or_else(refused)?),
        _ => return Err(overload_error(method, arguments.len())),
    };
    let width = method_error::integer(method, "totalWidth", width)?;
    let width = usize::try_from(width).map_err(|_| {
        out_of_range(
            method,
            arguments.len(),
            &nonnegative("totalWidth", i64::from(width)),
        )
    })?;
    if width > 1 << 26 {
        return Err(refused());
    }
    let padding = vec![fill; width.saturating_sub(units.len())];
    let result = if left {
        [padding.as_slice(), units].concat()
    } else {
        [units, padding.as_slice()].concat()
    };
    Ok(Value::String(PsString::from_units(result)))
}

/// What .NET's `ToString` gives an element inside `Join` or `Concat`.
fn element_text(value: &Value) -> Result<PsString, RuntimeError> {
    match value {
        Value::StringArray(_) => Ok("System.String[]".into()),
        value if value.sequence().is_some() => match value {
            Value::Array(_) => Ok("System.Object[]".into()),
            _ => Err(refused()),
        },
        value => Ok(value.to_ps_string()),
    }
}

fn joined(separator: &PsString, values: &[Value]) -> Result<Value, RuntimeError> {
    let mut result = Vec::new();
    for (index, value) in values.iter().enumerate() {
        if index > 0 {
            result.extend(separator.units());
        }
        result.extend(element_text(value)?.units());
    }
    Ok(Value::String(PsString::from_units(result)))
}

/// `[string]::Join`.
pub(super) fn join(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let Some((separator, rest)) = arguments.split_first() else {
        return Err(overload_error("Join", 0));
    };
    // `$null` binds the `char` separator, which is then U+0000.
    let separator = if separator.is_null_like() {
        PsString::from_units(vec![0])
    } else {
        separator.to_ps_string()
    };
    match rest {
        [value] if value.is_null_like() => Err(method_error::invocation(
            "ArgumentNullException",
            "Join",
            2,
            "Value cannot be null. (Parameter 'values')",
        )),
        [value] => joined(&separator, &flatten_value(value.clone())),
        // `Join(separator, string[], startIndex, count)`.
        [values, start, count] if is_integer(start) && is_integer(count) => {
            let values = flatten_value(values.clone());
            let (start, count) = (
                i64::from(convert_int32(start)?),
                i64::from(convert_int32(count)?),
            );
            let room = values.len() as i64 - count;
            if start < 0 {
                return Err(out_of_range("Join", 4, &nonnegative("startIndex", start)));
            }
            if count < 0 {
                return Err(out_of_range("Join", 4, &nonnegative("count", count)));
            }
            if start > room {
                return Err(out_of_range(
                    "Join",
                    4,
                    &format!(
                        "startIndex ('{start}') must be less than or equal to '{room}'. (Parameter 'startIndex')\nActual value was {start}."
                    ),
                ));
            }
            joined(
                &separator,
                &values[start as usize..(start + count) as usize],
            )
        }
        values => joined(&separator, values),
    }
}

/// `[string]::Concat`.
pub(super) fn concat(arguments: &[Value]) -> Result<Value, RuntimeError> {
    match arguments {
        [value] if value.is_null_like() => Err(method_error::invocation(
            "ArgumentNullException",
            "Concat",
            1,
            "Value cannot be null. (Parameter 'args')",
        )),
        [value] => joined(&"".into(), &flatten_value(value.clone())),
        values => joined(&"".into(), values),
    }
}
