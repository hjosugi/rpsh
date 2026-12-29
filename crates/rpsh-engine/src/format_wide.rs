//! Format-Wide. Upstream: `FormatWideCommand` and `WideViewGenerator`.

use rpsh_format::wide_grid;
use rpsh_runtime::{RuntimeError, Value};

use super::ArgumentBinding;
use super::format_views::{self, Shape};
use super::{Engine, EngineError, PreparedArguments, convert_int32, functions};

pub(super) const CELL: &str = "__WideCell";
const COLUMNS: &str = "__WideColumns";

fn binding(key: &str) -> ArgumentBinding {
    match key.to_ascii_lowercase().as_str() {
        "autosize" | "showerror" | "displayerror" | "force" => ArgumentBinding::Switch,
        other => functions::common_binding(other).unwrap_or(ArgumentBinding::Named),
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn field(item: &Value, name: &str) -> Option<Value> {
    let Value::Object(object) = item else {
        return None;
    };
    object
        .entries()
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, value)| value.clone())
}

/// The grid of one `Format-Wide` run.
pub(super) fn render(items: &[Value], width: usize) -> Option<String> {
    let values: Vec<String> = items
        .iter()
        .map(|item| field(item, CELL).map_or_else(String::new, |v| v.to_string()))
        .collect();
    let columns = match field(items.first()?, COLUMNS) {
        Some(Value::Int32(columns)) => usize::try_from(columns).ok()?,
        _ => 0,
    };
    Some(format!("\n{}\n", wide_grid(&values, columns, width)?))
}

impl Engine {
    pub(super) fn format_wide(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments_matching(arguments, binding)?;
        if positional.len() > 1 {
            return Err(refuse("Format-Wide with extra positional arguments"));
        }
        let mut property = positional.first().cloned();
        let (mut object, mut columns, mut auto_size) = (None, None, false);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "property" => property = Some(value.clone()),
                "inputobject" => object = Some(value.clone()),
                "column" => columns = Some(convert_int32(value)?),
                "autosize" => auto_size = super::ops::is_true(value),
                "erroraction" => {}
                _ => return Err(refuse("this Format-Wide parameter")),
            }
        }
        if let Some(columns) = columns
            && columns < 1
        {
            return Err(format_views::column_range_error(columns));
        }
        if auto_size && columns.is_some() {
            return Err(format_views::error(
                "FormatCannotSpecifyAutosizeAndColumns",
                "FormatWideCommand",
                "InvalidArgument: (:) [Format-Wide], InvalidDataException",
                "System.IO.InvalidDataException",
                "Cmdlet parameters AutoSize and Column are mutually exclusive.",
            ));
        }
        let property = property.filter(|value| !value.is_null_like());
        let property = property
            .map(|value| format_views::Selector::new(value, "FormatWideCommand"))
            .transpose()?;
        let inputs: &[Value] = match (&object, pipeline) {
            (Some(_), Some(_)) => return Err(refuse("-InputObject with pipeline input")),
            (Some(object), None) => {
                if object.sequence().is_some() {
                    return Err(refuse("Format-Wide -InputObject with a collection"));
                }
                std::slice::from_ref(object)
            }
            (None, input) => input.unwrap_or_default(),
        };
        let columns = if auto_size { 0 } else { columns.unwrap_or(2) };
        let session = format_views::next_session();
        let mut out = Vec::new();
        for input in inputs {
            if matches!(input, Value::AutomationNull | Value::Null) {
                continue;
            }
            let shape = format_views::shape(input)?;
            if shape == Shape::Scalar {
                // Out-of-band values pass through. After a view has started
                // pwsh writes them between its rows.
                if out.iter().any(|value| field(value, CELL).is_some()) {
                    return Err(refuse("Format-Wide with a value between objects"));
                }
                out.push(input.clone());
                continue;
            }
            let cells = match (&property, shape) {
                (Some(_), Shape::Dictionary) => {
                    return Err(refuse("Format-Wide -Property on a dictionary"));
                }
                (Some(selector), _) => vec![selector.value(self, input, shape)?],
                (None, Shape::Dictionary) => format_views::dictionary_keys(input),
                (None, Shape::Custom) => vec![format_views::default_value(input)?],
                (None, Shape::Typed) => {
                    return Err(refuse("the Format-Wide view of this type"));
                }
                (None, Shape::Scalar) => unreachable!(),
            };
            for cell in cells {
                let text = format_views::cell_text(&cell)?;
                out.push(format_views::entry(
                    session,
                    vec![
                        (CELL.into(), Value::String(text)),
                        (COLUMNS.into(), Value::Int32(columns)),
                    ],
                ));
            }
        }
        if out.is_empty() {
            // pwsh's formatter still flushes an empty run, which shows as
            // one blank line.
            out.push(Value::String("".into()));
        }
        Ok(out)
    }
}
