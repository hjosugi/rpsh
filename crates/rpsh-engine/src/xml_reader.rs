//! A reader for the XML that .NET's `XmlWriter` produces: elements,
//! attributes, text, the predefined entities and character references.
//! Anything else (a DTD, CDATA, a processing instruction inside the document,
//! a mismatched tag) makes the whole document unreadable, so the caller can
//! refuse it.

/// One element with its child elements and the text between them.
pub(super) struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<Element>,
    pub text: String,
}

impl Element {
    pub(super) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Nesting deeper than this is refused rather than overflowing the stack.
const MAX_DEPTH: usize = 200;

struct Reader<'a> {
    rest: &'a str,
}

fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n')
}

fn decode(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = at + rest[at..].find(';')?;
        let name = &rest[at + 1..end];
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let digits = name.strip_prefix('#')?;
                let code = match digits.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => digits.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

impl<'a> Reader<'a> {
    fn space(&mut self) {
        self.rest = self.rest.trim_start_matches(is_space);
    }

    fn eat(&mut self, token: &str) -> bool {
        match self.rest.strip_prefix(token) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn until(&mut self, token: &str) -> Option<&'a str> {
        let at = self.rest.find(token)?;
        let found = &self.rest[..at];
        self.rest = &self.rest[at + token.len()..];
        Some(found)
    }

    fn comments(&mut self) -> Option<()> {
        loop {
            self.space();
            if !self.eat("<!--") {
                return Some(());
            }
            self.until("-->")?;
        }
    }

    fn name(&mut self) -> Option<String> {
        let end = self
            .rest
            .find(|ch: char| is_space(ch) || matches!(ch, '/' | '>' | '=' | '<'))?;
        if end == 0 {
            return None;
        }
        let name = self.rest[..end].to_owned();
        self.rest = &self.rest[end..];
        Some(name)
    }

    /// An element whose `<` has just been read.
    fn element(&mut self, depth: usize) -> Option<Element> {
        if depth > MAX_DEPTH || self.rest.starts_with(['!', '?']) {
            return None;
        }
        let mut element = Element {
            name: self.name()?,
            attributes: Vec::new(),
            children: Vec::new(),
            text: String::new(),
        };
        loop {
            self.space();
            if self.eat("/>") {
                return Some(element);
            }
            if self.eat(">") {
                break;
            }
            let name = self.name()?;
            self.space();
            if !self.eat("=") {
                return None;
            }
            self.space();
            let quote = if self.eat("\"") {
                "\""
            } else if self.eat("'") {
                "'"
            } else {
                return None;
            };
            let value = decode(self.until(quote)?)?;
            element.attributes.push((name, value));
        }
        loop {
            let at = self.rest.find('<')?;
            element.text.push_str(&decode(&self.rest[..at])?);
            self.rest = &self.rest[at..];
            if self.eat("<!--") {
                self.until("-->")?;
                continue;
            }
            if self.eat("</") {
                if self.name()? != element.name {
                    return None;
                }
                self.space();
                return self.eat(">").then_some(element);
            }
            self.eat("<");
            element.children.push(self.element(depth + 1)?);
        }
    }
}

/// The root element of a well-formed document.
pub(super) fn parse(source: &str) -> Option<Element> {
    // Line ends are normalized before parsing, as XML requires.
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut reader = Reader {
        rest: source.strip_prefix('\u{feff}').unwrap_or(&source),
    };
    if reader.eat("<?xml") {
        reader.until("?>")?;
    }
    reader.comments()?;
    if !reader.eat("<") {
        return None;
    }
    let root = reader.element(0)?;
    reader.comments()?;
    reader.rest.is_empty().then_some(root)
}
