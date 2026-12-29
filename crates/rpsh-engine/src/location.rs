//! The current location: what `Get-Location` returns and `$PWD` holds, and how
//! `Set-Location`, `Push-Location` and `Pop-Location` move it.
//!
//! PowerShell keeps the path as it was typed, so a location reached through a
//! symbolic link keeps the link's name. The process directory is set as well.

use super::errors::{ScriptException, error_record};
use super::{Engine, EngineError, fs_paths};
use rpsh_runtime::{RuntimeError, Value, wildcard};
use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    /// The process directory and the path that led to it.
    static LOGICAL: RefCell<Option<(PathBuf, String)>> = const { RefCell::new(None) };
}

/// The current location as PowerShell spells it.
pub(super) fn path() -> String {
    let Ok(physical) = std::env::current_dir() else {
        return String::new();
    };
    LOGICAL.with_borrow(|logical| match logical {
        Some((directory, path)) if *directory == physical => path.clone(),
        _ => physical.display().to_string(),
    })
}

/// Takes the location the process was started in from `PWD`, the way a unix
/// shell passes its location on. The variable only counts when it names the
/// directory the kernel reports.
pub fn adopt_environment() {
    if LOGICAL.with_borrow(Option::is_some) {
        return;
    }
    let (Ok(physical), Some(spelled)) = (
        std::env::current_dir(),
        std::env::var("PWD")
            .ok()
            .filter(|path| path.starts_with('/')),
    ) else {
        return;
    };
    if std::fs::canonicalize(&spelled).is_ok_and(|real| real == physical) {
        LOGICAL.set(Some((physical, spelled)));
    }
}

/// Upstream's `PathInfo` for the FileSystem provider. Its default view shows
/// the path alone.
pub(super) fn current() -> Value {
    let path = path();
    let text = |text: &str| Value::String(text.into());
    Value::object(vec![
        ("Drive".to_owned(), text("/")),
        (
            "Provider".to_owned(),
            text("Microsoft.PowerShell.Core\\FileSystem"),
        ),
        ("ProviderPath".to_owned(), text(&path)),
        ("Path".to_owned(), text(&path)),
        (
            "__TypeName".to_owned(),
            text("System.Management.Automation.PathInfo"),
        ),
        ("__Format".to_owned(), text("Table")),
        (
            "__TableProperty".to_owned(),
            Value::array(vec![text("Path")]),
        ),
    ])
}

/// The locations `Set-Location -` and `+` go through.
#[derive(Debug)]
pub(super) struct History {
    back: Vec<String>,
    forward: Vec<String>,
}

const HISTORY: usize = 20;

impl Default for History {
    /// A new session has already moved once, from the root.
    fn default() -> Self {
        Self {
            back: vec!["/".to_owned()],
            forward: Vec::new(),
        }
    }
}

enum Found {
    Directory(String),
    Missing(String),
    Several,
}

fn home() -> Result<String, EngineError> {
    std::env::var("HOME")
        .ok()
        .filter(|home| home.starts_with('/'))
        .ok_or_else(|| refused("a home directory that is not set"))
}

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// The directory `given` names from the current location.
fn find(given: &str, literal: bool) -> Result<Found, EngineError> {
    let path = given.replace('\\', "/");
    // `env:`, `variable:`, a registry drive or `FileSystem::`.
    if path
        .split('/')
        .next()
        .is_some_and(|head| head.contains(':'))
    {
        return Err(refused("a location outside the file system path syntax"));
    }
    // No path at all means home, as `~` does.
    let path = if path.is_empty() || path == "~" {
        home()?
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{}/{rest}", home()?)
    } else {
        path
    };
    let full = if path.starts_with('/') {
        path
    } else {
        format!("{}/{path}", self::path().trim_end_matches('/'))
    };
    let full = fs_paths::full_path(&full);
    if !literal && fs_paths::has_wildcard(&full) {
        return matching(&full, given);
    }
    Ok(match std::fs::metadata(&full) {
        Ok(found) if found.is_dir() => Found::Directory(full),
        Ok(_) => Found::Missing(given.to_owned()),
        Err(_) => Found::Missing(full),
    })
}

