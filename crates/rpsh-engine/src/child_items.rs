//! `Get-ChildItem` over the file system.
//!
//! The order is the FileSystem provider's: a directory lists its
//! subdirectories and then its files by name, and `-Recurse` goes into the
//! subdirectories in the order the file system gives them. With `-Include` or
//! `-Exclude` it goes into each one as soon as it is listed, by name.

use super::command_arguments::PreparedArguments;
use super::errors::error_record;
use super::{
    Engine, EngineError, convert_int32, expand_home, flatten_value, fs_item, fs_paths, location,
};
use rpsh_runtime::{PsString, RuntimeError, Value, ops, wildcard};
use std::path::Path;

fn refused(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

/// What `-Attributes` can ask of an item.
#[derive(Clone, Copy, Default)]
struct Attributes {
    directory: bool,
    hidden: bool,
    readonly: bool,
    link: bool,
}

/// `-Attributes`: alternatives (`,`) of conjunctions (`+`) of names that may
/// be negated (`!`).
struct Expression(Vec<Vec<(bool, String)>>);

const ATTRIBUTES: &[&str] = &[
    "readonly",
    "hidden",
    "system",
    "directory",
    "archive",
    "device",
    "normal",
    "temporary",
    "sparsefile",
    "reparsepoint",
    "compressed",
    "offline",
    "notcontentindexed",
    "encrypted",
    "integritystream",
    "noscrubdata",
];

impl Expression {
    fn parse(value: &Value) -> Result<Self, EngineError> {
        let text = flatten_value(value.clone())
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        text.split(',')
            .map(|alternative| {
                alternative
                    .split('+')
                    .map(|factor| {
                        let factor = factor.trim();
                        let (negated, name) = match factor.strip_prefix('!') {
                            Some(name) => (true, name.trim()),
                            None => (false, factor),
                        };
                        let name = name.to_ascii_lowercase();
                        ATTRIBUTES
                            .contains(&name.as_str())
                            .then_some((negated, name))
                            .ok_or_else(|| refused("this -Attributes expression"))
                    })
                    .collect()
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    fn mentions(&self, wanted: &str) -> bool {
        self.0.iter().flatten().any(|(_, name)| name == wanted)
    }

    fn matches(&self, item: Attributes) -> bool {
        self.0.iter().any(|all| {
            all.iter().all(|(negated, name)| {
                let set = match name.as_str() {
                    "directory" => item.directory,
                    "hidden" => item.hidden,
                    "readonly" => item.readonly,
                    "reparsepoint" => item.link,
                    "normal" => !(item.directory || item.hidden || item.readonly || item.link),
                    // A Unix file system sets none of the others.
                    _ => false,
                };
                set != *negated
            })
        })
    }
}

/// The effective user and group, which decide what is read only.
fn identity() -> Option<(u32, u32)> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let effective = |label: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(label))?
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    };
    Some((effective("Uid:")?, effective("Gid:")?))
}

#[cfg(unix)]
fn readonly(path: &Path) -> Result<bool, EngineError> {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(data) = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path)) else {
        return Ok(false);
    };
    let (user, group) = identity().ok_or_else(|| refused("the read-only attribute here"))?;
    let write = if data.uid() == user {
        0o200
    } else if data.gid() == group {
        0o020
    } else {
        0o002
    };
    Ok(data.mode() & write == 0)
}

#[cfg(not(unix))]
fn readonly(path: &Path) -> Result<bool, EngineError> {
    Ok(std::fs::metadata(path).is_ok_and(|data| data.permissions().readonly()))
}

/// One entry of a directory, or a path named on the command line.
#[derive(Clone)]
struct Child {
    /// The name from the listed directory, which `-Name` writes.
    relative: String,
    leaf: String,
    /// The path to open it by.
    path: String,
    directory: bool,
    link: bool,
}

impl Child {
    fn new(relative: String, path: String) -> Self {
        let leaf = relative
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(&relative)
            .to_owned();
        let link = std::fs::symlink_metadata(&path).is_ok_and(|data| data.is_symlink());
        let directory = std::fs::metadata(&path).is_ok_and(|data| data.is_dir());
        Self {
            relative,
            leaf,
            path,
            directory,
            link,
        }
    }

    fn hidden(&self) -> bool {
        self.leaf.starts_with('.')
    }
}

