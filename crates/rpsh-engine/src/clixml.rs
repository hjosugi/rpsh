//! CLIXML. Upstream: `Serialization.cs` (`System.Management.Automation`) and
//! the `*-Clixml` cmdlets. Only values whose .NET type is known exactly are
//! serialized; everything else is refused.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rpsh_runtime::{ArrayList, PsString, RuntimeError, Value};

use super::ArgumentBinding;
use super::xml_reader::{self, Element};
use super::{
    Engine, EngineError, PreparedArguments, ScriptException, convert_int32, encoding, errors,
    expand_glob, expand_home, functions, hidden_type, is_hidden, pstypenames, timespan_ticks,
    timespan_value, version_value, visible_entries,
};

const NAMESPACE: &str = "http://schemas.microsoft.com/powershell/2004/04";
const TYPE_NAMES: &str = "__PSTypeNames";
/// The names a deserialized object got from `<Props>`, so they go back there.
const PROPS: &str = "__CliProps";
const TO_STRING: &str = "__CliToString";
const CUSTOM: &str = "System.Management.Automation.PSCustomObject";
const HASHTABLE: &str = "System.Collections.Hashtable";
const ORDERED: &str = "System.Collections.Specialized.OrderedDictionary";
const DESERIALIZED: &str = "Deserialized.";
/// Deeper object graphs are refused rather than overflowing the stack.
const MAX_DEPTH: usize = 64;

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn unreadable() -> EngineError {
    refuse("reading this CLIXML")
}

/// `XmlConvert.EncodeName`-like escaping of PowerShell's serializer, then the
/// XML escapes of an element or attribute.
fn encode(text: &PsString, attribute: bool) -> Result<String, EngineError> {
    let units: Vec<u16> = text.units().collect();
    let mut out = String::with_capacity(units.len());
    for (index, &unit) in units.iter().enumerate() {
        match unit {
            0xFFFE | 0xFFFF => return Err(refuse("this character in CLIXML")),
            0..=0x1F | 0x7F..=0x9F | 0xD800..=0xDFFF => {
                out.push_str(&format!("_x{unit:04X}_"));
            }
            0x5F if matches!(units.get(index + 1), Some(0x78 | 0x58)) => {
                out.push_str("_x005F_");
            }
            0x26 => out.push_str("&amp;"),
            0x3C => out.push_str("&lt;"),
            0x3E => out.push_str("&gt;"),
            0x22 if attribute => out.push_str("&quot;"),
            unit => {
                out.push(char::from_u32(u32::from(unit)).ok_or_else(|| refuse("this CLIXML text"))?)
            }
        }
    }
    Ok(out)
}

/// The inverse of the `_xHHHH_` escapes.
fn decode(text: &str) -> PsString {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let escape = units.get(index..index + 7).and_then(|window| {
            if window[0] != 0x5F || window[1] != 0x78 || window[6] != 0x5F {
                return None;
            }
            let hex = String::from_utf16(&window[2..6]).ok()?;
            hex.chars()
                .all(|ch| ch.is_ascii_hexdigit())
                .then(|| u16::from_str_radix(&hex, 16).ok())?
        });
        match escape {
            Some(unit) => {
                out.push(unit);
                index += 7;
            }
            None => {
                out.push(units[index]);
                index += 1;
            }
        }
    }
    PsString::from_units(out)
}

