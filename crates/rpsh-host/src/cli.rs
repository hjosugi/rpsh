//! Command-line parsing, following upstream's `CommandLineParameterParser.cs`.

use std::path::PathBuf;

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// `-Version`
    Version,
    /// `-Help`, `-?`
    Help,
    /// `-Command <text>`: the rest of the command line, joined with spaces.
    Command(String),
    /// `-File <path>`, or the first argument that is not a switch, plus the
    /// arguments that follow it.
    File { path: PathBuf, args: Vec<String> },
    /// No script given: an interactive session.
    Interactive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// A switch or mode upstream has and rpsh does not handle yet.
    NotImplemented(&'static str),
    /// `-Command` with nothing after it. Upstream exits with 64.
    MissingCommand,
    /// `-File` with nothing after it. Upstream exits with 64.
    MissingFile,
    /// Any other command line upstream rejects with 64, as its message catalog
    /// key and the value the message names.
    Invalid(&'static str, Option<String>),
}

/// The switches that change how the invocation runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Options {
    pub non_interactive: bool,
    /// `-WorkingDirectory`
    pub directory: Option<String>,
}

const EXECUTION_POLICIES: &[&str] = &[
    "allsigned",
    "bypass",
    "default",
    "remotesigned",
    "restricted",
    "undefined",
    "unrestricted",
];

/// Every switch upstream accepts, in the order it tests them, as
/// `(name, shortest accepted prefix)`. A switch matches when it is a prefix of
/// `name` at least as long as the second string; the first match wins.
/// Source: `MatchSwitch` calls in `CommandLineParameterParser.cs`, the reference release.
const SWITCHES: &[(&str, &str)] = &[
    ("version", "v"),
    ("help", "h"),
    ("login", "l"),
    ("noexit", "noe"),
    ("noprofile", "nop"),
    ("nologo", "nol"),
    ("noninteractive", "noni"),
    ("socketservermode", "so"),
    ("v2socketservermode", "v2so"),
    ("servermode", "s"),
    ("namedpipeservermode", "nam"),
    ("sshservermode", "sshs"),
    ("noprofileloadtime", "noprofileloadtime"),
    ("interactive", "i"),
    ("configurationfile", "configurationfile"),
    ("configurationname", "config"),
    ("custompipename", "cus"),
    ("commandwithargs", "commandwithargs"),
    ("cwa", "cwa"),
    ("command", "c"),
    ("windowstyle", "w"),
    ("file", "f"),
    ("outputformat", "o"),
    ("of", "o"),
    ("inputformat", "inp"),
    ("if", "if"),
    ("executionpolicy", "ex"),
    ("ep", "ep"),
    ("encodedcommand", "e"),
    ("ec", "e"),
    ("encodedarguments", "encodeda"),
    ("ea", "ea"),
    ("settingsfile", "settings"),
    ("sta", "sta"),
    ("mta", "mta"),
    ("workingdirectory", "wo"),
    ("wd", "wd"),
    (
        "removeworkingdirectorytrailingcharacter",
        "removeworkingdirectorytrailingcharacter",
    ),
    ("token", "to"),
    ("utctimestamp", "utc"),
];

/// The full name of the switch `key` selects, if any. `key` is lower case and
/// has no leading dashes.
fn match_switch(key: &str) -> Option<&'static str> {
    if key == "?" {
        return Some("help");
    }
    SWITCHES
        .iter()
        .find(|(name, shortest)| key.len() >= shortest.len() && name.starts_with(key))
        .map(|(name, _)| *name)
}

/// Parses the arguments that follow the program name.
pub fn parse_args(args: &[String]) -> Result<Invocation, CliError> {
    parse_with_options(args).map(|(invocation, _)| invocation)
}

