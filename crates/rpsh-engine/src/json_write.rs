//! `ConvertTo-Json`: the text Newtonsoft writes for the values rpsh has.

use super::{events, is_hidden};
use rpsh_runtime::{Object, RuntimeError, Value};
use std::fmt::Write as _;

/// `-EscapeHandling`.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Escape {
    Default,
    NonAscii,
    Html,
}

impl Escape {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "default" => Some(Self::Default),
            "escapenonascii" => Some(Self::NonAscii),
            "escapehtml" => Some(Self::Html),
            _ => None,
        }
    }
}

pub(super) struct Writer {
    depth: usize,
    compress: bool,
    escape: Escape,
    /// `-EnumsAsStrings`: an enum becomes its name instead of its number.
    pub(super) enums_as_strings: bool,
    /// Set once a value below `depth` was written as its string.
    pub truncated: bool,
    /// The objects being written. A repeated one is only cut off by `depth`.
    outer: Vec<Object>,
}

fn refused(feature: &'static str) -> RuntimeError {
    RuntimeError::NotImplemented { feature }
}

/// The text Newtonsoft writes for a `DateTime`: the round-trip format, the
/// fraction trimmed of trailing zeros, and the suffix that the kind asks for.
fn datetime_roundtrip(entries: &[(String, Value)]) -> String {
    let field = |name: &str| -> i64 {
        entries
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| super::convert_int64(value).ok())
            .unwrap_or(0)
    };
    let mut text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        field("__Year"),
        field("__Month"),
        field("__Day"),
        field("__Hour"),
        field("__Minute"),
        field("__Second"),
    );
    let fraction = field("__Fraction");
    if fraction > 0 {
        let digits = format!("{:07}", fraction);
        let trimmed = digits.trim_end_matches('0');
        if !trimmed.is_empty() {
            text.push('.');
            text.push_str(trimmed);
        }
    }
    match field("__Kind") {
        1 => text.push('Z'),
        2 => {
            // The offset that was valid where the wall time sits. The wall
            // time read as UTC gives the zone a question it can answer.
            let wall = super::days_from_civil(
                field("__Year") as i32,
                field("__Month") as i32,
                field("__Day") as i32,
            ) * 86_400
                + field("__Hour") * 3_600
                + field("__Minute") * 60
                + field("__Second");
            let offset = super::clock::offset_at(wall - super::clock::offset_at(wall));
            let sign = if offset < 0 { '-' } else { '+' };
            let _ = write!(
                text,
                "{sign}{:02}:{:02}",
                offset.rem_euclid(86_400) / 3_600,
                (offset.rem_euclid(3_600)) / 60
            );
        }
        _ => {}
    }
    text
}

/// The names of .NET types whose properties rpsh holds as pwsh serializes them.
const PLAIN_TYPES: &[&str] = &[
    "System.Collections.DictionaryEntry",
    "System.Collections.Hashtable",
    "System.Collections.Specialized.OrderedDictionary",
    "System.Guid",
    "System.Management.Automation.OrderedHashtable",
    "System.Management.Automation.PSCustomObject",
    "System.Management.Automation.PSObject",
    "System.Version",
];

fn type_name(entries: &[(String, Value)]) -> Option<String> {
    entries
        .iter()
        .find_map(|(key, value)| match (key.as_str(), value) {
            ("__TypeName", Value::String(name)) => Some(name.to_string_lossy()),
            _ => None,
        })
}

/// What a value beyond `-Depth` is written as: its `ToString()`.
fn cut_off(value: &Value) -> String {
    let element = |item: &Value| match item.sequence() {
        Some(_) => "System.Object[]".to_owned(),
        None => item.to_ps_string().to_string_lossy(),
    };
    match value.sequence() {
        Some(items) => items.iter().map(element).collect::<Vec<_>>().join(" "),
        None => value.to_ps_string().to_string_lossy(),
    }
}

impl Writer {
    pub(super) fn new(depth: usize, compress: bool, escape: Escape) -> Self {
        Self {
            depth,
            compress,
            escape,
            enums_as_strings: false,
            truncated: false,
            outer: Vec::new(),
        }
    }

