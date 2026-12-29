//! A table with fixed column widths, as a format view with `GroupBy` draws it.

use crate::command::{cell_width, cells};

/// One column: its header (a line break separates header lines), the width the
/// view asks for and its alignment.
#[derive(Debug, Clone, Copy)]
pub struct Column {
    pub header: &'static str,
    pub width: usize,
    pub right: bool,
}

/// Word wrap as the custom view does it: a word's trailing space counts
/// towards the line, and a word longer than a line is split where it starts.
pub fn wrap_spaced(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    let mut used = 0;
    for piece in text.split_inclusive(' ') {
        let length = cells(piece);
        if used + length > width && length <= width && used > 0 {
            lines.push(String::new());
            used = 0;
        }
        for ch in piece.chars() {
            let size = cell_width(ch);
            if used + size > width && used > 0 {
                lines.push(String::new());
                used = 0;
            }
            lines.last_mut().expect("a line").push(ch);
            used += size;
        }
    }
    lines
}

/// Wrap `text` at word boundaries; a word longer than a line starts on the
/// current line and is split.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = vec![String::new()];
    let mut used = 0;
    for piece in text.split_inclusive(' ') {
        let word = piece.trim_end_matches(' ');
        let length = cells(word);
        if used + length > width && length <= width {
            lines.push(String::new());
            used = 0;
        }
        for ch in word.chars() {
            let size = cell_width(ch);
            if used + size > width && used > 0 {
                lines.push(String::new());
                used = 0;
            }
            lines.last_mut().expect("a line").push(ch);
            used += size;
        }
        if piece.len() > word.len() && used < width {
            lines.last_mut().expect("a line").push(' ');
            used += 1;
        }
    }
    lines
}

/// Cut `text` to `width` cells, ending in an ellipsis. A single cell holds the
/// first character alone.
pub fn truncate(text: &str, width: usize) -> String {
    if cells(text) <= width {
        return text.to_owned();
    }
    let room = if width > 1 { width - 1 } else { width };
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let size = cell_width(ch);
        if used + size > room {
            break;
        }
        out.push(ch);
        used += size;
    }
    if width > 1 {
        out.push('…');
    }
    out
}

fn line(cells_in: &[(String, usize, bool)], out: &mut String) {
    let Some(last) = cells_in.iter().rposition(|(text, _, _)| !text.is_empty()) else {
        out.push('\n');
        return;
    };
    for (index, (text, width, right)) in cells_in.iter().enumerate().take(last + 1) {
        let padding = " ".repeat(width.saturating_sub(cells(text)));
        if index > 0 {
            out.push(' ');
        }
        if *right {
            out.push_str(&padding);
            out.push_str(text);
        } else {
            out.push_str(text);
            if index < last {
                out.push_str(&padding);
            }
        }
    }
    out.push('\n');
}

/// The columns that fit in `width`, each with the cells it gets.
fn fit(columns: &[Column], width: usize) -> Vec<(Column, usize)> {
    let mut used = 0;
    let mut layout = Vec::new();
    for column in columns {
        let start = if layout.is_empty() { 0 } else { used + 1 };
        if start >= width {
            break;
        }
        let size = column.width.min(width - start);
        layout.push((*column, size));
        used = start + size;
    }
    layout
}

/// The header lines and their underline.
pub fn header(columns: &[Column], width: usize, out: &mut String) {
    let layout = fit(columns, width);
    let wrapped: Vec<Vec<String>> = layout
        .iter()
        .map(|(column, size)| {
            column
                .header
                .split('\n')
                .flat_map(|text| wrap(text, *size))
                .map(|text| text.trim_end().to_owned())
                .collect()
        })
        .collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(0);
    for row in 0..height {
        let row_cells: Vec<_> = layout
            .iter()
            .zip(&wrapped)
            .map(|((column, size), lines)| {
                (
                    lines.get(row).cloned().unwrap_or_default(),
                    *size,
                    column.right,
                )
            })
            .collect();
        line(&row_cells, out);
    }
    let underline: Vec<_> = layout
        .iter()
        .map(|(column, size)| {
            let longest = column.header.split('\n').map(cells).max().unwrap_or(0);
            ("-".repeat(longest.min(*size)), *size, column.right)
        })
        .collect();
    line(&underline, out);
}

/// One row of values, truncated to the columns.
pub fn row(columns: &[Column], width: usize, values: &[String], out: &mut String) {
    let row_cells: Vec<_> = fit(columns, width)
        .into_iter()
        .zip(values)
        .map(|((column, size), value)| (truncate(value, size), size, column.right))
        .collect();
    line(&row_cells, out);
}

/// The grid `Format-Wide` draws: `columns` equal columns, the first ones one
/// cell wider when the width does not divide. Zero columns sizes them to the
/// longest value. `None` if the columns do not fit.
pub fn wide_grid(values: &[String], columns: usize, width: usize) -> Option<String> {
    let columns = match columns {
        0 => {
            let longest = values.iter().map(|value| cells(value)).max()?;
            ((width + 1) / (longest.max(1) + 1)).max(1)
        }
        given => given,
    };
    let room = width.checked_sub(columns - 1)?;
    if room < columns {
        return None;
    }
    let size = |index: usize| room / columns + usize::from(index < room % columns);
    let mut out = String::new();
    for row in values.chunks(columns) {
        for index in 0..columns {
            let value = row.get(index).map_or("", String::as_str);
            let value = match value.split_once('\n') {
                Some((first, _)) => truncate(&format!("{first}…"), size(index)),
                None => truncate(value, size(index)),
            };
            if index > 0 {
                out.push(' ');
            }
            out.push_str(&value);
            if index + 1 < columns {
                out.push_str(&" ".repeat(size(index).saturating_sub(cells(&value))));
            }
        }
        out.push('\n');
    }
    Some(out)
}
