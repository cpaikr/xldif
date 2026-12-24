//! Release checks as an external process, against a local release origin.
//!
//! Debug builds take the origin from `XLDIF_RELEASE_ORIGIN`; without it they
//! never check on their own, which keeps every other test offline. Release
//! builds ignore it, so these tests run only with debug assertions.
#![cfg(debug_assertions)]

mod common;

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

use common::{Answer, CURRENT, DEAD_PROXY, LATEST_MANIFEST, Origin, TARGET, manifest};

const ASSET: &str = "/release-assets/release-manifest.json";
const NEWER: &str = "999.0.0";

/// A release origin, two workbooks, and a cache.
struct Fixture {
    origin: Origin,
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let book = xldif_fixtures::basic().unwrap().save_to_buffer().unwrap();
        for name in ["a.xlsx", "b.xlsx"] {
            std::fs::write(directory.path().join(name), &book).unwrap();
        }
        Self { origin: Origin::start(), directory }
    }

    /// Answers the link to the latest release's manifest, as github.com does:
    /// with a redirect to its asset host.
    fn publish(&self, manifest: Vec<u8>) {
        self.origin.answer(LATEST_MANIFEST, Answer::Redirect(ASSET));
        self.origin.answer(ASSET, Answer::Body(manifest));
    }

    fn publish_version(&self, version: &str) {
        self.publish(manifest(version, &[(TARGET, "0")]));
    }

    fn cache(&self) -> PathBuf {
        self.directory.path().join("cache")
    }

    fn cache_file(&self) -> PathBuf {
        self.cache().join("release-check-v2.json")
    }

    fn put_in_cache(&self, content: &str) {
        std::fs::create_dir_all(self.cache()).unwrap();
        std::fs::write(self.cache_file(), content).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xldif"));
        command
            .args(args)
            .current_dir(self.directory.path())
            .env("XLDIF_RELEASE_ORIGIN", &self.origin.address)
            .env("XLDIF_CACHE_DIR", self.cache())
            .env(DEAD_PROXY.0, DEAD_PROXY.1)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("XLDIF_NO_UPDATE_CHECK")
            .env_remove("XLDIF_FIXTURE_ARCHIVE_TARGET");
        command
    }

    fn inspect(&self) -> Command {
        self.command(&["inspect", "a.xlsx"])
    }

    /// The result of `version --check`, run by `command`.
    fn check(&self, change: impl FnOnce(&mut Command) -> &mut Command) -> Value {
        let mut envelope = success(&change(&mut self.command(&["version", "--check"])).output().unwrap());
        assert!(envelope.get("advisories").is_none(), "the report is the result, not an advisory");
        envelope["result"]["release"].take()
    }

    /// How often the latest release was asked for.
    fn requests(&self) -> usize {
        self.origin.requests(LATEST_MANIFEST)
    }
}

fn success(output: &Output) -> Value {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(text.ends_with('\n') && text.lines().count() == 1, "one line: {text:?}");
    serde_json::from_slice(&output.stdout).expect("one JSON envelope")
}

fn seconds_ago(seconds: u64) -> String {
    humantime::format_rfc3339_seconds(SystemTime::now() - Duration::from_secs(seconds)).to_string()
}

/// This build's archive target, or `None` where xldif builds from source.
fn target() -> Option<&'static str> {
    cfg!(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")).then_some(TARGET)
}

#[test]
fn version_alone_stays_local() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    let envelope = success(&fixture.command(&["version"]).output().unwrap());
    assert_eq!(envelope["command"], "version");
    assert_eq!(
        envelope["result"],
        json!({"version": CURRENT, "contract": "1", "target": target(), "installation": "source"})
    );
    assert!(envelope.get("advisories").is_none());
    assert_eq!(fixture.requests(), 0);
}

#[test]
fn version_check_reports_the_latest_release() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    let mut release = fixture.check(|command| command);
    let release = release.as_object_mut().unwrap();
    assert!(release["ageSeconds"].take().as_u64().unwrap() < 60);
    assert!(humantime::parse_rfc3339(release["observedAt"].take().as_str().unwrap()).is_ok());
    let archive = target().map(|target| {
        format!("https://github.com/cpaikr/xldif/releases/download/v{NEWER}/xldif-v{NEWER}-{target}.zip")
    });
    let expected = json!({
        "currentVersion": CURRENT, "target": target(), "comparison": "newer", "latestVersion": NEWER,
        "releaseUrl": format!("https://github.com/cpaikr/xldif/releases/tag/v{NEWER}"), "archiveUrl": archive,
        "distribution": "complete", "freshness": "fresh", "observedAt": null, "ageSeconds": null,
        "lastRefreshFailedAt": null, "problems": [],
    });
    assert_eq!(Value::Object(release.clone()), expected);
    assert!(fixture.cache_file().is_file());
}

