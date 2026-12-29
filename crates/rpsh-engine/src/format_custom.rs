//! Format-Custom. Upstream: `FormatCustomCommand` and `ComplexViewGenerator`.

use rpsh_format::wrap_spaced;
use rpsh_runtime::{RuntimeError, Value};

use super::ArgumentBinding;
use super::format_views::{self, Selector, Shape};
use super::{
    Engine, EngineError, PreparedArguments, convert_int32, functions, hidden_type, pstypenames,
    visible_entries,
};

pub(super) const LINES: &str = "__CustomLines";
/// Marks an object standing for one `System.Collections.DictionaryEntry`.
const ENTRY_MARK: &str = "__CustomDictionaryEntry";
const DEFAULT_DEPTH: i32 = 5;

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "showerror" | "displayerror" | "force" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn line_parts(line: &Value) -> Option<(usize, String)> {
    match line.sequence()?.to_vec().as_slice() {
        [Value::Int32(indent), text] => Some((usize::try_from(*indent).ok()?, text.to_string())),
        _ => None,
    }
}

/// The blocks of one `Format-Custom` run, wrapped at `width`.
pub(super) fn render(items: &[Value], width: usize) -> String {
    let mut out = String::from("\n");
    for item in items {
        let lines = match item {
            Value::Object(object) => object
                .entries()
                .iter()
                .find(|(key, _)| key == LINES)
                .cloned(),
            _ => None,
        };
        if let Some((_, Value::Array(lines))) = &lines {
            for (indent, text) in lines.iter().filter_map(line_parts) {
                for part in wrap_spaced(&text, width.saturating_sub(indent)) {
                    out.push_str(&" ".repeat(indent));
                    out.push_str(&part);
                    out.push('\n');
                }
            }
        }
        out.push('\n');
    }
    out.push('\n');
    out
}

fn dictionary_entry(key: &str, value: &Value) -> Value {
    let key = Value::String(key.into());
    Value::object(vec![
        ("Key".into(), key.clone()),
        ("Value".into(), value.clone()),
        ("Name".into(), key),
        (ENTRY_MARK.into(), Value::Bool(true)),
    ])
}

fn is_entry(entries: &[(String, Value)]) -> bool {
    entries.iter().any(|(key, _)| key == ENTRY_MARK)
}

/// The elements of a value the view draws in brackets.
fn elements(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::Array(items) | Value::StringArray(items) => Some(items.to_vec()),
        Value::ArrayList(list) | Value::ObjectList(list) => Some(list.items().to_vec()),
        Value::Object(entries) if format_views::shape(value).ok() == Some(Shape::Dictionary) => {
            Some(
                visible_entries(&entries.entries())
                    .into_iter()
                    .map(|(key, value)| dictionary_entry(key, value))
                    .collect(),
            )
        }
        _ => None,
    }
}

