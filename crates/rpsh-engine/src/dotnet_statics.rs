//! `System.Math`, `System.Convert`, the numeric `Parse` methods,
//! `System.Random`, `System.Version` and the `DateTime` and `TimeSpan`
//! constructors, with their .NET range checks and errors.
use super::{
    RandomGenerator, TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MILLISECOND, TICKS_PER_MINUTE,
    TICKS_PER_SECOND, datetime_value, guid_random_bytes, hidden_type, method_error, startup::Stage,
    timespan_value, version_value,
};
use rpsh_runtime::{PsString, RuntimeError, Value};

const MIDPOINT: &str = "System.MidpointRounding";
const RANDOM: &str = "System.Random";

fn refused() -> RuntimeError {
    RuntimeError::NotImplemented {
        feature: "this .NET method argument",
    }
}

fn thrown(id: &'static str, method: &str, count: usize, detail: &str) -> RuntimeError {
    method_error::invocation(id, method, count, detail)
}

#[derive(Clone, Copy, PartialEq)]
enum Midpoint {
    ToEven,
    AwayFromZero,
    ToZero,
    ToNegativeInfinity,
    ToPositiveInfinity,
}

/// Rounds the exact binary value of `value` at a decimal place, as .NET does.
fn round_places(value: f64, places: usize, mode: Midpoint) -> f64 {
    if !value.is_finite() {
        return value;
    }
    // 1074 places write any double out exactly.
    let exact = format!("{:.1074}", value.abs());
    let (whole, fraction) = exact.split_once('.').unwrap_or((&exact, ""));
    let (kept, rest) = fraction.split_at(places.min(fraction.len()));
    let mut digits: Vec<u8> = whole.bytes().chain(kept.bytes()).collect();
    let rest = rest.trim_end_matches('0');
    let negative = value.is_sign_negative();
    let up = match mode {
        Midpoint::ToZero => false,
        Midpoint::ToNegativeInfinity => negative && !rest.is_empty(),
        Midpoint::ToPositiveInfinity => !negative && !rest.is_empty(),
        Midpoint::AwayFromZero => rest >= "5",
        Midpoint::ToEven => {
            rest > "5" || rest == "5" && digits.last().is_some_and(|d| (d - b'0') % 2 == 1)
        }
    };
    if up {
        let mut at = digits.len();
        loop {
            if at == 0 {
                digits.insert(0, b'1');
                break;
            }
            at -= 1;
            if digits[at] == b'9' {
                digits[at] = b'0';
            } else {
                digits[at] += 1;
                break;
            }
        }
    }
    digits.insert(digits.len() - kept.len(), b'.');
    let rounded: f64 = String::from_utf8_lossy(&digits)
        .parse()
        .unwrap_or(value.abs());
    if negative { -rounded } else { rounded }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    SByte,
    Byte,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
    Double,
}

impl Kind {
    fn of(value: &Value) -> Option<Self> {
        Some(match value {
            Value::SByte(_) => Self::SByte,
            Value::Byte(_) => Self::Byte,
            Value::Int16(_) => Self::Int16,
            Value::UInt16(_) => Self::UInt16,
            Value::Int32(_) => Self::Int32,
            Value::UInt32(_) => Self::UInt32,
            Value::Int64(_) => Self::Int64,
            Value::UInt64(_) => Self::UInt64,
            Value::Double(_) => Self::Double,
            _ => return None,
        })
    }

    fn named(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        Some(match lower.strip_prefix("system.").unwrap_or(&lower) {
            "sbyte" => Self::SByte,
            "byte" => Self::Byte,
            "int16" | "short" => Self::Int16,
            "uint16" | "ushort" => Self::UInt16,
            "int" | "int32" => Self::Int32,
            "uint" | "uint32" => Self::UInt32,
            "long" | "int64" => Self::Int64,
            "ulong" | "uint64" => Self::UInt64,
            "double" => Self::Double,
            _ => return None,
        })
    }