#[derive(Default)]
struct Wanted {
    force: bool,
    files: bool,
    directories: bool,
    hidden: bool,
    readonly: bool,
    system: bool,
    names: bool,
    depth: Option<usize>,
    filter: Option<String>,
    include: Vec<String>,
    exclude: Vec<String>,
    attributes: Option<Expression>,
}

impl Wanted {
    /// Whether `-Include` or `-Exclude` is given.
    fn selects(&self) -> bool {
        !self.include.is_empty() || !self.exclude.is_empty()
    }

    /// Whether a hidden item is looked at.
    fn visible(&self, child: &Child) -> bool {
        self.force
            || self.hidden
            || !child.hidden()
            || self
                .attributes
                .as_ref()
                .is_some_and(|expression| expression.mentions("hidden"))
    }

    fn matches(&self, child: &Child) -> Result<bool, EngineError> {
        let like = |pattern: &String| ops::wildcard_match(&child.leaf, pattern, false);
        if !self.visible(child)
            || (self.files && child.directory)
            || (self.directories && !child.directory)
            || (self.hidden && !child.hidden())
            || self.system
            || self.exclude.iter().any(like)
            || (!self.include.is_empty() && !self.include.iter().any(like))
            || !self.filter.as_ref().is_none_or(like)
        {
            return Ok(false);
        }
        if self.readonly && !readonly(Path::new(&child.path))? {
            return Ok(false);
        }
        let Some(expression) = &self.attributes else {
            return Ok(true);
        };
        let asks_readonly = expression.mentions("readonly") || expression.mentions("normal");
        Ok(expression.matches(Attributes {
            directory: child.directory,
            hidden: child.hidden(),
            readonly: asks_readonly && readonly(Path::new(&child.path))?,
            link: child.link,
        }))
    }
}

/// A directory's entries as the file system gives them.
fn entries(directory: &str, prefix: &str) -> Result<Vec<Child>, EngineError> {
    let unreadable = || refused("Get-ChildItem over an unreadable directory");
    let mut children = Vec::new();
    for entry in std::fs::read_dir(directory).map_err(|_| unreadable())? {
        let entry = entry.map_err(|_| unreadable())?;
        let Ok(name) = entry.file_name().into_string() else {
            return Err(refused("a file name that is not UTF-8"));
        };
        let path = if directory.ends_with('/') {
            format!("{directory}{name}")
        } else {
            format!("{directory}/{name}")
        };
        children.push(Child::new(format!("{prefix}{name}"), path));
    }
    Ok(children)
}

/// Directories first, then files, each in name order.
fn sort(children: &mut [Child]) -> Result<(), EngineError> {
    let mut failure = None;
    children.sort_by(|left, right| {
        right.directory.cmp(&left.directory).then_with(|| {
            fs_paths::compare_names(&left.leaf, &right.leaf).unwrap_or_else(|error| {
                failure = Some(error);
                std::cmp::Ordering::Equal
            })
        })
    });
    failure.map_or(Ok(()), |error| Err(error.into()))
}

struct Walk<'a> {
    wanted: &'a Wanted,
    /// The directories above the one being listed, when links are followed.
    above: Vec<std::path::PathBuf>,
    found: Vec<Child>,
}

impl Walk<'_> {
    fn keep(&mut self, child: &Child) -> Result<(), EngineError> {
        if self.wanted.matches(child)? {
            self.found.push(child.clone());
        }
        Ok(())
    }

    fn enters(&self, child: &Child, level: usize) -> bool {
        child.directory
            && self.wanted.visible(child)
            && self.wanted.depth.is_some_and(|depth| level < depth)
            // A listing of names, or one that includes or excludes, follows
            // links. A plain `-Recurse` does not.
            && (!child.link || self.wanted.names || self.wanted.selects())
    }

    fn list(&mut self, directory: &str, prefix: &str, level: usize) -> Result<(), EngineError> {
        let raw = entries(directory, prefix)?;
        let mut sorted = raw.clone();
        sort(&mut sorted)?;
        let at_once = !self.wanted.names && self.wanted.selects();
        if !at_once {
            for child in &sorted {
                self.keep(child)?;
            }
        }
        let next = if at_once || self.wanted.names {
            &sorted
        } else {
            &raw
        };
        for child in next {
            if at_once {
                self.keep(child)?;
            }
            if !self.enters(child, level) {
                continue;
            }
            if child.link {
                let target = std::fs::canonicalize(&child.path)
                    .map_err(|_| refused("Get-ChildItem through this link"))?;
                if self.above.iter().any(|above| above.starts_with(&target)) {
                    return Err(refused("Get-ChildItem over a link cycle"));
                }
            }
            self.above.push(
                std::fs::canonicalize(&child.path)
                    .unwrap_or_else(|_| Path::new(&child.path).to_path_buf()),
            );
            self.list(&child.path, &format!("{}/", child.relative), level + 1)?;
            self.above.pop();
        }
        Ok(())
    }
}

