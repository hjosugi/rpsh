//! `Group-Object`'s `GroupInfo` and its table view.

use rpsh_format::{CommandTableItem, group_count_table, group_table};
use rpsh_runtime::Value;

use super::{dictionary_view, hidden_type};

pub(super) const TYPE_NAME: &str = "Microsoft.PowerShell.Commands.GroupInfo";
pub(super) const NO_ELEMENT: &str = "Microsoft.PowerShell.Commands.GroupInfoNoElement";

/// `group` is `None` for `-NoElement`.
pub(super) fn object(
    name: String,
    count: usize,
    group: Option<Vec<Value>>,
    values: Vec<Value>,
) -> Value {
    let mut entries = vec![
        ("Name".to_owned(), Value::String(name.into())),
        ("Count".to_owned(), Value::Int32(count as i32)),
    ];
    let type_name = if group.is_some() {
        TYPE_NAME
    } else {
        NO_ELEMENT
    };
    if let Some(group) = group {
        entries.push(("Group".to_owned(), Value::array(group)));
    }
    entries.push(("Values".to_owned(), Value::array(values)));
    entries.push(("__TypeName".to_owned(), Value::String(type_name.into())));
    Value::object(entries)
}

fn cell(entries: &[(String, Value)], name: &str) -> String {
    entries
        .iter()
        .find(|(key, _)| key == name)
        .map_or_else(String::new, |(_, value)| {
            dictionary_view::display_text(value)
        })
}

/// The table of a run of groups, when `objects` starts with one.
pub(super) fn table(objects: &[Value], width: usize) -> Option<String> {
    let first = objects.first()?;
    let kind = hidden_type(first)?;
    let elements = match kind.as_str() {
        TYPE_NAME => true,
        NO_ELEMENT => false,
        _ => return None,
    };
    let Value::Object(entries) = first else {
        return None;
    };
    let entries = entries.entries();
    // Format-List and chosen columns draw the objects themselves.
    if entries.iter().any(|(key, value)| {
        (key == "__Format" && value.to_string() != "Table")
            || key == "__TableProperty"
            || key == "__HideHeaders"
    }) {
        return None;
    }
    let groups = objects.iter().map(|value| match value {
        Value::Object(entries) if hidden_type(value).as_deref() == Some(kind.as_str()) => {
            Ok(entries)
        }
        other => Err(other.to_string()),
    });
    Some(if elements {
        let items: Vec<CommandTableItem<3>> = groups
            .map(|group| match group {
                Ok(entries) => CommandTableItem::Command([
                    cell(&entries.entries(), "Count"),
                    cell(&entries.entries(), "Name"),
                    cell(&entries.entries(), "Group"),
                ]),
                Err(text) => CommandTableItem::Text(text),
            })
            .collect();
        group_table(&items, width)
    } else {
        let items: Vec<CommandTableItem<2>> = groups
            .map(|group| match group {
                Ok(entries) => CommandTableItem::Command([
                    cell(&entries.entries(), "Count"),
                    cell(&entries.entries(), "Name"),
                ]),
                Err(text) => CommandTableItem::Text(text),
            })
            .collect();
        group_count_table(&items, width)
    })
}