#[test]
fn a_command_carries_an_update_advisory_and_reuses_the_cache() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    let quiet = success(&fixture.inspect().env("XLDIF_NO_UPDATE_CHECK", "1").output().unwrap());
    let mut envelope = success(&fixture.inspect().output().unwrap());
    let advisories = envelope.as_object_mut().unwrap().remove("advisories").expect("an advisory");
    assert_eq!(envelope, quiet, "only the advisory differs");
    assert_eq!(advisories.as_array().unwrap().len(), 1);
    assert_eq!(advisories[0]["code"], "update_available");
    assert_eq!(advisories[0]["check"]["latestVersion"], NEWER);
    let message = advisories[0]["message"].as_str().unwrap();
    assert!(message.contains(&format!("xldif {NEWER} is available")), "{message}");
    assert!(message.contains(&format!("--tag v{NEWER} xldif-cli")) && !message.contains("xldif upgrade"), "{message}");

    // A release archive's executable is told to upgrade itself, and a
    // comparison that went to a file carries the advisory too.
    let compare = ["compare", "a.xlsx", "b.xlsx", "--format", "html", "-o", "r.html"];
    let archive = fixture.command(&compare).env("XLDIF_FIXTURE_ARCHIVE_TARGET", TARGET).output().unwrap();
    let envelope = success(&archive);
    let message = envelope["advisories"][0]["message"].as_str().unwrap();
    assert!(message.contains("`xldif upgrade`") && !message.contains("cargo"), "{message}");
    assert_eq!(fixture.requests(), 1, "a fresh cache is not refreshed");
}

#[test]
fn current_or_unpublished_releases_add_nothing() {
    for (version, comparison) in [(Some(CURRENT), "equal"), (None, "no_stable_release")] {
        let fixture = Fixture::new();
        if let Some(version) = version {
            fixture.publish_version(version);
        }
        let quiet = |requests| {
            let envelope = success(&fixture.inspect().output().unwrap());
            assert!(envelope.get("advisories").is_none(), "{envelope}");
            assert_eq!(fixture.requests(), requests);
        };
        quiet(1);
        let release = fixture.check(|command| command);
        assert_eq!((&release["comparison"], &release["freshness"]), (&json!(comparison), &json!("fresh")));
        assert_eq!(fixture.requests(), 2, "an explicit check asks whatever the cache holds");
        quiet(2);
    }
}

#[test]
fn neither_the_request_nor_the_cache_says_anything_of_the_workbooks() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    std::fs::copy(fixture.directory.path().join("a.xlsx"), fixture.directory.path().join("merger-draft.xlsx")).unwrap();
    success(&fixture.command(&["compare", "merger-draft.xlsx", "b.xlsx"]).output().unwrap());

    let heads = fixture.origin.heads();
    assert_eq!(heads.len(), 2, "the manifest link and its asset");
    for (head, path) in heads.iter().zip([LATEST_MANIFEST, ASSET]) {
        let mut lines = head.trim_end().lines();
        assert_eq!(lines.next(), Some(format!("GET {path} HTTP/1.1").as_str()));
        let mut headers: Vec<(String, &str)> =
            lines.map(|line| line.split_once(": ").unwrap()).map(|(k, v)| (k.to_lowercase(), v)).collect();
        headers.sort();
        let host = fixture.origin.address.trim_start_matches("http://");
        let expected = [("accept", "*/*"), ("host", host), ("user-agent", &format!("xldif/{CURRENT}"))];
        assert_eq!(headers, expected.map(|(k, v)| (k.to_owned(), v)), "{head}");
    }

    let names: Vec<_> = std::fs::read_dir(fixture.cache()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    assert_eq!(names, ["release-check-v2.json"], "no other file");
    let mut cache: Value = serde_json::from_slice(&std::fs::read(fixture.cache_file()).unwrap()).unwrap();
    cache["evidence"]["observedAt"].take();
    let latest = json!({"version": NEWER, "archive": target().is_some()});
    let expected = json!({
        "target": target(), "origin": fixture.origin.address,
        "evidence": {"observedAt": null, "latest": latest}, "lastFailureAt": null,
    });
    assert_eq!(cache, expected);
}

