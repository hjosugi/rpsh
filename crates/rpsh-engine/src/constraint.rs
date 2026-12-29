//! The type a variable declared with `[type]$name` keeps.

use super::cast_to;
use rpsh_runtime::{RuntimeError, Value};

/// The types whose conversions match what a constrained variable does.
const TYPES: &[&str] = &[
    "array",
    "bool",
    "boolean",
    "byte",
    "byte[]",
    "char",
    "double",
    "hashtable",
    "int",
    "int32",
    "int64",
    "long",
    "object",
    "object[]",
    "pscustomobject",
    "string",
    "string[]",
    "switch",
];

/// `type_name` as it is listed above, without the `System.` it may carry.
fn listed(type_name: &str) -> Option<&'static str> {
    let lower = type_name.to_ascii_lowercase();
    let name = lower.strip_prefix("system.").unwrap_or(&lower);
    let name = name
        .strip_prefix("management.automation.")
        .unwrap_or(name)
        .strip_prefix("collections.")
        .unwrap_or(name);
    TYPES.iter().find(|known| **known == name).copied()
}

pub(super) fn supported(type_name: &str) -> bool {
    listed(type_name).is_some()
}

/// The value a variable constrained to `type_name` holds after `value` is
/// assigned to it.
pub(super) fn convert(type_name: &str, value: Value) -> Result<Value, RuntimeError> {
    let Some(name) = listed(type_name) else {
        return Err(RuntimeError::NotImplemented {
            feature: "a variable constrained to this type",
        });
    };
    let converted = match name {
        "object" => Ok(value),
        "array" | "object[]" | "string[]" | "byte[]" if value.is_null_like() => Ok(value),
        "array" => Ok(match value {
            Value::Array(_) | Value::StringArray(_) => value,
            other => cast_to("object[]", other)?,
        }),
        // Unlike a cast, a variable takes no text for a Boolean.
        "bool" | "boolean" | "switch" => match value.base_value() {
            Value::Bool(_)
            | Value::Int32(_)
            | Value::Int64(_)
            | Value::Double(_)
            | Value::Null
            | Value::AutomationNull => cast_to("bool", value),
            Value::String(_) => Err(RuntimeError::Script {
                id: "RuntimeException",
                category: String::new(),
                exception_type: "",
                message: "Cannot convert value \"System.String\" to type \"System.Boolean\". Boolean parameters accept only Boolean values and numbers, such as $True, $False, 1 or 0.".to_owned(),
            }),
            _ => Err(RuntimeError::NotImplemented {
                feature: "this value for a Boolean variable",
            }),
        },
        "string" if value.is_null_like() => Ok(Value::String("".into())),
        name => cast_to(name, value),
    };
    converted.map_err(|error| match error {
        RuntimeError::Script { message, .. } => RuntimeError::Script {
            id: "RuntimeException",
            category: "MetadataError: (:) [], ArgumentTransformationMetadataException".to_owned(),
            exception_type: "System.Management.Automation.ArgumentTransformationMetadataException",
            message,
        },
        other => other,
    })
}
