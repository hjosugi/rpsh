//! A small backtracking engine for the subset of .NET regular expressions that
//! `-match`, `-replace`, `-split`, `switch -Regex` and `Select-String` need.
//!
//! Supported: literals, `.`, `^`, `$`, `\A`, `\z`, `\Z`, `\b`, `\B`, character
//! classes, `\d` `\w` `\s` and their negations, character escapes, numbered and
//! named groups, back-references `\1` to `\9`, lookarounds, greedy and lazy
//! quantifiers including `{n,m}`, a leading `(?ims)` option group, and the .NET
//! replacement syntax. Anything else is refused by the caller, never
//! approximated. #41 decides what replaces this engine.
//!
//! The pattern is compiled to a small program and run with an explicit
//! backtracking stack, so a long input cannot overflow the native stack.

/// The largest `{n,m}` bound, and the largest program the bounds may expand to.
const MAX_REPEAT: usize = 2000;
const MAX_PROGRAM: usize = 20_000;

#[derive(Debug, Clone)]
pub struct Regex {
    program: Vec<Inst>,
    /// The slots of the loop marks the program uses.
    marks: usize,
    /// Group names by number; a numbered group is named after its number.
    names: Vec<String>,
    case_sensitive: bool,
    multiline: bool,
    singleline: bool,
}

#[derive(Debug, Clone)]
enum Node {
    Alt(Vec<Node>),
    Seq(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
        lazy: bool,
    },
    Capture(usize, Box<Node>),
    Look {
        behind: bool,
        negated: bool,
        node: Box<Node>,
    },
    Assert(Assert),
    BackReference(usize),
    Char(char),
    Any,
    Class(Vec<ClassItem>, bool),
    Set(Set, bool),
}

#[derive(Debug, Clone)]
enum Inst {
    One(Node),
    Assert(Assert),
    BackReference(usize),
    /// Try the first target; come back to the second one.
    Split(usize, usize),
    Jump(usize),
    Open(usize),
    Close(usize),
    Mark(usize),
    /// The end of an unbounded iteration: an empty one leaves the loop.
    Again {
        mark: usize,
        head: usize,
        exit: usize,
    },
    Look {
        behind: bool,
        negated: bool,
        program: Vec<Inst>,
    },
    Matched,
}

#[derive(Debug, Clone, Copy)]
enum Assert {
    LineStart,
    LineEnd,
    TextStart,
    TextEnd,
    TextEndOrNewline,
    Boundary(bool),
}

#[derive(Debug, Clone, Copy)]
enum Set {
    Digit,
    Word,
    Space,
}

#[derive(Debug, Clone)]
enum ClassItem {
    Char(char),
    Range(char, char),
    Set(Set, bool),
}

/// One match, in character positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    pub groups: Vec<Option<(usize, usize)>>,
}

type Captures = Vec<Option<(usize, usize)>>;
/// A quantifier's minimum, maximum and length in the pattern.
type Bounds = (usize, Option<usize>, usize);