    fn full_name(self) -> &'static str {
        match self {
            Self::SByte => "System.SByte",
            Self::Byte => "System.Byte",
            Self::Int16 => "System.Int16",
            Self::UInt16 => "System.UInt16",
            Self::Int32 => "System.Int32",
            Self::UInt32 => "System.UInt32",
            Self::Int64 => "System.Int64",
            Self::UInt64 => "System.UInt64",
            Self::Double => "System.Double",
        }
    }

    fn overflow(self) -> &'static str {
        match self {
            Self::SByte => "Value was either too large or too small for a signed byte.",
            Self::Byte => "Value was either too large or too small for an unsigned byte.",
            Self::Int16 => "Value was either too large or too small for an Int16.",
            Self::UInt16 => "Value was either too large or too small for a UInt16.",
            Self::Int32 => "Value was either too large or too small for an Int32.",
            Self::UInt32 => "Value was either too large or too small for a UInt32.",
            Self::Int64 => "Value was either too large or too small for an Int64.",
            Self::UInt64 => "Value was either too large or too small for a UInt64.",
            Self::Double => "Value was either too large or too small for a Double.",
        }
    }

    fn integer(self, number: i128) -> Option<Value> {
        Some(match self {
            Self::SByte => Value::SByte(number.try_into().ok()?),
            Self::Byte => Value::Byte(number.try_into().ok()?),
            Self::Int16 => Value::Int16(number.try_into().ok()?),
            Self::UInt16 => Value::UInt16(number.try_into().ok()?),
            Self::Int32 => Value::Int32(number.try_into().ok()?),
            Self::UInt32 => Value::UInt32(number.try_into().ok()?),
            Self::Int64 => Value::Int64(number.try_into().ok()?),
            Self::UInt64 => Value::UInt64(number.try_into().ok()?),
            Self::Double => Value::Double(number as f64),
        })
    }

    fn bits(self) -> u32 {
        match self {
            Self::SByte | Self::Byte => 8,
            Self::Int16 | Self::UInt16 => 16,
            Self::Int32 | Self::UInt32 => 32,
            _ => 64,
        }
    }
}

fn whole(value: &Value) -> Option<i128> {
    Some(match value {
        Value::SByte(n) => i128::from(*n),
        Value::Byte(n) => i128::from(*n),
        Value::Int16(n) => i128::from(*n),
        Value::UInt16(n) => i128::from(*n),
        Value::Int32(n) => i128::from(*n),
        Value::UInt32(n) => i128::from(*n),
        Value::Int64(n) => i128::from(*n),
        Value::UInt64(n) => i128::from(*n),
        Value::Char(unit) => i128::from(*unit),
        Value::Bool(flag) => i128::from(*flag),
        Value::Null | Value::AutomationNull => 0,
        _ => return None,
    })
}

/// `int.Parse` with `NumberStyles.Integer`: a sign and decimal digits.
fn integer_text(text: &str) -> Option<i128> {
    let text = text.trim();
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Too long for i128 is certainly out of range for every .NET integer.
    Some(text.parse().unwrap_or(i128::MAX))
}

/// `double.Parse` in an English culture: digits with optional group
/// separators, a fraction and an exponent.
fn double_text(text: &str) -> Result<Option<f64>, RuntimeError> {
    let text = text.trim();
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    if ["infinity", "nan", "∞"]
        .iter()
        .any(|word| body.eq_ignore_ascii_case(word))
    {
        return Err(refused());
    }
    let (mantissa, exponent) = match body.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let valid = (!whole.is_empty() || !fraction.is_empty())
        && !whole.starts_with(',')
        && whole.bytes().all(|b| b.is_ascii_digit() || b == b',')
        && digits(fraction)
        && exponent.is_none_or(|e| {
            let e = e.strip_prefix(['+', '-']).unwrap_or(e);
            !e.is_empty() && digits(e)
        });
    Ok(valid.then(|| text.replace(',', "").parse().ok()).flatten())
}

fn not_a_number(text: &str) -> String {
    format!("The input string '{text}' was not in a correct format.")
}

/// Converts an argument to the parameter type a method was bound to.
fn argument(
    method: &str,
    parameter: &str,
    value: &Value,
    kind: Kind,
) -> Result<Value, RuntimeError> {
    let failed = |why: &str| {
        let text = value.to_string();
        let detail = format!(
            "Cannot convert value \"{text}\" to type \"{}\". Error: \"{why}\"",
            kind.full_name()
        );
        method_error::argument_error(method, parameter, kind.full_name(), &text, &detail)
    };
    if kind == Kind::Double {
        return match value {
            Value::Double(n) => Ok(Value::Double(*n)),
            Value::String(text) => {
                let text = text.to_string_lossy();
                double_text(&text)?
                    .map(Value::Double)
                    .ok_or_else(|| failed(&not_a_number(&text)))
            }
            value => whole(value)
                .map(|n| Value::Double(n as f64))
                .ok_or_else(refused),
        };
    }
    let number = match value {
        Value::Double(n) => {
            let rounded = n.round_ties_even();
            if !rounded.is_finite() || rounded.abs() >= 1e30 {
                return Err(failed(kind.overflow()));
            }
            rounded as i128
        }
        Value::String(text) if text.is_empty() => 0,
        Value::String(text) => {
            let text = text.to_string_lossy();
            integer_text(&text).ok_or_else(|| failed(&not_a_number(&text)))?
        }
        value => whole(value).ok_or_else(refused)?,
    };
    kind.integer(number).ok_or_else(|| failed(kind.overflow()))
}