/// `XmlConvert.ToString(double)`: the round-trip format.
pub(super) fn round_trip_double(value: f64) -> String {
    if value.is_nan() {
        return "NaN".into();
    }
    if value.is_infinite() {
        return if value > 0.0 { "INF" } else { "-INF" }.into();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("an exponent");
    let exponent: i32 = exponent.parse().expect("an integer exponent");
    if (-4..17).contains(&exponent) {
        return format!("{value}");
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}E{sign}{:02}", exponent.abs())
}

const TICKS_PER_SECOND: u64 = 10_000_000;

/// `XmlConvert.ToString(TimeSpan)`, an ISO 8601 duration.
fn duration(ticks: i64) -> String {
    let mut out = String::from(if ticks < 0 { "-P" } else { "P" });
    let ticks = ticks.unsigned_abs();
    let seconds = ticks / TICKS_PER_SECOND;
    let fraction = ticks % TICKS_PER_SECOND;
    let (days, hours, minutes, seconds) = (
        seconds / 86_400,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    );
    if days > 0 {
        out.push_str(&format!("{days}D"));
    }
    if hours > 0 || minutes > 0 || seconds > 0 || fraction > 0 || days == 0 {
        out.push('T');
        if hours > 0 {
            out.push_str(&format!("{hours}H"));
        }
        if minutes > 0 {
            out.push_str(&format!("{minutes}M"));
        }
        if seconds > 0 || fraction > 0 || (days == 0 && hours == 0 && minutes == 0) {
            out.push_str(&seconds.to_string());
            if fraction > 0 {
                let digits = format!("{fraction:07}");
                out.push('.');
                out.push_str(digits.trim_end_matches('0'));
            }
            out.push('S');
        }
    }
    out
}

fn parse_duration(text: &str) -> Option<i64> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let mut rest = rest.strip_prefix('P')?;
    let mut ticks: i64 = 0;
    let mut time = false;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('T') {
            (time, rest) = (true, after);
            continue;
        }
        let end = rest.find(|ch: char| !ch.is_ascii_digit() && ch != '.')?;
        let (number, unit) = (&rest[..end], rest.as_bytes()[end]);
        let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
        let scale: i64 = match (time, unit) {
            (false, b'D') => 86_400,
            (true, b'H') => 3600,
            (true, b'M') => 60,
            (true, b'S') => 1,
            _ => return None,
        };
        let mut amount = whole
            .parse::<i64>()
            .ok()?
            .checked_mul(scale * TICKS_PER_SECOND as i64)?;
        if !fraction.is_empty() {
            if unit != b'S' || fraction.len() > 7 {
                return None;
            }
            amount = amount.checked_add(format!("{fraction:0<7}").parse().ok()?)?;
        }
        ticks = ticks.checked_add(amount)?;
        rest = &rest[end + 1..];
    }
    Some(if negative { -ticks } else { ticks })
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .enumerate()
            .fold(0u32, |group, (index, &byte)| {
                group | u32::from(byte) << (16 - 8 * index)
            });
        for index in 0..4 {
            out.push(if index <= chunk.len() {
                char::from(BASE64[(group >> (18 - 6 * index) & 63) as usize])
            } else {
                '='
            });
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut group, mut bits) = (0u32, 0);
    for byte in text.bytes().filter(|byte| !byte.is_ascii_whitespace()) {
        if byte == b'=' {
            break;
        }
        let digit = BASE64.iter().position(|&digit| digit == byte)?;
        group = group << 6 | u32::try_from(digit).ok()?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((group >> bits) as u8);
        }
    }
    Some(out)
}

fn same_instance(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => a.same(b),
        (Value::Array(a), Value::Array(b)) | (Value::StringArray(a), Value::StringArray(b)) => {
            Rc::ptr_eq(a, b)
        }
        (Value::ArrayList(a), Value::ArrayList(b))
        | (Value::ObjectList(a), Value::ObjectList(b)) => a == b,
        _ => false,
    }
}

