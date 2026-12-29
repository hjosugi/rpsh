//! Console host: the command line, script files and interactive sessions.
//!
//! Upstream: `src/Microsoft.PowerShell.ConsoleHost`. Nushell analogue:
//! `nu-cli`.
//!
//! # Status
//!
//! `-Command` and `-File` run through the engine. There is no interactive
//! session, no profile loading and no formatting beyond `Display`.

mod cli;

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use rpsh_engine::{Engine, EngineError};
use rpsh_messages as messages;

pub use cli::{CliError, Invocation, parse_args};

/// How rpsh chooses the upstream release it is measured against.
///
/// `scripts/fetch-pwsh.sh` resolves the latest stable release; every result
/// file and golden records the version it actually ran with.
pub const REFERENCE_POLICY: &str = "latest stable";

/// Exit code when rpsh stops because it does not implement something.
///
/// A script can exit with this code on its own, so the harness also requires
/// stderr to start with [`NOT_IMPLEMENTED_MARKER`] before it counts a run as
/// "not implemented" rather than as a wrong answer.
pub const EXIT_NOT_IMPLEMENTED: i32 = 99;

/// What stderr starts with when rpsh exits with [`EXIT_NOT_IMPLEMENTED`].
/// The missing feature's label follows.
pub const NOT_IMPLEMENTED_MARKER: &str = "rpsh: not implemented: ";

/// Upstream's `ExitCodeBadCommandLineParameter`.
const EXIT_BAD_COMMAND_LINE: i32 = 64;

/// Upstream `CommandLineParameterParserStrings` messages, by catalog key.
const MISSING_COMMAND_PARAMETER: &str = "CommandLineParameterParserStrings/MissingCommandParameter";
const MISSING_FILE_ARGUMENT: &str = "CommandLineParameterParserStrings/MissingFileArgument";
const ARGUMENT_FILE_DOES_NOT_EXIST: &str =
    "CommandLineParameterParserStrings/ArgumentFileDoesNotExist";

/// Runs rpsh with the arguments that follow the program name and returns the
/// process exit code.
pub fn run(args: &[String]) -> i32 {
    rpsh_engine::startup::host_arguments();
    if let [only] = args
        && only == rpsh_engine::JOB_HOST_SWITCH
    {
        return run_job();
    }
    if let Some(code) = login(args) {
        return code;
    }
    let (invocation, options) = match cli::parse_with_options(args) {
        Ok(invocation) => invocation,
        Err(CliError::NotImplemented(feature)) => return not_implemented(feature),
        Err(CliError::MissingCommand) => {
            eprintln!("{}", messages::text(MISSING_COMMAND_PARAMETER));
            return EXIT_BAD_COMMAND_LINE;
        }
        Err(CliError::MissingFile) => {
            eprintln!("{}", messages::text(MISSING_FILE_ARGUMENT));
            return EXIT_BAD_COMMAND_LINE;
        }
        Err(CliError::Invalid(key, value)) => {
            let key = format!("CommandLineParameterParserStrings/{key}");
            eprintln!(
                "{}",
                messages::format(&key, &[value.as_deref().unwrap_or_default()])
            );
            return EXIT_BAD_COMMAND_LINE;
        }
    };
    let non_interactive = options.non_interactive;
    let directory = options.directory.as_deref();
    match invocation {
        Invocation::Version => {
            println!(
                "rpsh {} (targets {REFERENCE_POLICY} PowerShell)",
                env!("CARGO_PKG_VERSION")
            );
            0
        }
        Invocation::Help => {
            println!("{USAGE}");
            0
        }
        Invocation::Command(source) => {
            change_directory(directory);
            run_source_with(&source, &[], None, non_interactive)
        }
        Invocation::File { path, args } => run_file(&path, &args, directory, non_interactive),
        Invocation::Interactive => not_implemented("interactive sessions"),
    }
}