fn double_of(value: &Value) -> f64 {
    match value {
        Value::Double(n) => *n,
        value => whole(value).unwrap_or(0) as f64,
    }
}

pub(super) fn midpoint_member(name: &str) -> Option<Value> {
    const NAMES: [&str; 5] = [
        "ToEven",
        "AwayFromZero",
        "ToZero",
        "ToNegativeInfinity",
        "ToPositiveInfinity",
    ];
    let number = NAMES.iter().position(|n| n.eq_ignore_ascii_case(name))?;
    Some(Value::object(vec![
        ("__TypeName".into(), Value::String(MIDPOINT.into())),
        ("__Text".into(), Value::String(NAMES[number].into())),
        ("__EnumValue".into(), Value::Int32(number as i32)),
        ("value__".into(), Value::Int32(number as i32)),
    ]))
}

const DATETIME_KIND: &str = "System.DateTimeKind";

const KINDS: [&str; 3] = ["Unspecified", "Utc", "Local"];

pub(super) fn datetime_kind(name: &str) -> Option<Value> {
    let number = KINDS.iter().position(|n| n.eq_ignore_ascii_case(name))?;
    Some(datetime_kind_number(number as i32))
}

fn enum_number(value: &Value) -> i32 {
    let Value::Object(entries) = value else {
        return 0;
    };
    match entries
        .entries()
        .iter()
        .find(|(key, _)| key == "__EnumValue")
    {
        Some((_, Value::Int32(number))) => *number,
        _ => 0,
    }
}

pub(super) fn datetime_kind_number(number: i32) -> Value {
    let number = number.clamp(0, 2);
    Value::object(vec![
        ("__TypeName".into(), Value::String(DATETIME_KIND.into())),
        (
            "__Text".into(),
            Value::String(KINDS[number as usize].into()),
        ),
        ("__EnumValue".into(), Value::Int32(number)),
        ("value__".into(), Value::Int32(number)),
    ])
}

fn midpoint(value: &Value) -> Option<Midpoint> {
    let mode = match value {
        Value::Object(entries) if hidden_type(value).as_deref() == Some(MIDPOINT) => entries
            .entries()
            .iter()
            .find(|(key, _)| key == "__Text")
            .map(|(_, text)| text.to_string())?,
        Value::String(text) => text.to_string_lossy(),
        _ => return None,
    };
    Some(match mode.to_ascii_lowercase().as_str() {
        "toeven" => Midpoint::ToEven,
        "awayfromzero" => Midpoint::AwayFromZero,
        "tozero" => Midpoint::ToZero,
        "tonegativeinfinity" => Midpoint::ToNegativeInfinity,
        "topositiveinfinity" => Midpoint::ToPositiveInfinity,
        _ => return None,
    })
}

fn round(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let number = |value: &Value| match Kind::of(value) {
        Some(_) => Ok(double_of(value)),
        None => argument("Round", "a", value, Kind::Double).map(|v| double_of(&v)),
    };
    let digits = |value: &Value| {
        let digits = argument("Round", "digits", value, Kind::Int32)?;
        usize::try_from(double_of(&digits) as i64)
            .ok()
            .filter(|d| *d <= 15)
            .ok_or_else(refused)
    };
    let (value, places, mode) = match arguments {
        [value] => (number(value)?, 0, Midpoint::ToEven),
        [value, second] if hidden_type(second).as_deref() == Some(MIDPOINT) => {
            (number(value)?, 0, midpoint(second).ok_or_else(refused)?)
        }
        [value, places] => (number(value)?, digits(places)?, Midpoint::ToEven),
        [value, places, mode] => (
            number(value)?,
            digits(places)?,
            midpoint(mode).ok_or_else(refused)?,
        ),
        _ => return Err(method_error::overload_error("Round", arguments.len())),
    };
    Ok(Value::Double(round_places(value, places, mode)))
}

/// The `System.Math` methods whose result type follows the argument type.
/// `hints` holds the casts written on the arguments, which choose the overload.
pub(super) fn math(
    method: &str,
    arguments: &[Value],
    hints: &[Option<&str>],
) -> Option<Result<Value, RuntimeError>> {
    Stage::Types.enter();
    let lower = method.to_ascii_lowercase();
    let name = match lower.as_str() {
        "abs" => "Abs",
        "max" => "Max",
        "min" => "Min",
        "sign" => "Sign",
        "clamp" => "Clamp",
        "round" => "Round",
        "floor" => "Floor",
        "ceiling" => "Ceiling",
        "truncate" => "Truncate",
        _ => return None,
    };
    Some(math_call(name, arguments, hints))
}

