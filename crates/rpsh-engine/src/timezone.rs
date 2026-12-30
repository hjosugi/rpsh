//! Get-TimeZone. The reference catalog includes the ICU display names and
//! historical DST flag that cannot be recovered from a TZif footer alone.
//! Refresh with scripts/gen-timezones.ps1 when the reference changes.
use std::{fs, path::Path};

use rpsh_commands::signature::GET_TIME_ZONE as COMMAND;
use rpsh_runtime::{Value, ops, wildcard};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, cmdlet,
    convert_path::mandatory_strings, environment, errors, flatten_value, globalization, member,
    timespan_value,
};

const EN: &str = include_str!("../assets/en-US/timezones.tsv");
const JA: &str = include_str!("../assets/ja-JP/timezones.tsv");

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

fn zones(data: &'static str) -> impl Iterator<Item = Zone> {
    data.lines().map(|row| {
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

// A copied system zone has no ID in its TZif data. Match complete files
// against the installed database, keeping a canonical ID when aliases exist.
fn zone_file_id(path: &Path) -> Option<String> {
    let resolved = fs::canonicalize(path).ok()?;
    if let Some((_, id)) = resolved.to_string_lossy().split_once("/zoneinfo/") {
        return Some(id.to_owned());
    }
    let metadata = fs::metadata(&resolved).ok()?;
    if !metadata.is_file() || !(44..=1_048_576).contains(&metadata.len()) {
        return None;
    }
    let bytes = fs::read(resolved).ok()?;
    if !bytes.starts_with(b"TZif") {
        return None;
    }
    let root = Path::new("/usr/share/zoneinfo");
    zones(EN).filter(|z| z.iana).find_map(|zone| {
        let candidate = root.join(zone.id);
        (fs::metadata(&candidate).ok()?.len() == metadata.len()
            && fs::read(candidate).ok()? == bytes)
            .then(|| zone.id.to_owned())
    })
}

fn local_id(tz: Option<Value>) -> String {
    if let Some(tz) = tz {
        let tz = tz.to_string();
        let name = tz.strip_prefix(':').unwrap_or(&tz);
        if Path::new(name).is_absolute() {
            return zone_file_id(Path::new(name)).unwrap_or_default();
        }
        return name.to_owned();
    }
    zone_file_id(Path::new("/etc/localtime")).unwrap_or_else(|| {
        fs::read_to_string("/etc/timezone")
            .unwrap_or_default()
            .trim()
            .to_owned()
    })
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
        &format!("TimeZoneNotFound,{}", COMMAND.implementation),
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
        let call = cmdlet::bind(&COMMAND, arguments)?;
        let get = |key| call.bound.get(key);
        let id = get("Id");
        let name = get("Name");
        let list = get("ListAvailable");
        let count = [id, name, list].into_iter().flatten().count();
        if count > 1 {
            return Err(cmdlet::binding_error(
                &COMMAND,
                "AmbiguousParameterSet",
                &[],
            ));
        }
        let data = match globalization::current_name().as_str() {
            "ja-JP" | "ja" => JA,
            _ => EN,
        };
        if let Some(input) = pipeline {
            let mut output = Vec::new();
            for item in input {
                if count > 0 {
                    let error =
                        cmdlet::binding_record(&COMMAND, "InputObjectNotBound", &[], item.clone());
                    self.cmdlet_result::<()>(
                        Err(EngineError::Script(ScriptException::new(error))),
                        &call.common,
                    )?;
                    continue;
                }
                // Id binds by property before the fallback conversion to a name.
                let property = member(item, "Id")?;
                let (key, values) = if property.is_null_like() {
                    ("Name", flatten_value(item.clone()))
                } else {
                    ("Id", flatten_value(property))
                };
                output.extend(self.lookup_zones(data, key, values, &call.common)?);
            }
            return Ok(output);
        }
        if list.is_some_and(ops::is_true) {
            return Ok(zones(data)
                .filter(|z| z.listed)
                .map(|z| z.value())
                .collect());
        }
        if let Some(value) = id {
            let values = mandatory_strings((COMMAND.name, COMMAND.implementation), "Id", value)?;
            return self.lookup_zones(data, "Id", values, &call.common);
        }
        if let Some(value) = name.filter(|v| !v.is_null_like()) {
            return self.lookup_zones(data, "Name", flatten_value(value.clone()), &call.common);
        }
        let local = local_id(environment::get(&self.variables, "TZ"));
        let zone = zones(data)
            .find(|z| z.iana && z.id == local)
            .or_else(|| zones(data).find(|z| z.id == "UTC"))
            .expect("catalog contains UTC");
        Ok(vec![zone.value()])
    }

    fn lookup_zones(
        &mut self,
        data: &'static str,
        key: &str,
        items: Vec<Value>,
        common: &[(String, Value)],
    ) -> Result<Vec<Value>, EngineError> {
        let mut output = Vec::new();
        for item in items {
            let text = item.to_string();
            let before = output.len();
            if key == "Id" {
                if let Some(zone) = zones(data)
                    .find(|z| z.id == text || (z.id == "UTC" && text.eq_ignore_ascii_case("UTC")))
                {
                    output.push(zone.value());
                }
            } else {
                let pattern = wildcard::Matcher::new(&text.as_str().into(), 2)?;
                for zone in zones(data).filter(|z| z.listed) {
                    if pattern.is_match(Some(&zone.standard.into()))?
                        || pattern.is_match(Some(&zone.daylight.into()))?
                    {
                        output.push(zone.value());
                    }
                }
            }
            if output.len() == before {
                self.cmdlet_result::<()>(Err(missing(key, &text)), common)?;
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_localtime_follows_the_system_link() {
        if let Ok(path) = fs::canonicalize("/etc/localtime")
            && let Some((_, id)) = path.to_string_lossy().split_once("/zoneinfo/")
        {
            for name in ["/etc/localtime", ":/etc/localtime"] {
                assert_eq!(local_id(Some(Value::String(name.into()))), id);
            }
        }
    }

    #[test]
    fn catalog_has_unique_ids_and_whole_minute_offsets() {
        for data in [EN, JA] {
            let mut ids = std::collections::HashSet::new();
            for zone in zones(data) {
                assert!(ids.insert(zone.id), "{}", zone.id);
                assert_eq!(zone.ticks % super::super::TICKS_PER_MINUTE, 0);
            }
            assert!(ids.contains("UTC"));
        }
    }
}