/// `-Login`, which upstream takes only first: run again under a login shell,
/// so that the profile has been read.
fn login(args: &[String]) -> Option<i32> {
    let first = args.first()?.strip_prefix('-')?.to_ascii_lowercase();
    if first.is_empty() || !"login".starts_with(&first) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let Ok(program) = std::env::current_exe() else {
            return Some(not_implemented("-Login without the program's path"));
        };
        // macOS keeps the login environment in zsh's files.
        let shell = if cfg!(target_os = "macos") {
            "/bin/zsh"
        } else {
            "/bin/sh"
        };
        let error = std::process::Command::new(shell)
            .args(["-l", "-c", "exec \"$0\" \"$@\""])
            .arg(program)
            .args(&args[1..])
            .exec();
        eprintln!("rpsh: cannot run {shell}: {error}");
        Some(1)
    }
    #[cfg(not(unix))]
    {
        Some(not_implemented("-Login"))
    }
}

/// `-WorkingDirectory`: a directory that is not there is reported and the
/// run goes on where it is.
fn change_directory(directory: Option<&str>) {
    if let Some(directory) = directory
        && let Err(message) = rpsh_engine::start_in(directory)
    {
        eprintln!("{message}");
    }
}

const USAGE: &str = "\
Usage: rpsh [-Login] [-NoProfile] [-NoLogo] [-NonInteractive]
            [-ExecutionPolicy <policy>] [-WorkingDirectory <directory>]
            [[-File] <filePath> [args]] [-Command <string>]
            [-EncodedCommand <base64>] [-Version] [-Help]

Switches are case-insensitive and may be abbreviated the way pwsh allows.
Anything rpsh does not implement yet ends the run with exit code 99.";

fn not_implemented(feature: &str) -> i32 {
    eprintln!("{NOT_IMPLEMENTED_MARKER}{feature}");
    EXIT_NOT_IMPLEMENTED
}

/// The child process of `Start-Job`: the request is on standard input.
fn run_job() -> i32 {
    let request = match io::read_to_string(io::stdin()) {
        Ok(request) => request,
        Err(_) => return not_implemented("an unreadable job request"),
    };
    let mut out = io::stdout().lock();
    let mut engine = Engine::for_console_with_mode(true);
    match engine.run_job(&request, &mut out) {
        Ok(()) => 0,
        Err(error) => not_implemented(&error.to_string()),
    }
}

fn run_file(path: &Path, args: &[String], directory: Option<&str>, non_interactive: bool) -> i32 {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => {
            let path = path.display().to_string();
            eprintln!(
                "{}",
                messages::format(ARGUMENT_FILE_DOES_NOT_EXIST, &[&path])
            );
            return EXIT_BAD_COMMAND_LINE;
        }
    };
    // The script is named from where rpsh started, not from the new directory.
    let absolute = directory.and_then(|_| std::path::absolute(path).ok());
    let path = absolute.as_deref().unwrap_or(path);
    change_directory(directory);
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    match std::str::from_utf8(bytes) {
        Ok(source) => run_source_with(source, args, Some(path), non_interactive),
        Err(_) => not_implemented("script files that are not UTF-8"),
    }
}

fn run_source_with(
    source: &str,
    args: &[String],
    path: Option<&Path>,
    non_interactive: bool,
) -> i32 {
    let mut out = io::stdout().lock();
    let mut engine = Engine::for_console_with_mode(non_interactive);
    let result = if let Some(path) = path {
        engine.run_script_with(source, args, Some(path), &mut out)
    } else {
        engine.run_command_text(source, &mut out)
    };
    let flushed = out.flush();
    let code = match (result, flushed) {
        (Ok(code), Ok(())) => code,
        (Err(EngineError::Io(error)), _) | (Ok(_), Err(error)) => {
            eprintln!("rpsh: cannot write output: {error}");
            1
        }
        (Err(EngineError::Script(error)), _) => {
            eprintln!("{}", error.diagnostic(source, path));
            1
        }
        (Err(error), _) => {
            eprintln!("{NOT_IMPLEMENTED_MARKER}{error}");
            EXIT_NOT_IMPLEMENTED
        }
    };
    // PowerShell.Exiting follows the script and any error it ended with.
    if code != EXIT_NOT_IMPLEMENTED
        && let Err(error) = engine.finish(&mut out).and_then(|()| Ok(out.flush()?))
    {
        eprintln!("{NOT_IMPLEMENTED_MARKER}{error}");
        return EXIT_NOT_IMPLEMENTED;
    }
    code
}