fn math_call(
    name: &'static str,
    arguments: &[Value],
    hints: &[Option<&str>],
) -> Result<Value, RuntimeError> {
    if arguments
        .iter()
        .any(|a| matches!(a, Value::Decimal(_) | Value::BigInteger(_)))
    {
        return Err(refused());
    }
    let arity = match name {
        "Max" | "Min" => 2,
        "Clamp" => 3,
        "Round" => return round(arguments),
        _ => 1,
    };
    if arguments.len() != arity {
        return Err(method_error::overload_error(name, arguments.len()));
    }
    // A cast on an argument chooses the overload; otherwise the first
    // argument that is a number does.
    let kind = hints
        .iter()
        .find_map(|hint| hint.and_then(Kind::named))
        .or_else(|| arguments.iter().find_map(Kind::of));
    let first = &arguments[0];
    match name {
        "Floor" | "Ceiling" | "Truncate" => {
            let value = double_of(&argument(name, "d", first, Kind::Double)?);
            Ok(Value::Double(match name {
                "Floor" => value.floor(),
                "Ceiling" => value.ceil(),
                _ => value.trunc(),
            }))
        }
        "Sign" => {
            let value = double_of(&argument(name, "value", first, Kind::Double)?);
            if value.is_nan() {
                return Err(refused());
            }
            Ok(Value::Int32(if value > 0.0 {
                1
            } else if value < 0.0 {
                -1
            } else {
                0
            }))
        }
        "Abs" => {
            let kind = match kind {
                Some(Kind::UInt32) => Kind::Int64,
                Some(Kind::Byte | Kind::UInt16 | Kind::UInt64) => return Err(refused()),
                Some(kind) => kind,
                None => Kind::Double,
            };
            match argument(name, "value", first, kind)? {
                Value::Double(n) => Ok(Value::Double(n.abs())),
                value => {
                    let number = whole(&value).ok_or_else(refused)?;
                    kind.integer(number.abs()).ok_or_else(|| {
                        thrown(
                            "OverflowException",
                            name,
                            1,
                            "Negating the minimum value of a twos complement number is invalid.",
                        )
                    })
                }
            }
        }
        "Max" | "Min" => {
            let kind = kind.ok_or_else(refused)?;
            let left = argument(name, "val1", first, kind)?;
            let right = argument(name, "val2", &arguments[1], kind)?;
            let larger = if let (Some(a), Some(b)) = (whole(&left), whole(&right)) {
                a >= b
            } else {
                let (a, b) = (double_of(&left), double_of(&right));
                if a.is_nan() || b.is_nan() {
                    return Ok(Value::Double(f64::NAN));
                }
                a >= b
            };
            Ok(if larger == (name == "Max") {
                left
            } else {
                right
            })
        }
        _ => {
            let kind = kind.ok_or_else(refused)?;
            let value = argument(name, "value", first, kind)?;
            let low = argument(name, "min", &arguments[1], kind)?;
            let high = argument(name, "max", &arguments[2], kind)?;
            let less = |a: &Value, b: &Value| match (whole(a), whole(b)) {
                (Some(a), Some(b)) => a < b,
                _ => double_of(a) < double_of(b),
            };
            if less(&high, &low) {
                return Err(thrown(
                    "ArgumentException",
                    name,
                    3,
                    &format!("'{low}' cannot be greater than {high}."),
                ));
            }
            Ok(if less(&value, &low) {
                low
            } else if less(&high, &value) {
                high
            } else {
                value
            })
        }
    }
}

fn bool_text(method: &str, text: &str) -> Result<Value, RuntimeError> {
    let word = text.trim();
    if word.eq_ignore_ascii_case("true") {
        Ok(Value::Bool(true))
    } else if word.eq_ignore_ascii_case("false") {
        Ok(Value::Bool(false))
    } else {
        Err(thrown(
            "FormatException",
            method,
            1,
            &format!("String '{text}' was not recognized as a valid Boolean."),
        ))
    }
}

/// Parses the text of an integer, as `int.Parse` and `Convert.ToInt32` do.
fn parse_integer(method: &str, text: &str, kind: Kind) -> Result<Value, RuntimeError> {
    let number = integer_text(text)
        .ok_or_else(|| thrown("FormatException", method, 1, &not_a_number(text)))?;
    kind.integer(number)
        .ok_or_else(|| thrown("OverflowException", method, 1, kind.overflow()))
}

