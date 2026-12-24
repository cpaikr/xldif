//! The process boundary: parses arguments, runs one command, and writes
//! exactly one stdout document: a JSON envelope, or plain text for help,
//! `--version`, and text views. stderr stays empty, even when a command
//! panics.

use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Mutex, Once};

use clap::error::ErrorKind as Refusal;

use crate::envelope::Success;
use crate::{App, Failure, Output, release_check};

/// A tool's command line, as clap parses it.
pub trait Tool: clap::Parser {
    const APP: App;

    /// The name of the command given, which its envelope repeats.
    fn name(&self) -> &'static str;

    /// Whether JSON is to be indented (`--pretty`).
    fn pretty(&self) -> bool;

    /// The files the command reads and writes, when its result may carry a
    /// notice of a newer release: the check never replaces one of them with
    /// its cache. `None` for a command that never checks.
    fn files_beside_a_check(&self) -> Option<Vec<PathBuf>>;

    /// Runs the command. A tool that needs a deeper stack runs it on a thread of
    /// its own, and passes that thread's panic on with
    /// [`std::panic::resume_unwind`]: unwrapping what `join` returns would panic
    /// again, and hide the first one's message.
    fn run(self) -> Result<Output, Failure>;
}

/// Runs the tool on this process's arguments.
pub fn main<T: Tool>() -> ExitCode {
    let (text, code) = document::<T>(&std::env::args_os().collect::<Vec<_>>());
    match write_document(&mut io::stdout().lock(), &text) {
        Ok(()) => ExitCode::from(code),
        // The document was lost, which only the exit status can still say.
        Err(_) => ExitCode::FAILURE,
    }
}

/// Writes the one stdout document. A closed pipe is fine: the reader stopped
/// listening.
fn write_document(out: &mut impl Write, text: &str) -> io::Result<()> {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e),
        _ => Ok(()),
    }
}

/// What an invocation prints, and its exit status.
fn document<T: Tool>(argv: &[OsString]) -> (String, u8) {
    let app = T::APP;
    // No arguments are exactly `--help`: the same parser renders both.
    let help = (argv.len() == 1).then(|| "--help".into());
    // Paths stay OS strings: a file's name need not be valid Unicode. An
    // argument that must be text (a sheet's name) and is not fails to parse.
    let tool = match T::try_parse_from(argv.iter().cloned().chain(help)) {
        Ok(tool) => tool,
        Err(e) if matches!(e.kind(), Refusal::DisplayHelp | Refusal::DisplayVersion) => return (e.to_string(), 0),
        Err(e) => {
            let arguments: Vec<_> = argv.iter().skip(1).map(|argument| argument.to_string_lossy()).collect();
            let command = arguments.iter().find(|argument| !argument.starts_with('-')).map_or("", AsRef::as_ref);
            let failure = refusal::<T>(&e, command);
            let pretty = arguments.iter().any(|argument| argument == "--pretty");
            return (failure.render(&app, command, pretty), failure.exit_code());
        }
    };
    let (command, pretty) = (tool.name(), tool.pretty());
    let files = tool.files_beside_a_check();
    let ran = guarded(|| {
        Ok(match tool.run()? {
            Output::Text(text) => text,
            Output::Json(json) => {
                // A check that fails costs the advisory, never the command.
                let check = files.map(|files| guarded(|| release_check::advisory(&app, &files)));
                let advisories = check.and_then(Result::ok).flatten().into_iter().collect();
                json.render(&Success { app: &app, command, advisories, pretty })
            }
        })
    });
    match ran.unwrap_or_else(|detail| Err(Failure::internal(&app, &detail))) {
        Ok(text) => (text, 0),
        Err(failure) => (failure.render(&app, command, pretty), failure.exit_code()),
    }
}

/// What clap says is wrong with the arguments: its message, which names the
/// missing ones on lines of their own, without the usage and tips it prints
/// below a blank line, and the help to ask for.
fn refusal<T: Tool>(error: &clap::Error, command: &str) -> Failure {
    let tool = T::APP.name;
    let rendered = error.to_string();
    let lines: Vec<_> = rendered.lines().map(str::trim).take_while(|line| !line.is_empty()).collect();
    let message = lines.join(" ").trim_start_matches("error: ").to_owned();
    // A name that is not a command (a typo) has no help of its own.
    let known = T::command().get_subcommands().any(|known| known.get_name() == command);
    let hint = if known {
        format!("run `{tool} {command} --help` for options and examples")
    } else {
        format!("run `{tool} --help` for commands")
    };
    Failure::usage(message, hint)
}

