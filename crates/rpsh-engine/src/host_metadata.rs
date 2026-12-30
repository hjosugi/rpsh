//! Read-only ConsoleHost defaults and engine feature discovery.
use super::{
    Engine, EngineError, PreparedArguments, cmdlet_params::Param, convert_path::mandatory_strings,
    wildcards,
};
use rpsh_runtime::{RuntimeError, Value, wildcard};

fn colors(base: u8) -> Value {
    let mut fields = Vec::new();
    for (prefix, offset) in [("", 0), ("Bright", 60)] {
        for (i, name) in [
            "Black", "Red", "Green", "Yellow", "Blue", "Magenta", "Cyan", "White",
        ]
        .iter()
        .enumerate()
        {
            fields.push((
                format!("{prefix}{name}"),
                Value::String(format!("\x1b[{}m", base + offset + i as u8).into()),
            ));
        }
    }
    Value::object(fields)
}

pub(super) fn style() -> Value {
    let mut fields = vec![
        ("OutputRendering".into(), Value::String("PlainText".into())),
        ("AutoSizeDefaultFormatting".into(), Value::Bool(false)),
        ("Reset".into(), Value::String("\x1b[0m".into())),
    ];
    for (name, on, off) in [
        ("Blink", 5, 25),
        ("Bold", 1, 22),
        ("Dim", 2, 22),
        ("Hidden", 8, 28),
        ("Reverse", 7, 27),
        ("Italic", 3, 23),
        ("Underline", 4, 24),
        ("Strikethrough", 9, 29),
    ] {
        fields.push((name.into(), Value::String(format!("\x1b[{on}m").into())));
        fields.push((
            format!("{name}Off"),
            Value::String(format!("\x1b[{off}m").into()),
        ));
    }
    fields.push(("Foreground".into(), colors(30)));
    fields.push(("Background".into(), colors(40)));
    fields.push((
        "Progress".into(),
        Value::object(vec![
            ("Style".into(), Value::String("\x1b[33;1m".into())),
            ("MaxWidth".into(), Value::Int32(120)),
            ("View".into(), Value::String("Minimal".into())),
            ("UseOSCIndicator".into(), Value::Bool(false)),
        ]),
    ));
    Value::object(fields)
}

// The built-in features in the pinned engine. User configuration and
// features contributed by third-party modules are separate work.
const FEATURES: &[(&str, &str)] = &[
    (
        "PSLoadAssemblyFromNativeCode",
        "Expose an API to allow assembly loading from native code",
    ),
    (
        "PSProfileDSCResource",
        "DSC v3 resources for managing PowerShell profile.",
    ),
    (
        "PSSerializeJSONLongEnumAsNumber",
        "Serialize enums based on long or ulong as an numeric value rather than the string representation when using ConvertTo-Json.",
    ),
];

impl Engine {
    pub(super) fn experimental_features(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, &[Param::value("Name", Some(0))])?;
        let names = match (bound.value("Name"), pipeline) {
            (Some(value), None) => mandatory_strings(
                (
                    "Get-ExperimentalFeature",
                    "Microsoft.PowerShell.Commands.GetExperimentalFeatureCommand",
                ),
                "Name",
                value,
            )?,
            (None, Some([])) => return Ok(Vec::new()),
            (None, Some(items)) => items.to_vec(),
            (None, None) => Vec::new(),
            _ => {
                return Err(RuntimeError::NotImplemented {
                    feature: "Get-ExperimentalFeature with pipeline and -Name",
                }
                .into());
            }
        };
        let patterns = names
            .iter()
            .map(|v| wildcard::Matcher::new(&v.to_string().into(), 2))
            .collect::<Result<Vec<_>, _>>()?;
        let mut result = Vec::new();
        for &(name, description) in FEATURES {
            if patterns.is_empty() || wildcards::matches_any(&patterns, name)? {
                result.push(Value::object(vec![
                    (
                        "__TypeName".into(),
                        Value::String("System.Management.Automation.ExperimentalFeature".into()),
                    ),
                    ("Name".into(), Value::String(name.into())),
                    ("Description".into(), Value::String(description.into())),
                    ("Source".into(), Value::String("PSEngine".into())),
                    ("Enabled".into(), Value::Bool(false)),
                ]));
            }
        }
        Ok(result)
    }
}
