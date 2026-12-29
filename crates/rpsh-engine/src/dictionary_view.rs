//! The built-in views of dictionaries from `PowerShellCore.format.ps1xml`: a
//! run of them shares one Name/Value table, or one list.

use rpsh_format::CommandTableItem;
use rpsh_runtime::Value;

use super::{
    datetime_fields, format_datetime, format_marker, format_table_properties, hidden_type,
    visible_entries,
};

/// `$FormatEnumerationLimit`'s default.
const ENUMERATION_LIMIT: usize = 4;

pub(super) fn is_dictionary(value: &Value) -> bool {
    hidden_type(value).is_some_and(|name| name.contains("Dictionary") || name.contains("Hashtable"))
}

/// One value as a list view writes it: collections go in braces.
pub(super) fn display_text(value: &Value) -> String {
    let braces = |items: Vec<String>| {
        let shown = items.len().min(ENUMERATION_LIMIT);
        let more = if items.len() > shown { "…" } else { "" };
        format!("{{{}{more}}}", items[..shown].join(", "))
    };
    if let Some(items) = value.sequence() {
        return braces(items.iter().map(ToString::to_string).collect());
    }
    // A view writes a date as the culture does, unlike a conversion to text.
    if let Some(fields) = datetime_fields(value)
        && let Ok(text) = format_datetime(fields, "G")
    {
        return text;
    }
    if let Value::Object(entries) = value
        && is_dictionary(value)
    {
        let entries = entries.entries();
        return braces(
            visible_entries(&entries)
                .iter()
                .map(|(key, value)| format!("[{key}, {value}]"))
                .collect(),
        );
    }
    value.to_string()
}

/// A table cell holds one line.
pub(super) fn one_line(text: &str) -> String {
    match text.split_once('\n') {
        Some((first, _)) => format!("{}…", first.trim_end_matches('\r')),
        None => text.to_owned(),
    }
}

pub(super) fn cell_text(value: &Value) -> String {
    one_line(&display_text(value))
}

/// `None` when the group is not headed by a dictionary in its default view.
pub(super) fn view(objects: &[Value], width: usize) -> Option<String> {
    let first = objects.first()?;
    if !is_dictionary(first) || !format_table_properties(first).is_empty() {
        return None;
    }
    let list = format_marker(first).as_deref() == Some("List");
    let mut rows = Vec::new();
    for object in objects {
        match object {
            Value::Object(entries) if is_dictionary(object) => {
                rows.extend(
                    visible_entries(&entries.entries())
                        .iter()
                        .map(|(key, value)| {
                            CommandTableItem::Command([(*key).clone(), cell_text(value)])
                        }),
                );
            }
            other => rows.push(CommandTableItem::Text(other.to_string())),
        }
    }
    // Empty dictionaries open no view.
    if !rows
        .iter()
        .any(|row| matches!(row, CommandTableItem::Command(_)))
    {
        return Some(
            rows.iter()
                .filter_map(|row| match row {
                    CommandTableItem::Text(text) => Some(format!("{text}\n")),
                    CommandTableItem::Command(_) => None,
                })
                .collect(),
        );
    }
    if !list {
        return Some(rpsh_format::variable_table(&rows, width, false, false));
    }
    let mut text = String::from("\n");
    for row in &rows {
        match row {
            CommandTableItem::Command([name, value]) => {
                text.push_str(&format!("Name  : {name}\nValue : {value}\n\n"));
            }
            CommandTableItem::Text(line) => {
                text.push_str(line);
                text.push('\n');
            }
        }
    }
    Some(text)
}