fn parse_radix(value: &Value, base: &Value, kind: Kind) -> Result<Value, RuntimeError> {
    let method = match kind {
        Kind::Int64 => "ToInt64",
        _ => "ToInt32",
    };
    let base = double_of(&argument(method, "fromBase", base, Kind::Int32)?) as i64;
    if !matches!(base, 2 | 8 | 10 | 16) {
        return Err(thrown("ArgumentException", method, 2, "Invalid Base."));
    }
    let Value::String(text) = value else {
        return Err(refused());
    };
    let text = text.to_string_lossy();
    if base == 10 {
        return parse_integer(method, &text, kind);
    }
    let digits = match base {
        16 => text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(&text),
        _ => &text,
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(base as u32)) {
        return Err(refused());
    }
    // The digits are the two's complement bits of the signed result.
    let raw = u128::from_str_radix(digits, base as u32).map_err(|_| refused())?;
    let width = 1u128 << kind.bits();
    if raw >= width {
        return Err(thrown("OverflowException", method, 2, kind.overflow()));
    }
    let mut number = raw as i128;
    if raw >= width / 2 {
        number -= width as i128;
    }
    kind.integer(number).ok_or_else(refused)
}

fn radix_text(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let [value, base] = arguments else {
        return Err(method_error::overload_error("ToString", arguments.len()));
    };
    let base = double_of(&argument("ToString", "toBase", base, Kind::Int32)?) as i64;
    if !matches!(base, 2 | 8 | 10 | 16) {
        return Err(thrown("ArgumentException", "ToString", 2, "Invalid Base."));
    }
    let kind = Kind::of(value)
        .filter(|k| matches!(k, Kind::Byte | Kind::Int16 | Kind::Int32 | Kind::Int64))
        .ok_or_else(refused)?;
    let number = whole(value).ok_or_else(refused)?;
    let bits = if number < 0 {
        (number + (1i128 << kind.bits())) as u128
    } else {
        number as u128
    };
    Ok(Value::String(
        match base {
            2 => format!("{bits:b}"),
            8 => format!("{bits:o}"),
            16 => format!("{bits:x}"),
            _ => number.to_string(),
        }
        .into(),
    ))
}

/// The `System.Convert` methods.
pub(super) fn convert(method: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let (kind, name) = match method.to_ascii_lowercase().as_str() {
        "tobyte" => (Some(Kind::Byte), "ToByte"),
        "tosbyte" => (Some(Kind::SByte), "ToSByte"),
        "toint16" => (Some(Kind::Int16), "ToInt16"),
        "touint16" => (Some(Kind::UInt16), "ToUInt16"),
        "toint32" => (Some(Kind::Int32), "ToInt32"),
        "touint32" => (Some(Kind::UInt32), "ToUInt32"),
        "toint64" => (Some(Kind::Int64), "ToInt64"),
        "touint64" => (Some(Kind::UInt64), "ToUInt64"),
        "todouble" => (Some(Kind::Double), "ToDouble"),
        "toboolean" => (None, "ToBoolean"),
        "tostring" => (None, "ToString"),
        _ => return None,
    };
    Some(convert_call(kind, name, arguments))
}

fn convert_call(
    kind: Option<Kind>,
    name: &'static str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    let value = match arguments {
        [value] => value,
        [value, base] if matches!(kind, Some(Kind::Int32 | Kind::Int64)) => {
            return parse_radix(value, base, kind.ok_or_else(refused)?);
        }
        [_, _] if name == "ToString" => return radix_text(arguments),
        _ => return Err(method_error::overload_error(name, arguments.len())),
    };
    let Some(kind) = kind else {
        return match (name, value) {
            ("ToString", Value::Null | Value::AutomationNull) => Ok(Value::String("".into())),
            ("ToString", Value::Object(_)) => Err(refused()),
            ("ToString", value) => Ok(Value::String(value.to_ps_string())),
            (_, Value::String(text)) => bool_text(name, &text.to_string_lossy()),
            (_, Value::Double(n)) => Ok(Value::Bool(*n != 0.0)),
            (_, value) => whole(value)
                .map(|n| Value::Bool(n != 0))
                .ok_or_else(refused),
        };
    };
    match value {
        Value::String(text) => {
            let text = text.to_string_lossy();
            if kind == Kind::Double {
                double_text(&text)?
                    .map(Value::Double)
                    .ok_or_else(|| thrown("FormatException", name, 1, &not_a_number(&text)))
            } else {
                parse_integer(name, &text, kind)
            }
        }
        Value::Double(n) if kind == Kind::Double => Ok(Value::Double(*n)),
        Value::Double(n) => {
            let rounded = n.round_ties_even();
            (rounded.is_finite() && rounded.abs() < 1e30)
                .then(|| kind.integer(rounded as i128))
                .flatten()
                .ok_or_else(|| thrown("OverflowException", name, 1, kind.overflow()))
        }
        value => {
            let number = whole(value).ok_or_else(refused)?;
            kind.integer(number)
                .ok_or_else(|| thrown("OverflowException", name, 1, kind.overflow()))
        }
    }
}

