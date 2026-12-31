//! `ConvertTo-Xml`: PowerShell's simple object-to-XML serializer.
//!
//! Upstream writes one `Object` element per pipeline item inside an `Objects`
//! root, or a `Property` element for nested values. The formatting mirrors
//! `XmlWriter` with two-space indentation in `String`/`Stream` output and the
//! compact form in an `XmlDocument`'s `OuterXml`.

use super::{hidden_type, is_hidden};
use rpsh_runtime::Value;

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";

struct XmlNode {
    tag: &'static str,
    attrs: Vec<(&'static str, String)>,
    children: Vec<XmlNode>,
    text: Option<String>,
}

impl XmlNode {
    fn new(tag: &'static str) -> Self {
        Self {
            tag,
            attrs: Vec::new(),
            children: Vec::new(),
            text: None,
        }
    }

    fn attr(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.attrs.push((name, value.into()));
        self
    }
}

struct Options {
    depth: i32,
    no_type: bool,
}

struct Serializer<'a> {
    options: &'a Options,
    first_call: bool,
}

impl Serializer<'_> {
    fn element(&mut self, property: Option<&str>) -> XmlNode {
        if let Some(name) = property {
            return XmlNode::new("Property").attr("Name", name);
        }
        if self.first_call {
            self.first_call = false;
            XmlNode::new("Object")
        } else {
            XmlNode::new("Property")
        }
    }

    fn with_type(mut node: XmlNode, ty: &str, no_type: bool) -> XmlNode {
        if !no_type {
            node.attrs.push(("Type", ty.to_owned()));
        }
        node
    }

    fn write_one(&mut self, value: &Value, property: Option<&str>, depth: i32) -> XmlNode {
        if value.is_null_like() {
            return self.element(property);
        }
        if let Some((ty, text)) = primitive_text(value) {
            let node = self.element(property);
            let mut node = Self::with_type(node, &ty, self.options.no_type);
            node.text = Some(text);
            return node;
        }
        match value {
            Value::Array(items) | Value::StringArray(items) => {
                self.write_sequence(items, property, depth, value.type_name())
            }
            Value::ArrayList(list) | Value::ObjectList(list) => {
                let items = list.items().clone();
                self.write_sequence(&items, property, depth, value.type_name())
            }
            Value::Collection(collection) => {
                let items = collection.items.items();
                self.write_sequence(&items, property, depth, collection.ty.full_name)
            }
            Value::InputEnumerator(input) if input.valid() => {
                let items = input.take_remaining().to_vec();
                self.write_sequence(&items, property, depth, value.type_name())
            }
            Value::Object(entries) => {
                if let Some(ty) = dictionary_type(value) {
                    let entries: Vec<(String, Value)> = entries
                        .iter()
                        .filter(|(key, _)| !is_hidden(key))
                        .cloned()
                        .collect();
                    let mut node = self.element(property);
                    if !self.options.no_type {
                        node.attrs.push(("Type", ty));
                    }
                    for (key, item) in entries {
                        let key_value = Value::String(key.as_str().into());
                        let key_node = self.write_one(&key_value, Some("Key"), depth);
                        node.children.push(key_node);
                        let value_node = self.write_one(&item, Some("Value"), depth);
                        node.children.push(value_node);
                    }
                    return node;
                }
                let ty = hidden_type(value)
                    .unwrap_or_else(|| "System.Management.Automation.PSCustomObject".to_owned());
                self.write_complex(value, entries, &ty, property, depth)
            }
            _ => {
                let node = self.element(property);
                let mut node = Self::with_type(node, value.type_name(), self.options.no_type);
                node.text = Some(value.to_string());
                node
            }
        }
    }

    fn write_sequence(
        &mut self,
        items: &[Value],
        property: Option<&str>,
        depth: i32,
        ty: &str,
    ) -> XmlNode {
        let mut node = self.element(property);
        if !self.options.no_type {
            node.attrs.push(("Type", ty.to_owned()));
        }
        for item in items {
            let child = self.write_one(item, None, depth);
            node.children.push(child);
        }
        node
    }

    fn write_complex(
        &mut self,
        value: &Value,
        entries: &[(String, Value)],
        ty: &str,
        property: Option<&str>,
        depth: i32,
    ) -> XmlNode {
        if depth <= 0 {
            return self.write_as_string(value, entries, ty, property);
        }
        let mut node = self.element(property);
        if !self.options.no_type {
            node.attrs.push(("Type", ty.to_owned()));
        }
        let child_depth = depth - 1;
        for (name, item) in entries {
            if is_hidden(name) {
                continue;
            }
            let child = if item.is_null_like() {
                let mut child = XmlNode::new("Property").attr("Name", name.clone());
                if !self.options.no_type {
                    child.attrs.push(("Type", "System.Object".to_owned()));
                }
                child
            } else {
                self.write_one(item, Some(name), child_depth)
            };
            node.children.push(child);
        }
        node
    }

    fn write_as_string(
        &mut self,
        value: &Value,
        entries: &[(String, Value)],
        ty: &str,
        property: Option<&str>,
    ) -> XmlNode {
        let visible: Vec<&(String, Value)> = entries
            .iter()
            .filter(|(name, _)| !is_hidden(name))
            .collect();
        let mut node = self.element(property);
        if !self.options.no_type {
            node.attrs.push(("Type", ty.to_owned()));
        }
        if visible.is_empty() {
            node.text = Some(value.to_string());
            return node;
        }
        let mut text = self.element(None);
        if !self.options.no_type {
            text.attrs.push(("Type", "System.String".to_owned()));
        }
        text.text = Some(value.to_string());
        node.children.push(text);
        for (name, item) in visible {
            let mut child = self.element(Some(name));
            if !self.options.no_type {
                child.attrs.push((
                    "Type",
                    "System.Management.Automation.PSNoteProperty".to_owned(),
                ));
            }
            child.text = Some(item.to_string());
            node.children.push(child);
        }
        node
    }
}