/// Runs `run`, turning a panic into its message, so that a bug still ends in
/// one document, exit status 1, and an empty stderr.
fn guarded<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    static INSTALL: Once = Once::new();
    static PANIC: Mutex<Option<String>> = Mutex::new(None);
    // In place of the default hook, which writes to stderr, and for the whole
    // process: a panic on any thread, a release check left behind at its
    // deadline included, leaves its message and place in the code here.
    INSTALL.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            if let Ok(mut slot) = PANIC.lock() {
                *slot = Some(info.to_string());
            }
        }));
    });
    // Nothing the command touched is used again after a panic.
    catch_unwind(AssertUnwindSafe(run)).map_err(|_| {
        let detail = PANIC.lock().ok().and_then(|mut slot| slot.take()).unwrap_or_default();
        detail.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

#[cfg(test)]
mod tests {
    use clap::{Parser, Subcommand};
    use serde::Serializer;
    use serde_json::{Value, json};

    use super::*;
    use crate::TEST;

    #[derive(Parser)]
    #[command(name = "tooldif", version = TEST.version)]
    struct Drawings {
        #[arg(long, global = true)]
        pretty: bool,
        #[command(subcommand)]
        command: Command,
    }

    #[derive(Subcommand)]
    enum Command {
        Compare {
            base: String,
            other: String,
        },
        Text,
        Fail,
        Panic,
        PanicLate,
        Deep {
            #[arg(long)]
            panic: bool,
        },
    }

    /// A result that cannot be written.
    struct Broken;

    impl serde::Serialize for Broken {
        fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            panic!("late")
        }
    }

    impl Tool for Drawings {
        const APP: App = TEST;

        fn name(&self) -> &'static str {
            match self.command {
                Command::Compare { .. } => "compare",
                Command::Text => "text",
                Command::Fail => "fail",
                Command::Panic => "panic",
                Command::PanicLate => "panic-late",
                Command::Deep { .. } => "deep",
            }
        }

        fn pretty(&self) -> bool {
            self.pretty
        }

        fn files_beside_a_check(&self) -> Option<Vec<PathBuf>> {
            None
        }

        fn run(self) -> Result<Output, Failure> {
            match self.command {
                Command::Compare { base, other } => {
                    Ok(Output::json(json!({"base": base, "other": other}), Vec::<Value>::new()))
                }
                Command::Text => Ok(Output::Text("plain\n".to_owned())),
                Command::Fail => Err(Failure::new("io_error", "no", None)),
                Command::Panic => panic!("a\nbug"),
                Command::PanicLate => Ok(Output::json(Broken, Vec::<Value>::new())),
                Command::Deep { panic } => {
                    let command = move || {
                        assert!(!panic, "deep down");
                        Ok(Output::json(json!({"deep": true}), Vec::<Value>::new()))
                    };
                    let thread = std::thread::Builder::new().stack_size(16 << 20).spawn(command).unwrap();
                    thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                }
            }
        }
    }

    fn run(arguments: &[&str]) -> (String, u8) {
        let argv: Vec<OsString> = ["tooldif"].iter().chain(arguments).map(Into::into).collect();
        document::<Drawings>(&argv)
    }

    fn failure(arguments: &[&str], code: u8) -> Value {
        let (text, exit) = run(arguments);
        assert_eq!(exit, code, "{text}");
        let envelope: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&envelope["ok"], &envelope["result"]), (&json!(false), &Value::Null), "{text}");
        envelope
    }

    #[test]
    fn a_command_prints_one_document() {
        let (text, code) = run(&["compare", "a", "b"]);
        assert_eq!(code, 0);
        let envelope: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((&envelope["ok"], &envelope["command"]), (&json!(true), &json!("compare")));
        assert_eq!(envelope["result"], json!({"base": "a", "other": "b"}));
        assert!(text.ends_with('\n') && text.lines().count() == 1, "{text}");
        assert!(run(&["compare", "a", "b", "--pretty"]).0.lines().count() > 1);
        assert_eq!(run(&["text"]), ("plain\n".to_owned(), 0));
        assert_eq!(failure(&["fail"], 1)["error"]["code"], "io_error");
        assert_eq!(run(&["--version"]), ("tooldif 1.2.3\n".to_owned(), 0));
        assert_eq!(run(&[]), run(&["--help"]));
    }

    #[test]
    fn arguments_that_do_not_parse_name_the_help_to_ask_for() {
        for (arguments, command, hint) in [
            (
                &["compare", "a", "--nope"][..],
                json!("compare"),
                "run `tooldif compare --help` for options and examples",
            ),
            (&["comapre", "a", "b"], json!("comapre"), "run `tooldif --help` for commands"),
            (&["--nope"], Value::Null, "run `tooldif --help` for commands"),
        ] {
            let envelope = failure(arguments, 2);
            assert_eq!(envelope["command"], command);
            assert_eq!(envelope["error"]["code"], "invalid_invocation");
            assert_eq!(envelope["error"]["hint"], hint);
        }
        assert!(run(&["--pretty", "--nope"]).0.starts_with("{\n"));
        let missing = &failure(&["compare", "a"], 2)["error"]["message"];
        assert_eq!(missing, "the following required arguments were not provided: <OTHER>");
    }

    #[test]
    fn a_command_may_run_on_a_thread_of_its_own() {
        let (text, code) = run(&["deep"]);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains(r#""result":{"deep":true}"#), "{text}");
    }

    #[test]
    fn a_panic_becomes_an_internal_error() {
        let commands = [(&["panic"][..], "a bug"), (&["panic-late"], "late"), (&["deep", "--panic"], "deep down")];
        for (command, said) in commands {
            let envelope = failure(command, 1);
            assert_eq!(envelope["error"]["code"], "internal_error");
            let message = envelope["error"]["message"].as_str().unwrap();
            assert!(message.starts_with("tooldif hit an internal error: "), "{message}");
            assert!(message.contains(said) && message.contains("process.rs"), "{message}");
        }
    }

    /// A stdout that fails every write with `kind`.
    struct Failing(ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_pipe_is_fine_and_other_write_failures_are_not() {
        assert!(write_document(&mut Failing(ErrorKind::BrokenPipe), "{}\n").is_ok());
        assert!(write_document(&mut Failing(ErrorKind::StorageFull), "{}\n").is_err());
        assert!(write_document(&mut Vec::new(), "{}\n").is_ok());
    }
}