/// `int.Parse`, `double.Parse`, `bool.Parse` and their siblings.
pub(super) fn parse(type_name: &str, arguments: &[Value]) -> Option<Result<Value, RuntimeError>> {
    let boolean = matches!(type_name, "bool" | "boolean");
    let kind = Kind::named(type_name);
    if !boolean && kind.is_none() {
        return None;
    }
    Some((|| {
        let (value, hex) = match arguments {
            [value] => (value, false),
            [value, style]
                if kind.is_some_and(|k| k != Kind::Double)
                    && style.to_string().eq_ignore_ascii_case("HexNumber") =>
            {
                (value, true)
            }
            [_, _] => return Err(refused()),
            _ => return Err(method_error::overload_error("Parse", arguments.len())),
        };
        let text = value.to_ps_string().to_string_lossy();
        let Some(kind) = kind else {
            return bool_text("Parse", &text);
        };
        if kind == Kind::Double {
            return double_text(&text)?
                .map(Value::Double)
                .ok_or_else(|| thrown("FormatException", "Parse", 1, &not_a_number(&text)));
        }
        if hex {
            let digits = text.trim();
            if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(thrown("FormatException", "Parse", 2, &not_a_number(&text)));
            }
            let raw = u128::from_str_radix(digits, 16).map_err(|_| refused())?;
            return i128::try_from(raw)
                .ok()
                .and_then(|n| kind.integer(n))
                .ok_or_else(refused);
        }
        parse_integer("Parse", &text, kind)
    })())
}

fn integers(method: &str, arguments: &[Value], kind: Kind) -> Result<Vec<i64>, RuntimeError> {
    arguments
        .iter()
        .map(|value| {
            Ok(whole(&argument(method, "value", value, kind)?).ok_or_else(refused)? as i64)
        })
        .collect()
}

/// `[datetime]::new(year, month, day[, hour, minute, second])`.
pub(super) fn datetime_new(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let (arguments, kind) = match arguments {
        [fields @ .., kind]
            if fields.len() == 6 && hidden_type(kind).as_deref() == Some(DATETIME_KIND) =>
        {
            (fields, enum_number(kind))
        }
        arguments => (arguments, 0),
    };
    let (date, time) = match arguments.len() {
        3 => (arguments, [0, 0, 0].as_slice()),
        6 => (&arguments[..3], [].as_slice()),
        _ => return Err(refused()),
    };
    let date = integers(".ctor", date, Kind::Int32)?;
    let time = if arguments.len() == 6 {
        integers(".ctor", &arguments[3..], Kind::Int32)?
    } else {
        time.to_vec()
    };
    let unrepresentable = |what: &str| {
        thrown(
            "ArgumentOutOfRangeException",
            ".ctor",
            arguments.len(),
            &format!("{what} parameters describe an un-representable DateTime."),
        )
    };
    let (year, month, day) = (date[0], date[1], date[2]);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
        return Err(unrepresentable("Year, Month, and Day"));
    }
    if !(0..24).contains(&time[0]) || !(0..60).contains(&time[1]) || !(0..60).contains(&time[2]) {
        return Err(unrepresentable("Hour, Minute, and Second"));
    }
    let result = datetime_value(
        year as i32,
        month as i32,
        day as i32,
        time[0] as i32,
        time[1] as i32,
        time[2] as i32,
    );
    Ok(super::with_clock(result, 0, kind))
}

/// `[timespan]::FromSeconds` and its siblings.
pub(super) fn timespan_from(method: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let [value] = arguments else {
        return Err(refused());
    };
    let (scale, display) = match method {
        "fromticks" => {
            return argument("FromTicks", "value", value, Kind::Int64)
                .map(|ticks| timespan_value(whole(&ticks).unwrap_or(0) as i64));
        }
        "frommilliseconds" => (TICKS_PER_MILLISECOND, "FromMilliseconds"),
        "fromseconds" => (TICKS_PER_SECOND, "FromSeconds"),
        "fromminutes" => (TICKS_PER_MINUTE, "FromMinutes"),
        "fromhours" => (TICKS_PER_HOUR, "FromHours"),
        _ => (TICKS_PER_DAY, "FromDays"),
    };
    let amount = double_of(&argument(display, "value", value, Kind::Double)?);
    let ticks = (amount * scale as f64).round();
    if ticks.is_nan() {
        return Err(refused());
    }
    if ticks.abs() >= i64::MAX as f64 {
        return Err(thrown(
            "OverflowException",
            display,
            1,
            "TimeSpan overflowed because the duration is too long.",
        ));
    }
    Ok(timespan_value(ticks as i64))
}

