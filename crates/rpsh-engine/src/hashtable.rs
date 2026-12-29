//! The hashtable and ordered dictionary methods that change or copy the
//! object. A change is seen by every variable that holds it.

use super::{hidden_type, is_hidden, method_error};
use rpsh_runtime::{Object, RuntimeError, Value};

const HASHTABLE: &str = "System.Collections.Hashtable";
const ORDERED: &str = "System.Collections.Specialized.OrderedDictionary";
const BOUND_PARAMETERS: &str = "System.Management.Automation.PSBoundParametersDictionary";

/// `None` when the object is no dictionary or the method is not one of these.
pub(super) fn method(
    object: &Object,
    name: &str,
    arguments: &[Value],
) -> Option<Result<Value, RuntimeError>> {
    let kind = hidden_type(&Value::Object(object.clone()))?;
    let dictionary = kind == HASHTABLE || kind == ORDERED;
    let lower = name.to_ascii_lowercase();
    match (lower.as_str(), arguments) {
        ("clone", []) if kind == HASHTABLE => Some(Ok(Value::object(
            object.entries().as_ref().clone(),
        ))),
        ("clear", []) if dictionary => {
            object.update(|entries| entries.retain(|(key, _)| is_hidden(key)));
            Some(Ok(Value::AutomationNull))
        }
        ("remove", [key]) if dictionary || kind == BOUND_PARAMETERS => {
            Some(string_key(object, key).map(|key| {
                object.update(|entries| {
                    entries.retain(|(entry, _)| is_hidden(entry) || !same_key(entry, &key));
                });
                Value::AutomationNull
            }))
        }
        ("add", [key, value]) if dictionary => Some(string_key(object, key).and_then(|key| {
            let entries = object.entries();
            if let Some((existing, _)) = entries
                .iter()
                .find(|(entry, _)| !is_hidden(entry) && same_key(entry, &key))
            {
                let detail = format!(
                    "Item has already been added. Key in dictionary: '{existing}'  Key being added: '{key}'"
                );
                return Err(method_error::invocation("ArgumentException", "Add", 2, &detail));
            }
            drop(entries);
            object.update(|entries| entries.push((key, value.clone())));
            Ok(Value::AutomationNull)
        })),
        _ => None,
    }
}

/// Keys that are not strings are stored apart, and names that start with two
/// underscores are the engine's own.
fn string_key(object: &Object, key: &Value) -> Result<String, RuntimeError> {
    let numeric = object
        .entries()
        .iter()
        .any(|(entry, _)| entry == "__NumericKeys");
    match key {
        Value::String(text) if !numeric && !is_hidden(&text.to_string_lossy()) => {
            Ok(text.to_string_lossy())
        }
        _ => Err(RuntimeError::NotImplemented {
            feature: "this hashtable key",
        }),
    }
}

fn same_key(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}
