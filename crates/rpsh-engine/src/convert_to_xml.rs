//! ConvertTo-Xml with `-As String` and `-As Stream`. Upstream:
//! `ConvertToXmlCommand` and `CustomSerialization`. The default `-As Document`
//! needs an `XmlDocument`, which rpsh does not have.

use rpsh_runtime::{RuntimeError, Value, clr_double_text};

use super::ArgumentBinding;
use super::{
    Engine, EngineError, PreparedArguments, convert_int32, format_timespan, format_views,
    functions, hidden_type, pstypenames, timespan_ticks, visible_entries,
};

const HEADER: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";
const CUSTOM: &str = "System.Management.Automation.PSCustomObject";
const HASHTABLE: &str = "System.Collections.Hashtable";
const ORDERED: &str = "System.Collections.Specialized.OrderedDictionary";
/// Deeper lists are refused rather than overflowing the stack.
const MAX_LEVEL: usize = 32;

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "notypeinformation" | "nti" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

enum Body {
    /// `<Object ... />`.
    Empty,
    Text(String),
    Children(Vec<Element>),
}

struct Element {
    name: Option<String>,
    type_name: Option<&'static str>,
    body: Body,
}

/// Text or attribute content the way `XmlWriter` writes it.
fn escape(text: &str, attribute: bool) -> Result<String, EngineError> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\t' if attribute => out.push_str("&#x9;"),
            '\n' if attribute => out.push_str("&#xA;"),
            '\r' if attribute => out.push_str("&#xD;"),
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\t' | '\n' => out.push(ch),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                return Err(refuse("this character in XML"));
            }
            ch => out.push(ch),
        }
    }
    Ok(out)
}

fn scalar(value: &Value) -> Result<(&'static str, String), EngineError> {
    let text = value.to_string();
    Ok(match value {
        Value::String(units) => (
            "System.String",
            String::from_utf16(&units.units().collect::<Vec<_>>())
                .map_err(|_| refuse("this character in XML"))?,
        ),
        Value::Bool(_) => ("System.Boolean", text),
        Value::Char(_) => ("System.Char", text),
        Value::Int16(_) => ("System.Int16", text),
        Value::Int32(_) => ("System.Int32", text),
        Value::Int64(_) => ("System.Int64", text),
        Value::UInt16(_) => ("System.UInt16", text),
        Value::UInt32(_) => ("System.UInt32", text),
        Value::UInt64(_) => ("System.UInt64", text),
        Value::Byte(_) => ("System.Byte", text),
        Value::SByte(_) => ("System.SByte", text),
        Value::Decimal(_) => ("System.Decimal", text),
        Value::Double(number) => (
            "System.Double",
            if number.is_infinite() {
                if *number > 0.0 { "∞" } else { "-∞" }.into()
            } else {
                clr_double_text(*number)
            },
        ),
        Value::Object(_) => match hidden_type(value).as_deref() {
            Some("System.Guid") => ("System.Guid", text),
            Some("System.Version") => ("System.Version", text),
            Some("System.TimeSpan") => (
                "System.TimeSpan",
                format_timespan(
                    timespan_ticks(value)
                        .ok_or_else(|| refuse("ConvertTo-Xml of this TimeSpan"))?,
                ),
            ),
            _ => return Err(refuse("ConvertTo-Xml of this .NET object")),
        },
        _ => return Err(refuse("ConvertTo-Xml of this value")),
    })
}

#[derive(Clone, Copy)]
struct Builder {
    types: bool,
}

impl Builder {
    fn typed(self, name: Option<String>, type_name: &'static str, body: Body) -> Element {
        Element {
            name,
            type_name: self.types.then_some(type_name),
            body,
        }
    }

    fn list(
        self,
        name: Option<String>,
        type_name: &'static str,
        children: Vec<Element>,
    ) -> Element {
        let body = if children.is_empty() {
            Body::Empty
        } else {
            Body::Children(children)
        };
        self.typed(name, type_name, body)
    }