impl Regex {
    pub fn new(pattern: &str, case_sensitive: bool) -> Result<Regex, &'static str> {
        let mut parser = Parser {
            chars: pattern.chars().collect(),
            at: 0,
            groups: Vec::new(),
            case_sensitive,
            multiline: false,
            singleline: false,
        };
        parser.options()?;
        let mut body = parser.alt()?;
        if parser.at != parser.chars.len() {
            return Err("an unbalanced regular expression group");
        }
        // .NET numbers unnamed groups first and then named ones.
        let mut names = vec!["0".to_owned()];
        let mut numbers = vec![0; parser.groups.len()];
        for (slot, name) in parser.groups.iter().enumerate() {
            if name.is_none() {
                numbers[slot] = names.len();
                names.push(names.len().to_string());
            }
        }
        for (slot, name) in parser.groups.iter().enumerate() {
            if let Some(name) = name {
                numbers[slot] = match names.iter().position(|known| known == name) {
                    Some(number) => number,
                    None => {
                        names.push(name.clone());
                        names.len() - 1
                    }
                };
            }
        }
        renumber(&mut body, &numbers);
        let mut compiler = Compiler {
            program: Vec::new(),
            marks: 0,
        };
        compiler.emit(&body)?;
        compiler.program.push(Inst::Matched);
        Ok(Regex {
            program: compiler.program,
            marks: compiler.marks,
            names,
            case_sensitive: parser.case_sensitive,
            multiline: parser.multiline,
            singleline: parser.singleline,
        })
    }

    /// The name of each group, in the order of [`Match::groups`].
    pub fn group_names(&self) -> &[String] {
        &self.names
    }

    pub fn find(&self, text: &str) -> Option<Match> {
        self.find_from(&text.chars().collect::<Vec<_>>(), 0)
    }

    fn find_from(&self, chars: &[char], from: usize) -> Option<Match> {
        let mut matcher = Matcher {
            text: chars,
            case_sensitive: self.case_sensitive,
            multiline: self.multiline,
            singleline: self.singleline,
            captures: vec![None; self.names.len()],
            opened: vec![0; self.names.len()],
            marks: vec![0; self.marks],
        };
        (from..=chars.len()).find_map(|start| {
            let end = matcher.run(&self.program, start, None)?;
            let mut groups = matcher.captures.clone();
            groups[0] = Some((start, end));
            Some(Match { start, end, groups })
        })
    }

    /// Every match from left to right. After an empty match the search starts
    /// one character later.
    pub fn matches(&self, chars: &[char]) -> Vec<Match> {
        let mut matches = Vec::new();
        let mut from = 0;
        while from <= chars.len() {
            let Some(found) = self.find_from(chars, from) else {
                break;
            };
            from = if found.end == found.start {
                found.end + 1
            } else {
                found.end
            };
            matches.push(found);
        }
        matches
    }

    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::new();
        let mut copied = 0;
        for found in self.matches(&chars) {
            out.extend(&chars[copied..found.start]);
            self.expand(replacement, &found, &chars, &mut out);
            copied = found.end;
        }
        out.extend(&chars[copied..]);
        out
    }

    /// `Regex.Split`: captured groups are part of the result, and `limit`
    /// bounds the number of pieces between matches (0 means no bound).
    pub fn split(&self, text: &str, limit: usize) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        let mut parts = Vec::new();
        let mut copied = 0;
        let splits = if limit == 0 { usize::MAX } else { limit - 1 };
        for found in self.matches(&chars).into_iter().take(splits) {
            parts.push(chars[copied..found.start].iter().collect());
            for &(start, end) in found.groups.iter().skip(1).flatten() {
                parts.push(chars[start..end].iter().collect());
            }
            copied = found.end;
        }
        parts.push(chars[copied..].iter().collect());
        parts
    }

    /// Appends the .NET expansion of `replacement` for one match.
    fn expand(&self, replacement: &str, found: &Match, text: &[char], out: &mut String) {
        let group = |out: &mut String, number: usize| {
            if let Some((start, end)) = found.groups[number] {
                out.extend(&text[start..end]);
            }
        };
        let chars: Vec<char> = replacement.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            let ch = chars[at];
            at += 1;
            if ch != '$' {
                out.push(ch);
                continue;
            }
            match chars.get(at) {
                Some('$') => out.push('$'),
                Some('&') => group(out, 0),
                Some('`') => out.extend(&text[..found.start]),
                Some('\'') => out.extend(&text[found.end..]),
                Some('_') => out.extend(text),
                Some('+') => group(out, self.names.len() - 1),
                Some('{') => {
                    let close = chars[at + 1..].iter().position(|c| *c == '}');
                    let number = close.and_then(|length| {
                        let name: String = chars[at + 1..at + 1 + length].iter().collect();
                        self.names.iter().position(|known| *known == name)
                    });
                    match (number, close) {
                        (Some(number), Some(length)) => {
                            group(out, number);
                            at += length + 2;
                        }
                        _ => out.push('$'),
                    }
                    continue;
                }
                Some(digit) if digit.is_ascii_digit() => {
                    let digits: String = chars[at..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    match self.names.iter().position(|known| *known == digits) {
                        Some(number) => {
                            group(out, number);
                            at += digits.len();
                        }
                        None => out.push('$'),
                    }
                    continue;
                }
                _ => {
                    out.push('$');
                    continue;
                }
            }
            at += 1;
        }
    }
}

