//! Text and byte content for filesystem, variable and environment paths.
use super::{
    Engine, EngineError, RuntimeError, Value, automatic_variable, convert_int32, encoding,
    environment, expand_glob, expand_home, ops, strip_scope,
};
impl Engine {
    /// Reads each file in turn: the counts and `-Raw` apply to one at a time.
    pub(super) fn read_plain_content(
        &mut self,
        paths: &[String],
        named: &[(String, Value)],
    ) -> Result<Vec<Value>, EngineError> {
        let refused = |feature: &'static str| -> EngineError {
            RuntimeError::NotImplemented { feature }.into()
        };
        if paths.iter().any(|path| {
            path.split_once(':').is_some_and(|(provider, name)| {
                !name.is_empty() && matches!(provider.to_ascii_lowercase().as_str(), "alias")
            })
        }) {
            return Err(refused("Get-Content for this provider"));
        }
        let patterns = |wanted: &str| -> Vec<String> {
            named
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .flat_map(|(_, value)| super::flatten_value(value.clone()))
                .map(|value| value.to_string())
                .collect()
        };
        let (include, exclude) = (patterns("include"), patterns("exclude"));
        let bytes_wanted = named
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("asbytestream") && ops::is_true(value));
        let mut outputs = Vec::new();
        for path in paths {
            if let Some((provider, name)) = path.split_once(':') {
                let name = name.trim_start_matches("\\");
                let environment = provider.eq_ignore_ascii_case("env");
                if !name.is_empty() && (environment || provider.eq_ignore_ascii_case("variable")) {
                    let value = if environment {
                        environment::get(&self.variables, name)
                    } else {
                        let key = strip_scope(name);
                        self.variables.get(key).or_else(|| automatic_variable(key))
                    };
                    let Some(value) = value else {
                        return Err(refused("Get-Content of a missing variable"));
                    };
                    outputs.extend(content_items(&value.to_string(), named)?);
                    continue;
                }
            }
            let path = expand_home(path);
            let wildcard = path.contains(['*', '?']);
            if !wildcard && !(include.is_empty() && exclude.is_empty()) {
                return Err(refused("Get-Content -Include without a wildcard path"));
            }
            let files = if wildcard {
                expand_glob(&path)
            } else {
                vec![path]
            };
            for file in files {
                let target = std::path::Path::new(&file);
                let name = target
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                let matches = |pattern: &String| ops::wildcard_match(&name, pattern, false);
                if (!include.is_empty() && !include.iter().any(matches))
                    || exclude.iter().any(matches)
                {
                    continue;
                }
                if !target.exists() {
                    self.report_missing_path("Get-Content", &file)?;
                    continue;
                }
                let Ok(bytes) = std::fs::read(&file) else {
                    return Err(refused("Get-Content of a directory or unreadable file"));
                };
                if bytes_wanted {
                    outputs.extend(bytes.into_iter().map(Value::Byte));
                } else {
                    outputs.extend(content_items(&encoding::decode_with_bom(&bytes), named)?);
                }
            }
        }
        Ok(outputs)
    }
    pub(super) fn write_plain_content(
        &mut self,
        paths: &[String],
        values: &[Value],
        named: &[(String, Value)],
    ) -> Result<(), EngineError> {
        let no_newline = named
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("nonewline") && ops::is_true(value));
        let mut text = String::new();
        let provider_paths = paths.iter().all(|path| {
            path.split_once(':').is_some_and(|(provider, name)| {
                !name.is_empty()
                    && (provider.eq_ignore_ascii_case("env")
                        || provider.eq_ignore_ascii_case("variable"))
            })
        });
        if provider_paths {
            let text = values
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            for path in paths {
                let Some((provider, name)) = path.split_once(':') else {
                    continue;
                };
                let name = name.trim_start_matches("\\");
                let value = Value::String(text.as_str().into());
                if provider.eq_ignore_ascii_case("env") {
                    environment::set(&mut self.variables, name, &value);
                } else {
                    self.variables.insert(strip_scope(name).to_owned(), value);
                }
            }
            return Ok(());
        }
        if named
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("asbytestream") && ops::is_true(value))
        {
            let bytes: Vec<u8> = values
                .iter()
                .map(|value| convert_int32(value).map(|value| value as u8))
                .collect::<Result<_, _>>()?;
            for path in paths {
                std::fs::write(path, &bytes).map_err(|_| RuntimeError::NotImplemented {
                    feature: "Set-Content of an unwritable file",
                })?;
            }
            return Ok(());
        }
        for item in values {
            text.push_str(&item.to_string());
            if !no_newline {
                text.push('\n');
            }
        }
        for path in paths {
            let files = if path.contains(['*', '?']) {
                let force = named
                    .iter()
                    .any(|(name, value)| name.eq_ignore_ascii_case("force") && ops::is_true(value));
                super::file_guard::matches(path, force)
            } else {
                vec![path.to_owned()]
            };
            for path in files {
                std::fs::write(&path, &text).map_err(|_| RuntimeError::NotImplemented {
                    feature: "Set-Content of an unwritable file",
                })?;
            }
        }
        Ok(())
    }
}

/// What `Get-Content` writes for the text of one item.
fn content_items(text: &str, named: &[(String, Value)]) -> Result<Vec<Value>, EngineError> {
    let value = |wanted: &[&str]| {
        named
            .iter()
            .find(|(name, _)| wanted.iter().any(|known| name.eq_ignore_ascii_case(known)))
            .map(|(_, value)| value)
    };
    let count = |wanted: &[&str]| -> Result<Option<usize>, EngineError> {
        value(wanted)
            .map(|value| Ok(convert_int32(value)?.max(0) as usize))
            .transpose()
    };
    let total = count(&["totalcount", "first", "head"])?;
    let tail = count(&["tail", "last"])?;
    let read = count(&["readcount"])?;
    let raw = value(&["raw"]).is_some_and(ops::is_true);
    let delimiter = value(&["delimiter"]).map(ToString::to_string);
    if (total.is_some() && tail.is_some())
        || ((raw || delimiter.is_some()) && (total.is_some() || tail.is_some() || read.is_some()))
    {
        return Err(RuntimeError::NotImplemented {
            feature: "Get-Content with these parameters together",
        }
        .into());
    }
    let string = |part: &str| Value::String(part.into());
    if raw {
        return Ok(vec![string(text)]);
    }
    if let Some(delimiter) = delimiter {
        let mut parts: Vec<Value> = text.split(&delimiter).map(string).collect();
        if text.ends_with(&delimiter) {
            parts.pop();
        }
        return Ok(parts);
    }
    let mut lines: Vec<Value> = text
        .split('\n')
        .map(|line| string(line.trim_end_matches('\r')))
        .collect();
    if text.is_empty() || text.ends_with('\n') {
        lines.pop();
    }
    if let Some(total) = total {
        lines.truncate(total);
    }
    if let Some(tail) = tail {
        lines = lines.split_off(lines.len().saturating_sub(tail));
    }
    // `-ReadCount` sends arrays of that many lines, and 0 sends one.
    Ok(match read {
        None | Some(1) => lines,
        Some(0) if lines.is_empty() => lines,
        Some(0) => vec![Value::array(lines)],
        Some(size) => lines
            .chunks(size)
            .map(|chunk| Value::array(chunk.to_vec()))
            .collect(),
    })
}