/// What an `<Obj>` holds.
enum Body {
    List(Vec<Value>),
    Dictionary(Vec<(String, Value)>),
    Members {
        to_string: Option<PsString>,
        props: Vec<(String, Value)>,
        members: Vec<(String, Value)>,
    },
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn custom_body(value: &Value, entries: &[(String, Value)]) -> Result<Body, EngineError> {
    let listed: Vec<String> = match entries.iter().find(|(key, _)| key == PROPS) {
        Some((_, Value::Array(names))) => names.iter().map(ToString::to_string).collect(),
        _ => Vec::new(),
    };
    let (mut props, mut members) = (Vec::new(), Vec::new());
    for (name, slot) in visible_entries(entries) {
        if name.eq_ignore_ascii_case("PSTypeName") {
            return Err(refuse("serializing a PSTypeName property"));
        }
        let pair = (name.clone(), slot.clone());
        if listed.contains(name) {
            props.push(pair);
        } else {
            members.push(pair);
        }
    }
    let to_string = entries
        .iter()
        .find(|(key, _)| key == TO_STRING)
        .map(|_| value.to_ps_string());
    Ok(Body::Members {
        to_string,
        props,
        members,
    })
}

/// Whether the object keeps a `ToString` text beside its properties, which the
/// host lists rather than printing the text.
pub(super) fn has_to_string(entries: &[(String, Value)]) -> bool {
    entries.iter().any(|(key, _)| key == TO_STRING)
}

thread_local! {
    /// The type names of deserialized lists, which have no slot of their own.
    static LIST_NAMES: RefCell<Vec<(ArrayList, Vec<String>)>> = const { RefCell::new(Vec::new()) };
}

fn list_names(list: &ArrayList) -> Vec<String> {
    LIST_NAMES.with_borrow(|names| {
        names
            .iter()
            .find(|(seen, _)| seen == list)
            .map(|(_, types)| types.clone())
            .unwrap_or_else(|| strings(&[ArrayList::TYPE, "System.Object"]))
    })
}

/// The type names and contents of a value written as `<Obj>`, or `None` for a
/// primitive.
fn compound(value: &Value) -> Result<Option<(Vec<String>, Body)>, EngineError> {
    let array = |items: &[Value], kind: &str| {
        Some((
            strings(&[kind, "System.Array", "System.Object"]),
            Body::List(items.to_vec()),
        ))
    };
    Ok(match value {
        Value::Array(items) => {
            if !items.is_empty() && items.iter().all(|item| matches!(item, Value::Byte(_))) {
                None
            } else {
                array(items, "System.Object[]")
            }
        }
        Value::StringArray(items) => array(items, "System.String[]"),
        Value::ArrayList(list) => Some((list_names(list), Body::List(list.items().to_vec()))),
        Value::ObjectList(list) => Some((
            strings(&[ArrayList::OBJECT_LIST_TYPE, "System.Object"]),
            Body::List(list.items().to_vec()),
        )),
        Value::Object(entries) => {
            let entries = entries.entries();
            if entries.iter().any(|(key, _)| key == "__Class") {
                return Err(refuse("serializing a class instance"));
            }
            let stored = entries.iter().any(|(key, _)| key == TYPE_NAMES);
            let names = || match pstypenames(&entries) {
                Value::Array(names) | Value::StringArray(names) => {
                    names.iter().map(ToString::to_string).collect()
                }
                _ => Vec::new(),
            };
            match hidden_type(value).as_deref() {
                None | Some(CUSTOM) => Some((names(), custom_body(value, &entries)?)),
                Some(kind @ (HASHTABLE | ORDERED)) => {
                    let mut pairs = Vec::new();
                    for (key, slot) in visible_entries(&entries) {
                        // Keys are kept as text, so an integer key is lost.
                        if key.parse::<i64>().is_ok() {
                            return Err(refuse("serializing a numeric dictionary key"));
                        }
                        pairs.push((key.clone(), slot.clone()));
                    }
                    let names = if stored {
                        names()
                    } else {
                        strings(&[kind, "System.Object"])
                    };
                    Some((names, Body::Dictionary(pairs)))
                }
                Some("System.Guid" | "System.Version" | "System.TimeSpan") => None,
                Some(_) => return Err(refuse("serializing this .NET object")),
            }
        }
        _ => None,
    })
}

#[derive(Default)]
struct Writer {
    out: String,
    objects: Vec<Value>,
    types: Vec<Vec<String>>,
}

impl Writer {
    fn line(&mut self, depth: usize, text: &str) {
        self.out.push('\n');
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
    }

