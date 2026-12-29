//! Format-Hex. Upstream: `FormatHex` and `ByteCollection`
//! (`Microsoft.PowerShell.Commands.Utility`).

use std::cell::Cell;

use rpsh_format::{Column, header, row, wrap};
use rpsh_runtime::{PsString, RuntimeError, Value};

use super::ArgumentBinding;
use super::{
    Engine, EngineError, PreparedArguments, ScriptException, convert_int64, errors, expand_glob,
    expand_home, flatten_value, functions, hidden_type, out_file_encoding,
};

pub(super) const TYPE_NAME: &str = "Microsoft.PowerShell.Commands.ByteCollection";
const LINE: usize = 16;

const COLUMNS: [Column; 3] = [
    Column {
        header: "Offset",
        width: 16,
        right: true,
    },
    Column {
        header: "Bytes\n00 01 02 03 04 05 06 07 08 09 0A 0B 0C 0D 0E 0F",
        width: 47,
        right: false,
    },
    Column {
        header: "Ascii",
        width: 16,
        right: false,
    },
];

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "raw" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn exception(exception_type: &str, message: &str) -> Value {
    Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ])
}

fn error(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},Microsoft.PowerShell.Commands.FormatHex"),
        category,
        exception(exception_type, message),
        message,
        target,
    )))
}

fn unsupported_type(type_name: &str) -> EngineError {
    error(
        "FormatHexTypeNotSupported",
        &format!("InvalidArgument: ({type_name}:RuntimeType) [Format-Hex], ArgumentException"),
        "System.ArgumentException",
        &format!(
            "Cannot convert input of type '{type_name}' to hexadecimal. To view the hexadecimal formatting of its string representation, pipe it to the Out-String cmdlet before piping it to Format-Hex."
        ),
        Value::Type(type_name.into()),
    )
}

fn null_input(category: &str) -> EngineError {
    error(
        "ParameterArgumentValidationErrorNullNotAllowed",
        category,
        "System.Management.Automation.ParameterBindingValidationException",
        "Cannot bind argument to parameter 'InputObject' because it is null.",
        Value::Null,
    )
}

/// The `ValidateRange` failure of `-Offset` or `-Count`.
fn out_of_range(name: &str, value: i64, bound: &str) -> EngineError {
    error(
        "ParameterArgumentValidationError",
        "InvalidData: (:) [Format-Hex], ParameterBindingValidationException",
        "System.Management.Automation.ParameterBindingValidationException",
        &format!(
            "Cannot validate argument on parameter '{name}'. The argument \"{value}\" cannot be validated because its value is not {bound}."
        ),
        Value::Null,
    )
}

/// `{0:X8}` of an object hash, which the reference draws per process.
fn group_label(name: &str, full_name: &str) -> String {
    thread_local! { static SEED: Cell<u32> = const { Cell::new(0) }; }
    let seed = SEED.with(|seed| {
        seed.set(seed.get().wrapping_add(1));
        seed.get()
    });
    let hash = seed.wrapping_mul(0x9E37_79B1) & 0x07FF_FFFF;
    format!("{name} ({full_name}) <{hash:08X}>")
}

fn collection(offset: u64, bytes: &[u8], path: Option<&str>, label: &str) -> Value {
    let hex_offset = format!("{offset:016X}");
    let hex = bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let ascii: String = bytes
        .iter()
        .map(|&byte| match byte {
            0 => ' ',
            0x01..=0x1F | 0x7F..=0x9F => '\u{FFFD}',
            other => char::from(other),
        })
        .collect();
    let newline = if bytes.len() == LINE { "\n" } else { "" };
    let text = format!("{hex_offset}   {hex:<47}  {ascii:<16}{newline}");
    let string = |text: &str| Value::String(PsString::from(text));
    Value::object(vec![
        ("__TypeName".into(), string(TYPE_NAME)),
        ("__Text".into(), string(&text)),
        ("Offset".into(), Value::UInt32(offset as u32)),
        ("Offset64".into(), Value::UInt64(offset)),
        (
            "Bytes".into(),
            Value::array(bytes.iter().copied().map(Value::Byte).collect()),
        ),
        ("Path".into(), path.map_or(Value::Null, string)),
        ("HexOffset".into(), string(&hex_offset)),
        ("Label".into(), string(label)),
        ("HexBytes".into(), string(&hex)),
        ("Ascii".into(), string(&ascii)),
    ])
}