fn renumber(node: &mut Node, numbers: &[usize]) {
    match node {
        Node::Alt(nodes) | Node::Seq(nodes) => {
            for node in nodes {
                renumber(node, numbers);
            }
        }
        Node::Capture(slot, inner) => {
            *slot = numbers[*slot];
            renumber(inner, numbers);
        }
        Node::Repeat { node, .. } | Node::Look { node, .. } => renumber(node, numbers),
        _ => {}
    }
}

/// .NET compares without case through the simple lowercase mapping.
fn lower(ch: char) -> char {
    let mut mapped = ch.to_lowercase();
    match (mapped.next(), mapped.next()) {
        (Some(first), None) => first,
        _ => ch,
    }
}

fn upper(ch: char) -> char {
    let mut mapped = ch.to_uppercase();
    match (mapped.next(), mapped.next()) {
        (Some(first), None) => first,
        _ => ch,
    }
}

/// The first code point of every run of ten decimal digits (category Nd) in
/// the Basic Multilingual Plane, which is what .NET's `\d` sees.
const DIGIT_ZEROS: &[u32] = &[
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66,
    0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90,
    0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10,
];

fn in_set(set: Set, ch: char) -> bool {
    match set {
        Set::Digit => DIGIT_ZEROS
            .iter()
            .any(|zero| (*zero..zero + 10).contains(&u32::from(ch))),
        Set::Word => {
            ch.is_alphanumeric()
                || matches!(
                    ch,
                    '_' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{fe33}' | '\u{fe34}'
                )
                || matches!(ch, '\u{fe4d}'..='\u{fe4f}' | '\u{ff3f}')
        }
        Set::Space => ch.is_whitespace(),
    }
}

struct Compiler {
    program: Vec<Inst>,
    marks: usize,
}

impl Compiler {
    fn emit(&mut self, node: &Node) -> Result<(), &'static str> {
        if self.program.len() > MAX_PROGRAM {
            return Err("a regular expression this large");
        }
        match node {
            Node::Char(_) | Node::Any | Node::Class(..) | Node::Set(..) => {
                self.program.push(Inst::One(node.clone()));
            }
            Node::Assert(assert) => self.program.push(Inst::Assert(*assert)),
            Node::BackReference(number) => self.program.push(Inst::BackReference(*number)),
            Node::Seq(parts) => {
                for part in parts {
                    self.emit(part)?;
                }
            }
            Node::Alt(branches) => {
                let mut exits = Vec::new();
                for (index, branch) in branches.iter().enumerate() {
                    if index + 1 == branches.len() {
                        self.emit(branch)?;
                        break;
                    }
                    let split = self.hole();
                    self.emit(branch)?;
                    exits.push(self.hole());
                    self.program[split] = Inst::Split(split + 1, self.program.len());
                }
                let end = self.program.len();
                for exit in exits {
                    self.program[exit] = Inst::Jump(end);
                }
            }
            Node::Capture(number, inner) => {
                self.program.push(Inst::Open(*number));
                self.emit(inner)?;
                self.program.push(Inst::Close(*number));
            }
            Node::Look {
                behind,
                negated,
                node,
            } => {
                let outer = std::mem::take(&mut self.program);
                self.emit(node)?;
                self.program.push(Inst::Matched);
                let program = std::mem::replace(&mut self.program, outer);
                self.program.push(Inst::Look {
                    behind: *behind,
                    negated: *negated,
                    program,
                });
            }
            Node::Repeat {
                node,
                min,
                max,
                lazy,
            } => {
                for _ in 0..*min {
                    self.emit(node)?;
                }
                let split = |body: usize, exit: usize| {
                    if *lazy {
                        Inst::Split(exit, body)
                    } else {
                        Inst::Split(body, exit)
                    }
                };
                if let Some(max) = max {
                    let mut heads = Vec::new();
                    for _ in *min..*max {
                        heads.push(self.hole());
                        self.emit(node)?;
                    }
                    let end = self.program.len();
                    for head in heads {
                        self.program[head] = split(head + 1, end);
                    }
                } else {
                    let mark = self.marks;
                    self.marks += 1;
                    let head = self.hole();
                    self.program.push(Inst::Mark(mark));
                    self.emit(node)?;
                    let tail = self.hole();
                    let exit = self.program.len();
                    self.program[head] = split(head + 1, exit);
                    self.program[tail] = Inst::Again { mark, head, exit };
                }
            }
        }
        Ok(())
    }

    /// Reserves an instruction to be written once its targets are known.
    fn hole(&mut self) -> usize {
        self.program.push(Inst::Matched);
        self.program.len() - 1
    }
}