#[test]
fn trouble_with_the_check_shows_only_when_asked() {
    let fixture = Fixture::new();
    let show = |problem: &str, change: &dyn Fn(&mut Command)| {
        let mut inspect = fixture.inspect();
        change(&mut inspect);
        let envelope = success(&inspect.output().unwrap());
        assert!(envelope.get("advisories").is_none(), "{problem}: {envelope}");
        let release = fixture.check(|command| {
            change(command);
            command
        });
        let problems = release["problems"].as_array().unwrap();
        assert!(problems.iter().any(|said| said.as_str().unwrap().contains(problem)), "{problem}: {release}");
        let _ = std::fs::remove_dir_all(fixture.cache());
        release
    };
    fixture.origin.answer(LATEST_MANIFEST, Answer::Status(503));
    let release = show("returned HTTP 503", &|_| {});
    assert_eq!((&release["comparison"], &release["freshness"]), (&Value::Null, &json!("unavailable")));
    assert!(release["lastRefreshFailedAt"].is_string());

    let mut large = manifest(NEWER, &[(TARGET, "0")]);
    large.resize(large.len() + (64 << 10), b' ');
    fixture.publish(large);
    show("exceeds 65536 bytes", &|_| {});
    fixture.publish(b"not a manifest".to_vec());
    show("not valid release-manifest JSON", &|_| {});

    // Nothing listens at the discard port.
    show("release manifest request", &|command| {
        command.env("XLDIF_RELEASE_ORIGIN", "http://127.0.0.1:9");
    });
    fixture.publish_version(CURRENT);
    show("XLDIF_CACHE_DIR must be an absolute directory path", &|command| {
        command.env("XLDIF_CACHE_DIR", "relative");
    });
    assert!(!fixture.directory.path().join("relative").exists());
}

#[test]
fn a_failed_request_waits_an_hour_but_not_for_an_explicit_check() {
    let fixture = Fixture::new();
    fixture.origin.answer(LATEST_MANIFEST, Answer::Status(503));
    for _ in 0..2 {
        success(&fixture.inspect().output().unwrap());
        assert_eq!(fixture.requests(), 1);
    }
    fixture.publish_version(NEWER);
    assert_eq!(fixture.check(|command| command)["comparison"], "newer");
    let envelope = success(&fixture.inspect().output().unwrap());
    assert_eq!(envelope["advisories"][0]["code"], "update_available");
    assert_eq!(fixture.requests(), 2);
}

#[test]
fn without_an_answer_the_last_one_counts() {
    let fixture = Fixture::new();
    let seen = |seconds| {
        let latest = json!({"version": NEWER, "archive": true});
        json!({
            "target": target(), "origin": fixture.origin.address,
            "evidence": {"observedAt": seconds_ago(seconds), "latest": latest}, "lastFailureAt": null,
        })
    };
    fixture.origin.answer(LATEST_MANIFEST, Answer::Status(503));
    fixture.put_in_cache(&seen(3 * 86_400).to_string());
    let envelope = success(&fixture.inspect().output().unwrap());
    let message = envelope["advisories"][0]["message"].as_str().unwrap();
    assert!(message.contains(NEWER) && message.contains("Checked 3 days ago"), "{message}");
    assert_eq!(fixture.requests(), 1);

    for (seconds, freshness) in [(3 * 86_400, "stale"), (60, "fresh")] {
        fixture.put_in_cache(&seen(seconds).to_string());
        let release = fixture.check(|command| command);
        assert_eq!((&release["comparison"], &release["freshness"]), (&json!("newer"), &json!(freshness)));
        assert!(release["problems"][0].as_str().unwrap().contains("HTTP 503"), "{release}");
        assert!(release["lastRefreshFailedAt"].is_string());
    }
}

#[test]
fn a_corrupt_cache_is_replaced_and_reported_when_asked() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    fixture.put_in_cache("{not json");
    let release = fixture.check(|command| command);
    assert!(release["problems"][0].as_str().unwrap().contains("corrupt"), "{release}");
    assert_eq!(release["comparison"], "newer");
    fixture.put_in_cache("{not json");
    for _ in 0..2 {
        let envelope = success(&fixture.inspect().output().unwrap());
        assert_eq!(envelope["advisories"][0]["code"], "update_available");
    }
    assert_eq!(fixture.requests(), 2);
}

#[test]
fn a_slow_origin_costs_a_command_little() {
    let fixture = Fixture::new();
    fixture.origin.answer(LATEST_MANIFEST, Answer::Late(Duration::from_secs(30)));
    let started = Instant::now();
    let envelope = success(&fixture.inspect().output().unwrap());
    assert!(envelope.get("advisories").is_none(), "{envelope}");
    let release = fixture.check(|command| command);
    assert!(release["problems"][0].as_str().unwrap().contains("exceeded 1500 ms"), "{release}");
    assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
}