/// The items a wildcard path names, hidden ones only when they are asked for.
fn matching(path: &str, wanted: &Wanted) -> Result<Vec<Child>, EngineError> {
    let rooted = path.starts_with('/');
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let mut found = vec![String::new()];
    for (index, segment) in segments.iter().enumerate() {
        let join = |directory: &str, name: &str| match (directory.is_empty(), rooted) {
            (true, true) => format!("/{name}"),
            (true, false) => name.to_owned(),
            (false, _) => format!("{directory}/{name}"),
        };
        let mut next = Vec::new();
        if fs_paths::has_wildcard(segment) {
            let matcher = wildcard::Matcher::new(&PsString::from(*segment), 2)
                .map_err(|_| refused("this wildcard pattern"))?;
            for directory in &found {
                let open = match (directory.is_empty(), rooted) {
                    (true, true) => "/",
                    (true, false) => ".",
                    (false, _) => directory,
                };
                for child in entries(open, "")? {
                    if wanted.visible(&child)
                        && (index + 1 == segments.len() || child.directory)
                        && matcher.is_match(Some(&PsString::from(child.leaf.as_str())))?
                    {
                        next.push(join(directory, &child.leaf));
                    }
                }
            }
        } else {
            next = found
                .iter()
                .map(|directory| join(directory, segment))
                .filter(|path| Path::new(path).symlink_metadata().is_ok())
                .collect();
        }
        found = next;
    }
    let mut children: Vec<Child> = found
        .into_iter()
        .map(|path| Child::new(path.clone(), path))
        .collect();
    sort(&mut children)?;
    Ok(children)
}

fn item(child: &Child) -> Value {
    let text = |text: &str| Value::String(text.into());
    let length = std::fs::metadata(&child.path)
        .or_else(|_| std::fs::symlink_metadata(&child.path))
        .map_or(0, |data| data.len());
    let full = if child.path.starts_with('/') {
        fs_paths::full_path(&child.path)
    } else {
        fs_paths::full_path(&format!(
            "{}/{}",
            location::path().trim_end_matches('/'),
            child.path
        ))
    };
    let mut entries = vec![
        (
            "__TypeName".to_owned(),
            text(if child.directory {
                "System.IO.DirectoryInfo"
            } else {
                "System.IO.FileInfo"
            }),
        ),
        ("Name".to_owned(), text(&child.leaf)),
        ("FullName".to_owned(), text(&full)),
        ("PSIsContainer".to_owned(), Value::Bool(child.directory)),
        (
            "Mode".to_owned(),
            text(if child.directory { "d----" } else { "-----" }),
        ),
        ("Length".to_owned(), Value::Int64(length as i64)),
    ];
    if child.link {
        entries.push(("LinkType".to_owned(), text("SymbolicLink")));
        let target = std::fs::read_link(&child.path).map_or_else(
            |_| String::new(),
            |path| path.to_string_lossy().into_owned(),
        );
        entries.push(("Target".to_owned(), text(&target)));
    }
    if !child.directory {
        let (base, extension) = fs_item::split_name(&child.leaf);
        entries.push(("BaseName".to_owned(), text(base)));
        entries.push(("Extension".to_owned(), text(extension)));
    }
    Value::object(entries)
}

impl Engine {
    /// The error for an item that is there but hidden.
    pub(super) fn report_hidden_item(
        &mut self,
        command: &str,
        path: &str,
    ) -> Result<(), EngineError> {
        let full = fs_paths::full_path(path);
        let message = format!("Could not find item {full}.");
        let class = command.replace('-', "");
        self.report_record(error_record(
            &format!("ItemNotFound,Microsoft.PowerShell.Commands.{class}Command"),
            &format!("ObjectNotFound: ({full}:String) [{command}], IOException"),
            "System.IO.IOException",
            &message,
            &message,
        ))
    }