    pub(super) fn text(&mut self, value: &Value) -> Result<String, RuntimeError> {
        self.value(value, 0)
    }

    fn value(&mut self, value: &Value, level: usize) -> Result<String, RuntimeError> {
        if let Some(text) = super::extended_string(value) {
            return Ok(self.quote(&text.to_string_lossy()));
        }
        let value = value.base_value();
        if let Some(items) = value.sequence() {
            if level > self.depth {
                self.truncated = true;
                return Ok(self.quote(&cut_off(value)));
            }
            let mut parts = Vec::with_capacity(items.len());
            for item in items.iter() {
                parts.push(self.value(item, level + 1)?);
            }
            return Ok(self.group('[', parts, ']', level));
        }
        Ok(match value {
            Value::Null | Value::AutomationNull => "null".to_owned(),
            Value::Bool(value) => value.to_string(),
            Value::Char(unit) => {
                let ch = char::from_u32(u32::from(*unit)).unwrap_or(char::REPLACEMENT_CHARACTER);
                self.quote(&ch.to_string())
            }
            Value::Int32(_)
            | Value::Int64(_)
            | Value::UInt32(_)
            | Value::UInt64(_)
            | Value::Int16(_)
            | Value::UInt16(_)
            | Value::Byte(_)
            | Value::SByte(_)
            | Value::BigInteger(_) => value.to_string(),
            Value::Double(number) if !number.is_finite() => {
                return Err(refused("ConvertTo-Json of NaN or infinity"));
            }
            // A whole floating-point number keeps its decimal place.
            Value::Double(_) | Value::Decimal(_) => {
                let mut text = value.to_string();
                if !text.contains(['.', 'E', 'e']) {
                    text.push_str(".0");
                }
                text
            }
            Value::String(text) => self.quote(&text.to_string_lossy()),
            Value::Object(object) => self.object(value, object, level)?,
            _ => return Err(refused("ConvertTo-Json for this value")),
        })
    }

    /// The object Newtonsoft writes for a `TimeSpan`: every field, in its
    /// order, from the ticks.
    fn timespan(&mut self, ticks: i64, level: usize) -> String {
        const SECOND: i64 = 10_000_000;
        const MINUTE: i64 = 60 * SECOND;
        const HOUR: i64 = 60 * MINUTE;
        const DAY: i64 = 24 * HOUR;
        let total = |ticks: i64, unit: i64| Value::Double(ticks as f64 / unit as f64);
        let entries = [
            ("Ticks", Value::Int64(ticks)),
            ("Days", Value::Int32((ticks / DAY) as i32)),
            ("Hours", Value::Int32(((ticks / HOUR) % 24) as i32)),
            (
                "Milliseconds",
                Value::Int32(((ticks / 10_000) % 1_000) as i32),
            ),
            ("Microseconds", Value::Int32(((ticks / 10) % 1_000) as i32)),
            ("Nanoseconds", Value::Int32(((ticks % 10) * 100) as i32)),
            ("Minutes", Value::Int32(((ticks / MINUTE) % 60) as i32)),
            ("Seconds", Value::Int32(((ticks / SECOND) % 60) as i32)),
            ("TotalDays", total(ticks, DAY)),
            ("TotalHours", total(ticks, HOUR)),
            ("TotalMilliseconds", total(ticks, 10_000)),
            ("TotalMicroseconds", total(ticks, 10)),
            ("TotalNanoseconds", total(ticks * 100, 1)),
            ("TotalMinutes", total(ticks, MINUTE)),
            ("TotalSeconds", total(ticks, SECOND)),
        ];
        let separator = if self.compress { ":" } else { ": " };
        let parts = entries
            .iter()
            .map(|(name, value)| {
                // The numbers are all plain: they cannot recurse.
                format!(
                    "{}{separator}{}",
                    self.quote(name),
                    self.value(value, level + 1)
                        .unwrap_or_else(|_| "null".into())
                )
            })
            .collect::<Vec<_>>();
        self.group('{', parts, '}', level)
    }

