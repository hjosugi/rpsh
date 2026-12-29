//! `ConvertTo-Csv`, `Export-Csv`, `ConvertFrom-Csv` and `Import-Csv`.

use super::command_arguments::PreparedArguments;
use super::function_drive::option;
use super::{
    Engine, EngineError, encoding, expand_glob, file_guard, flatten_value, hidden_type, is_hidden,
    ops, pstypenames, string_parameter,
};
use rpsh_runtime::{RuntimeError, Value};

const OBSOLETE_NO_TYPE: &str = "Parameter 'NoTypeInformation' is obsolete. This parameter is obsolete and has no effect. The default behavior is to not include type information. Use -IncludeTypeInformation to include type information.";
const DEFAULT_HEADERS: &str = "One or more headers were not specified. Default names starting with \"H\" have been used in place of any missing headers.";

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn text(value: &str) -> Value {
    Value::String(value.into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UseQuotes {
    Always,
    AsNeeded,
    Never,
}

struct Format {
    delimiter: char,
    use_quotes: UseQuotes,
    quote_fields: Option<Vec<String>>,
    include_type_information: bool,
    no_header: bool,
}

impl Format {
    fn new(named: &[(String, Value)]) -> Result<Self, EngineError> {
        let on = |wanted: &str| option(named, &[wanted]).is_some_and(ops::is_true);
        let use_quotes = option(named, &["usequotes"]).map(ToString::to_string);
        let quote_fields = option(named, &["quotefields"]).map(|value| {
            flatten_value(value.clone())
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        });
        if use_quotes.is_some() && quote_fields.is_some() {
            return Err(refused("CSV with both -UseQuotes and -QuoteFields"));
        }
        let use_quotes = match use_quotes
            .map(|value| value.to_ascii_lowercase())
            .as_deref()
        {
            None | Some("always") => UseQuotes::Always,
            Some("asneeded") => UseQuotes::AsNeeded,
            Some("never") => UseQuotes::Never,
            Some(_) => return Err(refused("CSV -UseQuotes value")),
        };
        Ok(Self {
            delimiter: delimiter(named),
            use_quotes,
            quote_fields,
            include_type_information: on("includetypeinformation"),
            no_header: on("noheader"),
        })
    }

    /// A field; a null one is empty without quotes.
    fn field(&self, value: Option<&str>, column: &str) -> String {
        let Some(value) = value else {
            return String::new();
        };
        let quote = match &self.quote_fields {
            Some(fields) => fields
                .iter()
                .any(|field| field.eq_ignore_ascii_case(column)),
            None => match self.use_quotes {
                UseQuotes::Always => true,
                UseQuotes::Never => false,
                UseQuotes::AsNeeded => value.contains([self.delimiter, '"', '\r', '\n']),
            },
        };
        if quote {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_owned()
        }
    }

    fn header(&self, columns: &[String]) -> String {
        columns
            .iter()
            .map(|name| self.field(Some(name), name))
            .collect::<Vec<_>>()
            .join(&self.delimiter.to_string())
    }
}

fn delimiter(named: &[(String, Value)]) -> char {
    option(named, &["delimiter"])
        .and_then(|value| value.to_string().chars().next())
        .unwrap_or(',')
}

/// The properties of one object to write, or `None` for a value that has none.
type Row = Option<Vec<(String, Value)>>;

fn row(item: &Value) -> Result<Row, EngineError> {
    match item {
        Value::Object(entries) => {
            let kind = hidden_type(item);
            let written = kind.as_deref().is_none_or(|kind| {
                !kind.starts_with("System.")
                    || matches!(
                        kind,
                        "System.Management.Automation.PSCustomObject"
                            | "System.Collections.Hashtable"
                            | "System.Collections.Specialized.OrderedDictionary"
                            | "System.Management.Automation.OrderedHashtable"
                    )
            });
            if !written {
                return Err(refused("CSV of this .NET object"));
            }
            Ok(Some(entries.entries().as_ref().clone()))
        }
        // A string is adapted to its one property.
        Value::String(value) => {
            let length = value.to_string_lossy().encode_utf16().count();
            Ok(Some(vec![(
                "Length".to_owned(),
                Value::Int32(length as i32),
            )]))
        }
        Value::Bool(_) | Value::Int32(_) | Value::Int64(_) | Value::Double(_) => Ok(None),
        _ => Err(refused("CSV of this value")),
    }
}

fn cell(value: &Value) -> Result<Option<String>, EngineError> {
    Ok(match value {
        Value::Null | Value::AutomationNull => None,
        Value::Array(_) => Some("System.Object[]".to_owned()),
        Value::StringArray(_) => Some("System.String[]".to_owned()),
        Value::ArrayList(_) | Value::ObjectList(_) | Value::Collection(_) => {
            return Err(refused("CSV of a collection property"));
        }
        // `DateTime.ToString()` follows the culture.
        _ if hidden_type(value).as_deref() == Some("System.DateTime") => {
            return Err(refused("CSV of a DateTime"));
        }
        value => Some(value.to_string()),
    })
}

fn visible<'a>(row: &'a [(String, Value)], column: &str) -> Option<&'a Value> {
    row.iter()
        .find(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(column))
        .map(|(_, value)| value)
}