    pub(super) fn get_child_items(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let mut wanted = Wanted::default();
        let mut paths = Vec::new();
        let mut literal = false;
        let mut recurse = false;
        let strings = |value: &Value| -> Vec<String> {
            flatten_value(value.clone())
                .iter()
                .map(ToString::to_string)
                .collect()
        };
        for (name, value) in &named {
            let on = ops::is_true(value);
            match name.to_ascii_lowercase().as_str() {
                "path" => paths = strings(value),
                "literalpath" => {
                    paths = strings(value);
                    literal = true;
                }
                "recurse" => recurse = on,
                "file" => wanted.files = on,
                "directory" => wanted.directories = on,
                "hidden" => wanted.hidden = on,
                "readonly" => wanted.readonly = on,
                "system" => wanted.system = on,
                "force" => wanted.force = on,
                "name" => wanted.names = on,
                "depth" => wanted.depth = Some(convert_int32(value)?.max(0) as usize),
                "filter" => wanted.filter = Some(value.to_string()),
                "include" => wanted.include = strings(value),
                "exclude" => wanted.exclude = strings(value),
                "attributes" => wanted.attributes = Some(Expression::parse(value)?),
                // The gate has refused every other parameter of the cmdlet.
                _ => {}
            }
        }
        let mut rest = positional.iter();
        if paths.is_empty()
            && let Some(value) = rest.next()
        {
            paths = strings(value);
        }
        if wanted.filter.is_none()
            && let Some(value) = rest.next()
        {
            wanted.filter = Some(value.to_string());
        }
        if rest.next().is_some() {
            return Err(refused("this Get-ChildItem argument"));
        }
        if paths.is_empty() && !input.is_empty() {
            // A piped file system item is bound by its full path.
            literal = input.iter().all(|value| matches!(value, Value::Object(_)));
            paths = input.iter().map(ToString::to_string).collect();
        }
        if paths.is_empty() {
            paths.push(".".to_owned());
        }
        if paths.len() == 1
            && let Some(items) =
                self.provider_children(&paths[0], wanted.names, wanted.filter.as_deref())
        {
            return Ok(items);
        }
        // `-Depth` recurses by itself.
        recurse |= wanted.depth.is_some();
        if recurse && wanted.depth.is_none() {
            wanted.depth = Some(usize::MAX);
        }
        let mut outputs = Vec::new();
        for given in &paths {
            let path = expand_home(given);
            let pattern = !literal && fs_paths::has_wildcard(&path);
            let mut walk = Walk {
                wanted: &wanted,
                above: Vec::new(),
                found: Vec::new(),
            };
            if pattern {
                let matched = matching(&path, &wanted)?;
                // With `-Include` or `-Exclude` but no `-Recurse`, pwsh keeps
                // only the files the filters name and drops every directory
                // the wildcard names, even one the include would take.
                let top = wanted.selects() && wanted.depth.is_none();
                for child in &matched {
                    if top && child.directory {
                        continue;
                    }
                    walk.keep(child)?;
                }
                for child in &matched {
                    if walk.enters(child, 0) {
                        walk.list(&child.path, &format!("{}/", child.leaf), 1)?;
                    }
                }
                if wanted.names {
                    for child in &mut walk.found {
                        if child.relative == child.path {
                            child.relative.clone_from(&child.leaf);
                        }
                    }
                }
            } else {
                if !recurse && !wanted.include.is_empty() {
                    // Without a wildcard or `-Recurse`, pwsh matches
                    // `-Include` against the directory asked for itself; if
                    // it does not take the directory, nothing is listed.
                    let full = fs_paths::full_path(&path);
                    let taken = wanted
                        .include
                        .iter()
                        .any(|pattern| ops::wildcard_match(&full, pattern, false));
                    if !taken {
                        continue;
                    }
                }
                match std::fs::metadata(&path) {
                    Ok(data) if data.is_dir() => walk.list(&path, "", 0)?,
                    _ if Path::new(&path).symlink_metadata().is_ok() => {
                        let child = Child::new(path.clone(), path.clone());
                        if wanted.visible(&child) {
                            walk.keep(&child)?;
                        } else {
                            self.report_hidden_item("Get-ChildItem", &path)?;
                        }
                        if wanted.names {
                            for child in &mut walk.found {
                                child.relative.clone_from(&child.leaf);
                            }
                        }
                    }
                    _ => self.report_missing_path("Get-ChildItem", &path)?,
                }
            }
            outputs.extend(walk.found.iter().map(|child| {
                if wanted.names {
                    Value::String(child.relative.as_str().into())
                } else {
                    item(child)
                }
            }));
        }
        Ok(outputs)
    }
}