/// An object the view opens up: its class name and properties.
type Class = (&'static str, Vec<(String, Value)>);

/// The object as a class, or `None` for a value shown as text.
fn members(value: &Value) -> Result<Option<Class>, EngineError> {
    if matches!(value, Value::Null | Value::AutomationNull) {
        return Ok(None);
    }
    let shape = format_views::shape(value)?;
    let Value::Object(entries) = value else {
        return Ok(None);
    };
    let entries = entries.entries();
    let properties = || {
        visible_entries(&entries)
            .into_iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    };
    if is_entry(&entries) {
        return Ok(Some(("DictionaryEntry", properties())));
    }
    match shape {
        Shape::Scalar => Ok(None),
        Shape::Custom => {
            if entries.iter().any(|(key, _)| key == "__Class")
                || pstypenames(&entries)
                    .sequence()
                    .and_then(|names| names.to_vec().first().map(ToString::to_string))
                    .as_deref()
                    != Some("System.Management.Automation.PSCustomObject")
            {
                return Err(refuse("the Format-Custom view of this type"));
            }
            Ok(Some(("PSCustomObject", properties())))
        }
        Shape::Dictionary | Shape::Typed => Err(refuse("the Format-Custom view of this type")),
    }
}

/// A value as text, as far as `ToString` of it is known.
fn scalar_text(value: &Value) -> Result<String, EngineError> {
    match value {
        Value::Null | Value::AutomationNull => Ok(String::new()),
        value if format_views::shape(value)? == Shape::Scalar => Ok(value.to_string()),
        _ => Err(refuse("showing this value in Format-Custom")),
    }
}

/// An object past `-Depth`, on one line.
fn leaf(value: &Value) -> Result<String, EngineError> {
    let Value::Object(entries) = value else {
        return scalar_text(value);
    };
    let entries = entries.entries();
    if is_entry(&entries) {
        let parts = visible_entries(&entries);
        let [(_, key), (_, slot), ..] = parts.as_slice() else {
            return Err(refuse("showing this value in Format-Custom"));
        };
        return Ok(format!("[{key}, {}]", scalar_text(slot)?));
    }
    if members(value)?.is_none() {
        return scalar_text(value);
    }
    let mut parts = Vec::new();
    for (name, slot) in visible_entries(&entries) {
        let text = match slot {
            Value::Array(_) => "System.Object[]".to_owned(),
            Value::StringArray(_) => "System.String[]".to_owned(),
            Value::Object(_) => match format_views::shape(slot)? {
                Shape::Custom if members(slot)?.is_some() => String::new(),
                Shape::Dictionary => hidden_type(slot).unwrap_or_default(),
                _ => return Err(refuse("showing this value in Format-Custom")),
            },
            slot => scalar_text(slot)?,
        };
        parts.push(format!("{name}={text}"));
    }
    Ok(format!("@{{{}}}", parts.join("; ")))
}

struct View {
    lines: Vec<Value>,
    depth: i32,
}

impl View {
    fn push(&mut self, indent: usize, text: &str) {
        self.lines.push(Value::array(vec![
            Value::Int32(i32::try_from(indent).unwrap_or(i32::MAX)),
            Value::String(text.into()),
        ]));
    }

    /// One line per line of the text.
    fn text(&mut self, indent: usize, text: &str) -> Result<(), EngineError> {
        let text = text.replace("\r\n", "\n");
        if text.contains('\r') {
            return Err(refuse("a carriage return in Format-Custom"));
        }
        for line in text.split('\n') {
            self.push(indent, line);
        }
        Ok(())
    }

    fn object(
        &mut self,
        class: &str,
        properties: &[(String, Value)],
        indent: usize,
        level: i32,
    ) -> Result<(), EngineError> {
        self.push(indent, &format!("class {class}"));
        self.push(indent, "{");
        for (name, value) in properties {
            self.property(name, value, indent + 2, level + 1)?;
        }
        self.push(indent, "}");
        Ok(())
    }

    fn property(
        &mut self,
        name: &str,
        value: &Value,
        indent: usize,
        level: i32,
    ) -> Result<(), EngineError> {
        let label = format!("{name} = ");
        if let Some(items) = elements(value) {
            self.push(indent, &label);
            return self.list(&items, indent + 2, level);
        }
        match members(value)? {
            Some((class, properties)) if level <= self.depth => {
                self.push(indent, &label);
                self.object(class, &properties, indent + 2, level)
            }
            _ => {
                let text = label + &leaf(value)?;
                self.text(indent, &text)
            }
        }
    }

    fn list(&mut self, items: &[Value], indent: usize, level: i32) -> Result<(), EngineError> {
        self.push(indent, "[");
        for item in items {
            self.element(item, indent + 2, level + 1)?;
        }
        self.push(indent, "]");
        self.push(indent, "");
        Ok(())
    }

    fn element(&mut self, value: &Value, indent: usize, level: i32) -> Result<(), EngineError> {
        if level > self.depth {
            let text = leaf(value)?;
            return self.text(indent, &text);
        }
        if let Some(items) = elements(value) {
            self.push(indent, "");
            return self.list(&items, indent + 2, level);
        }
        match members(value)? {
            Some((class, properties)) => self.object(class, &properties, indent, level),
            None => {
                let text = leaf(value)?;
                self.text(indent, &text)
            }
        }
    }
}

impl Engine {
    pub(super) fn format_custom(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("Format-Custom with extra positional arguments"));
        }
        let mut property = positional.first().cloned();
        let (mut object, mut depth) = (None, DEFAULT_DEPTH);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "property" => property = Some(value.clone()),
                "inputobject" => object = Some(value.clone()),
                "depth" => depth = convert_int32(value)?,
                "erroraction" => {}
                _ => return Err(refuse("this Format-Custom parameter")),
            }
        }
        if depth < 1 {
            return Err(format_views::error(
                "ParameterArgumentValidationError",
                "FormatCustomCommand",
                "InvalidData: (:) [Format-Custom], ParameterBindingValidationException",
                "System.Management.Automation.ParameterBindingValidationException",
                &format!(
                    "Cannot validate argument on parameter 'Depth'. The {depth} argument is less than the minimum allowed range of 1. Supply an argument that is greater than or equal to 1 and then try the command again."
                ),
            ));
        }
        let selectors = match property.filter(|value| !value.is_null_like()) {
            None => None,
            Some(value) => {
                let names = value.sequence().map(|items| items.to_vec());
                let names = names.unwrap_or_else(|| vec![value]);
                let mut selectors = Vec::new();
                for name in names {
                    match Selector::new(name, "FormatCustomCommand")? {
                        Selector::Name(name) => selectors.push(name),
                        Selector::Script(_) => {
                            return Err(refuse("a calculated property in Format-Custom"));
                        }
                    }
                }
                Some(selectors)
            }
        };
        let inputs: Vec<Value> = match (object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => vec![object],
            (None, input) => input.unwrap_or_default().to_vec(),
        };
        let inputs: Vec<Value> = inputs
            .into_iter()
            .flat_map(|input| match input {
                Value::Array(items) | Value::StringArray(items) => items.to_vec(),
                Value::ArrayList(list) | Value::ObjectList(list) => list.items().to_vec(),
                input => vec![input],
            })
            .collect();
        let session = format_views::next_session();
        let mut out = Vec::new();
        let mut drawn = false;
        for input in &inputs {
            if matches!(input, Value::AutomationNull | Value::Null) {
                continue;
            }
            let blocks = match format_views::shape(input)? {
                Shape::Scalar => {
                    // Out-of-band values pass through, but not between blocks.
                    if drawn {
                        return Err(refuse("Format-Custom with a value between objects"));
                    }
                    out.push(input.clone());
                    continue;
                }
                Shape::Dictionary if selectors.is_some() => {
                    return Err(refuse("Format-Custom -Property on a dictionary"));
                }
                Shape::Dictionary => elements(input).unwrap_or_default(),
                Shape::Custom => vec![input.clone()],
                Shape::Typed => return Err(refuse("the Format-Custom view of this type")),
            };
            for block in blocks {
                let Some((class, mut properties)) = members(&block)? else {
                    return Err(refuse("the Format-Custom view of this type"));
                };
                if let Some(selectors) = &selectors {
                    let mut chosen = Vec::new();
                    for name in selectors {
                        let wildcard = name.contains(['*', '?', '[']);
                        chosen.extend(
                            properties
                                .iter()
                                .filter(|(key, _)| {
                                    if wildcard {
                                        super::ops::wildcard_match(key, name, false)
                                    } else {
                                        key.eq_ignore_ascii_case(name)
                                    }
                                })
                                .cloned(),
                        );
                    }
                    properties = chosen;
                }
                if properties.is_empty() {
                    return Err(refuse("Format-Custom of an object without properties"));
                }
                let mut view = View {
                    lines: Vec::new(),
                    depth,
                };
                view.object(class, &properties, 0, 0)?;
                drawn = true;
                out.push(format_views::entry(
                    session,
                    vec![(LINES.into(), Value::array(view.lines))],
                ));
            }
        }
        Ok(out)
    }
}
