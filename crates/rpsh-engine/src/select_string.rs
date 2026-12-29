//! `Select-String`: lines that match, as `MatchInfo` objects.

use super::command_arguments::PreparedArguments;
use super::function_drive::option;
use super::{Engine, EngineError, flatten_value, hidden_type, ops};
use rpsh_runtime::{RuntimeError, Value, regex::Regex};
use std::path::{Path, PathBuf};

pub(super) const TYPE_NAME: &str = "Microsoft.PowerShell.Commands.MatchInfo";
const STREAM: &str = "InputStream";

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

pub(super) fn is_match_info(value: &Value) -> bool {
    hidden_type(value).as_deref() == Some(TYPE_NAME)
}

fn entry(value: &Value, name: &str) -> Option<Value> {
    let Value::Object(object) = value else {
        return None;
    };
    object
        .entries()
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
}

/// The lines `ToString` shows, with `path` as the name of the file.
fn lines(found: &Value, path: Option<&str>) -> String {
    let line = entry(found, "Line").map_or_else(String::new, |line| line.to_string());
    let number = entry(found, "LineNumber")
        .and_then(|number| number.to_string().parse::<i64>().ok())
        .unwrap_or(0);
    let one = |mark: &str, number: i64, line: &str| match path {
        Some(path) => format!("{mark}{path}:{number}:{line}"),
        None => format!("{mark}{line}"),
    };
    let Some(context @ Value::Object(_)) = entry(found, "Context") else {
        return one("", number, &line);
    };
    let list = |name: &str| entry(&context, name).map_or_else(Vec::new, flatten_value);
    let before = list("PreContext");
    let mut shown = Vec::new();
    for (back, line) in before.iter().enumerate() {
        let number = number - (before.len() - back) as i64;
        shown.push(one("  ", number, &line.to_string()));
    }
    shown.push(one("> ", number, &line));
    for (ahead, line) in list("PostContext").iter().enumerate() {
        shown.push(one("  ", number + 1 + ahead as i64, &line.to_string()));
    }
    shown.join("\n")
}

/// How a match is written to the host: a file is named from where the session
/// is.
pub(super) fn view(found: &Value) -> String {
    let path = entry(found, "Path").map_or_else(String::new, |path| path.to_string());
    if path == STREAM {
        return lines(found, None);
    }
    let relative = std::env::current_dir()
        .ok()
        .and_then(|here| {
            Path::new(&path)
                .strip_prefix(here)
                .ok()
                .map(|rest| rest.to_string_lossy().into_owned())
        })
        .unwrap_or(path);
    lines(found, Some(&relative))
}

/// The text of a run of matches, as `Out-String` and a redirection give it.
pub(super) fn group(input: &[Value]) -> Option<String> {
    if !input.first().is_some_and(is_match_info) {
        return None;
    }
    let mut out = String::from("\n");
    for value in input {
        if is_match_info(value) {
            out.push_str(&view(value));
        } else {
            out.push_str(&value.to_string());
        }
        out.push('\n');
    }
    out.push('\n');
    Some(out)
}

