//! Release checks as an external process, against a local release server.
//!
//! Development builds honor `XLDIF_RELEASE_ORIGIN`; without it they never
//! check on their own, which keeps every other test offline. Release
//! builds ignore it, so these tests run only with debug assertions.

#![cfg(debug_assertions)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

/// A release origin that answers every request with one response and
/// counts the requests.
struct Server {
    origin: String,
    hits: Arc<AtomicUsize>,
}

impl Server {
    fn start(status: u16, body: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        let response = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(
                    line.starts_with("GET /cpaikr/xldif/releases/latest/download/release-manifest.json "),
                    "{line}"
                );
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {}
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Self { origin, hits }
    }

    fn manifest(version: &str) -> Self {
        let body = format!(
            r#"{{"version":"{version}","tag":"v{version}","targets":[{{"target":"x86_64-pc-windows-msvc","archive":"xldif-v{version}-x86_64-pc-windows-msvc.zip"}}]}}"#
        );
        Self::start(200, &body)
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

/// A per-test directory: the cache, and a workbook to inspect.
struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("xldif-release-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("basic.xlsx"), xldif_fixtures::basic().unwrap().save_to_buffer().unwrap()).unwrap();
        Self(dir)
    }

    fn cache(&self) -> PathBuf {
        self.0.join("cache")
    }

    fn book(&self) -> String {
        self.0.join("basic.xlsx").to_str().unwrap().to_owned()
    }

    fn run(&self, origin: Option<&str>, extra_env: &[(&str, &str)], args: &[&str]) -> (i32, Value) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xldif"));
        command.args(args).env("XLDIF_CACHE_DIR", self.cache()).env_remove("XLDIF_NO_UPDATE_CHECK");
        match origin {
            Some(origin) => command.env("XLDIF_RELEASE_ORIGIN", origin),
            None => command.env_remove("XLDIF_RELEASE_ORIGIN"),
        };
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        assert!(out.stderr.is_empty(), "{}", String::from_utf8_lossy(&out.stderr));
        let stdout = String::from_utf8(out.stdout).unwrap();
        let value = serde_json::from_str(&stdout).unwrap_or(Value::String(stdout));
        (out.status.code().unwrap(), value)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn version_without_check_stays_local() {
    let server = Server::manifest("999.0.0");
    let work = Work::new("local");
    let (code, env) = work.run(Some(&server.origin), &[], &["version"]);
    assert_eq!(code, 0);
    assert_eq!(env["command"], "version");
    assert_eq!(env["result"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(env["result"]["contract"], "1");
    assert!(env["result"].get("release").is_none() && env.get("advisories").is_none());
    assert_eq!(server.hits(), 0);
}

#[test]
fn version_check_reports_a_newer_release() {
    let server = Server::manifest("999.0.0");
    let work = Work::new("newer");
    let (code, env) = work.run(Some(&server.origin), &[], &["version", "--check"]);
    assert_eq!(code, 0);
    let release = &env["result"]["release"];
    assert_eq!(release["comparison"], "newer");
    assert_eq!(release["freshness"], "fresh");
    assert_eq!(release["latestVersion"], "999.0.0");
    assert_eq!(release["releaseUrl"], "https://github.com/cpaikr/xldif/releases/tag/v999.0.0");
    assert_eq!(release["problems"], serde_json::json!([]));
    assert!(env.get("advisories").is_none(), "the report is the result, not an advisory");
    assert!(work.cache().join("release-check-v1.json").is_file());
    assert_eq!(server.hits(), 1);
}

#[test]
fn a_command_carries_an_update_advisory_and_reuses_the_cache() {
    let server = Server::manifest("999.0.0");
    let work = Work::new("advisory");
    let (quiet_code, quiet) = work.run(None, &[("XLDIF_NO_UPDATE_CHECK", "1")], &["inspect", &work.book()]);
    let (code, env) = work.run(Some(&server.origin), &[], &["inspect", &work.book()]);
    assert_eq!((quiet_code, code), (0, 0));
    let advisories = env["advisories"].as_array().unwrap();
    assert_eq!(advisories.len(), 1);
    assert_eq!(advisories[0]["code"], "update_available");
    assert!(advisories[0]["message"].as_str().unwrap().contains("xldif 999.0.0 is available"));
    // Apart from the advisory, the envelope is what it would have been.
    let mut without = env.clone();
    without.as_object_mut().unwrap().remove("advisories");
    assert_eq!(without, quiet);

    let (_, again) = work.run(Some(&server.origin), &[], &["inspect", &work.book()]);
    assert_eq!(again["advisories"][0]["code"], "update_available");
    assert_eq!(server.hits(), 1, "a fresh cache is not refreshed");
}

#[test]
fn current_or_unpublished_releases_add_nothing() {
    for (server, comparison) in
        [(Server::manifest(env!("CARGO_PKG_VERSION")), "equal"), (Server::start(404, "Not Found"), "no_stable_release")]
    {
        let work = Work::new(comparison);
        let (_, env) = work.run(Some(&server.origin), &[], &["inspect", &work.book()]);
        assert!(env.get("advisories").is_none(), "{env}");
        let (_, check) = work.run(Some(&server.origin), &[], &["version", "--check"]);
        assert_eq!(check["result"]["release"]["comparison"], comparison);
        assert_eq!(server.hits(), 1);
    }
}

#[test]
fn an_unreachable_origin_is_silent_on_commands_and_reported_when_asked() {
    // A port that was free a moment ago: connections are refused.
    let origin = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let work = Work::new("unreachable");
    let (code, env) = work.run(Some(&origin), &[], &["inspect", &work.book()]);
    assert_eq!(code, 0);
    assert!(env.get("advisories").is_none());
    let (code, check) = work.run(Some(&origin), &[], &["version", "--check"]);
    assert_eq!(code, 0);
    let release = &check["result"]["release"];
    assert_eq!(release["freshness"], "unavailable");
    assert!(release["problems"][0].as_str().unwrap().contains("release manifest request"), "{release}");
}

#[test]
fn opting_out_skips_every_check() {
    let server = Server::manifest("999.0.0");
    let work = Work::new("opt-out");
    let opt_out = [("XLDIF_NO_UPDATE_CHECK", "1")];
    let (_, env) = work.run(Some(&server.origin), &opt_out, &["inspect", &work.book()]);
    assert!(env.get("advisories").is_none());
    let (code, check) = work.run(Some(&server.origin), &opt_out, &["version", "--check"]);
    assert_eq!(code, 0);
    let release = &check["result"]["release"];
    assert_eq!(release["freshness"], "unavailable");
    assert!(release["problems"][0].as_str().unwrap().contains("XLDIF_NO_UPDATE_CHECK"));
    assert_eq!(server.hits(), 0);
    assert!(!work.cache().exists());
}

#[test]
fn failures_text_views_and_development_builds_do_not_check() {
    let server = Server::manifest("999.0.0");
    let work = Work::new("no-check");
    let (code, _) = work.run(Some(&server.origin), &[], &["no-such-command"]);
    assert_eq!(code, 2);
    let (code, _) = work.run(Some(&server.origin), &[], &["inspect", "missing.xlsx"]);
    assert_eq!(code, 1);
    let (code, text) = work.run(Some(&server.origin), &[], &["inspect", &work.book(), "--format", "text"]);
    assert_eq!(code, 0);
    assert!(text.is_string());
    assert_eq!(server.hits(), 0);
    // Without a test origin, a development build does not look on its own.
    let (_, env) = work.run(None, &[], &["inspect", &work.book()]);
    assert!(env.get("advisories").is_none());
    assert!(!work.cache().exists());
}