/// `[timespan]::new(ticks)`, `(h, m, s)`, `(d, h, m, s[, ms[, µs]])`.
pub(super) fn timespan_new(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let scales: &[i64] = match arguments.len() {
        1 => &[1],
        3 => &[TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND],
        4..=6 => &[
            TICKS_PER_DAY,
            TICKS_PER_HOUR,
            TICKS_PER_MINUTE,
            TICKS_PER_SECOND,
            TICKS_PER_MILLISECOND,
            TICKS_PER_MILLISECOND / 1000,
        ],
        count => return Err(method_error::overload_error("new", count)),
    };
    let kind = if arguments.len() == 1 {
        Kind::Int64
    } else {
        Kind::Int32
    };
    let mut ticks = 0i128;
    for (part, scale) in integers(".ctor", arguments, kind)?.iter().zip(scales) {
        ticks += i128::from(*part) * i128::from(*scale);
    }
    i64::try_from(ticks).map(timespan_value).map_err(|_| {
        thrown(
            "ArgumentOutOfRangeException",
            ".ctor",
            arguments.len(),
            "TimeSpan overflowed because the duration is too long.",
        )
    })
}

/// Why `text` is not a `System.Version`, or its canonical form.
fn version_text(text: &str) -> Result<String, String> {
    let parts: Vec<&str> = text.split('.').collect();
    if !(2..=4).contains(&parts.len()) {
        return Err("Version string portion was too short or too long. (Parameter 'input')".into());
    }
    let numbers = parts
        .iter()
        .map(|part| match integer_text(part) {
            Some(n) if n < 0 => Err(format!(
                "input ('{n}') must be a non-negative value. (Parameter 'input')\nActual value was {n}."
            )),
            Some(n) => i32::try_from(n).map_err(|_| Kind::Int32.overflow().into()),
            None => Err(not_a_number(part)),
        })
        .collect::<Result<Vec<i32>, String>>()?;
    Ok(numbers
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("."))
}

/// Whether `value` is a `System.Version`.
pub(super) fn is_version(value: &Value) -> bool {
    matches!(value, Value::Object(_)) && hidden_type(value).as_deref() == Some("System.Version")
}

/// `[version]value`.
pub(super) fn version_cast(value: Value) -> Result<Value, RuntimeError> {
    if is_version(&value) || value.is_null_like() {
        return Ok(value);
    }
    let text = value.to_string();
    match version_text(&text) {
        Ok(canonical) => Ok(version_value(canonical)),
        Err(why) => Err(method_error::cast_error(
            "InvalidCastParseTargetInvocation",
            format!("Cannot convert value \"{text}\" to type \"System.Version\". Error: \"{why}\""),
        )),
    }
}

/// `[version]::Parse` and `[version]::new`.
pub(super) fn version_static(method: &str, arguments: &[Value]) -> Result<Value, RuntimeError> {
    let text = match arguments {
        [Value::String(text)] => text.to_string_lossy(),
        [_] => return Err(refused()),
        parts if method == "new" && (2..=4).contains(&parts.len()) => {
            integers(".ctor", parts, Kind::Int32)?
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(".")
        }
        parts => return Err(method_error::overload_error(method, parts.len())),
    };
    let display = if method == "new" { ".ctor" } else { "Parse" };
    version_text(&text)
        .map(version_value)
        .map_err(|why| thrown("ArgumentException", display, arguments.len(), &why))
}

/// Major, Minor, Build and Revision, an absent part counting as -1.
pub(super) fn version_parts(value: &Value) -> Option<[i32; 4]> {
    let Value::Object(entries) = value else {
        return None;
    };
    if !is_version(value) {
        return None;
    }
    let entries = entries.entries();
    let part = |name: &str| {
        entries
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, v)| whole(v))
            .map(|v| v as i32)
    };
    Some([
        part("Major")?,
        part("Minor")?,
        part("Build")?,
        part("Revision")?,
    ])
}