/// A file is read as `StreamReader` reads it: by its byte order mark, else
/// UTF-8, with any line ending.
fn file_lines(bytes: &[u8]) -> Vec<String> {
    let utf16 = |bytes: &[u8], big: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| {
                let pair = [pair[0], pair[1]];
                if big {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    let text = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, false),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, true),
        rest => String::from_utf8_lossy(rest).into_owned(),
    };
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut characters = text.chars().peekable();
    while let Some(ch) = characters.next() {
        match ch {
            '\r' | '\n' => {
                if ch == '\r' && characters.peek() == Some(&'\n') {
                    characters.next();
                }
                lines.push(std::mem::take(&mut line));
            }
            ch => line.push(ch),
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// The lines searched and where they came from.
struct Document {
    path: Option<PathBuf>,
    /// Each line with its number.
    lines: Vec<(i64, String)>,
}

struct Search {
    patterns: Vec<String>,
    regexes: Vec<Regex>,
    case_sensitive: bool,
    all_matches: bool,
    not_match: bool,
}

/// The characters of one match and of its groups.
type Span = (usize, usize, Vec<(String, Option<(usize, usize)>)>);

impl Search {
    /// The pattern that matched the line and what it matched.
    fn find(&self, line: &str) -> Option<(&str, Vec<Span>)> {
        if self.regexes.is_empty() {
            let found = self.patterns.iter().find(|pattern| {
                if self.case_sensitive {
                    line.contains(pattern.as_str())
                } else {
                    line.to_lowercase().contains(&pattern.to_lowercase())
                }
            })?;
            return Some((found, Vec::new()));
        }
        let characters: Vec<char> = line.chars().collect();
        for (pattern, regex) in self.patterns.iter().zip(&self.regexes) {
            let matches = if self.all_matches {
                regex.matches(&characters)
            } else {
                regex.find(line).into_iter().collect()
            };
            if !matches.is_empty() {
                let spans = matches
                    .into_iter()
                    .map(|found| {
                        let groups = regex
                            .group_names()
                            .iter()
                            .cloned()
                            .zip(found.groups.iter().copied())
                            .collect();
                        (found.start, found.end, groups)
                    })
                    .collect();
                return Some((pattern, spans));
            }
        }
        None
    }
}

/// A `Match` or one of its `Group`s. Positions are in UTF-16 code units.
fn capture(characters: &[char], name: &str, span: Option<(usize, usize)>) -> Vec<(String, Value)> {
    let units = |upto: usize| {
        characters[..upto]
            .iter()
            .map(|ch| ch.len_utf16())
            .sum::<usize>()
    };
    let (value, index, length) = span.map_or_else(
        || (String::new(), 0, 0),
        |(start, end)| {
            let value: String = characters[start..end].iter().collect();
            (value, units(start), units(end) - units(start))
        },
    );
    vec![
        ("Success".to_owned(), Value::Bool(span.is_some())),
        ("Name".to_owned(), text(name)),
        ("Index".to_owned(), Value::Int32(index as i32)),
        ("Length".to_owned(), Value::Int32(length as i32)),
        ("Value".to_owned(), text(&value)),
        ("__Text".to_owned(), text(&value)),
    ]
}

fn match_value(line: &str, (start, end, groups): &Span) -> Value {
    let characters: Vec<char> = line.chars().collect();
    let groups = groups
        .iter()
        .map(|(name, span)| {
            let mut group = capture(&characters, name, *span);
            group.push((
                "__TypeName".to_owned(),
                text("System.Text.RegularExpressions.Group"),
            ));
            Value::object(group)
        })
        .collect();
    let mut fields = capture(&characters, "0", Some((*start, *end)));
    fields.insert(0, ("Groups".to_owned(), Value::array(groups)));
    fields.push((
        "__TypeName".to_owned(),
        text("System.Text.RegularExpressions.Match"),
    ));
    Value::object(fields)
}

impl Engine {
    pub(super) fn select_string(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let flag = |wanted: &str| option(&named, &[wanted]).is_some_and(ops::is_true);
        let words = |value: &Value| -> Vec<String> {
            flatten_value(value.clone())
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        let mut positional = positional.iter();
        let patterns = option(&named, &["pattern"])
            .or_else(|| positional.next())
            .map(words)
            .unwrap_or_default();
        if patterns.is_empty() {
            return Err(refused("Select-String without a pattern"));
        }
        let literal = option(&named, &["literalpath"]);
        let paths = option(&named, &["path"])
            .or(literal)
            .or_else(|| positional.next())
            .map(words);
        if positional.next().is_some() {
            return Err(refused("Select-String with more positional arguments"));
        }
        let given = option(&named, &["inputobject"]);
        let simple = flag("simplematch");
        let case_sensitive = flag("casesensitive");
        let regexes = if simple {
            Vec::new()
        } else {
            patterns
                .iter()
                .map(|pattern| {
                    Regex::new(pattern, case_sensitive)
                        .map_err(|feature| RuntimeError::NotImplemented { feature })
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        let search = Search {
            patterns,
            regexes,
            case_sensitive,
            all_matches: flag("allmatches"),
            not_match: flag("notmatch"),
        };
        let context = match option(&named, &["context"]) {
            None => None,
            Some(value) => {
                let counts = flatten_value(value.clone())
                    .iter()
                    .map(|count| count.to_string().parse::<usize>())
                    .collect::<Result<Vec<_>, _>>();
                match counts.as_deref() {
                    Ok([both]) => Some((*both, *both)),
                    Ok([before, after]) => Some((*before, *after)),
                    _ => return Err(refused("this Select-String -Context")),
                }
            }
        };
        let documents = match (input.is_empty() && given.is_none(), paths) {
            (true, Some(paths)) => self.documents(&paths, literal.is_some(), &named)?,
            (true, None) => Vec::new(),
            (false, Some(_)) => return Err(refused("Select-String with a path and input")),
            (false, None) => match given {
                Some(value) if input.is_empty() => {
                    if value.sequence().is_some() {
                        return Err(refused("Select-String -InputObject of a collection"));
                    }
                    vec![Document {
                        path: None,
                        lines: vec![(1, value.to_string())],
                    }]
                }
                _ => input_documents(input)?,
            },
        };
        let mut outputs = Vec::new();
        let ignore_case = !search.case_sensitive;
        for document in &documents {
            for (at, (number, line)) in document.lines.iter().enumerate() {
                let found = search.find(line);
                if found.is_some() == search.not_match {
                    continue;
                }
                if flag("quiet") {
                    return Ok(vec![Value::Bool(true)]);
                }
                if flag("raw") {
                    outputs.push(text(line));
                } else {
                    let (pattern, spans) = found.unwrap_or_else(|| {
                        (
                            search.patterns.last().map_or("", String::as_str),
                            Vec::new(),
                        )
                    });
                    let full = document
                        .path
                        .as_ref()
                        .map(|path| path.display().to_string());
                    let name = document
                        .path
                        .as_ref()
                        .and_then(|path| path.file_name())
                        .map(|name| name.to_string_lossy().into_owned());
                    let context = context.map_or(Value::Null, |(before, after)| {
                        let take = |range: std::ops::Range<usize>| {
                            Value::array(
                                document.lines[range]
                                    .iter()
                                    .map(|(_, line)| text(line))
                                    .collect(),
                            )
                        };
                        let end = document.lines.len().min(at + 1 + after);
                        Value::object(vec![
                            ("PreContext".to_owned(), take(at.saturating_sub(before)..at)),
                            ("PostContext".to_owned(), take(at + 1..end)),
                        ])
                    });
                    let found = Value::object(vec![
                        ("IgnoreCase".to_owned(), Value::Bool(ignore_case)),
                        ("LineNumber".to_owned(), Value::Int32(*number as i32)),
                        ("Line".to_owned(), text(line)),
                        (
                            "Filename".to_owned(),
                            text(name.as_deref().unwrap_or(STREAM)),
                        ),
                        ("Path".to_owned(), text(full.as_deref().unwrap_or(STREAM))),
                        ("Pattern".to_owned(), text(pattern)),
                        ("Context".to_owned(), context),
                        (
                            "Matches".to_owned(),
                            Value::array(
                                spans.iter().map(|span| match_value(line, span)).collect(),
                            ),
                        ),
                        ("__TypeName".to_owned(), text(TYPE_NAME)),
                    ]);
                    let string = lines(&found, full.as_deref());
                    if let Value::Object(object) = found.clone() {
                        object.update(|fields| {
                            fields.push(("__Text".to_owned(), text(&string)));
                        });
                        outputs.push(Value::Object(object));
                    }
                }
                // `-List` keeps the first match of each file.
                if flag("list") && document.path.is_some() {
                    break;
                }
            }
        }
        Ok(outputs)
    }

    /// The files the paths name, under `-Include` and `-Exclude`.
    fn documents(
        &mut self,
        paths: &[String],
        literal: bool,
        named: &[(String, Value)],
    ) -> Result<Vec<Document>, EngineError> {
        let patterns = |name: &str| {
            option(named, &[name]).map_or_else(Vec::new, |value| flatten_value(value.clone()))
        };
        let include = patterns("include");
        let exclude = patterns("exclude");
        let mut documents = Vec::new();
        for path in paths {
            let files = if !literal && path.contains(['*', '?', '[']) {
                super::expand_glob(path)
            } else {
                vec![path.clone()]
            };
            for file in files {
                let full =
                    std::path::absolute(&file).map_err(|_| refused("this Select-String path"))?;
                let name = full
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                let matches =
                    |pattern: &Value| ops::wildcard_match(&name, &pattern.to_string(), false);
                if (!include.is_empty() && !include.iter().any(matches))
                    || exclude.iter().any(matches)
                {
                    continue;
                }
                if !full.exists() {
                    self.report_missing_path("Select-String", &file)?;
                    continue;
                }
                let Ok(bytes) = std::fs::read(&full) else {
                    return Err(refused("Select-String of a path that cannot be read"));
                };
                documents.push(Document {
                    path: Some(full),
                    lines: (1..).zip(file_lines(&bytes)).collect(),
                });
            }
        }
        Ok(documents)
    }
}

/// Pipeline input: files are searched, anything else is a line of the stream.
fn input_documents(input: &[Value]) -> Result<Vec<Document>, EngineError> {
    let mut files = Vec::new();
    let mut stream = Vec::new();
    let mut number = 0;
    for item in input {
        for item in flatten_value(item.clone()) {
            match hidden_type(&item).as_deref() {
                Some("System.IO.FileInfo") => {
                    let full = entry(&item, "FullName")
                        .map(|path| PathBuf::from(path.to_string()))
                        .ok_or_else(|| refused("Select-String of this file"))?;
                    let Ok(bytes) = std::fs::read(&full) else {
                        return Err(refused("Select-String of a path that cannot be read"));
                    };
                    files.push(Document {
                        path: Some(full),
                        lines: (1..).zip(file_lines(&bytes)).collect(),
                    });
                }
                Some("System.IO.DirectoryInfo" | TYPE_NAME) => {
                    return Err(refused("Select-String of this input"));
                }
                _ => {
                    number += 1;
                    stream.push((number, item.to_string()));
                }
            }
        }
    }
    if !files.is_empty() && !stream.is_empty() {
        return Err(refused("Select-String of files and strings together"));
    }
    if !stream.is_empty() {
        files.push(Document {
            path: None,
            lines: stream,
        });
    }
    Ok(files)
}