/// A real check goes through the proxy the environment names. The proxy here is
/// the local server, which refuses the tunnel, so github.com is never reached;
/// it also shows what a proxy is told.
#[test]
fn a_real_check_uses_the_proxy_the_environment_names() {
    let fixture = Fixture::new();
    let release =
        fixture.check(|command| command.env_remove("XLDIF_RELEASE_ORIGIN").env(DEAD_PROXY.0, &fixture.origin.address));
    assert!(release["comparison"].is_null());
    assert!(release["problems"][0].as_str().unwrap().contains("request failed"), "{release}");
    let heads = fixture.origin.heads();
    assert_eq!(heads.len(), 1);
    assert!(heads[0].starts_with("CONNECT github.com:443 HTTP/1.1\r\n"), "{}", heads[0]);
}

#[test]
fn opting_out_skips_every_check() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    let envelope = success(&fixture.inspect().env("XLDIF_NO_UPDATE_CHECK", "1").output().unwrap());
    assert!(envelope.get("advisories").is_none());
    let release = fixture.check(|command| command.env("XLDIF_NO_UPDATE_CHECK", "1"));
    assert_eq!(release["freshness"], "unavailable");
    assert!(release["problems"][0].as_str().unwrap().contains("XLDIF_NO_UPDATE_CHECK"), "{release}");
    assert_eq!(fixture.requests(), 0);
    assert!(!fixture.cache().exists());
    // "0" keeps checks on.
    let envelope = success(&fixture.inspect().env("XLDIF_NO_UPDATE_CHECK", "0").output().unwrap());
    assert_eq!(envelope["advisories"][0]["code"], "update_available");
}

#[test]
fn failures_text_views_and_development_builds_do_not_check() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    for args in [
        &[][..],
        &["--help"],
        &["version", "--help"],
        &["--version"],
        &["version"],
        &["inspect", "a.xlsx", "--format", "text"],
        &["inspect", "missing.xlsx"],
        &["compare", "a.xlsx"],
        &["no-such-command"],
    ] {
        let output = fixture.command(args).output().unwrap();
        assert!(output.stderr.is_empty(), "{args:?}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("\"advisories\""), "{args:?}");
    }
    // Without a test origin, a development build does not look on its own.
    let envelope = success(&fixture.inspect().env_remove("XLDIF_RELEASE_ORIGIN").output().unwrap());
    assert!(envelope.get("advisories").is_none());
    assert_eq!(fixture.origin.heads().len(), 0);
    assert!(!fixture.cache().exists());
}

/// Possible only with a cache directory override that names the user's own.
#[test]
fn a_file_of_the_command_at_the_cache_path_is_left_alone() {
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    std::fs::create_dir_all(fixture.cache()).unwrap();
    let cache = fixture.cache_file();
    let path = cache.to_str().unwrap();
    let quiet = |args: &[&str]| {
        let envelope = success(&fixture.command(args).output().unwrap());
        assert!(envelope.get("advisories").is_none(), "{envelope}");
        assert_eq!(fixture.requests(), 0);
    };
    let book = std::fs::read(fixture.directory.path().join("a.xlsx")).unwrap();
    std::fs::write(&cache, &book).unwrap();
    quiet(&["inspect", path]);
    // Under another name for it too.
    quiet(&["compare", "b.xlsx", "cache/release-check-v2.json"]);
    assert_eq!(std::fs::read(&cache).unwrap(), book);
    std::fs::remove_file(&cache).unwrap();
    quiet(&["compare", "a.xlsx", "b.xlsx", "--format", "html", "-o", path]);
    assert!(std::fs::read_to_string(&cache).unwrap().starts_with("<!doctype html>"));
}

#[cfg(unix)]
#[test]
fn a_named_pipe_in_place_of_the_cache_is_left_alone() {
    use std::os::unix::fs::FileTypeExt as _;
    use std::process::Stdio;
    let fixture = Fixture::new();
    fixture.publish_version(NEWER);
    std::fs::create_dir_all(fixture.cache()).unwrap();
    assert!(Command::new("mkfifo").arg(fixture.cache_file()).status().unwrap().success());
    let finish = |mut command: Command| {
        let mut child = command.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let started = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if started.elapsed() > Duration::from_secs(20) {
                child.kill().unwrap();
                panic!("the check blocked on the cache");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        success(&child.wait_with_output().unwrap())
    };
    let envelope = finish(fixture.inspect());
    assert!(envelope.get("advisories").is_none(), "{envelope}");
    assert_eq!(fixture.requests(), 0, "nothing can be cached, so nothing is asked");
    let envelope = finish(fixture.command(&["version", "--check"]));
    let release = &envelope["result"]["release"];
    assert_eq!(release["comparison"], "newer");
    let problems = release["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{release}");
    assert!(problems[0].as_str().unwrap().contains("not a regular file"), "{release}");
    assert!(std::fs::metadata(fixture.cache_file()).unwrap().file_type().is_fifo(), "the pipe is not replaced");
}
