//! The JSON process contract (version 1), shared in shape with `dsd`.
//!
//! Every JSON invocation prints one newline-terminated object:
//! `{ok, command, result, warnings, error, metadata}`. `ok` is true exactly
//! when the exit status is 0. `error.code` is a stable category; messages
//! and hints are for people.
//!
//! A success may also carry `advisories`: notices about the tool itself (a
//! newer release), separate from `warnings`, which describe the result. The
//! key is absent when there are none, and an advisory never changes the
//! result or the exit status.

use serde::Serialize;
use serde_json::Value;

use crate::App;

pub const CONTRACT_VERSION: &str = "1";

/// What a command prints when it succeeds.
pub enum Output {
    Text(String),
    Json(Json),
}

/// A result and its warnings, to be written into an envelope. They are written
/// as they are, not made into a tree of JSON values first, which takes several
/// times the memory of either.
pub struct Json(Box<dyn FnOnce(&Success<'_>) -> String + Send>);

impl Output {
    /// A command's result, with warnings in the tool's own form: each a `code`
    /// and a `message`, and what else it says.
    pub fn json(result: impl Serialize + Send + 'static, warnings: Vec<impl Serialize + Send + 'static>) -> Self {
        Self::Json(Json(Box::new(move |success| success.around(&result, &warnings))))
    }
}

impl Json {
    pub(crate) fn render(self, success: &Success<'_>) -> String {
        (self.0)(success)
    }
}

/// What an envelope says of a success beside its result.
pub(crate) struct Success<'a> {
    pub app: &'a App,
    pub command: &'a str,
    pub advisories: Vec<Value>,
    pub pretty: bool,
}

impl Success<'_> {
    fn around(&self, result: &impl Serialize, warnings: &[impl Serialize]) -> String {
        let envelope = Envelope {
            ok: true,
            command: Some(self.command),
            result: Some(result),
            warnings,
            error: None,
            metadata: Metadata::of(self.app),
            advisories: &self.advisories,
        };
        envelope.render(self.pretty)
    }
}

/// A failed invocation.
#[derive(Debug)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
    usage: bool,
}

impl Failure {
    /// A failure with its own stable code: exit status 1.
    pub fn new(code: &'static str, message: impl Into<String>, hint: Option<String>) -> Self {
        Self { code, message: message.into(), hint, usage: false }
    }

    /// The arguments could not be parsed: exit status 2.
    pub(crate) fn usage(message: String, hint: String) -> Self {
        Self { code: "invalid_invocation", message, hint: Some(hint), usage: true }
    }

    /// A command panicked: a bug in the tool, reported like any other failure.
    pub(crate) fn internal(app: &App, detail: &str) -> Self {
        let App { name, noun, .. } = app;
        let hint =
            format!("this is a bug in {name}, not a problem with the invocation; the message may quote {noun} text");
        Self::new("internal_error", format!("{name} hit an internal error: {detail}"), Some(hint))
    }

    pub(crate) const fn exit_code(&self) -> u8 {
        if self.usage { 2 } else { 1 }
    }

    /// The envelope of this failure; `command` is empty when none was named.
    pub(crate) fn render(&self, app: &App, command: &str, pretty: bool) -> String {
        let envelope = Envelope::<(), ()> {
            ok: false,
            command: Some(command).filter(|command| !command.is_empty()),
            result: None,
            warnings: &[],
            error: Some(Problem { code: self.code, message: &self.message, hint: self.hint.as_deref() }),
            metadata: Metadata::of(app),
            advisories: &[],
        };
        envelope.render(pretty)
    }
}

impl From<dif_core::Error> for Failure {
    fn from(e: dif_core::Error) -> Self {
        Self::new(e.code.as_str(), e.message, e.hint)
    }
}

#[derive(Serialize)]
struct Envelope<'a, R, W> {
    ok: bool,
    command: Option<&'a str>,
    result: Option<&'a R>,
    warnings: &'a [W],
    error: Option<Problem<'a>>,
    metadata: Metadata,
    #[serde(skip_serializing_if = "<[Value]>::is_empty")]
    advisories: &'a [Value],
}

#[derive(Serialize)]
struct Problem<'a> {
    code: &'static str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<&'a str>,
}

#[derive(Serialize)]
struct Metadata {
    tool: &'static str,
    version: &'static str,
    contract: &'static str,
}

impl Metadata {
    fn of(app: &App) -> Self {
        Self { tool: app.name, version: app.version, contract: CONTRACT_VERSION }
    }
}

impl<R: Serialize, W: Serialize> Envelope<'_, R, W> {
    /// The whole document, before any of it is written: a panic on the way
    /// can then still become the one document.
    fn render(&self, pretty: bool) -> String {
        let text = if pretty { serde_json::to_string_pretty(self) } else { serde_json::to_string(self) };
        let mut text = text.expect("results always serialize");
        text.push('\n');
        text
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::TEST;

    fn success(advisories: Vec<Value>, pretty: bool) -> String {
        let Output::Json(json) = Output::json(json!({"b": 1, "a": null}), vec![json!({"code": "c", "message": "m"})])
        else {
            unreachable!()
        };
        json.render(&Success { app: &TEST, command: "compare", advisories, pretty })
    }

    #[test]
    fn a_result_stands_in_the_envelope_as_it_is() {
        let metadata = r#""metadata":{"tool":"tooldif","version":"1.2.3","contract":"1"}"#;
        let start = r#"{"ok":true,"command":"compare","result":{"b":1,"a":null},"warnings":[{"code":"c","message":"m"}],"error":null,"#;
        assert_eq!(success(Vec::new(), false), format!("{start}{metadata}}}\n"));
        let advised = success(vec![json!({"code": "update_available"})], false);
        assert_eq!(advised, format!("{start}{metadata},\"advisories\":[{{\"code\":\"update_available\"}}]}}\n"));
        let pretty = success(Vec::new(), true);
        assert!(pretty.starts_with("{\n  \"ok\": true,\n") && pretty.ends_with("}\n"), "{pretty}");
        let read = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        assert_eq!(read(&pretty), read(&success(Vec::new(), false)));
    }

    #[test]
    fn a_failure_has_no_result_and_a_hint_only_where_it_has_one() {
        let failure = Failure::new("io_error", "it broke", None);
        assert_eq!(
            failure.render(&TEST, "inspect", false),
            r#"{"ok":false,"command":"inspect","result":null,"warnings":[],"error":{"code":"io_error","message":"it broke"},"metadata":{"tool":"tooldif","version":"1.2.3","contract":"1"}}"#
                .to_owned()
                + "\n"
        );
        assert_eq!(failure.exit_code(), 1);
        let usage = Failure::usage("what?".to_owned(), "ask again".to_owned());
        assert_eq!(usage.exit_code(), 2);
        let text = usage.render(&TEST, "", false);
        assert!(text.contains(r#""command":null"#) && text.contains(r#""hint":"ask again""#), "{text}");
    }
}