/// The bytes of one input value and the .NET type the group is named after.
/// The last field says whether successive values of the type share a group.
fn input_bytes(
    value: &Value,
    encoding: Option<&Value>,
) -> Result<(Vec<u8>, &'static str, &'static str, bool), EngineError> {
    macro_rules! number {
        ($bytes:expr, $name:literal) => {
            Ok(($bytes.to_vec(), $name, concat!("System.", $name), true))
        };
    }
    match value.base_value() {
        Value::String(text) => {
            let mut bytes = Vec::new();
            let encoding = match encoding {
                Some(value) => out_file_encoding(value)?,
                None => super::encoding::UTF8,
            };
            encoding.encode(&text.to_string_lossy(), &mut bytes);
            Ok((bytes, "String", "System.String", false))
        }
        Value::Bool(value) => number!(i32::from(*value).to_le_bytes(), "Boolean"),
        Value::Char(value) => number!([*value as u8], "Char"),
        Value::Int32(value) => number!(value.to_le_bytes(), "Int32"),
        Value::Int64(value) => number!(value.to_le_bytes(), "Int64"),
        Value::UInt32(value) => number!(value.to_le_bytes(), "UInt32"),
        Value::UInt64(value) => number!(value.to_le_bytes(), "UInt64"),
        Value::Int16(value) => number!(value.to_le_bytes(), "Int16"),
        Value::UInt16(value) => number!(value.to_le_bytes(), "UInt16"),
        Value::Byte(value) => number!([*value], "Byte"),
        Value::SByte(value) => number!(value.to_le_bytes(), "SByte"),
        Value::Double(value) => number!(value.to_le_bytes(), "Double"),
        Value::Array(items) => {
            // There is no typed byte[] here, so an array of bytes is one.
            let bytes: Option<Vec<u8>> = items
                .iter()
                .map(|item| match item {
                    Value::Byte(byte) => Some(*byte),
                    _ => None,
                })
                .collect();
            match bytes {
                Some(bytes) if !bytes.is_empty() => Ok((bytes, "Byte[]", "System.Byte[]", false)),
                _ => {
                    // Numbers of one type may have come from a typed array.
                    let typed = items.first().is_none_or(|first| {
                        !matches!(first, Value::String(_) | Value::Object(_))
                            && items
                                .iter()
                                .all(|item| item.type_name() == first.type_name())
                    });
                    if typed {
                        Err(refuse("Format-Hex of this array"))
                    } else {
                        Err(unsupported_type("System.Object[]"))
                    }
                }
            }
        }
        Value::StringArray(_) => Err(unsupported_type("System.String[]")),
        Value::Decimal(_) => Err(unsupported_type("System.Decimal")),
        Value::BigInteger(_) => Err(unsupported_type("System.Numerics.BigInteger")),
        Value::Object(_) => {
            let name = hidden_type(value)
                .unwrap_or_else(|| "System.Management.Automation.PSCustomObject".to_owned());
            match name.as_str() {
                "System.Management.Automation.PSCustomObject"
                | "System.Collections.Hashtable"
                | "System.Collections.Specialized.OrderedDictionary"
                | "System.DateTime"
                | "System.TimeSpan"
                | "System.Guid"
                | "System.Version" => Err(unsupported_type(&name)),
                _ => Err(refuse("Format-Hex of this object")),
            }
        }
        _ => Err(refuse("Format-Hex of this value")),
    }
}

/// The window `-Offset` and `-Count` leave of one byte stream.
struct Stream {
    bytes: Vec<u8>,
    skip: u64,
    left: u64,
    offset: u64,
    label: String,
    path: Option<String>,
}

impl Stream {
    fn new(label: String, path: Option<String>, skip: u64, left: u64, offset: u64) -> Self {
        Self {
            bytes: Vec::new(),
            skip,
            left,
            offset,
            label,
            path,
        }
    }