/// The one directory a wildcard path names. Hidden directories never match.
fn matching(full: &str, given: &str) -> Result<Found, EngineError> {
    let mut directories = vec![String::new()];
    for segment in full.split('/').filter(|segment| !segment.is_empty()) {
        let mut next = Vec::new();
        if fs_paths::has_wildcard(segment) {
            let matcher = wildcard::Matcher::new(&segment.into(), 2)
                .map_err(|_| refused("this wildcard pattern"))?;
            for directory in &directories {
                let Ok(entries) = std::fs::read_dir(format!("{directory}/")) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if !name.starts_with('.')
                        && entry.path().is_dir()
                        && matcher.is_match(Some(&name.as_str().into()))?
                    {
                        next.push(format!("{directory}/{name}"));
                    }
                }
            }
        } else {
            if segment.contains('`') {
                return Err(refused("this escaped path"));
            }
            next = directories
                .iter()
                .map(|directory| format!("{directory}/{segment}"))
                .filter(|path| std::path::Path::new(path).is_dir())
                .collect();
        }
        directories = next;
    }
    Ok(match directories.as_slice() {
        [] => Found::Missing(given.to_owned()),
        [one] => Found::Directory(if one.is_empty() {
            "/".to_owned()
        } else {
            one.clone()
        }),
        _ => Found::Several,
    })
}

fn change(directory: &str) -> Result<(), EngineError> {
    let trimmed = directory.trim_end_matches('/');
    let logical = if trimmed.is_empty() { "/" } else { trimmed };
    std::env::set_current_dir(logical).map_err(|_| refused("a location that cannot be entered"))?;
    if let Ok(physical) = std::env::current_dir() {
        LOGICAL.set(Some((physical, logical.to_owned())));
    }
    Ok(())
}

/// Moves to the directory a new session is to start in.
pub fn start_in(directory: &str) -> Result<(), String> {
    super::dotnet_io::remember_start();
    match find(directory, true) {
        Ok(Found::Directory(directory)) => change(&directory).map_err(|error| error.to_string()),
        Ok(Found::Missing(path)) => Err(format!(
            "Set-Location: Cannot find path '{path}' because it does not exist."
        )),
        Ok(Found::Several) => Err("Set-Location: the path names several directories.".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

impl Engine {
    /// Moves as `command` asks, reporting a path that names no one directory.
    /// Returns whether it moved.
    pub(super) fn move_location(
        &mut self,
        command: &str,
        path: &str,
        literal: bool,
    ) -> Result<bool, EngineError> {
        let previous = self::path();
        if path == "-" || path == "+" {
            return self.move_in_history(command, path == "-", previous);
        }
        match find(path, literal)? {
            Found::Directory(directory) => {
                change(&directory)?;
                let history = &mut self.location_history;
                history.back.push(previous);
                if history.back.len() > HISTORY {
                    history.back.remove(0);
                }
                history.forward.clear();
                return Ok(true);
            }
            Found::Missing(shown) => self.report_path_not_found(command, &shown)?,
            Found::Several => {
                let message = format!(
                    "Cannot set the location because path '{path}' resolved to multiple \
                     containers. You can only set the location to a single container at a time."
                );
                let class = command.replace('-', "");
                let record = error_record(
                    &format!("Argument,Microsoft.PowerShell.Commands.{class}Command"),
                    &format!("InvalidArgument: (:) [{command}], PSArgumentException"),
                    "System.Management.Automation.PSArgumentException",
                    &message,
                    &message,
                );
                self.report_record(record)?;
            }
        }
        Ok(false)
    }

    fn move_in_history(
        &mut self,
        command: &str,
        back: bool,
        previous: String,
    ) -> Result<bool, EngineError> {
        let history = &mut self.location_history;
        let (from, to) = if back {
            (&mut history.back, &mut history.forward)
        } else {
            (&mut history.forward, &mut history.back)
        };
        let Some(target) = from.pop() else {
            let direction = if back { "backwards" } else { "forwards" };
            let message = format!("There is no location history left to navigate {direction}.");
            let class = command.replace('-', "");
            return Err(EngineError::Script(ScriptException::new(error_record(
                &format!(
                    "System.InvalidOperationException,Microsoft.PowerShell.Commands.{class}Command"
                ),
                &format!("NotSpecified: (:) [{command}], InvalidOperationException"),
                "System.InvalidOperationException",
                &message,
                &message,
            ))));
        };
        to.push(previous);
        if std::path::Path::new(&target).is_dir() {
            change(&target)?;
            return Ok(true);
        }
        self.report_path_not_found(command, &target)?;
        Ok(false)
    }
}