    fn object(
        &mut self,
        value: &Value,
        object: &Object,
        level: usize,
    ) -> Result<String, RuntimeError> {
        let entries = object.entries().to_vec();
        // A job's state is read live and is only part of the object.
        if entries.iter().any(|(name, _)| name == events::STATE) {
            return Err(refused("ConvertTo-Json of a job"));
        }
        if entries
            .iter()
            .any(|(name, _)| name == "__NumericKeys" || name == "__ProcessName")
        {
            return Err(refused("ConvertTo-Json for this value"));
        }
        let kind = type_name(&entries);
        match kind.as_deref() {
            Some("System.DateTime") => {
                return Ok(self.quote(&datetime_roundtrip(&entries)));
            }
            Some("System.TimeSpan") => {
                let ticks = super::timespan_ticks(value).unwrap_or(0);
                return Ok(self.timespan(ticks, level));
            }
            _ if entries.iter().any(|(name, _)| name == "__EnumValue") => {
                let number = entries
                    .iter()
                    .find(|(name, _)| name == "__EnumValue")
                    .and_then(|(_, value)| super::convert_int64(value).ok())
                    .unwrap_or(0);
                return Ok(if self.enums_as_strings {
                    let name = entries
                        .iter()
                        .find(|(name, _)| name == "__Text")
                        .map(|(_, value)| value.to_string())
                        .unwrap_or_default();
                    self.quote(&name)
                } else {
                    number.to_string()
                });
            }
            _ => {}
        }
        if let Some(kind) = &kind
            && kind.starts_with("System.")
            && !PLAIN_TYPES.contains(&kind.as_str())
        {
            return Err(refused("ConvertTo-Json for this .NET type"));
        }
        if level > self.depth {
            self.truncated = true;
            return Ok(self.quote(&cut_off(value)));
        }
        if self.outer.iter().any(|seen| seen.same(object)) && self.depth > 16 {
            return Err(refused("ConvertTo-Json of an object that holds itself"));
        }
        self.outer.push(object.clone());
        let mut parts = Vec::with_capacity(entries.len());
        let separator = if self.compress { ":" } else { ": " };
        for (name, value) in entries.iter().filter(|(name, _)| !is_hidden(name)) {
            let name = self.quote(name);
            let value = self.value(value, level + 1)?;
            parts.push(format!("{name}{separator}{value}"));
        }
        if kind.as_deref() == Some("System.Version") {
            // `MajorRevision` and `MinorRevision` are the halves of `Revision`.
            let revision = entries
                .iter()
                .find(|(name, _)| name == "Revision")
                .and_then(|(_, value)| value.to_string().parse::<i32>().ok())
                .ok_or_else(|| refused("ConvertTo-Json of this version"))?;
            for (name, half) in [
                ("MajorRevision", revision >> 16),
                ("MinorRevision", i32::from(revision as i16)),
            ] {
                let name = self.quote(name);
                parts.push(format!("{name}{separator}{half}"));
            }
        }
        self.outer.pop();
        Ok(self.group('{', parts, '}', level))
    }

    fn group(&self, open: char, parts: Vec<String>, close: char, level: usize) -> String {
        if parts.is_empty() {
            return format!("{open}{close}");
        }
        if self.compress {
            return format!("{open}{}{close}", parts.join(","));
        }
        let pad = " ".repeat(level * 2);
        let separator = format!(",\n{pad}  ");
        format!("{open}\n{pad}  {}\n{pad}{close}", parts.join(&separator))
    }

    fn quote(&self, text: &str) -> String {
        let mut out = String::from("\"");
        for ch in text.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                ch if ch < ' '
                    || matches!(ch, '\u{85}' | '\u{2028}' | '\u{2029}')
                    || (self.escape == Escape::Html && matches!(ch, '<' | '>' | '&' | '\''))
                    || (self.escape == Escape::NonAscii && !ch.is_ascii()) =>
                {
                    for unit in ch.encode_utf16(&mut [0; 2]) {
                        let _ = write!(out, "\\u{unit:04x}");
                    }
                }
                ch => out.push(ch),
            }
        }
        out.push('"');
        out
    }
}