    fn value(
        &mut self,
        value: &Value,
        name: Option<&str>,
        depth: usize,
    ) -> Result<(), EngineError> {
        if depth > MAX_DEPTH {
            return Err(refuse("serializing this deeply nested value"));
        }
        let name = match name {
            Some(name) => format!(" N=\"{}\"", encode(&name.into(), true)?),
            None => String::new(),
        };
        let Some((types, body)) = compound(value)? else {
            return self.primitive(value, &name, depth);
        };
        if let Some(id) = self
            .objects
            .iter()
            .position(|seen| same_instance(seen, value))
        {
            self.line(depth, &format!("<Ref{name} RefId=\"{id}\" />"));
            return Ok(());
        }
        let id = self.objects.len();
        self.objects.push(value.clone());
        self.line(depth, &format!("<Obj{name} RefId=\"{id}\">"));
        match self.types.iter().position(|seen| *seen == types) {
            Some(id) => self.line(depth + 1, &format!("<TNRef RefId=\"{id}\" />")),
            None => {
                let id = self.types.len();
                self.line(depth + 1, &format!("<TN RefId=\"{id}\">"));
                for kind in &types {
                    let kind = encode(&kind.as_str().into(), false)?;
                    self.line(depth + 2, &format!("<T>{kind}</T>"));
                }
                self.line(depth + 1, "</TN>");
                self.types.push(types);
            }
        }
        match body {
            Body::List(items) => {
                if items.is_empty() {
                    self.line(depth + 1, "<LST />");
                } else {
                    self.line(depth + 1, "<LST>");
                    for item in &items {
                        self.value(item, None, depth + 2)?;
                    }
                    self.line(depth + 1, "</LST>");
                }
            }
            Body::Dictionary(pairs) => {
                if pairs.is_empty() {
                    self.line(depth + 1, "<DCT />");
                } else {
                    self.line(depth + 1, "<DCT>");
                    for (key, item) in &pairs {
                        self.line(depth + 2, "<En>");
                        self.value(&Value::String(key.as_str().into()), Some("Key"), depth + 3)?;
                        self.value(item, Some("Value"), depth + 3)?;
                        self.line(depth + 2, "</En>");
                    }
                    self.line(depth + 1, "</DCT>");
                }
            }
            Body::Members {
                to_string,
                props,
                members,
            } => {
                if let Some(text) = to_string {
                    let text = encode(&text, false)?;
                    self.line(depth + 1, &format!("<ToString>{text}</ToString>"));
                }
                for (tag, items) in [("Props", props), ("MS", members)] {
                    if items.is_empty() {
                        continue;
                    }
                    self.line(depth + 1, &format!("<{tag}>"));
                    for (key, item) in &items {
                        self.value(item, Some(key), depth + 2)?;
                    }
                    self.line(depth + 1, &format!("</{tag}>"));
                }
            }
        }
        self.line(depth, "</Obj>");
        Ok(())
    }

