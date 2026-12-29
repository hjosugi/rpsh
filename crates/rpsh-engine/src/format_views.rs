//! The objects that have their own format view, drawn as one run. Upstream:
//! `src/System.Management.Automation/FormatAndOutput`.

use rpsh_runtime::Value;

use super::{format_hex, format_value_group, hidden_type};

#[derive(Clone, Copy, PartialEq)]
enum View {
    Hex,
}

fn view(value: &Value) -> Option<View> {
    match hidden_type(value)?.as_str() {
        format_hex::TYPE_NAME => Some(View::Hex),
        _ => None,
    }
}

pub(super) fn supported(value: &Value) -> bool {
    view(value).is_some()
}

/// Draw the leading run of one view, then whatever follows it.
pub(super) fn group(input: &[Value], width: usize) -> Option<String> {
    let kind = view(input.first()?)?;
    let end = input
        .iter()
        .position(|value| view(value) != Some(kind))
        .unwrap_or(input.len());
    let mut text = match kind {
        View::Hex => format_hex::render(&input[..end], width),
    };
    text.push_str(&format_value_group(&input[end..], width));
    Some(text)
}