pub(crate) fn parse_with_options(args: &[String]) -> Result<(Invocation, Options), CliError> {
    let mut options = Options::default();
    let mut encoded = None;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        index += 1;
        // Upstream accepts `-switch`, `--switch` and `/switch`. Anything it
        // does not recognize as a switch starts the script file name.
        if arg.starts_with("/-") || arg.starts_with("-/") {
            return Err(CliError::NotImplemented("mixed '-' and '/' switch prefix"));
        }
        let switch = arg
            .strip_prefix('-')
            .map(|rest| rest.strip_prefix('-').unwrap_or(rest))
            .or_else(|| arg.strip_prefix('/'))
            .and_then(|key| match_switch(&key.to_ascii_lowercase()));
        if encoded.is_some() && matches!(switch, Some("command" | "file" | "encodedcommand") | None)
        {
            return Err(CliError::Invalid("CommandAlreadySpecified", None));
        }
        // The value of a switch that takes one.
        let mut value = |missing| {
            index += 1;
            args.get(index - 1).ok_or(CliError::Invalid(missing, None))
        };
        match switch {
            Some("version") => return Ok((Invocation::Version, options)),
            Some("help") => return Ok((Invocation::Help, options)),
            // `-Login` acts only as the first argument, which `run` handles.
            Some("noprofile" | "nologo" | "noprofileloadtime" | "login") => {}
            Some("noninteractive") => options.non_interactive = true,
            // Execution policies do nothing outside Windows.
            Some("executionpolicy" | "ep") => {
                let policy = value("MissingExecutionPolicyParameter")?;
                if !EXECUTION_POLICIES.contains(&policy.to_ascii_lowercase().as_str()) {
                    return Err(CliError::Invalid(
                        "InvalidExecutionPolicyArgument",
                        Some(policy.clone()),
                    ));
                }
            }
            Some("workingdirectory" | "wd") => {
                options.directory = Some(value("MissingWorkingDirectoryArgument")?.clone());
            }
            Some("outputformat" | "of" | "inputformat" | "if") => {
                let format = value("MissingOutputFormatParameter")?;
                if !format.eq_ignore_ascii_case("text") {
                    return Err(CliError::NotImplemented("this input or output format"));
                }
            }
            Some("encodedcommand" | "ec") => {
                let text = value("MissingCommandParameter")?;
                encoded = Some(decode_command(text)?);
            }
            Some("windowstyle") => {
                return Err(CliError::Invalid("WindowStyleArgumentNotImplemented", None));
            }
            Some("sta") => return Err(CliError::Invalid("STANotImplemented", None)),
            Some("mta") => return Err(CliError::Invalid("MTANotImplemented", None)),
            Some("command") => {
                return command(&args[index..]).map(|action| (action, options));
            }
            Some("file") => {
                let Some(path) = args.get(index) else {
                    return Err(CliError::MissingFile);
                };
                return file(path, &args[index + 1..]).map(|action| (action, options));
            }
            Some(_) => return Err(CliError::NotImplemented("this command-line switch")),
            None => return file(arg, &args[index..]).map(|action| (action, options)),
        }
    }
    let invocation = encoded.map_or(Invocation::Interactive, Invocation::Command);
    Ok((invocation, options))
}