    fn primitive(&mut self, value: &Value, name: &str, depth: usize) -> Result<(), EngineError> {
        let (tag, text) = match value.base_value() {
            Value::Null | Value::AutomationNull => {
                self.line(depth, &format!("<Nil{name} />"));
                return Ok(());
            }
            Value::Bool(value) => ("B", value.to_string()),
            Value::Char(value) => ("C", value.to_string()),
            Value::Int32(value) => ("I32", value.to_string()),
            Value::Int64(value) => ("I64", value.to_string()),
            Value::UInt32(value) => ("U32", value.to_string()),
            Value::UInt64(value) => ("U64", value.to_string()),
            Value::Int16(value) => ("I16", value.to_string()),
            Value::UInt16(value) => ("U16", value.to_string()),
            Value::Byte(value) => ("By", value.to_string()),
            Value::SByte(value) => ("SB", value.to_string()),
            Value::Double(value) => ("Db", round_trip_double(*value)),
            Value::Decimal(value) => ("D", value.to_string_lossy()),
            Value::String(value) => ("S", encode(value, false)?),
            Value::Array(items) => {
                let bytes: Vec<u8> = items
                    .iter()
                    .filter_map(|item| match item {
                        Value::Byte(byte) => Some(*byte),
                        _ => None,
                    })
                    .collect();
                ("BA", base64(&bytes))
            }
            object @ Value::Object(_) => match hidden_type(object).as_deref() {
                Some("System.Guid") => ("G", object.to_string()),
                Some("System.Version") => ("Version", object.to_string()),
                Some("System.TimeSpan") => (
                    "TS",
                    duration(
                        timespan_ticks(object)
                            .ok_or_else(|| refuse("serializing this TimeSpan"))?,
                    ),
                ),
                _ => return Err(refuse("serializing this .NET object")),
            },
            _ => return Err(refuse("serializing this value")),
        };
        self.line(depth, &format!("<{tag}{name}>{text}</{tag}>"));
        Ok(())
    }
}

/// The document `ConvertTo-CliXml` returns and `Export-Clixml` writes.
fn serialize(items: &[Value]) -> Result<String, EngineError> {
    let mut writer = Writer::default();
    for item in items {
        writer.value(item, None, 1)?;
    }
    let open = format!("<Objs Version=\"1.1.0.1\" xmlns=\"{NAMESPACE}\"");
    Ok(if writer.out.is_empty() {
        format!("{open} />")
    } else {
        format!("{open}>{}\n</Objs>", writer.out)
    })
}

#[derive(Default)]
struct Deserializer {
    objects: HashMap<String, Value>,
    types: HashMap<String, Vec<String>>,
}

fn leaf(element: &Element) -> Result<&str, EngineError> {
    if element.children.is_empty() {
        Ok(&element.text)
    } else {
        Err(unreadable())
    }
}

fn number<T: std::str::FromStr>(element: &Element) -> Result<T, EngineError> {
    leaf(element)?.parse().map_err(|_| unreadable())
}

/// An element that holds other elements and no text of its own.
fn container(element: &Element) -> Result<&[Element], EngineError> {
    if element.text.trim().is_empty() {
        Ok(&element.children)
    } else {
        Err(unreadable())
    }
}

impl Deserializer {
    fn value(&mut self, element: &Element, depth: usize) -> Result<Value, EngineError> {
        if depth > MAX_DEPTH {
            return Err(refuse("reading this deeply nested CLIXML"));
        }
        Ok(match element.name.as_str() {
            "Nil" => Value::Null,
            "B" => Value::Bool(match leaf(element)? {
                "true" => true,
                "false" => false,
                _ => return Err(unreadable()),
            }),
            "C" => Value::Char(number(element)?),
            "I32" => Value::Int32(number(element)?),
            "I64" => Value::Int64(number(element)?),
            "U32" => Value::UInt32(number(element)?),
            "U64" => Value::UInt64(number(element)?),
            "I16" => Value::Int16(number(element)?),
            "U16" => Value::UInt16(number(element)?),
            "By" => Value::Byte(number(element)?),
            "SB" => Value::SByte(number(element)?),
            "Db" => Value::Double(match leaf(element)? {
                "INF" => f64::INFINITY,
                "-INF" => f64::NEG_INFINITY,
                _ => number(element)?,
            }),
            "D" => {
                let text = leaf(element)?;
                let digits = text.strip_prefix('-').unwrap_or(text);
                if digits.is_empty() || !digits.chars().all(|ch| ch.is_ascii_digit() || ch == '.') {
                    return Err(unreadable());
                }
                Value::Decimal(text.into())
            }
            "S" | "SBK" => Value::String(decode(leaf(element)?)),
            "BA" => Value::array(
                unbase64(leaf(element)?)
                    .ok_or_else(unreadable)?
                    .into_iter()
                    .map(Value::Byte)
                    .collect(),
            ),
            "G" => {
                let text = Value::String(leaf(element)?.into());
                Value::object(vec![
                    ("__TypeName".into(), Value::String("System.Guid".into())),
                    ("__Text".into(), text.clone()),
                    ("Guid".into(), text),
                ])
            }
            "Version" => version_value(leaf(element)?.to_owned()),
            "TS" => timespan_value(parse_duration(leaf(element)?).ok_or_else(unreadable)?),
            "Ref" => element
                .attribute("RefId")
                .and_then(|id| self.objects.get(id))
                .cloned()
                .ok_or_else(unreadable)?,
            "Obj" => self.object(element, depth)?,
            _ => return Err(refuse("this CLIXML element")),
        })
    }

    fn named(
        &mut self,
        element: &Element,
        depth: usize,
        out: &mut Vec<(String, Value)>,
    ) -> Result<(), EngineError> {
        for child in container(element)? {
            let name = child.attribute("N").ok_or_else(unreadable)?;
            let name = decode(name).to_string_lossy();
            if is_hidden(&name) || out.iter().any(|(seen, _)| seen.eq_ignore_ascii_case(&name)) {
                return Err(refuse("this CLIXML member name"));
            }
            let value = self.value(child, depth + 1)?;
            out.push((name, value));
        }
        Ok(())
    }

