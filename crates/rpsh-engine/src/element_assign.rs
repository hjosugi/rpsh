//! Assigning to an element: `$a[0] = 1` and `$h['k'] = 2`.
//!
//! Arrays are references upstream and copies here. An element can be replaced
//! only while one variable holds the array, where the two cannot be told apart.

use std::rc::Rc;

use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{Expr, ExprKind};

use super::{Engine, EngineError, array_list, convert_int32, metadata, strip_scope};

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

impl Engine {
    pub(super) fn assign_index(
        &mut self,
        target: &Expr,
        index: Value,
        value: Value,
    ) -> Result<(), EngineError> {
        if let ExprKind::Variable(name) = &target.kind
            && self.assign_array_element(name, &index, &value)?
        {
            return Ok(());
        }
        match self.eval_expression(target)? {
            Value::ArrayList(list) | Value::ObjectList(list) => {
                array_list::set_index(&list, &index, value)?
            }
            Value::Collection(c) => metadata::assign_index(&c, &index, value)?,
            _ => self.assign_property(
                target,
                &index.to_string(),
                value,
                "index assignment on a value that is not an object",
            )?,
        }
        Ok(())
    }

    /// Replace an element of the array in variable `name`. False when the
    /// variable does not hold an array.
    fn assign_array_element(
        &mut self,
        name: &str,
        index: &Value,
        value: &Value,
    ) -> Result<bool, EngineError> {
        let Some(slot) = self.variables.plain_mut(name, strip_scope(name)) else {
            return Ok(false);
        };
        let (items, strings) = match slot {
            Value::Array(items) => (items, false),
            Value::StringArray(items) => (items, true),
            _ => return Ok(false),
        };
        if index.sequence().is_some() {
            return Err(refuse("assigning an array slice"));
        }
        let at = array_list::position(convert_int32(index)?, items.len()).ok_or_else(|| {
            RuntimeError::Script {
                id: "System.IndexOutOfRangeException",
                category: "OperationStopped: (:) [], IndexOutOfRangeException".into(),
                exception_type: "System.IndexOutOfRangeException",
                message: "Index was outside the bounds of the array.".into(),
            }
        })?;
        let value = if !strings {
            // A String[] is not always marked as one, and would convert this.
            if !matches!(value, Value::String(_))
                && items.iter().all(|item| matches!(item, Value::String(_)))
            {
                return Err(refuse("storing a non-string among strings"));
            }
            value.clone()
        } else if value.sequence().is_some() {
            return Err(refuse("storing a collection in a string array"));
        } else {
            Value::String(value.to_string().into())
        };
        let items =
            Rc::get_mut(items).ok_or_else(|| refuse("assigning an element of a shared array"))?;
        items[at] = value;
        Ok(true)
    }
}