/// The script of `-EncodedCommand`: Base64 of UTF-16LE.
fn decode_command(text: &str) -> Result<String, CliError> {
    let bad = || CliError::Invalid("BadCommandValue", None);
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !digits.len().is_multiple_of(4) {
        return Err(bad());
    }
    let padding = digits.iter().rev().take_while(|b| **b == b'=').count();
    if padding > 2 {
        return Err(bad());
    }
    let mut bytes = Vec::with_capacity(digits.len() / 4 * 3);
    let mut group = 0u32;
    let mut bits = 0;
    for digit in &digits[..digits.len() - padding] {
        let value = match digit {
            b'A'..=b'Z' => digit - b'A',
            b'a'..=b'z' => digit - b'a' + 26,
            b'0'..=b'9' => digit - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(bad()),
        };
        group = (group << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((group >> bits) as u8);
        }
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16(&units)
        .map_err(|_| CliError::NotImplemented("an encoded command with a lone surrogate"))
}

fn command(rest: &[String]) -> Result<Invocation, CliError> {
    match rest {
        [] => Err(CliError::MissingCommand),
        [only] if only == "-" => Err(CliError::NotImplemented("-Command - (script from stdin)")),
        [first, ..] if first == "-" => Err(CliError::NotImplemented(
            "-Command - with trailing arguments",
        )),
        _ => Ok(Invocation::Command(rest.join(" "))),
    }
}

fn file(path: &str, script_args: &[String]) -> Result<Invocation, CliError> {
    if path == "-" {
        return Err(CliError::NotImplemented("-File - (script from stdin)"));
    }
    Ok(Invocation::File {
        path: PathBuf::from(path),
        args: script_args.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Invocation, CliError> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        parse_args(&args)
    }

    #[test]
    fn switches_match_by_prefix_and_ignore_case() {
        for spelling in ["-Command", "-c", "-com", "--command", "-COMMAND"] {
            assert_eq!(
                parse(&[spelling, "1"]),
                Ok(Invocation::Command("1".to_owned())),
                "{spelling}"
            );
        }
        assert_eq!(parse(&["-v"]), Ok(Invocation::Version));
        assert_eq!(parse(&["-?"]), Ok(Invocation::Help));
    }

    #[test]
    fn a_prefix_shorter_than_the_shortest_accepted_one_is_a_file_name() {
        // `-no` is ambiguous between -NoProfile, -NoLogo and friends, so
        // upstream does not treat it as a switch at all.
        assert_eq!(
            parse(&["-no"]),
            Ok(Invocation::File {
                path: PathBuf::from("-no"),
                args: Vec::new()
            })
        );
    }

    #[test]
    fn command_takes_the_rest_of_the_line() {
        assert_eq!(
            parse(&["-NoProfile", "-NonInteractive", "-Command", "1", "+", "1"]),
            Ok(Invocation::Command("1 + 1".to_owned()))
        );
        assert_eq!(parse(&["-c"]), Err(CliError::MissingCommand));
    }

    #[test]
    fn the_first_non_switch_argument_is_the_script() {
        let script = Ok(Invocation::File {
            path: PathBuf::from("a.ps1"),
            args: Vec::new(),
        });
        assert_eq!(parse(&["a.ps1"]), script);
        assert_eq!(parse(&["-nop", "-File", "a.ps1"]), script);
        assert_eq!(parse(&["-f"]), Err(CliError::MissingFile));
    }

    #[test]
    fn no_script_means_interactive() {
        assert_eq!(parse(&[]), Ok(Invocation::Interactive));
        assert_eq!(parse(&["-NoLogo"]), Ok(Invocation::Interactive));
    }

    #[test]
    fn upstream_switches_without_an_implementation_are_refused() {
        for args in [&["-NoExit"][..], &["-of", "XML"], &["-c", "-"]] {
            assert!(
                matches!(parse(args), Err(CliError::NotImplemented(_))),
                "{args:?}"
            );
        }
    }

    #[test]
    fn switches_with_values_are_read_and_checked() {
        // `1` in UTF-16LE.
        assert_eq!(
            parse(&["-ep", "Bypass", "-EncodedCommand", "MQA=", "-nop"]),
            Ok(Invocation::Command("1".to_owned()))
        );
        assert_eq!(
            parse(&["-wd", "/tmp", "-c", "1"]),
            Ok(Invocation::Command("1".to_owned()))
        );
        for args in [
            &["-ExecutionPolicy", "none"][..],
            &["-wd"],
            &["-e", "!!!!"],
            &["-e", "MQA=", "-c", "2"],
            &["-sta"],
        ] {
            assert!(
                matches!(parse(args), Err(CliError::Invalid(..))),
                "{args:?}"
            );
        }
    }
}