fn columns_of(row: &[(String, Value)]) -> Vec<String> {
    row.iter()
        .filter(|(key, _)| !is_hidden(key))
        .map(|(key, _)| key.clone())
        .collect()
}

/// The lines for the objects. `columns` are those of an existing file, which
/// gets no header, or empty to take them from the first object.
fn lines(
    items: &[Value],
    format: &Format,
    columns: Vec<String>,
) -> Result<Vec<String>, EngineError> {
    let mut columns = columns;
    let mut lines = Vec::new();
    for item in items {
        if matches!(item, Value::Null | Value::AutomationNull) {
            return Err(refused("CSV of a null object"));
        }
        let Some(row) = row(item)? else {
            continue;
        };
        if columns.is_empty() {
            columns = columns_of(&row);
            if columns.is_empty() {
                continue;
            }
            if !format.no_header {
                if format.include_type_information {
                    let name = match pstypenames(&row) {
                        Value::Array(names) | Value::StringArray(names) => {
                            names.first().map(ToString::to_string)
                        }
                        _ => None,
                    };
                    lines.push(format!("#TYPE {}", name.unwrap_or_default()));
                }
                lines.push(format.header(&columns));
            }
        }
        let cells = columns
            .iter()
            .map(|column| {
                let value = visible(&row, column).map_or(Ok(None), cell)?;
                Ok(format.field(value.as_deref(), column))
            })
            .collect::<Result<Vec<_>, EngineError>>()?;
        let line = cells.join(&format.delimiter.to_string());
        if !line.is_empty() {
            lines.push(line);
        }
    }
    Ok(lines)
}

/// The records of one string or file. Blank records are left out, as are the
/// lines at its start that begin with `#`, such as `#TYPE`. A delimiter at the
/// very end starts no field.
fn records(mut text: &str, delimiter: char) -> Vec<Vec<String>> {
    let ends = |ch: char| ch == '\r' || ch == '\n';
    while text.starts_with('#') {
        text = text.find(ends).map_or("", |end| &text[end..]);
        text = text.trim_start_matches(ends);
    }
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut chars = text.chars().peekable();
    while chars.peek().is_some() {
        // Spaces before a field are not part of it.
        while chars
            .next_if(|&ch| ch != delimiter && !ends(ch) && ch.is_whitespace())
            .is_some()
        {}
        let mut field = String::new();
        let quoted = chars.next_if_eq(&'"').is_some();
        if quoted {
            while let Some(ch) = chars.next() {
                if ch != '"' {
                    field.push(ch);
                } else if chars.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else {
                    break;
                }
            }
        }
        let mut rest = String::new();
        while let Some(ch) = chars.next_if(|&ch| ch != delimiter && !ends(ch)) {
            rest.push(ch);
        }
        if !quoted || !rest.trim().is_empty() {
            field.push_str(&rest);
        }
        record.push(field);
        match chars.next() {
            Some(ch) if ch == delimiter => continue,
            Some('\r') => {
                chars.next_if_eq(&'\n');
            }
            _ => {}
        }
        let done = std::mem::take(&mut record);
        if done.iter().any(|field| !field.is_empty()) {
            records.push(done);
        }
    }
    if record.iter().any(|field| !field.is_empty()) {
        records.push(record);
    }
    records
}

impl Engine {
    /// The objects of CSV records, the first being the header without
    /// `-Header`.
    fn csv_objects(
        &mut self,
        records: Vec<Vec<String>>,
        named: &[(String, Value)],
        outputs: &mut Vec<Value>,
    ) -> Result<(), EngineError> {
        let mut records = records.into_iter();
        let columns = match option(named, &["header"]) {
            Some(value) => flatten_value(value.clone())
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            None => {
                let Some(mut header) = records.next() else {
                    return Ok(());
                };
                let mut missing = 0;
                for name in &mut header {
                    if name.is_empty() {
                        missing += 1;
                        *name = format!("H{missing}");
                    }
                }
                if missing > 0 {
                    self.cmdlet_warning(named, DEFAULT_HEADERS)?;
                }
                header
            }
        };
        for (at, name) in columns.iter().enumerate() {
            if columns[..at]
                .iter()
                .any(|seen| seen.eq_ignore_ascii_case(name))
            {
                return Err(refused("CSV with a repeated header name"));
            }
        }
        for record in records {
            let mut cells = record.into_iter();
            outputs.push(Value::object(
                columns
                    .iter()
                    .map(|column| {
                        let value = cells.next().map_or(Value::Null, |cell| text(&cell));
                        (column.clone(), value)
                    })
                    .collect(),
            ));
        }
        Ok(())
    }