    /// One value at `level` below `<Objects>`. `member` says it is a custom
    /// object's property, whose null is typed.
    fn element(
        self,
        value: &Value,
        name: Option<String>,
        level: usize,
        member: bool,
    ) -> Result<Element, EngineError> {
        if level > MAX_LEVEL {
            return Err(refuse("ConvertTo-Xml of this deeply nested value"));
        }
        let items = |items: &[Value]| {
            items
                .iter()
                .map(|item| self.element(item, None, level + 1, false))
                .collect::<Result<Vec<_>, _>>()
        };
        match value {
            Value::Null | Value::AutomationNull => Ok(if member {
                self.typed(name, "System.Object", Body::Empty)
            } else {
                Element {
                    name,
                    type_name: None,
                    body: Body::Empty,
                }
            }),
            Value::Array(array)
                if !array.is_empty() && array.iter().all(|item| matches!(item, Value::Byte(_))) =>
            {
                Ok(self.typed(name, "System.Byte[]", Body::Text("System.Byte[]".into())))
            }
            Value::Array(array) => Ok(self.list(name, "System.Object[]", items(array)?)),
            Value::StringArray(array) => Ok(self.list(name, "System.String[]", items(array)?)),
            Value::ArrayList(array) => {
                Ok(self.list(name, "System.Collections.ArrayList", items(&array.items())?))
            }
            Value::Object(entries) => {
                let entries = entries.entries();
                if entries.iter().any(|(key, _)| key == "__Class") {
                    return Err(refuse("ConvertTo-Xml of a class instance"));
                }
                match hidden_type(value).as_deref() {
                    None | Some(CUSTOM) => {
                        let plain = pstypenames(&entries)
                            .sequence()
                            .and_then(|names| names.to_vec().first().map(ToString::to_string))
                            .is_some_and(|first| !first.starts_with("Deserialized."));
                        // pwsh writes a nested object that is past -Depth in a
                        // form of its own.
                        if level > 1 || !plain {
                            return Err(refuse("ConvertTo-Xml of a nested object"));
                        }
                        let children = visible_entries(&entries)
                            .into_iter()
                            .map(|(key, slot)| {
                                self.element(slot, Some(key.clone()), level + 1, true)
                            })
                            .collect::<Result<Vec<_>, _>>()?;
                        Ok(self.list(name, CUSTOM, children))
                    }
                    Some(kind @ (HASHTABLE | ORDERED)) => {
                        if level > 1 && !(level == 2 && member) {
                            return Err(refuse("ConvertTo-Xml of a nested dictionary"));
                        }
                        let kind = if kind == HASHTABLE {
                            HASHTABLE
                        } else {
                            ORDERED
                        };
                        let mut children = Vec::new();
                        for (key, slot) in visible_entries(&entries) {
                            // Keys are kept as text, so an integer key is lost.
                            if key.parse::<i64>().is_ok() {
                                return Err(refuse("ConvertTo-Xml of a numeric key"));
                            }
                            let key = Value::String(key.as_str().into());
                            children.push(self.element(
                                &key,
                                Some("Key".into()),
                                level + 1,
                                false,
                            )?);
                            children.push(self.element(
                                slot,
                                Some("Value".into()),
                                level + 1,
                                false,
                            )?);
                        }
                        Ok(self.list(name, kind, children))
                    }
                    _ => {
                        let (type_name, text) = scalar(value)?;
                        Ok(self.typed(name, type_name, Body::Text(text)))
                    }
                }
            }
            value => {
                let (type_name, text) = scalar(value)?;
                Ok(self.typed(name, type_name, Body::Text(text)))
            }
        }
    }
}