    fn push(&mut self, bytes: &[u8], out: &mut Vec<Value>) {
        let skipped = usize::try_from(self.skip).map_or(bytes.len(), |n| n.min(bytes.len()));
        self.skip -= skipped as u64;
        let rest = &bytes[skipped..];
        let taken = usize::try_from(self.left).map_or(rest.len(), |n| n.min(rest.len()));
        self.left -= taken as u64;
        self.bytes.extend_from_slice(&rest[..taken]);
        let full = self.bytes.len() / LINE * LINE;
        for line in self.bytes[..full].chunks(LINE) {
            out.push(collection(
                self.offset,
                line,
                self.path.as_deref(),
                &self.label,
            ));
            self.offset += LINE as u64;
        }
        self.bytes.drain(..full);
    }

    fn finish(self, out: &mut Vec<Value>) {
        if !self.bytes.is_empty() {
            out.push(collection(
                self.offset,
                &self.bytes,
                self.path.as_deref(),
                &self.label,
            ));
        }
    }
}

/// The table of one run of `ByteCollection` objects, a header per label.
pub(super) fn render(items: &[Value], width: usize) -> String {
    let field = |item: &Value, name: &str| match item {
        Value::Object(entries) => {
            let entries = entries.entries();
            entries
                .iter()
                .find(|(key, _)| key == name)
                .map_or_else(String::new, |(_, value)| value.to_string())
        }
        _ => String::new(),
    };
    let mut out = String::from("\n");
    let mut open: Option<String> = None;
    for item in items {
        let label = field(item, "Label");
        if open.as_ref() != Some(&label) {
            if open.is_some() {
                out.push('\n');
            }
            for line in wrap(&format!("   Label: {label}"), width) {
                out.push_str(&line);
                out.push('\n');
            }
            out.push('\n');
            header(&COLUMNS, width, &mut out);
            open = Some(label);
        }
        let values = ["HexOffset", "HexBytes", "Ascii"].map(|name| field(item, name));
        row(&COLUMNS, width, &values, &mut out);
    }
    out.push('\n');
    out
}

struct Options<'a> {
    skip: u64,
    count: u64,
    encoding: Option<&'a Value>,
}

impl Engine {
    fn hex_file(
        &mut self,
        path: &str,
        options: &Options<'_>,
        named: &[(String, Value)],
        out: &mut Vec<Value>,
    ) -> Result<(), EngineError> {
        let full = std::path::absolute(path)
            .map(|full| full.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_owned());
        let failure = match std::fs::metadata(&full) {
            // Upstream throws here, so -ErrorAction has no say.
            Ok(metadata) if metadata.is_dir() => {
                return Err(error(
                    "System.UnauthorizedAccessException",
                    "NotSpecified: (:) [Format-Hex], UnauthorizedAccessException",
                    "System.UnauthorizedAccessException",
                    &format!("Access to the path '{full}' is denied."),
                    Value::Null,
                ));
            }
            Ok(metadata) if !metadata.is_file() => {
                return Err(refuse("Format-Hex of a special file"));
            }
            Ok(_) => None,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Some(error(
                "FileNotFound",
                "ObjectNotFound: (System.String[]:String[]) [Format-Hex], ItemNotFoundException",
                "System.Management.Automation.ItemNotFoundException",
                &format!("Cannot find path '{full}' because it does not exist."),
                Value::array(vec![Value::String(full.as_str().into())]),
            )),
            Err(_) => return Err(refuse("Format-Hex cannot read this file")),
        };
        if let Some(failure) = failure {
            self.cmdlet_result::<()>(Err(failure), named)?;
            return Ok(());
        }
        let bytes = std::fs::read(&full).map_err(|_| refuse("Format-Hex cannot read this file"))?;
        let start = usize::try_from(options.skip).map_or(bytes.len(), |n| n.min(bytes.len()));
        let mut stream = Stream::new(full.clone(), Some(full), 0, options.count, options.skip);
        stream.push(&bytes[start..], out);
        stream.finish(out);
        Ok(())
    }

