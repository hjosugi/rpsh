//! TimeSpan exposes more properties than the default PowerShell list view.
use super::{format_timespan, method_error, visible_entries};
use rpsh_runtime::{RuntimeError, Value};

pub(super) fn fields(ticks: i64) -> [(&'static str, Value); 15] {
    const SECOND: i64 = 10_000_000;
    const MINUTE: i64 = 60 * SECOND;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let total = |ticks: i64, unit: i64| Value::Double(ticks as f64 / unit as f64);
    [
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
        ("TotalNanoseconds", Value::Double(ticks as f64 * 100.0)),
        ("TotalMinutes", total(ticks, MINUTE)),
        ("TotalSeconds", total(ticks, SECOND)),
    ]
}

pub(super) fn display_entries(entries: &[(String, Value)]) -> Vec<(&String, &Value)> {
    if !entries.iter().any(|(k, v)| {
        k == "__TypeName"
            && matches!(v, Value::String(s) if s.as_ascii() == Some("System.TimeSpan"))
    }) {
        return visible_entries(entries);
    }
    [
        "Days",
        "Hours",
        "Minutes",
        "Seconds",
        "Milliseconds",
        "Ticks",
        "TotalDays",
        "TotalHours",
        "TotalMinutes",
        "TotalSeconds",
        "TotalMilliseconds",
    ]
    .iter()
    .filter_map(|name| entries.iter().find(|(k, _)| k == name))
    .map(|(k, v)| (k, v))
    .collect()
}

pub(super) fn to_string(ticks: i64, args: &[Value]) -> Result<Value, RuntimeError> {
    let pattern = match args {
        [] | [Value::Null] => String::new(),
        [Value::String(text)] => text.to_string_lossy(),
        _ => {
            return Err(RuntimeError::NotImplemented {
                feature: "TimeSpan.ToString with format provider",
            });
        }
    };
    let text = match pattern.as_str() {
        "" | "c" | "t" | "T" => format_timespan(ticks),
        "g" | "G" => {
            return Err(RuntimeError::NotImplemented {
                feature: "culture-specific TimeSpan format",
            });
        }
        _ => custom(ticks, &pattern).ok_or_else(|| {
            method_error::invocation(
                "FormatException",
                "ToString",
                1,
                "Input string was not in a correct format.",
            )
        })?,
    };
    Ok(Value::String(text.into()))
}

// Custom formats use absolute components. Separators and signs are literals.
fn custom(ticks: i64, pattern: &str) -> Option<String> {
    let n = ticks.unsigned_abs();
    let seconds = n / 10_000_000;
    if pattern.chars().count() == 1 {
        return None;
    }
    let mut chars = pattern.chars().peekable();
    let mut out = String::new();
    while let Some(mut c) = chars.next() {
        match c {
            '\\' => {
                out.push(chars.next()?);
                continue;
            }
            '\'' | '"' => {
                loop {
                    let next = chars.next()?;
                    if next == c {
                        break;
                    }
                    out.push(if next == '\\' { chars.next()? } else { next });
                }
                continue;
            }
            _ => {}
        }
        let mut width = 1;
        if c == '%' {
            c = chars.next()?;
        } else {
            while chars.next_if_eq(&c).is_some() {
                width += 1;
            }
        }
        let v = match c {
            'd' if width <= 8 => seconds / 86400,
            'h' if width <= 2 => seconds / 3600 % 24,
            'm' if width <= 2 => seconds / 60 % 60,
            's' if width <= 2 => seconds % 60,
            'f' | 'F' if width <= 7 => {
                let digits = format!("{:07}", n % 10_000_000);
                let part = &digits[..width];
                out.push_str(if c == 'F' {
                    part.trim_end_matches('0')
                } else {
                    part
                });
                continue;
            }
            _ => return None,
        };
        out.push_str(&format!("{v:0width$}"));
    }
    Some(out)
}
