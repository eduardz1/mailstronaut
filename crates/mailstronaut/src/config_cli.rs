//! The commands that work without a window.

use std::{
    env,
    ffi::{OsStr, OsString},
    io::Write as _,
    path::PathBuf,
    process::ExitCode,
};

use directories::BaseDirs;
use mailstronaut_config::{helper, keymap, native, persistence, process, source};
use tokio::runtime;
use tokio_util::sync::CancellationToken;

/// How the application was asked to start.
#[derive(Default)]
pub struct Launch {
    /// Show made-up mail, without a configuration or an account.
    pub demo: bool,
    /// Work without a window until there is something to show.
    pub background: bool,
    pub config: Option<PathBuf>,
    /// The `mailto:` link a browser handed over.
    pub link: Option<String>,
}

/// Run a command which needs no window, or say how to start the application.
/// # Errors
/// Returns the exit code once a command has run, or when the arguments make no sense.
pub fn launch(arguments: &[OsString]) -> Result<Launch, ExitCode> {
    let words: Vec<_> = arguments
        .iter()
        .map(|word| word.to_str().unwrap_or_default())
        .collect();
    match words.as_slice() {
        ["--internal-evaluate-config"] => return Err(helper::run()),
        ["--internal-evaluate-raw"] => return Err(helper::run_raw()),
        ["--internal-project-threads"] => {
            return Err(mailstronaut_core::threads::helper::run());
        }
        ["mcp"] => return Err(crate::assistant::run()),
        ["--version"] => {
            print(concat!("mailstronaut ", env!("CARGO_PKG_VERSION"), "\n"));
            return Err(ExitCode::SUCCESS);
        }
        ["--help"] => {
            print(
                "Usage: mailstronaut [--demo | [--background] [--config FILE] | [--config FILE] mailto:ADDRESS | --version | mcp | config <init|check|export> [--path FILE] | config reconcile --declared FILE [--path FILE]]\n",
            );
            return Err(ExitCode::SUCCESS);
        }
        ["config", ..] => {
            return Err(match configuration_command(&arguments[1..]) {
                Ok(message) => {
                    print(&message);
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("{message}");
                    ExitCode::FAILURE
                }
            });
        }
        ["--demo"] => {
            return Ok(Launch {
                demo: true,
                config: default_path(),
                ..Launch::default()
            });
        }
        _ => {}
    }
    let mut launch = Launch::default();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        if argument == "--background" {
            launch.background = true;
        } else if argument == "--config" {
            launch.config = Some(rest.next().ok_or_else(unknown)?.into());
        } else if is_mail_link(argument) {
            launch.link = argument.to_str().map(str::to_owned);
        } else {
            return Err(unknown());
        }
    }
    if launch.background && launch.link.is_some() {
        return Err(unknown());
    }
    launch.config = launch.config.or_else(default_path);
    Ok(launch)
}

/// Whoever reads this may have stopped, such as `head`.
fn print(text: &str) {
    _ = std::io::stdout().write_all(text.as_bytes());
}

fn default_path() -> Option<PathBuf> {
    BaseDirs::new().map(|base| base.config_dir().join("mailstronaut/config.nix"))
}

fn unknown() -> ExitCode {
    eprintln!("Unknown arguments. Use --help for usage.");
    ExitCode::from(2)
}

fn is_mail_link(argument: &OsStr) -> bool {
    argument
        .to_str()
        .and_then(|argument| argument.get(..7))
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
}

/// Select a command and optional explicit file without interpreting user text.
fn configuration_command(arguments: &[OsString]) -> Result<String, String> {
    const USAGE: &str = "Usage: mailstronaut config <init|check|export> [--path FILE] | config reconcile --declared FILE [--path FILE]";
    let (command, declared, explicit_path) = match arguments {
        [command] => (command, None, None),
        [command, flag, path] if flag == OsStr::new("--path") => {
            (command, None, Some(PathBuf::from(path)))
        }
        [command, flag, declared] if flag == OsStr::new("--declared") => {
            (command, Some(PathBuf::from(declared)), None)
        }
        [command, first, declared, second, path]
            if first == OsStr::new("--declared") && second == OsStr::new("--path") =>
        {
            (
                command,
                Some(PathBuf::from(declared)),
                Some(PathBuf::from(path)),
            )
        }
        _ => return Err(USAGE.into()),
    };
    let path = explicit_path
        .or_else(default_path)
        .ok_or("unable to locate the configuration directory")?;
    if command == OsStr::new("init") && declared.is_none() {
        persistence::initialize(&path).map_err(|error| error.to_string())?;
        return Ok("Created the configuration.\n".into());
    }
    let executable = env::current_exe().map_err(|_error| "unable to locate this executable")?;
    let runtime = runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_error| "unable to start configuration runtime")?;
    let cancellation = CancellationToken::new();
    if command == OsStr::new("reconcile") {
        let declared = declared.ok_or(USAGE)?;
        runtime
            .block_on(persistence::reconcile(
                &executable,
                &declared,
                &path,
                &cancellation,
            ))
            .map_err(|error| error.to_string())?;
        return Ok("Applied declared configuration.\n".into());
    }
    if declared.is_some() {
        return Err(USAGE.into());
    }
    let is_check = command == OsStr::new("check");
    if !is_check && command != OsStr::new("export") {
        return Err("Unknown configuration command. Use init, check, export or reconcile.".into());
    }
    let source = source::read(&path)
        .map_err(|error| error.to_string())?
        .ok_or("configuration does not exist")?;
    let validated = runtime
        .block_on(process::evaluate(&executable, &source, &cancellation))
        .map_err(|error| error.to_string())?;
    if is_check {
        // The names of its commands are checked when they are bound, which takes the application.
        let shortcuts = path.with_file_name(keymap::FILE);
        let (read, _) = runtime.block_on(keymap::load(&shortcuts, &executable, &cancellation));
        read.map_err(|problem| format!("{}: {problem}", keymap::FILE))?;
        return Ok("Configuration is valid.\n".into());
    }
    native::export(&validated).map_err(|_error| "unable to export configuration".into())
}