    pub(super) fn convert_to_csv(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        if !positional.is_empty() {
            return Err(refused("ConvertTo-Csv with a positional argument"));
        }
        if option(&named, &["notypeinformation"]).is_some() {
            self.cmdlet_warning(&named, OBSOLETE_NO_TYPE)?;
        }
        let format = Format::new(&named)?;
        let given = given_object(&named, input)?;
        let items = given.as_ref().map_or(input, |value| &value[..]);
        Ok(lines(items, &format, Vec::new())?
            .iter()
            .map(|line| text(line))
            .collect())
    }

    pub(super) fn export_csv(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, mut named) =
            self.evaluate_arguments_matching(arguments, file_guard::writer_binding)?;
        self.check_file_command(&file_guard::EXPORT_CSV, &positional, &mut named)?;
        let path = option(&named, &["path", "literalpath"])
            .or_else(|| positional.first())
            .map(ToString::to_string)
            .ok_or_else(|| refused("Export-Csv without a path"))?;
        if option(&named, &["notypeinformation"]).is_some() {
            self.cmdlet_warning(&named, OBSOLETE_NO_TYPE)?;
        }
        let format = Format::new(&named)?;
        let given = given_object(&named, input)?;
        let items = given.as_ref().map_or(input, |value| &value[..]);
        let append = option(&named, &["append"]).is_some_and(ops::is_true);
        // Appended rows follow the columns the file already has.
        let existing = if append {
            std::fs::read(&path)
                .ok()
                .map(|bytes| records(&encoding::decode_with_bom(&bytes), format.delimiter))
                .and_then(|records| records.into_iter().next())
        } else {
            None
        };
        let columns = existing.unwrap_or_default();
        if let Some(first) = items.first()
            && let Some(first) = row(first)?
            && columns
                .iter()
                .any(|column| visible(&first, column).is_none())
        {
            return Err(refused("Export-Csv -Append with other property names"));
        }
        let mut written = lines(items, &format, columns)?.join("\n");
        if !written.is_empty() {
            written.push('\n');
        }
        let result = if append {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .and_then(|mut file| file.write_all(written.as_bytes()))
        } else {
            std::fs::write(&path, written)
        };
        result.map_err(|_| refused("Export-Csv cannot write this file"))?;
        Ok(Vec::new())
    }

    pub(super) fn convert_from_csv(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        if !positional.is_empty() {
            return Err(refused("ConvertFrom-Csv with a positional argument"));
        }
        let given = option(&named, &["inputobject"]).filter(|_| input.is_empty());
        let items = given.map_or_else(|| input.to_vec(), |value| vec![value.clone()]);
        // Each string is read by itself, so a quoted field cannot span two.
        let read = items
            .into_iter()
            .flat_map(flatten_value)
            .flat_map(|item| records(&item.to_string(), delimiter(&named)))
            .collect();
        let mut outputs = Vec::new();
        self.csv_objects(read, &named, &mut outputs)?;
        Ok(outputs)
    }

    pub(super) fn import_csv(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let paths = string_parameter(&positional, &named, &["Path", "LiteralPath"]);
        if paths.is_empty() || positional.len() > 1 {
            return Err(refused("Import-Csv with these paths"));
        }
        let mut outputs = Vec::new();
        for path in paths {
            let mut files = if path.contains(['*', '?']) {
                expand_glob(&path)
            } else {
                vec![path]
            };
            if files.len() != 1 {
                return Err(refused("Import-Csv of a path that is not one file"));
            }
            let path = files.remove(0);
            let bytes =
                std::fs::read(&path).map_err(|_| refused("Import-Csv of a missing file"))?;
            let read = records(&encoding::decode_with_bom(&bytes), delimiter(&named));
            self.csv_objects(read, &named, &mut outputs)?;
        }
        Ok(outputs)
    }
}

/// `-InputObject`, which is one object.
fn given_object(
    named: &[(String, Value)],
    input: &[Value],
) -> Result<Option<[Value; 1]>, EngineError> {
    match option(named, &["inputobject"]) {
        Some(value) if input.is_empty() => {
            if value.sequence().is_some() {
                return Err(refused("CSV -InputObject of a collection"));
            }
            Ok(Some([value.clone()]))
        }
        _ => Ok(None),
    }
}