    pub(super) fn format_hex(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        let mut paths = None;
        let mut literal = false;
        let mut object = None;
        let mut options = Options {
            skip: 0,
            count: u64::MAX,
            encoding: None,
        };
        if positional.len() > 1 {
            return Err(refuse("Format-Hex with extra positional arguments"));
        }
        if let Some(path) = positional.first() {
            paths = Some(path.clone());
        }
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" => paths = Some(value.clone()),
                "literalpath" | "pspath" | "lp" => {
                    paths = Some(value.clone());
                    literal = true;
                }
                "inputobject" => object = Some(value.clone()),
                "encoding" => options.encoding = Some(value),
                "offset" => {
                    let number = convert_int64(value)?;
                    options.skip = u64::try_from(number).map_err(|_| {
                        out_of_range("Offset", number, "greater than or equal to zero")
                    })?;
                }
                "count" => {
                    let number = convert_int64(value)?;
                    if number <= 0 {
                        return Err(out_of_range("Count", number, "greater than zero"));
                    }
                    options.count = number as u64;
                }
                "erroraction" => {}
                _ => return Err(refuse("this Format-Hex parameter")),
            }
        }
        let mut out = Vec::new();
        if let Some(paths) = paths {
            if object.is_some() || options.encoding.is_some() || pipeline.is_some() {
                return Err(refuse("Format-Hex paths with input or -Encoding"));
            }
            for path in flatten_value(paths) {
                if path.is_null_like() {
                    return Err(refuse("Format-Hex with a null path"));
                }
                let path = expand_home(&path.to_string());
                if !literal && path.contains(['*', '?', '[']) {
                    let mut matched = expand_glob(&path);
                    matched.sort();
                    for path in matched {
                        self.hex_file(&path, &options, &named, &mut out)?;
                    }
                } else {
                    self.hex_file(&path, &options, &named, &mut out)?;
                }
            }
            return Ok(out);
        }
        let inputs: &[Value] = match (&object, pipeline) {
            (Some(_), Some(_)) => {
                return Err(refuse("Format-Hex -InputObject with pipeline input"));
            }
            (Some(object), None) => {
                if object.is_null_like() {
                    return Err(null_input(
                        "InvalidData: (:) [Format-Hex], ParameterBindingValidationException",
                    ));
                }
                std::slice::from_ref(object)
            }
            (None, Some(input)) => input,
            (None, None) => return Err(refuse("Format-Hex without input")),
        };
        // The open group of same-typed values, and its type.
        let mut open: Option<(&'static str, Stream)> = None;
        for input in inputs {
            if matches!(input, Value::AutomationNull) {
                continue;
            }
            if input.is_null_like() {
                let failure = null_input(
                    "InvalidData: (:) [Format-Hex], ParameterBindingValidationException",
                );
                self.cmdlet_result::<()>(Err(failure), &named)?;
                continue;
            }
            let file = match hidden_type(input).as_deref() {
                Some("System.IO.FileInfo" | "System.IO.DirectoryInfo") => match input {
                    Value::Object(entries) => {
                        let entries = entries.entries();
                        Some(
                            entries
                                .iter()
                                .find(|(key, _)| key == "FullName")
                                .map(|(_, value)| value.to_string())
                                .ok_or_else(|| refuse("Format-Hex of this file object"))?,
                        )
                    }
                    _ => None,
                },
                _ => None,
            };
            if let Some(file) = file {
                if let Some((_, stream)) = open.take() {
                    stream.finish(&mut out);
                }
                self.hex_file(&file, &options, &named, &mut out)?;
                continue;
            }
            let (bytes, name, full_name, shared) = match input_bytes(input, options.encoding) {
                Ok(found) => found,
                Err(failure @ EngineError::Script(_)) => {
                    self.cmdlet_result::<()>(Err(failure), &named)?;
                    continue;
                }
                Err(other) => return Err(other),
            };
            if let Some((kind, stream)) = &mut open
                && shared
                && *kind == name
            {
                stream.push(&bytes, &mut out);
                continue;
            }
            if let Some((_, stream)) = open.take() {
                stream.finish(&mut out);
            }
            let mut stream = Stream::new(
                group_label(name, full_name),
                None,
                options.skip,
                options.count,
                0,
            );
            stream.push(&bytes, &mut out);
            if shared {
                open = Some((name, stream));
            } else {
                stream.finish(&mut out);
            }
        }
        if let Some((_, stream)) = open {
            stream.finish(&mut out);
        }
        Ok(out)
    }
}