    fn object(&mut self, element: &Element, depth: usize) -> Result<Value, EngineError> {
        let mut types = None;
        let mut to_string = None;
        let mut list = None;
        let mut dictionary = None;
        let mut members = Vec::new();
        let mut props = Vec::new();
        for child in container(element)? {
            match child.name.as_str() {
                "TN" => {
                    let names = container(child)?
                        .iter()
                        .map(|name| Ok(decode(leaf(name)?).to_string_lossy()))
                        .collect::<Result<Vec<_>, EngineError>>()?;
                    let id = child.attribute("RefId").ok_or_else(unreadable)?;
                    self.types.insert(id.to_owned(), names.clone());
                    types = Some(names);
                }
                "TNRef" => {
                    let names = child.attribute("RefId").and_then(|id| self.types.get(id));
                    types = Some(names.ok_or_else(unreadable)?.clone());
                }
                "ToString" => to_string = Some(decode(leaf(child)?)),
                "LST" | "IE" => {
                    let items = container(child)?
                        .iter()
                        .map(|item| self.value(item, depth + 1))
                        .collect::<Result<Vec<_>, _>>()?;
                    list = Some(items);
                }
                "DCT" => {
                    let mut pairs: Vec<(String, Value)> = Vec::new();
                    for entry in container(child)? {
                        let [key, value] = container(entry)? else {
                            return Err(unreadable());
                        };
                        if key.attribute("N") != Some("Key") || key.name != "S" {
                            return Err(refuse("a CLIXML dictionary key that is not a string"));
                        }
                        let key = decode(leaf(key)?).to_string_lossy();
                        if is_hidden(&key)
                            || key.parse::<i64>().is_ok()
                            || pairs
                                .iter()
                                .any(|(seen, _)| seen.eq_ignore_ascii_case(&key))
                        {
                            return Err(refuse("this CLIXML dictionary key"));
                        }
                        let value = self.value(value, depth + 1)?;
                        pairs.push((key, value));
                    }
                    dictionary = Some(pairs);
                }
                "MS" => self.named(child, depth, &mut members)?,
                "Props" => self.named(child, depth, &mut props)?,
                _ => return Err(refuse("this CLIXML object")),
            }
        }
        let types = types.ok_or_else(unreadable)?;
        let kind = types.first().ok_or_else(unreadable)?;
        let kind = kind.strip_prefix(DESERIALIZED).unwrap_or(kind).to_owned();
        let names = Value::array(
            types
                .iter()
                .map(|name| {
                    Value::String(if name.starts_with(DESERIALIZED) {
                        name.as_str().into()
                    } else {
                        format!("{DESERIALIZED}{name}").into()
                    })
                })
                .collect(),
        );
        let has_members = to_string.is_some() || !members.is_empty() || !props.is_empty();
        let value = match (list, dictionary) {
            (Some(items), None) if !has_members => {
                let list = ArrayList::from_values(items);
                let types = match &names {
                    Value::Array(names) => names.iter().map(ToString::to_string).collect(),
                    _ => Vec::new(),
                };
                LIST_NAMES.with_borrow_mut(|lists| lists.push((list.clone(), types)));
                Value::ArrayList(list)
            }
            (None, Some(mut pairs)) if !has_members => {
                if kind != HASHTABLE && kind != ORDERED {
                    return Err(refuse("reading this CLIXML dictionary type"));
                }
                pairs.push(("__TypeName".into(), Value::String(kind.into())));
                pairs.push((TYPE_NAMES.into(), names));
                Value::object(pairs)
            }
            (None, None) => {
                if props.iter().any(|(name, _)| {
                    members
                        .iter()
                        .any(|(seen, _)| seen.eq_ignore_ascii_case(name))
                }) {
                    return Err(refuse("this CLIXML member name"));
                }
                let listed = props
                    .iter()
                    .map(|(name, _)| Value::String(name.as_str().into()))
                    .collect::<Vec<_>>();
                let mut entries = members;
                entries.append(&mut props);
                if !listed.is_empty() {
                    entries.push((PROPS.into(), Value::array(listed)));
                }
                if let Some(text) = to_string {
                    entries.push((TO_STRING.into(), Value::Bool(true)));
                    entries.push(("__Text".into(), Value::String(text)));
                }
                entries.push((TYPE_NAMES.into(), names));
                Value::object(entries)
            }
            _ => return Err(refuse("this CLIXML object")),
        };
        if let Some(id) = element.attribute("RefId") {
            self.objects.insert(id.to_owned(), value.clone());
        }
        Ok(value)
    }
}

/// The values of a whole `<Objs>` document.
fn deserialize(source: &str) -> Result<Vec<Value>, EngineError> {
    let root = xml_reader::parse(source).ok_or_else(unreadable)?;
    if root.name != "Objs" || root.attribute("xmlns") != Some(NAMESPACE) {
        return Err(unreadable());
    }
    let mut reader = Deserializer::default();
    container(&root)?
        .iter()
        .map(|element| reader.value(element, 0))
        .collect()
}

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "force" | "noclobber" | "nooverwrite" | "whatif" | "confirm" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn error(
    command: &str,
    id: &str,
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

fn null_input(command: &str, name: &str) -> EngineError {
    error(
        command,
        "ParameterArgumentValidationErrorNullNotAllowed",
        &format!("InvalidData: (:) [{name}], ParameterBindingValidationException"),
        "System.Management.Automation.ParameterBindingValidationException",
        "Cannot bind argument to parameter 'InputObject' because it is null.",
    )
}

/// The `-Depth` range check. Depth only limits the properties of .NET
/// objects, which are not serialized here.
fn check_depth(value: &Value, command: &str, name: &str) -> Result<(), EngineError> {
    let depth = convert_int32(value)?;
    if depth >= 1 {
        return Ok(());
    }
    Err(error(
        command,
        "ParameterArgumentValidationError",
        &format!("InvalidData: (:) [{name}], ParameterBindingValidationException"),
        "System.Management.Automation.ParameterBindingValidationException",
        &format!(
            "Cannot validate argument on parameter 'Depth'. The {depth} argument is less than the minimum allowed range of 1. Supply an argument that is greater than or equal to 1 and then try the command again."
        ),
    ))
}

/// One literal or wildcard path, as text.
fn single_path(value: &Value, literal: bool) -> Result<String, EngineError> {
    let value = match value.sequence() {
        Some(items) if items.len() == 1 => items[0].clone(),
        Some(_) => return Err(refuse("CLIXML with several paths")),
        None => value.clone(),
    };
    if value.is_null_like() {
        return Err(refuse("CLIXML with a null path"));
    }
    let path = expand_home(&value.to_string());
    if literal || !path.contains(['*', '?', '[']) {
        return Ok(path);
    }
    let mut matched = expand_glob(&path);
    match matched.pop() {
        Some(path) if matched.is_empty() => Ok(path),
        _ => Err(refuse("this CLIXML wildcard path")),
    }
}

impl Engine {
    pub(super) fn convert_to_clixml(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("ConvertTo-CliXml with extra positional arguments"));
        }
        let mut object = positional.first().cloned();
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "inputobject" => object = Some(value.clone()),
                "depth" => check_depth(value, "ConvertToClixmlCommand", "ConvertTo-CliXml")?,
                "erroraction" => {}
                _ => return Err(refuse("this ConvertTo-CliXml parameter")),
            }
        }
        let items = match (object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => {
                if object.is_null_like() {
                    return Err(null_input("ConvertToClixmlCommand", "ConvertTo-CliXml"));
                }
                if matches!(object, Value::ScriptBlock(_)) {
                    return Err(refuse("a script block as ConvertTo-CliXml -InputObject"));
                }
                vec![object]
            }
            (None, Some(input)) => {
                let mut items = Vec::new();
                for item in input {
                    match item {
                        Value::AutomationNull => {}
                        Value::Null => {
                            let failure = null_input("ConvertToClixmlCommand", "ConvertTo-CliXml");
                            self.cmdlet_result::<()>(Err(failure), &named)?;
                        }
                        item => items.push(item.clone()),
                    }
                }
                items
            }
            (None, None) => return Err(refuse("ConvertTo-CliXml without input")),
        };
        let text = serialize(&items)?;
        Ok(vec![Value::String(text.into())])
    }

    pub(super) fn convert_from_clixml(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("ConvertFrom-CliXml with extra positional arguments"));
        }
        let mut object = positional.first().cloned();
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "inputobject" => object = Some(value.clone()),
                "erroraction" => {}
                _ => return Err(refuse("this ConvertFrom-CliXml parameter")),
            }
        }
        let sources: Vec<Value> = match (object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => {
                let items = object.sequence().map(|items| items.to_vec());
                items.unwrap_or_else(|| vec![object])
            }
            (None, Some(input)) => input.to_vec(),
            (None, None) => return Err(refuse("ConvertFrom-CliXml without input")),
        };
        let mut out = Vec::new();
        for source in sources {
            let Value::String(text) = source else {
                return Err(refuse("ConvertFrom-CliXml of a value that is not a string"));
            };
            if text.units().next().is_none() {
                return Err(error(
                    "ConvertFromClixmlCommand",
                    "ParameterArgumentValidationErrorEmptyStringNotAllowed",
                    "InvalidData: (:) [ConvertFrom-CliXml], ParameterBindingValidationException",
                    "System.Management.Automation.ParameterBindingValidationException",
                    "Cannot bind argument to parameter 'InputObject' because it is an empty string.",
                ));
            }
            out.extend(deserialize(&text.to_string_lossy())?);
        }
        Ok(out)
    }

    pub(super) fn export_clixml(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("Export-Clixml with extra positional arguments"));
        }
        let mut path = positional.first().cloned();
        let (mut literal, mut object, mut no_clobber) = (false, None, false);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" => path = Some(value.clone()),
                "literalpath" | "pspath" | "lp" => (path, literal) = (Some(value.clone()), true),
                "inputobject" => object = Some(value.clone()),
                "depth" => check_depth(value, "ExportClixmlCommand", "Export-Clixml")?,
                "noclobber" | "nooverwrite" => no_clobber = super::ops::is_true(value),
                "encoding"
                    if matches!(
                        value.to_string().to_ascii_lowercase().as_str(),
                        "utf8" | "utf8nobom"
                    ) => {}
                "force" | "erroraction" => {}
                _ => return Err(refuse("this Export-Clixml parameter")),
            }
        }
        let Some(path) = path else {
            return Err(refuse("Export-Clixml without a path"));
        };
        let given = single_path(&path, true)?;
        if !literal && given.contains(['*', '?', '[']) {
            return Err(refuse("Export-Clixml to a wildcard path"));
        }
        let items = match (object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => vec![object],
            (None, Some(input)) => input
                .iter()
                .filter(|item| !matches!(item, Value::AutomationNull))
                .cloned()
                .collect(),
            (None, None) => return Err(refuse("Export-Clixml without input")),
        };
        let full = std::path::absolute(&given)
            .map(|full| full.to_string_lossy().into_owned())
            .map_err(|_| refuse("this Export-Clixml path"))?;
        if no_clobber && std::path::Path::new(&full).exists() {
            return Err(error(
                "ExportClixmlCommand",
                "NoClobber",
                "ResourceExists: (:) [Export-Clixml], IOException",
                "System.IO.IOException",
                &format!("The file '{full}' already exists."),
            ));
        }
        let text = serialize(&items)?;
        std::fs::write(&full, text).map_err(|_| refuse("Export-Clixml cannot write this file"))?;
        Ok(Vec::new())
    }

    pub(super) fn import_clixml(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("Import-Clixml with extra positional arguments"));
        }
        let mut path = positional.first().cloned();
        let mut literal = false;
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" => path = Some(value.clone()),
                "literalpath" | "pspath" | "lp" => (path, literal) = (Some(value.clone()), true),
                "erroraction" => {}
                _ => return Err(refuse("this Import-Clixml parameter")),
            }
        }
        let paths = match (path, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("Import-Clixml path with pipeline input")),
            (Some(path), None) => {
                let items = path.sequence().map(|items| items.to_vec());
                items.unwrap_or_else(|| vec![path])
            }
            (None, Some(input)) => input.to_vec(),
            (None, None) => return Err(refuse("Import-Clixml without a path")),
        };
        let mut out = Vec::new();
        for path in paths {
            if hidden_type(&path).is_some() {
                return Err(refuse("Import-Clixml from a file object"));
            }
            let path = single_path(&path, literal)?;
            let full = std::path::absolute(&path)
                .map(|full| full.to_string_lossy().into_owned())
                .map_err(|_| refuse("this Import-Clixml path"))?;
            let bytes = match std::fs::read(&full) {
                Ok(bytes) => bytes,
                Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
                    return Err(error(
                        "ImportClixmlCommand",
                        "FileOpenFailure",
                        "OpenError: (:) [Import-Clixml], FileNotFoundException",
                        "System.IO.FileNotFoundException",
                        &format!("Could not find file '{full}'."),
                    ));
                }
                Err(_) => return Err(refuse("Import-Clixml cannot read this file")),
            };
            out.extend(deserialize(&encoding::decode_with_bom(&bytes))?);
        }
        Ok(out)
    }
}