/// What to undo, or where to resume, when a path fails.
enum Frame {
    Branch(usize, usize),
    Capture(usize, Option<(usize, usize)>),
    Opened(usize, usize),
    Mark(usize, usize),
}

struct Matcher<'a> {
    text: &'a [char],
    case_sensitive: bool,
    multiline: bool,
    singleline: bool,
    captures: Captures,
    opened: Vec<usize>,
    marks: Vec<usize>,
}

impl Matcher<'_> {
    fn same(&self, left: char, right: char) -> bool {
        left == right || (!self.case_sensitive && lower(left) == lower(right))
    }

    /// Whether a one-character node accepts the character at `pos`.
    fn accepts(&self, node: &Node, pos: usize) -> bool {
        let Some(&ch) = self.text.get(pos) else {
            return false;
        };
        match node {
            Node::Char(expected) => self.same(ch, *expected),
            Node::Any => self.singleline || ch != '\n',
            Node::Set(set, negated) => in_set(*set, ch) != *negated,
            Node::Class(items, negated) => {
                let forms = if self.case_sensitive {
                    [ch, ch, ch]
                } else {
                    [ch, lower(ch), upper(ch)]
                };
                let inside = items.iter().any(|item| {
                    forms.iter().any(|&form| match item {
                        ClassItem::Char(expected) => form == *expected,
                        ClassItem::Range(low, high) => (*low..=*high).contains(&form),
                        ClassItem::Set(set, negated) => in_set(*set, form) != *negated,
                    })
                });
                inside != *negated
            }
            _ => false,
        }
    }

    fn holds(&self, assert: Assert, pos: usize) -> bool {
        let length = self.text.len();
        let word = |at: usize| self.text.get(at).is_some_and(|ch| in_set(Set::Word, *ch));
        match assert {
            Assert::LineStart => pos == 0 || (self.multiline && self.text[pos - 1] == '\n'),
            Assert::LineEnd => {
                pos == length || (self.text[pos] == '\n' && (self.multiline || pos + 1 == length))
            }
            Assert::TextStart => pos == 0,
            Assert::TextEnd => pos == length,
            Assert::TextEndOrNewline => {
                pos == length || (pos + 1 == length && self.text[pos] == '\n')
            }
            Assert::Boundary(negated) => {
                let before = pos > 0 && word(pos - 1);
                (before != word(pos)) != negated
            }
        }
    }

    /// Runs `program` from `start` and returns where the first path in .NET's
    /// backtracking order ends. `required` is the end a lookbehind needs.
    fn run(&mut self, program: &[Inst], start: usize, required: Option<usize>) -> Option<usize> {
        let mut stack = Vec::new();
        let (mut at, mut pos) = (0, start);
        loop {
            let mut alive = true;
            let mut next = at + 1;
            match &program[at] {
                Inst::One(node) => {
                    alive = self.accepts(node, pos);
                    pos += 1;
                }
                Inst::Assert(assert) => alive = self.holds(*assert, pos),
                Inst::BackReference(number) => match self.captures[*number] {
                    Some((from, to)) => {
                        let size = to - from;
                        alive = pos + size <= self.text.len()
                            && (0..size).all(|offset| {
                                self.same(self.text[from + offset], self.text[pos + offset])
                            });
                        pos += size;
                    }
                    None => alive = false,
                },
                Inst::Split(first, second) => {
                    stack.push(Frame::Branch(*second, pos));
                    next = *first;
                }
                Inst::Jump(target) => next = *target,
                Inst::Open(number) => {
                    stack.push(Frame::Opened(*number, self.opened[*number]));
                    self.opened[*number] = pos;
                }
                Inst::Close(number) => {
                    stack.push(Frame::Capture(*number, self.captures[*number]));
                    self.captures[*number] = Some((self.opened[*number], pos));
                }
                Inst::Mark(mark) => {
                    stack.push(Frame::Mark(*mark, self.marks[*mark]));
                    self.marks[*mark] = pos;
                }
                Inst::Again { mark, head, exit } => {
                    next = if self.marks[*mark] == pos {
                        *exit
                    } else {
                        *head
                    };
                }
                Inst::Look {
                    behind,
                    negated,
                    program,
                } => {
                    let before = self.captures.clone();
                    let found = if *behind {
                        (0..=pos)
                            .rev()
                            .any(|from| self.run(program, from, Some(pos)).is_some())
                    } else {
                        self.run(program, pos, None).is_some()
                    };
                    alive = found != *negated;
                    for (number, old) in before.into_iter().enumerate() {
                        if *negated {
                            self.captures[number] = old;
                        } else if self.captures[number] != old {
                            stack.push(Frame::Capture(number, old));
                        }
                    }
                }
                Inst::Matched => {
                    if required.is_none_or(|end| end == pos) {
                        return Some(pos);
                    }
                    alive = false;
                }
            }
            if alive {
                at = next;
                continue;
            }
            loop {
                match stack.pop()? {
                    Frame::Branch(target, from) => {
                        (at, pos) = (target, from);
                        break;
                    }
                    Frame::Capture(number, old) => self.captures[number] = old,
                    Frame::Opened(number, old) => self.opened[number] = old,
                    Frame::Mark(mark, old) => self.marks[mark] = old,
                }
            }
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// One entry per capturing group in pattern order: its name, if any.
    groups: Vec<Option<String>>,
    case_sensitive: bool,
    multiline: bool,
    singleline: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek();
        if ch.is_some() {
            self.at += 1;
        }
        ch
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += 1;
        }
        found
    }

    /// A leading `(?ims-ims)` group.
    fn options(&mut self) -> Result<(), &'static str> {
        while self.chars[self.at..].starts_with(&['(', '?']) {
            let rest = &self.chars[self.at + 2..];
            let Some(length) = rest.iter().position(|c| !"imsnx-".contains(*c)) else {
                break;
            };
            if length == 0 || rest[length] != ')' {
                break;
            }
            let mut on = true;
            for &option in &rest[..length] {
                match option {
                    '-' => on = false,
                    'i' => self.case_sensitive = !on,
                    'm' => self.multiline = on,
                    's' => self.singleline = on,
                    _ => return Err("this regular expression option"),
                }
            }
            self.at += length + 3;
        }
        Ok(())
    }

    fn alt(&mut self) -> Result<Node, &'static str> {
        let mut branches = vec![self.seq()?];
        while self.eat('|') {
            branches.push(self.seq()?);
        }
        Ok(if branches.len() == 1 {
            branches.remove(0)
        } else {
            Node::Alt(branches)
        })
    }

    fn seq(&mut self) -> Result<Node, &'static str> {
        let mut parts = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.atom()?;
            parts.push(self.quantifier(atom)?);
        }
        Ok(Node::Seq(parts))
    }

    /// `{n}`, `{n,}` or `{n,m}` at the cursor, with its length. Any other brace
    /// is a literal character.
    fn bounds(&self) -> Result<Option<Bounds>, &'static str> {
        if self.peek() != Some('{') {
            return Ok(None);
        }
        let Some(length) = self.chars[self.at..].iter().position(|c| *c == '}') else {
            return Ok(None);
        };
        let body: String = self.chars[self.at + 1..self.at + length].iter().collect();
        let (min, max) = body.split_once(',').unwrap_or((&body, &body));
        let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        if !digits(min) || !(max.is_empty() || digits(max)) {
            return Ok(None);
        }
        let number = |text: &str| {
            text.parse::<usize>()
                .ok()
                .filter(|value| *value <= MAX_REPEAT)
                .ok_or("a regular expression repeat count this large")
        };
        let min = number(min)?;
        let max = if max.is_empty() {
            None
        } else {
            Some(number(max)?)
        };
        if max.is_some_and(|max| max < min) {
            return Err("a reversed regular expression repeat count");
        }
        Ok(Some((min, max, length + 1)))
    }

    fn quantifier(&mut self, atom: Node) -> Result<Node, &'static str> {
        let (min, max, length) = match self.peek() {
            Some('*') => (0, None, 1),
            Some('+') => (1, None, 1),
            Some('?') => (0, Some(1), 1),
            _ => match self.bounds()? {
                Some(bounds) => bounds,
                None => return Ok(atom),
            },
        };
        self.at += length;
        let lazy = self.eat('?');
        if matches!(self.peek(), Some('*' | '+' | '?')) || self.bounds()?.is_some() {
            return Err("a nested regular expression quantifier");
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
            lazy,
        })
    }

    fn atom(&mut self) -> Result<Node, &'static str> {
        if matches!(self.peek(), Some('*' | '+' | '?')) || self.bounds()?.is_some() {
            return Err("a regular expression quantifier with nothing to repeat");
        }
        match self.next() {
            Some('^') => Ok(Node::Assert(Assert::LineStart)),
            Some('$') => Ok(Node::Assert(Assert::LineEnd)),
            Some('.') => Ok(Node::Any),
            Some('(') => self.group(),
            Some('[') => self.class(),
            Some('\\') => self.escape(),
            Some(ch) => Ok(Node::Char(ch)),
            None => Ok(Node::Seq(Vec::new())),
        }
    }

    fn group(&mut self) -> Result<Node, &'static str> {
        let unsupported = "this regular expression group";
        let mut look = None;
        let mut capture = None;
        if self.eat('?') {
            match self.next() {
                Some(':') => {}
                Some('=') => look = Some((false, false)),
                Some('!') => look = Some((false, true)),
                Some('<') if self.eat('=') => look = Some((true, false)),
                Some('<') if self.eat('!') => look = Some((true, true)),
                Some(open @ ('<' | '\'')) => {
                    let close = if open == '<' { '>' } else { '\'' };
                    let mut name = String::new();
                    loop {
                        match self.next() {
                            Some(ch) if ch == close => break,
                            Some(ch) if ch.is_alphanumeric() || ch == '_' => name.push(ch),
                            _ => return Err(unsupported),
                        }
                    }
                    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
                        return Err(unsupported);
                    }
                    capture = Some(Some(name));
                }
                _ => return Err(unsupported),
            }
        } else {
            capture = Some(None);
        }
        let slot = capture.map(|name| {
            self.groups.push(name);
            self.groups.len() - 1
        });
        let inner = self.alt()?;
        if !self.eat(')') {
            return Err("an unclosed regular expression group");
        }
        Ok(match (slot, look) {
            (Some(slot), _) => Node::Capture(slot, Box::new(inner)),
            (None, Some((behind, negated))) => Node::Look {
                behind,
                negated,
                node: Box::new(inner),
            },
            (None, None) => inner,
        })
    }

    /// The character a `\` escape stands for, after the set and anchor
    /// escapes have been ruled out.
    fn character(&mut self, escaped: char) -> Result<char, &'static str> {
        let unsupported = "this regular expression escape";
        Ok(match escaped {
            't' => '\t',
            'n' => '\n',
            'r' => '\r',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'e' => '\u{1b}',
            'a' => '\u{7}',
            'x' | 'u' => {
                let length = if escaped == 'x' { 2 } else { 4 };
                let mut value = 0;
                for _ in 0..length {
                    let digit = self.next().and_then(|c| c.to_digit(16));
                    value = value * 16 + digit.ok_or(unsupported)?;
                }
                char::from_u32(value).ok_or(unsupported)?
            }
            other if other.is_alphanumeric() || other == '_' => return Err(unsupported),
            other => other,
        })
    }

    fn set(escaped: char) -> Option<(Set, bool)> {
        let set = match escaped.to_ascii_lowercase() {
            'd' => Set::Digit,
            'w' => Set::Word,
            's' => Set::Space,
            _ => return None,
        };
        Some((set, escaped.is_ascii_uppercase()))
    }

    fn escape(&mut self) -> Result<Node, &'static str> {
        let escaped = self.next().ok_or("a trailing regular expression escape")?;
        if let Some((set, negated)) = Self::set(escaped) {
            return Ok(Node::Set(set, negated));
        }
        Ok(match escaped {
            'b' => Node::Assert(Assert::Boundary(false)),
            'B' => Node::Assert(Assert::Boundary(true)),
            'A' => Node::Assert(Assert::TextStart),
            'z' => Node::Assert(Assert::TextEnd),
            'Z' => Node::Assert(Assert::TextEndOrNewline),
            '1'..='9' if !self.peek().is_some_and(|c| c.is_ascii_digit()) => {
                let number = escaped as usize - '0' as usize;
                // Named groups renumber the captures; keep the simple case.
                if number > self.groups.len() || self.groups.iter().any(Option::is_some) {
                    return Err("this regular expression back-reference");
                }
                Node::BackReference(number)
            }
            other => Node::Char(self.character(other)?),
        })
    }

    fn class(&mut self) -> Result<Node, &'static str> {
        let unclosed = "an unclosed regular expression class";
        let negated = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let ch = self.next().ok_or(unclosed)?;
            if ch == ']' && !first {
                return Ok(Node::Class(items, negated));
            }
            first = false;
            // `[a-z-[aeiou]]` subtracts a class.
            if ch == '-' && !items.is_empty() && self.peek() == Some('[') {
                return Err("regular expression class subtraction");
            }
            let ch = if ch == '\\' {
                let escaped = self.next().ok_or(unclosed)?;
                if let Some((set, negated)) = Self::set(escaped) {
                    items.push(ClassItem::Set(set, negated));
                    continue;
                }
                if escaped == 'b' {
                    '\u{8}'
                } else {
                    self.character(escaped)?
                }
            } else {
                ch
            };
            if self.peek() == Some('-') && self.chars.get(self.at + 1) == Some(&'[') {
                return Err("regular expression class subtraction");
            }
            if self.peek() == Some('-') && self.chars.get(self.at + 1).is_some_and(|c| *c != ']') {
                self.at += 1;
                let mut end = self.next().ok_or(unclosed)?;
                if end == '\\' {
                    let escaped = self.next().ok_or(unclosed)?;
                    end = self.character(escaped)?;
                }
                if end < ch {
                    return Err("a reversed regular expression range");
                }
                items.push(ClassItem::Range(ch, end));
            } else {
                items.push(ClassItem::Char(ch));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched(pattern: &str, text: &str) -> Option<String> {
        let found = Regex::new(pattern, false).unwrap().find(text)?;
        let chars: Vec<char> = text.chars().collect();
        Some(chars[found.start..found.end].iter().collect())
    }

    #[test]
    fn captures_groups() {
        let regex = Regex::new("^(a)(b)", true).unwrap();
        let found = regex.find("abc").unwrap();
        assert_eq!(found.groups, [Some((0, 2)), Some((0, 1)), Some((1, 2))]);
    }

    #[test]
    fn folds_both_sides_without_case() {
        assert_eq!(matched("b", "ABC").as_deref(), Some("B"));
        assert_eq!(matched("[A-z]", "_x").as_deref(), Some("_"));
        assert!(Regex::new("b", true).unwrap().find("B").is_none());
    }

    #[test]
    fn quantifiers_prefer_like_dotnet() {
        assert_eq!(matched("a{2,3}", "aaaa").as_deref(), Some("aaa"));
        assert_eq!(matched("<.*?>", "<a><b>").as_deref(), Some("<a>"));
        assert_eq!(matched("(?:a|ab)+?c", "ababc").as_deref(), Some("ababc"));
        assert_eq!(matched("x{y}", "x{y}").as_deref(), Some("x{y}"));
    }

    #[test]
    fn replaces_and_splits_in_place() {
        let replace =
            |pattern, text, with| Regex::new(pattern, false).unwrap().replace_all(text, with);
        assert_eq!(replace("^a", "aaa", "x"), "xaa");
        assert_eq!(replace("x*", "abc", "-"), "-a-b-c-");
        assert_eq!(replace("(b)", "abc", "${1}0$2"), "ab0$2c");
        let split = |pattern, text| Regex::new(pattern, false).unwrap().split(text, 0);
        assert_eq!(split(r"(\d)", "a1b"), ["a", "1", "b"]);
        assert_eq!(split("", "ab"), ["", "a", "b", ""]);
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        for pattern in [r"\p{L}", "a**", "*a", "[a-z-[b]]", "(?x)a", "(?>a)"] {
            assert!(Regex::new(pattern, false).is_err(), "{pattern}");
        }
        assert!(Regex::new("(?:(?:a{100}){100}){100}", false).is_err());
    }

    #[test]
    fn a_long_input_does_not_exhaust_the_stack() {
        let text = "ab".repeat(100_000);
        assert_eq!(
            matched("^(?:ab)*$", &text).map(|found| found.len()),
            Some(200_000)
        );
        assert_eq!(matched("(a?)*b", "aab").as_deref(), Some("aab"));
    }
}