fn entropy() -> i32 {
    let bytes = guid_random_bytes();
    i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn generator_state(generator: &RandomGenerator) -> Value {
    let mut state: Vec<Value> = generator
        .seed_array
        .iter()
        .map(|n| Value::Int32(*n))
        .collect();
    state.push(Value::Int32(generator.inext));
    state.push(Value::Int32(generator.inextp));
    Value::array(state)
}

/// `[Random]::new()` and `[Random]::new(seed)`.
pub(super) fn random_new(arguments: &[Value]) -> Result<Value, RuntimeError> {
    let seed = match arguments {
        [] => entropy(),
        [seed] => double_of(&argument(".ctor", "Seed", seed, Kind::Int32)?) as i32,
        _ => return Err(method_error::overload_error("new", arguments.len())),
    };
    Ok(Value::object(vec![
        ("__TypeName".into(), Value::String(RANDOM.into())),
        ("__Text".into(), Value::String(PsString::from(RANDOM))),
        (
            "__Random".into(),
            generator_state(&RandomGenerator::new(seed)),
        ),
    ]))
}

/// The next sample in `[0, 1)`, as .NET's seeded generator computes it.
fn unit_sample(generator: &mut RandomGenerator) -> f64 {
    f64::from(generator.sample()) * (1.0 / f64::from(i32::MAX))
}

/// `Next` and `NextDouble` on a `System.Random` object.
pub(super) fn random_method(
    value: &Value,
    method: &str,
    arguments: &[Value],
) -> Option<Result<Value, RuntimeError>> {
    let Value::Object(object) = value else {
        return None;
    };
    let state = object
        .entries()
        .iter()
        .find(|(key, _)| key == "__Random")
        .map(|(_, state)| state.clone())?;
    let name = method.to_ascii_lowercase();
    if !matches!(name.as_str(), "next" | "nextdouble") {
        return None;
    }
    Some((|| {
        let Value::Array(state) = state else {
            return Err(refused());
        };
        let mut numbers = state.iter().map(|n| whole(n).unwrap_or(0) as i32);
        let mut generator = RandomGenerator::new(0);
        for slot in &mut generator.seed_array {
            *slot = numbers.next().unwrap_or(0);
        }
        generator.inext = numbers.next().unwrap_or(0);
        generator.inextp = numbers.next().unwrap_or(0);
        let bound = |value: &Value, parameter: &str| -> Result<i64, RuntimeError> {
            Ok(double_of(&argument("Next", parameter, value, Kind::Int32)?) as i64)
        };
        let result = match (name.as_str(), arguments) {
            ("nextdouble", []) => Value::Double(unit_sample(&mut generator)),
            ("next", []) => Value::Int32(generator.sample()),
            ("next", [maximum]) => {
                let maximum = bound(maximum, "maxValue")?;
                if maximum < 0 {
                    return Err(thrown(
                        "ArgumentOutOfRangeException",
                        "Next",
                        1,
                        &method_error::nonnegative("maxValue", maximum),
                    ));
                }
                Value::Int32((unit_sample(&mut generator) * maximum as f64) as i32)
            }
            ("next", [minimum, maximum]) => {
                let minimum = bound(minimum, "minValue")?;
                let maximum = bound(maximum, "maxValue")?;
                if minimum > maximum {
                    return Err(thrown(
                        "ArgumentOutOfRangeException",
                        "Next",
                        2,
                        "'minValue' cannot be greater than maxValue. (Parameter 'minValue')",
                    ));
                }
                let range = maximum - minimum;
                let sample = if range <= i64::from(i32::MAX) {
                    unit_sample(&mut generator)
                } else {
                    // Two draws cover a range wider than one can.
                    let first = generator.sample();
                    let negative = generator.sample() % 2 == 0;
                    let mut wide = f64::from(if negative { -first } else { first });
                    wide += f64::from(i32::MAX - 1);
                    wide / (2.0 * f64::from(i32::MAX) - 1.0)
                };
                Value::Int32(((sample * range as f64) as i64 + minimum) as i32)
            }
            _ => return Err(method_error::overload_error(method, arguments.len())),
        };
        object.update(|entries| {
            if let Some((_, state)) = entries.iter_mut().find(|(key, _)| key == "__Random") {
                *state = generator_state(&generator);
            }
        });
        Ok(result)
    })())
}

/// The error of comparing a version with a value that is not one.
pub(super) fn comparison_failure(left: &Value, right: &Value, error: RuntimeError) -> RuntimeError {
    let why = match error {
        RuntimeError::Script { message, .. } => message,
        other => return other,
    };
    RuntimeError::Script {
        id: "ComparisonFailure",
        category: "NotSpecified: (:) [], RuntimeException".into(),
        exception_type: "System.Management.Automation.RuntimeException",
        message: format!("Could not compare \"{left}\" to \"{right}\". Error: \"{why}\""),
    }
}

/// `Version.CompareTo` and `Version.Equals` against another version.
pub(super) fn version_method(
    entries: &[(String, Value)],
    method: &str,
    arguments: &[Value],
) -> Result<Value, RuntimeError> {
    let [other] = arguments else {
        return Err(method_error::overload_error(method, arguments.len()));
    };
    let own = version_parts(&Value::object(entries.to_vec())).ok_or_else(refused)?;
    let other = version_parts(other).ok_or_else(refused)?;
    Ok(if method.eq_ignore_ascii_case("Equals") {
        Value::Bool(own == other)
    } else {
        Value::Int32(own.cmp(&other) as i32)
    })
}
