//! Get-TimeZone. The reference catalog includes the ICU display names and
//! historical DST flag that cannot be recovered from a TZif footer alone.
//! Refresh with scripts/gen-timezones.ps1 when the reference changes.
use std::fs;

use rpsh_runtime::{RuntimeError, Value, wildcard};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, cmdlet_params::Param,
    convert_path::mandatory_strings, environment, errors, timespan_value,
};

const COMMAND: (&str, &str) = (
    "Get-TimeZone",
    "Microsoft.PowerShell.Commands.GetTimeZoneCommand",
);
const PARAMETERS: &[Param] = &[
    Param::value("Id", None),
    Param::switch("ListAvailable"),
    Param::value("Name", Some(0)),
];

struct Zone {
    id: &'static str,
    ticks: i64,
    dst: bool,
    display: &'static str,
    standard: &'static str,
    daylight: &'static str,
    iana: bool,
    listed: bool,
}

fn zones() -> impl Iterator<Item = Zone> {
    include_str!("../assets/en-US/timezones.tsv")
        .lines()
        .map(|row| {
            let mut fields = row.split('\t');
            let mut field = || fields.next().expect("generated time zone field");
            Zone {
                id: field(),
                ticks: field().parse().expect("generated offset"),
                dst: field() == "1",
                display: field(),
                standard: field(),
                daylight: field(),
                iana: field() == "1",
                listed: field() == "1",
            }
        })
}

impl Zone {
    fn value(&self) -> Value {
        Value::object(vec![
            (
                "__TypeName".into(),
                Value::String("System.TimeZoneInfo".into()),
            ),
            ("__ToString".into(), Value::String(self.display.into())),
            ("Id".into(), Value::String(self.id.into())),
            ("HasIanaId".into(), Value::Bool(self.iana)),
            ("DisplayName".into(), Value::String(self.display.into())),
            ("StandardName".into(), Value::String(self.standard.into())),
            ("DaylightName".into(), Value::String(self.daylight.into())),
            ("BaseUtcOffset".into(), timespan_value(self.ticks)),
            ("SupportsDaylightSavingTime".into(), Value::Bool(self.dst)),
        ])
    }
}

fn local_id(tz: Option<Value>) -> String {
    if let Some(tz) = tz {
        let tz = tz.to_string();
        let name = tz.strip_prefix(':').unwrap_or(&tz);
        return name
            .strip_prefix("/usr/share/zoneinfo/")
            .unwrap_or(name)
            .to_owned();
    }
    if let Ok(path) = fs::read_link("/etc/localtime")
        && let Some((_, id)) = path.to_string_lossy().split_once("zoneinfo/")
    {
        return id.to_owned();
    }
    fs::read_to_string("/etc/timezone")
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn missing(key: &str, text: &str) -> EngineError {
    let kind = if key == "Id" { "ID" } else { "name" };
    let message = format!("The time zone {kind} '{text}' was not found on the local computer.");
    let exception = Value::object(vec![
        (
            "__TypeName".into(),
            Value::String("System.TimeZoneNotFoundException".into()),
        ),
        ("Message".into(), Value::String(message.as_str().into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("TimeZoneNotFound,{}", COMMAND.1),
        &format!("InvalidArgument: ({key}:String) [Get-TimeZone], TimeZoneNotFoundException"),
        exception,
        &message,
        Value::String(key.into()),
    )))
}

impl Engine {
    pub(super) fn get_timezone(
        &mut self,
        arguments: &PreparedArguments<'_>,
        pipeline: Option<&[Value]>,
    ) -> Result<Vec<Value>, EngineError> {
        let bound = self.bind_cmdlet(arguments, PARAMETERS)?;
        let id = bound.value("Id");
        let name = bound.value("Name");
        let list = bound.switch("ListAvailable");
        if [id.is_some(), name.is_some(), list, pipeline.is_some()]
            .into_iter()
            .filter(|v| *v)
            .count()
            > 1
        {
            return Err(RuntimeError::NotImplemented {
                feature: "conflicting Get-TimeZone parameters",
            }
            .into());
        }
        if list {
            return Ok(zones().filter(|z| z.listed).map(|z| z.value()).collect());
        }
        let key = if id.is_some() { "Id" } else { "Name" };
        let items = if let Some(value) = id.or(name) {
            mandatory_strings(COMMAND, key, value)?
        } else if let Some(input) = pipeline {
            input.to_vec()
        } else {
            let local = local_id(environment::get(&self.variables, "TZ"));
            let zone = zones()
                .find(|z| z.iana && z.id == local)
                .or_else(|| zones().find(|z| z.id == "UTC"))
                .expect("catalog contains UTC");
            return Ok(vec![zone.value()]);
        };
        let mut output = Vec::new();
        for item in items {
            let text = item.to_string();
            let before = output.len();
            if id.is_some() {
                if let Some(zone) = zones()
                    .find(|z| z.id == text || (z.id == "UTC" && text.eq_ignore_ascii_case("UTC")))
                {
                    output.push(zone.value());
                }
            } else {
                let pattern = wildcard::Matcher::new(&text.as_str().into(), 2)?;
                for zone in zones().filter(|z| z.listed) {
                    if pattern.is_match(Some(&zone.standard.into()))?
                        || pattern.is_match(Some(&zone.daylight.into()))?
                    {
                        output.push(zone.value());
                    }
                }
            }
            if output.len() == before {
                self.cmdlet_result::<()>(Err(missing(key, &text)), &bound.named)?;
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_unique_ids_and_whole_minute_offsets() {
        let mut ids = std::collections::HashSet::new();
        for zone in zones() {
            assert!(ids.insert(zone.id), "{}", zone.id);
            assert_eq!(zone.ticks % super::super::TICKS_PER_MINUTE, 0);
        }
        assert!(ids.contains("UTC"));
    }
}