fn write(element: &Element, tag: &str, indent: usize, out: &mut String) -> Result<(), EngineError> {
    out.push_str(&" ".repeat(indent));
    out.push('<');
    out.push_str(tag);
    if let Some(name) = &element.name {
        out.push_str(&format!(" Name=\"{}\"", escape(name, true)?));
    }
    if let Some(type_name) = element.type_name {
        out.push_str(&format!(" Type=\"{type_name}\""));
    }
    match &element.body {
        Body::Empty => out.push_str(" />"),
        Body::Text(text) => out.push_str(&format!(">{}</{tag}>", escape(text, false)?)),
        Body::Children(children) => {
            out.push('>');
            for child in children {
                out.push('\n');
                write(child, "Property", indent + 2, out)?;
            }
            out.push('\n');
            out.push_str(&" ".repeat(indent));
            out.push_str(&format!("</{tag}>"));
        }
    }
    Ok(())
}

impl Engine {
    pub(super) fn convert_to_xml(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("ConvertTo-Xml with extra positional arguments"));
        }
        let mut object = positional.first().cloned();
        let (mut form, mut types) = (None, true);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "inputobject" => object = Some(value.clone()),
                "as" => form = Some(value.to_string()),
                // Depth only matters below the levels that are converted here.
                "depth" => {
                    let depth = convert_int32(value)?;
                    if depth < 1 {
                        return Err(format_views::error(
                            "ParameterArgumentValidationError",
                            "ConvertToXmlCommand",
                            "InvalidData: (:) [ConvertTo-Xml], ParameterBindingValidationException",
                            "System.Management.Automation.ParameterBindingValidationException",
                            &format!(
                                "Cannot validate argument on parameter 'Depth'. The {depth} argument is less than the minimum allowed range of 1. Supply an argument that is greater than or equal to 1 and then try the command again."
                            ),
                        ));
                    }
                }
                "notypeinformation" | "nti" => types = !super::ops::is_true(value),
                "erroraction" => {}
                _ => return Err(refuse("this ConvertTo-Xml parameter")),
            }
        }
        let stream = match form.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("string") => false,
            Some("stream") => true,
            None | Some("document") => return Err(refuse("ConvertTo-Xml -As Document")),
            Some(_) => {
                let given = form.unwrap_or_default();
                return Err(format_views::error(
                    "ParameterArgumentValidationError",
                    "ConvertToXmlCommand",
                    "InvalidData: (:) [ConvertTo-Xml], ParameterBindingValidationException",
                    "System.Management.Automation.ParameterBindingValidationException",
                    &format!(
                        "Cannot validate argument on parameter 'As'. The argument \"{given}\" does not belong to the set \"Stream,String,Document\" specified by the ValidateSet attribute. Supply an argument that is in the set and then try the command again."
                    ),
                ));
            }
        };
        let inputs: Vec<Value> = match (object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => vec![object],
            (None, Some(input)) => input
                .iter()
                .filter(|item| !matches!(item, Value::AutomationNull))
                .cloned()
                .collect(),
            (None, None) => return Err(refuse("ConvertTo-Xml without input")),
        };
        let builder = Builder { types };
        let mut objects = Vec::new();
        for input in &inputs {
            let element = builder.element(input, None, 0, false)?;
            let mut text = String::new();
            write(&element, "Object", if stream { 0 } else { 2 }, &mut text)?;
            objects.push(text);
        }
        if objects.is_empty() && stream {
            return Err(refuse("ConvertTo-Xml -As Stream without objects"));
        }
        let lines = if objects.is_empty() {
            vec![HEADER.to_owned(), "<Objects />".to_owned()]
        } else {
            let mut lines = vec![HEADER.to_owned(), "<Objects>".to_owned()];
            lines.append(&mut objects);
            lines.push("</Objects>".to_owned());
            lines
        };
        Ok(if stream {
            lines
                .into_iter()
                .map(|line| Value::String(line.into()))
                .collect()
        } else {
            vec![Value::String(lines.join("\n").into())]
        })
    }
}
