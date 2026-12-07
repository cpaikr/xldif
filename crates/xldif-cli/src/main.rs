//! `xldif`: the process boundary. Parses arguments, runs one command, and
//! writes exactly one stdout document: a JSON envelope, or plain text for
//! help, `--version`, and `--format text` views. stderr stays empty, even
//! when a command panics.

mod cli;
mod commands;
mod envelope;
mod excel;
mod release_check;
mod series;

use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::ExitCode;
use std::sync::{Mutex, Once};

use clap::Parser as _;
use clap::error::ErrorKind;

use crate::cli::Cli;
use crate::envelope::{Envelope, Failure};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn write_stdout(text: &str) {
    let mut out = std::io::stdout().lock();
    // A closed pipe leaves nothing useful to report.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn command_name(argv: &[String]) -> String {
    argv.iter().skip(1).find(|a| !a.starts_with('-')).cloned().unwrap_or_default()
}

static PANIC: Mutex<Option<String>> = Mutex::new(None);

/// Replaces the default panic hook, which writes to stderr, for the whole
/// process: a panic on any thread, including a release check abandoned at
/// its deadline, keeps its message and source location here instead.
fn silence_panics() {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            if let Ok(mut slot) = PANIC.lock() {
                *slot = Some(info.to_string());
            }
        }));
    });
}

/// Runs a command with a panic turned into an `internal_error` failure, so
/// a bug still ends in one JSON document, exit status 1, and an empty
/// stderr.
fn guarded<T>(run: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    silence_panics();
    // Nothing the command touched is used again after a panic.
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| {
        let detail = PANIC.lock().ok().and_then(|mut slot| slot.take()).unwrap_or_default();
        Err(Failure::internal(&detail.split_whitespace().collect::<Vec<_>>().join(" ")))
    })
}

fn main() -> ExitCode {
    let argv_os: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // Arguments that are not valid Unicode cannot name anything this tool
    // matches, so they are an invalid invocation rather than a panic.
    let Some(argv) = argv_os.iter().map(|a| a.to_str().map(str::to_owned)).collect::<Option<Vec<String>>>() else {
        let failure =
            Failure::usage("arguments must be valid Unicode".to_owned(), "run `xldif --help` for commands".to_owned());
        write_stdout(&Envelope::failure("", &failure).render(false));
        return ExitCode::from(failure.exit_code());
    };
    let pretty = argv.iter().any(|a| a == "--pretty");
    // Bare `xldif` is exactly `xldif --help`: the same parser renders both.
    let parse_args = if argv.len() == 1 { vec![argv[0].clone(), "--help".to_owned()] } else { argv.clone() };
    let cli = match Cli::try_parse_from(&parse_args) {
        Ok(cli) => cli,
        Err(e) if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            write_stdout(&e.to_string());
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            let rendered = e.to_string();
            let message =
                rendered.lines().next().unwrap_or("invalid arguments").trim_start_matches("error: ").to_owned();
            let command = command_name(&argv);
            let hint = if command.is_empty() || e.kind() == ErrorKind::InvalidSubcommand {
                "run `xldif --help` for commands".to_owned()
            } else {
                format!("run `xldif {command} --help` for options and examples")
            };
            let failure = Failure::usage(message, hint);
            write_stdout(&Envelope::failure(&command, &failure).render(pretty));
            return ExitCode::from(failure.exit_code());
        }
    };
    let name = cli.command.name();
    match guarded(|| commands::run(cli.command, cli.unsaved)) {
        Ok(commands::Output::Text(text)) => {
            write_stdout(&text);
            ExitCode::SUCCESS
        }
        Ok(commands::Output::Json { result, warnings }) => {
            // `version --check` reports releases itself; other commands may
            // add a notice of a newer one.
            // A failing check is never the command's failure.
            let advisories = if name == "version" {
                Vec::new()
            } else {
                guarded(|| Ok(release_check::incidental_advisory())).ok().flatten().into_iter().collect()
            };
            let envelope = Envelope::success(name, result, &warnings).with_advisories(advisories);
            write_stdout(&envelope.render(cli.pretty));
            ExitCode::SUCCESS
        }
        Err(failure) => {
            write_stdout(&Envelope::failure(name, &failure).render(cli.pretty));
            ExitCode::from(failure.exit_code())
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panic_becomes_an_internal_error() {
        let failure = super::guarded::<()>(|| panic!("boom")).expect_err("a failure");
        assert_eq!((failure.code, failure.exit_code()), ("internal_error", 1));
        assert!(failure.message.contains("boom") && failure.message.contains("main.rs"), "{}", failure.message);
    }
}