fn primitive_text(value: &Value) -> Option<(String, String)> {
    match value {
        Value::Double(number) => Some((
            "System.Double".to_owned(),
            rpsh_runtime::clr_double_text(*number),
        )),
        Value::NumberWithText(number) => Some((
            number.0.type_name().to_owned(),
            match &number.0 {
                Value::Double(number) => rpsh_runtime::clr_double_text(*number),
                _ => value.to_string(),
            },
        )),
        Value::Bool(_)
        | Value::Char(_)
        | Value::Int32(_)
        | Value::Int64(_)
        | Value::UInt32(_)
        | Value::UInt64(_)
        | Value::Int16(_)
        | Value::UInt16(_)
        | Value::Byte(_)
        | Value::SByte(_)
        | Value::Decimal(_)
        | Value::BigInteger(_)
        | Value::String(_) => Some((value.type_name().to_owned(), value.to_string())),
        Value::Object(_) if hidden_type(value).as_deref() == Some("System.DateTime") => {
            Some(("System.DateTime".to_owned(), value.to_string()))
        }
        _ => None,
    }
}

fn dictionary_type(value: &Value) -> Option<String> {
    let ty = hidden_type(value)?;
    (ty.contains("Hashtable") || ty.contains("Dictionary")).then_some(ty)
}

fn render(node: &XmlNode, pretty: bool, indent: usize, out: &mut String) {
    if pretty {
        for _ in 0..indent {
            out.push_str("  ");
        }
    }
    out.push('<');
    out.push_str(node.tag);
    for (name, value) in &node.attrs {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        escape_attribute(value, out);
        out.push('"');
    }
    if let Some(text) = &node.text {
        out.push('>');
        escape_text(text, out);
        out.push_str("</");
        out.push_str(node.tag);
        out.push('>');
    } else if node.children.is_empty() {
        out.push_str(" />");
    } else {
        out.push('>');
        if pretty {
            out.push('\n');
        }
        for child in &node.children {
            render(child, pretty, indent + 1, out);
            if pretty {
                out.push('\n');
            }
        }
        if pretty {
            for _ in 0..indent {
                out.push_str("  ");
            }
        }
        out.push_str("</");
        out.push_str(node.tag);
        out.push('>');
    }
}

fn escape_text(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(ch),
        }
    }
}

fn escape_attribute(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            _ => out.push(ch),
        }
    }
}

fn objects_root(values: &[Value], options: &Options) -> XmlNode {
    let mut root = XmlNode::new("Objects");
    for value in values {
        let mut serializer = Serializer {
            options,
            first_call: true,
        };
        let child = serializer.write_one(value, None, options.depth);
        root.children.push(child);
    }
    root
}

pub(super) fn to_string(values: &[Value], depth: i32, no_type: bool) -> String {
    let options = Options { depth, no_type };
    let root = objects_root(values, &options);
    let mut out = String::from(DECLARATION);
    out.push('\n');
    render(&root, true, 0, &mut out);
    out
}

pub(super) fn to_document(values: &[Value], depth: i32, no_type: bool) -> Value {
    let options = Options { depth, no_type };
    let root = objects_root(values, &options);
    let mut compact = String::from(DECLARATION);
    render(&root, false, 0, &mut compact);
    Value::object(vec![
        (
            "__TypeName".to_owned(),
            Value::String("System.Xml.XmlDocument".into()),
        ),
        ("Name".to_owned(), Value::String("#document".into())),
        ("NodeType".to_owned(), Value::String("Document".into())),
        (
            "OuterXml".to_owned(),
            Value::String(compact.as_str().into()),
        ),
        ("InnerXml".to_owned(), Value::String(compact.into())),
        (
            "DocumentElement".to_owned(),
            Value::object(vec![
                (
                    "__TypeName".to_owned(),
                    Value::String("System.Xml.XmlElement".into()),
                ),
                ("Name".to_owned(), Value::String("Objects".into())),
            ]),
        ),
    ])
}

pub(super) fn to_stream(values: &[Value], depth: i32, no_type: bool) -> Vec<Value> {
    let options = Options { depth, no_type };
    let mut outputs = vec![
        Value::String(DECLARATION.into()),
        Value::String("<Objects>".into()),
    ];
    for value in values {
        let mut serializer = Serializer {
            options: &options,
            first_call: true,
        };
        let node = serializer.write_one(value, None, options.depth);
        let mut fragment = String::new();
        render(&node, true, 0, &mut fragment);
        outputs.push(Value::String(fragment.into()));
    }
    outputs.push(Value::String("</Objects>".into()));
    outputs
}
