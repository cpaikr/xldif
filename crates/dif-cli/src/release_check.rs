//! Whether a newer release is published: cached, advisory, and never an
//! installer (`upgrade` installs, on request).
//!
//! The latest release's manifest is fetched from GitHub and what it says is
//! cached for a day; a failed request waits an hour. The comparison is made
//! again from the running version on every check, so a replaced executable is
//! compared correctly at once. Neither the request nor the cache holds
//! anything of the files a command read.
//!
//! What is said unasked is a known update and nothing else. Trouble with the
//! check shows only in what `version --check` reports, so a computer without
//! network access is not told so on every command.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::App;
use crate::http::{self, GetError};
use crate::release::{self, Release, TARGET, Version};

/// In a file of its own beside that of released versions, `-v1`, whose times
/// and fields differ.
const CACHE_FILE: &str = "release-check-v2.json";
/// Agents may run a tool many times an hour. A daily request keeps the traffic
/// negligible even when many computers share one address.
const REFRESH_INTERVAL_SECONDS: u64 = 24 * 60 * 60;
const RETRY_COOLDOWN_SECONDS: u64 = 60 * 60;
/// The most a refresh may add to a command, connection included.
const REFRESH_BUDGET: Duration = Duration::from_millis(1_500);
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
/// What is written is well under 1 KB; anything larger is not a cache.
const MAX_CACHE_BYTES: u64 = 64 << 10;

/// Whole seconds since the Unix epoch, written as RFC 3339 in UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
struct Timestamp(u64);

impl Timestamp {
    fn now() -> Self {
        Self(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_secs()))
    }

    /// Whether this is less than so many seconds before `now`. A time in the
    /// future is not trusted; it would otherwise hold refreshes off.
    fn within(self, now: Self, seconds: u64) -> bool {
        self <= now && now.0 - self.0 < seconds
    }
}

impl TryFrom<String> for Timestamp {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        let time = humantime::parse_rfc3339(&text).ok();
        time.and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|since| Self(since.as_secs()))
            .ok_or_else(|| format!("not a time: {text}"))
    }
}

impl From<Timestamp> for String {
    fn from(time: Timestamp) -> Self {
        humantime::format_rfc3339_seconds(SystemTime::UNIX_EPOCH + Duration::from_secs(time.0)).to_string()
    }
}

/// The latest stable release as observed at a time; `latest` is `None` when no
/// published release has a manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    observed_at: Timestamp,
    latest: Option<Latest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Latest {
    version: Version,
    /// Whether it has an archive for this platform.
    archive: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheRecord {
    target: Option<String>,
    /// The origin a debug build was pointed at, absent for GitHub: what a test
    /// server said must not answer for the real one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    evidence: Option<Evidence>,
    last_failure_at: Option<Timestamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Comparison {
    Newer,
    Equal,
    Ahead,
    NoStableRelease,
    Uncomparable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Freshness {
    Fresh,
    Stale,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Distribution {
    /// The release has this platform's archive, or this platform has none and
    /// builds from source, as every release can be.
    Complete,
    /// The release lacks the archive this platform installs from.
    IncompleteDistribution,
}

/// How the running version compares with the latest release: what `version
/// --check` reports, and an update advisory carries.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCheck {
    current_version: &'static str,
    target: Option<&'static str>,
    comparison: Option<Comparison>,
    latest_version: Option<Version>,
    release_url: Option<String>,
    archive_url: Option<String>,
    distribution: Option<Distribution>,
    freshness: Freshness,
    observed_at: Option<Timestamp>,
    age_seconds: Option<u64>,
    last_refresh_failed_at: Option<Timestamp>,
    problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Beside a command's result: asks at most once a day.
    Incidental,
    /// `version --check`: asks whatever the cache holds.
    Explicit,
}

struct Settings<'a> {
    app: &'a App,
    disabled: Option<String>,
    origin: String,
    /// False only for a debug build's local test origin.
    https_only: bool,
    cache_directory: Result<PathBuf, String>,
}

impl<'a> Settings<'a> {
    fn of(app: &'a App, mode: Mode) -> Self {
        let opt_out = app.variable("NO_UPDATE_CHECK");
        let opted_out = std::env::var_os(&opt_out).is_some_and(|value| !value.is_empty() && value != "0");
        let (origin, https_only) = release::origin(app);
        // Tests and trial runs stay offline.
        let unasked = cfg!(debug_assertions) && https_only && mode == Mode::Incidental;
        let disabled = if opted_out {
            Some(format!("release checks are disabled by {opt_out}"))
        } else {
            unasked.then(|| "development builds check for releases only when asked".to_owned())
        };
        Self { app, disabled, origin, https_only, cache_directory: cache_directory(app) }
    }

    fn test_origin(&self) -> Option<&str> {
        (!self.https_only).then_some(self.origin.as_str())
    }
}

fn cache_directory(app: &App) -> Result<PathBuf, String> {
    let name = app.variable("CACHE_DIR");
    if let Some(directory) = std::env::var_os(&name).filter(|value| !value.is_empty()) {
        let directory = PathBuf::from(directory);
        return if directory.is_absolute() {
            Ok(directory)
        } else {
            Err(format!("{name} must be an absolute directory path"))
        };
    }
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let directory = if cfg!(windows) {
        absolute("LOCALAPPDATA").map(|root| root.join(app.name).join("cache"))
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|root| root.join("Library/Caches").join(app.name))
    } else {
        absolute("XDG_CACHE_HOME")
            .or_else(|| absolute("HOME").map(|root| root.join(".cache")))
            .map(|root| root.join(app.name))
    };
    directory.ok_or_else(|| format!("no user cache directory is available; set {name}"))
}

/// The advisory to attach to a successful command's envelope, if any. `files`
/// are the files the command read or wrote: when one of them is the cache file
/// (a cache directory override pointed at the user's files), the check stays
/// away rather than replace it.
pub(crate) fn advisory(app: &App, files: &[PathBuf]) -> Option<Value> {
    let settings = Settings::of(app, Mode::Incidental);
    if settings.disabled.is_some() {
        return None;
    }
    if let Ok(directory) = &settings.cache_directory {
        let cache = directory.join(CACHE_FILE);
        // Comparing identities opens the cache, so only a regular file is
        // compared; `load` reports anything else without opening it.
        let regular = std::fs::metadata(&cache).is_ok_and(|metadata| metadata.is_file());
        if files
            .iter()
            .any(|file| file == &cache || (regular && same_file::is_same_file(file, &cache).unwrap_or(false)))
        {
            return None;
        }
    }
    settings.check(Mode::Incidental, Timestamp::now()).advisory(app)
}

/// The report for `version --check`; what went wrong is part of it.
pub fn explicit_check(app: &App) -> ReleaseCheck {
    Settings::of(app, Mode::Explicit).check(Mode::Explicit, Timestamp::now())
}

impl Settings<'_> {
    fn check(&self, mode: Mode, now: Timestamp) -> ReleaseCheck {
        if let Some(reason) = &self.disabled {
            return report(self.app, &CacheRecord::default(), now, vec![reason.clone()]);
        }
        let mut problems = Vec::new();
        let directory = match &self.cache_directory {
            Ok(directory) => Some(directory.as_path()),
            Err(problem) => {
                problems.push(problem.clone());
                None
            }
        };
        let mut record = directory
            .map(|directory| {
                self.load(directory).unwrap_or_else(|problem| {
                    problems.push(problem);
                    CacheRecord::default()
                })
            })
            .unwrap_or_default();
        if mode == Mode::Incidental && !refresh_due(&record, now) {
            return report(self.app, &record, now, problems);
        }
        // Record the attempt before any network work. It doubles as the
        // cooldown if this process dies while it waits, and proves that the
        // cache can be written: a check nobody asked for refreshes only then,
        // so a cache that cannot be written never turns every command into a
        // request.
        let attempt = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: self.test_origin().map(str::to_owned),
            evidence: record.evidence,
            last_failure_at: Some(now),
        };
        let saved = directory.is_some_and(|directory| {
            save(self.app, directory, &attempt).map_err(|problem| add(&mut problems, problem)).is_ok()
        });
        if saved || mode == Mode::Explicit {
            record = attempt;
            self.refresh(directory.filter(|_| saved), &mut record, &mut problems, now);
        }
        // The request took time, in which what is known may have become stale,
        // or another process may have saved something newer.
        report(self.app, &record, now.max(Timestamp::now()), problems)
    }

    fn refresh(&self, directory: Option<&Path>, record: &mut CacheRecord, problems: &mut Vec<String>, now: Timestamp) {
        let (app, https_only) = (*self.app, self.https_only);
        let url = format!("{}{}", self.origin, release::latest_manifest_path(self.app));
        match within_budget(move || fetch(&app, &url, https_only, now)) {
            Ok(evidence) => {
                record.evidence = Some(evidence);
                record.last_failure_at = None;
            }
            Err(problem) => {
                problems.push(problem);
                // Another process may have saved fresh evidence since this one
                // read the cache: keep it. It was observed after `now`, so it
                // is judged as of the time it was read.
                let read_at = now.max(Timestamp::now());
                if let Some(directory) = directory
                    && let Ok(current) = self.load(directory)
                    && has_fresh_evidence(&current, read_at)
                {
                    *record = current;
                    return;
                }
                // Otherwise the attempt has recorded `now` as the last failure.
            }
        }
        if let Some(directory) = directory
            && let Err(problem) = save(self.app, directory, record)
        {
            add(problems, problem);
        }
    }

    /// A cache that cannot be read is reported and treated as absent.
    fn load(&self, directory: &Path) -> Result<CacheRecord, String> {
        let path = directory.join(CACHE_FILE);
        require_regular(&path)?;
        let mut bytes = Vec::new();
        match std::fs::File::open(&path).and_then(|file| file.take(MAX_CACHE_BYTES + 1).read_to_end(&mut bytes)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(CacheRecord::default()),
            Err(error) => {
                return Err(format!("could not read the release check cache {} ({error})", path.display()));
            }
        }
        let small = bytes.len() as u64 <= MAX_CACHE_BYTES;
        let record: Option<CacheRecord> = small.then(|| serde_json::from_slice(&bytes).ok()).flatten();
        let record = record
            .ok_or_else(|| format!("ignored a corrupt release check cache {}; it will be replaced", path.display()))?;
        // What was seen for another platform or at another origin says nothing
        // about this one.
        let same = record.target.as_deref() == TARGET && record.origin.as_deref() == self.test_origin();
        Ok(if same { record } else { CacheRecord::default() })
    }
}

/// Asks on another thread and waits at most the budget. The request's own
/// timeout bounds the network, but not a DNS lookup or, on Windows, the
/// check whether a certificate was revoked. A thread left behind ends with
/// the process.
fn within_budget(ask: impl FnOnce() -> Result<Evidence, String> + Send + 'static) -> Result<Evidence, String> {
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name("release-check".to_owned())
        .spawn(move || _ = send.send(ask()))
        .map_err(|error| format!("the release check could not start: {error}"))?;
    receive.recv_timeout(REFRESH_BUDGET).unwrap_or_else(|error| {
        Err(match error {
            mpsc::RecvTimeoutError::Timeout => over_budget(),
            mpsc::RecvTimeoutError::Disconnected => "the release check stopped unexpectedly".to_owned(),
        })
    })
}

/// Adds a problem not already there: reading and writing the cache can fail
/// for the same reason.
fn add(problems: &mut Vec<String>, problem: String) {
    if !problems.contains(&problem) {
        problems.push(problem);
    }
}

fn has_fresh_evidence(record: &CacheRecord, now: Timestamp) -> bool {
    record.evidence.as_ref().is_some_and(|evidence| evidence.observed_at.within(now, REFRESH_INTERVAL_SECONDS))
}

fn refresh_due(record: &CacheRecord, now: Timestamp) -> bool {
    let cooling_down = record.last_failure_at.is_some_and(|at| at.within(now, RETRY_COOLDOWN_SECONDS));
    !has_fresh_evidence(record, now) && !cooling_down
}

fn report(app: &App, record: &CacheRecord, now: Timestamp, problems: Vec<String>) -> ReleaseCheck {
    let evidence = record.evidence.as_ref();
    let latest = evidence.and_then(|evidence| evidence.latest);
    let comparison = match Version::parse(app.version) {
        None => Some(Comparison::Uncomparable),
        Some(current) => evidence.map(|_| match latest.map(|latest| latest.version.cmp(&current)) {
            None => Comparison::NoStableRelease,
            Some(std::cmp::Ordering::Greater) => Comparison::Newer,
            Some(std::cmp::Ordering::Equal) => Comparison::Equal,
            Some(std::cmp::Ordering::Less) => Comparison::Ahead,
        }),
    };
    let freshness = match evidence {
        None => Freshness::Unavailable,
        Some(_) if has_fresh_evidence(record, now) => Freshness::Fresh,
        Some(_) => Freshness::Stale,
    };
    let (distribution, archive_url) = latest.map(|latest| distribution(app, latest, TARGET)).unzip();
    ReleaseCheck {
        current_version: app.version,
        target: TARGET,
        comparison,
        latest_version: latest.map(|latest| latest.version),
        release_url: latest.map(|latest| release::page(app, latest.version)),
        archive_url: archive_url.flatten(),
        distribution,
        freshness,
        observed_at: evidence.map(|evidence| evidence.observed_at),
        // A time in the future has no age.
        age_seconds: evidence.and_then(|evidence| now.0.checked_sub(evidence.observed_at.0)),
        last_refresh_failed_at: record.last_failure_at,
        problems,
    }
}

/// Whether a release has what a platform installs from, and where that is.
fn distribution(app: &App, latest: Latest, target: Option<&str>) -> (Distribution, Option<String>) {
    let archive = |target| format!("{}{}", release::GITHUB, release::archive_path(app, latest.version, target));
    match target {
        Some(target) if latest.archive => (Distribution::Complete, Some(archive(target))),
        Some(_) => (Distribution::IncompleteDistribution, None),
        None => (Distribution::Complete, None),
    }
}

impl ReleaseCheck {
    /// The one thing said unasked: that a newer release is known, and how to
    /// get it.
    fn advisory(&self, app: &App) -> Option<Value> {
        let archive_build = crate::upgrade::archive_target(app).is_some();
        let mut message = self.update_help(app, archive_build)?;
        if let (Freshness::Stale, Some(age)) = (self.freshness, self.age_seconds) {
            let days = age / 86_400;
            let unit = if days == 1 { "day" } else { "days" };
            let _ = write!(message, " (Checked {days} {unit} ago; newer releases may exist.)");
        }
        let mut check = serde_json::to_value(self).expect("release checks serialize");
        // Problems can name local paths (the user's profile): they belong to
        // `version --check`, not to every command's output.
        check.as_object_mut().expect("an object").remove("problems");
        Some(json!({"code": "update_available", "message": message, "check": check}))
    }

    /// How to update when a newer release is known, by the way this build was
    /// installed.
    fn update_help(&self, app: &App, archive_build: bool) -> Option<String> {
        let latest = self.latest_version.filter(|_| self.comparison == Some(Comparison::Newer))?;
        let App { name, version, .. } = app;
        let page = release::page(app, latest);
        Some(match (archive_build, self.distribution) {
            (true, Some(Distribution::IncompleteDistribution)) => format!(
                "{name} {latest} is available at {page}; this is {version}. It has no archive for this platform yet: keep this version until it does."
            ),
            (true, _) => {
                format!("{name} {latest} is available; this is {version}. Run `{name} upgrade` to install it.")
            }
            (false, _) => format!(
                "{name} {latest} is available at {page}; this is {version}, built from source. Update it with `{}`.",
                release::cargo_install(app, &latest.to_string())
            ),
        })
    }
}

/// What is said when the request took too long, whether its own timeout or the
/// wait for its thread noticed first.
fn over_budget() -> String {
    format!("the release manifest request exceeded {} ms", REFRESH_BUDGET.as_millis())
}

fn fetch(app: &App, url: &str, https_only: bool, now: Timestamp) -> Result<Evidence, String> {
    let manifest =
        http::get(app, url, https_only, REFRESH_BUDGET, MAX_MANIFEST_BYTES).map_err(|error| match error {
            GetError::Request => "the release manifest request failed".to_owned(),
            GetError::TimedOut => over_budget(),
            GetError::Status(status) => format!("the release manifest request returned HTTP {status}"),
            GetError::TooLarge => format!("the release manifest exceeds {MAX_MANIFEST_BYTES} bytes"),
            GetError::Interrupted => "the release manifest request was interrupted".to_owned(),
        })?;
    // GitHub answers 404 when no published release has a manifest.
    let latest = manifest
        .map(|manifest| {
            let release = Release::read(&manifest).map_err(|detail| format!("the latest release manifest {detail}"))?;
            let archive = TARGET.is_some_and(|target| release.archive(target).is_some());
            Ok::<_, String>(Latest { version: release.version, archive })
        })
        .transpose()?;
    Ok(Evidence { observed_at: now, latest })
}

/// Atomic replace: processes at once may refresh twice but never read half a
/// file. The temporary file's name is always a new one, so nothing else in the
/// directory is overwritten.
fn save(app: &App, directory: &Path, record: &CacheRecord) -> Result<(), String> {
    let path = directory.join(CACHE_FILE);
    require_regular(&path)?;
    let bytes = serde_json::to_vec(record).expect("cache records serialize");
    let replace = || {
        std::fs::create_dir_all(directory)?;
        let mut temporary = tempfile::Builder::new().prefix(&format!(".{}-", app.name)).tempfile_in(directory)?;
        temporary.write_all(&bytes)?;
        // Not `persist`: on Windows it fails while another process has the
        // cache open, which a rename does not.
        let temporary = temporary.into_temp_path();
        std::fs::rename(&temporary, &path)
    };
    replace().map_err(|error: std::io::Error| {
        format!("could not write the release check cache {} ({error})", path.display())
    })
}

/// Refuses a cache entry the tool did not make: opening a named pipe would
/// block, and saving would replace it. A missing entry is fine.
fn require_regular(path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => {
            Err(format!("ignored the release check cache {}: it is not a regular file", path.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TEST;

    const DAY: u64 = REFRESH_INTERVAL_SECONDS;
    const NOW: Timestamp = Timestamp(20_000 * DAY);
    /// Nothing listens on port 9 (discard): a request fails, at once or, where
    /// Windows retries a refused connection, at the budget.
    const ORIGIN: &str = "http://127.0.0.1:9";

    fn settings(cache_directory: Result<PathBuf, String>) -> Settings<'static> {
        Settings { app: &TEST, disabled: None, origin: ORIGIN.to_owned(), https_only: false, cache_directory }
    }

    fn at(directory: &tempfile::TempDir) -> Settings<'static> {
        settings(Ok(directory.path().to_owned()))
    }

    /// What `settings` cached so many seconds before `now`, `latest` being the
    /// version of the latest release.
    fn seen(now: Timestamp, seconds: u64, latest: Option<&str>) -> CacheRecord {
        let latest = latest.map(|version| Latest { version: Version::parse(version).unwrap(), archive: true });
        CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: Some(ORIGIN.to_owned()),
            evidence: Some(Evidence { observed_at: Timestamp(now.0 - seconds), latest }),
            last_failure_at: None,
        }
    }

    #[test]
    fn times_are_written_as_rfc_3339() {
        let time = Timestamp::try_from("2026-09-30T12:34:56Z".to_owned()).unwrap();
        assert_eq!(String::from(time), "2026-09-30T12:34:56Z");
        for bad in ["yesterday", "", "1900-01-01T00:00:00Z"] {
            assert!(Timestamp::try_from(bad.to_owned()).is_err(), "{bad}");
        }
    }

    #[test]
    fn freshness_and_comparison_are_separate_and_only_an_update_is_said() {
        let of = |seconds, latest| report(&TEST, &seen(NOW, seconds, latest), NOW, vec!["a path".to_owned()]);
        for (version, comparison) in [
            (Some("1.2.4"), Comparison::Newer),
            (Some("1.2.3"), Comparison::Equal),
            (Some("1.2.2"), Comparison::Ahead),
            (None, Comparison::NoStableRelease),
        ] {
            for (seconds, freshness) in [(60, Freshness::Fresh), (2 * DAY, Freshness::Stale)] {
                let check = of(seconds, version);
                assert_eq!((check.comparison, check.freshness), (Some(comparison), freshness), "{version:?}");
                assert_eq!(check.age_seconds, Some(seconds));
                assert_eq!(check.advisory(&TEST).is_some(), comparison == Comparison::Newer, "{version:?}");
            }
        }
        let advisory = of(2 * DAY, Some("1.2.4")).advisory(&TEST).unwrap();
        assert_eq!(advisory["code"], "update_available");
        assert_eq!(advisory["check"]["releaseUrl"], "https://github.com/cpaikr/tooldif/releases/tag/v1.2.4");
        assert!(advisory["check"].get("problems").is_none(), "{advisory}");
        let message = advisory["message"].as_str().unwrap();
        assert!(message.contains("tooldif 1.2.4 is available") && message.contains("Checked 2 days ago"), "{message}");

        let unknown = report(&TEST, &CacheRecord::default(), NOW, vec!["offline".to_owned()]);
        assert_eq!((unknown.comparison, unknown.freshness), (None, Freshness::Unavailable));
        assert!(unknown.advisory(&TEST).is_none(), "missing evidence shows only when asked for");
        let odd = App { version: "1.2.3-dev", ..TEST };
        let uncomparable = report(&odd, &seen(NOW, 60, Some("1.2.4")), NOW, Vec::new());
        assert_eq!(uncomparable.comparison, Some(Comparison::Uncomparable));
        assert!(uncomparable.advisory(&odd).is_none());
    }

    #[test]
    fn the_update_help_names_the_way_this_build_updates() {
        let mut check = report(&TEST, &seen(NOW, 60, Some("1.2.4")), NOW, Vec::new());
        let archive = check.update_help(&TEST, true).unwrap();
        assert!(archive.contains("Run `tooldif upgrade`") && !archive.contains("cargo"), "{archive}");
        let source = check.update_help(&TEST, false).unwrap();
        let command = "cargo install --locked --force --git https://github.com/cpaikr/tooldif --tag v1.2.4 tooldif-cli";
        assert!(source.contains(command) && !source.contains("tooldif upgrade"), "{source}");
        check.distribution = Some(Distribution::IncompleteDistribution);
        let incomplete = check.update_help(&TEST, true).unwrap();
        assert!(incomplete.contains("no archive for this platform yet"), "{incomplete}");
    }

    #[test]
    fn a_release_is_complete_where_the_platform_has_no_archive_to_miss() {
        let version = Version::parse("1.2.4").unwrap();
        let of = |archive, target| distribution(&TEST, Latest { version, archive }, target);
        let url =
            "https://github.com/cpaikr/tooldif/releases/download/v1.2.4/tooldif-v1.2.4-x86_64-pc-windows-msvc.zip";
        let windows = Some("x86_64-pc-windows-msvc");
        assert_eq!(of(true, windows), (Distribution::Complete, Some(url.to_owned())));
        assert_eq!(of(false, windows), (Distribution::IncompleteDistribution, None));
        assert_eq!(of(false, None), (Distribution::Complete, None));
    }

    /// What the request's own timeout does not bound: a DNS lookup, or a look
    /// at whether a certificate was revoked.
    #[test]
    fn a_command_waits_no_longer_than_the_budget() {
        let began = std::time::Instant::now();
        let late = within_budget(|| {
            std::thread::sleep(Duration::from_secs(20));
            Err("answered".to_owned())
        });
        assert_eq!(late, Err(over_budget()));
        assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    }

    #[test]
    fn a_refresh_waits_for_the_interval_and_after_a_failure() {
        let failed = |at| CacheRecord { last_failure_at: Some(Timestamp(at)), ..CacheRecord::default() };
        for (record, due) in [
            (CacheRecord::default(), true),
            (seen(NOW, DAY - 1, None), false),
            (seen(NOW, DAY, None), true),
            (failed(NOW.0 - RETRY_COOLDOWN_SECONDS + 1), false),
            (failed(NOW.0 - RETRY_COOLDOWN_SECONDS), true),
            // A time in the future would otherwise hold refreshes off.
            (seen(Timestamp(NOW.0 + 60), 0, None), true),
            (failed(NOW.0 + 60), true),
        ] {
            assert_eq!(refresh_due(&record, NOW), due, "{record:?}");
        }
    }

    #[test]
    fn only_a_small_cache_of_the_same_origin_and_target_is_read() {
        let directory = tempfile::tempdir().unwrap();
        let (path, settings) = (directory.path().join(CACHE_FILE), at(&directory));
        let load = || settings.load(directory.path());
        assert_eq!(load(), Ok(CacheRecord::default()));
        let saved = CacheRecord { last_failure_at: Some(NOW), ..seen(NOW, 60, Some("1.2.4")) };
        save(&TEST, directory.path(), &saved).unwrap();
        assert_eq!(load(), Ok(saved.clone()));
        for other in [
            CacheRecord { origin: None, ..saved.clone() },
            CacheRecord { target: Some("other".to_owned()), ..saved.clone() },
        ] {
            save(&TEST, directory.path(), &other).unwrap();
            assert_eq!(load(), Ok(CacheRecord::default()), "{other:?}");
        }
        std::fs::write(&path, "{\"evidence\":").unwrap();
        assert!(load().unwrap_err().contains("corrupt"));
        // One larger than any cache is not read whole, even if it parses.
        let mut padded = serde_json::to_vec(&saved).unwrap();
        padded.resize(usize::try_from(MAX_CACHE_BYTES).unwrap(), b' ');
        std::fs::write(&path, &padded).unwrap();
        assert_eq!(load(), Ok(saved.clone()));
        padded.push(b' ');
        std::fs::write(&path, &padded).unwrap();
        assert!(load().unwrap_err().contains("corrupt"));
        // What is not a regular file is neither opened nor replaced.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(load().unwrap_err().contains("not a regular file"));
        assert!(save(&TEST, directory.path(), &saved).unwrap_err().contains("not a regular file"));
        assert!(path.is_dir());
    }

    #[test]
    fn saving_touches_only_the_cache_and_replaces_one_being_read() {
        let directory = tempfile::tempdir().unwrap();
        // The name a process id alone would give the temporary file.
        let theirs = directory.path().join(format!("{CACHE_FILE}.{}.tmp", std::process::id()));
        std::fs::write(&theirs, "theirs").unwrap();
        save(&TEST, directory.path(), &seen(NOW, 60, None)).unwrap();
        // Another process may have the cache open at this moment.
        let reader = std::fs::File::open(directory.path().join(CACHE_FILE)).unwrap();
        let record = seen(NOW, 0, Some("1.2.4"));
        save(&TEST, directory.path(), &record).unwrap();
        drop(reader);
        assert_eq!(at(&directory).load(directory.path()), Ok(record));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "theirs");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2, "no temporary file stays");
    }

    #[test]
    fn evidence_that_expires_during_the_request_is_reported_stale() {
        let directory = tempfile::tempdir().unwrap();
        // The check began 10 seconds ago, when the evidence had 5 left.
        let began = Timestamp(Timestamp::now().0 - 10);
        save(&TEST, directory.path(), &seen(began, DAY - 5, None)).unwrap();
        let check = at(&directory).check(Mode::Explicit, began);
        assert_eq!(check.freshness, Freshness::Stale);
        assert_eq!(check.last_refresh_failed_at, Some(began), "the wait counts from the request");
    }

    #[test]
    fn a_failed_refresh_keeps_what_another_process_saved_meanwhile() {
        let directory = tempfile::tempdir().unwrap();
        let settings = at(&directory);
        let began = Timestamp(Timestamp::now().0 - 10);
        // Saved 5 seconds after this check read an empty cache.
        let theirs = seen(Timestamp(began.0 + 5), 0, Some("1.2.4"));
        save(&TEST, directory.path(), &theirs).unwrap();
        let mut record = CacheRecord { last_failure_at: Some(began), ..seen(began, 0, None) };
        record.evidence = None;
        let mut problems = Vec::new();
        settings.refresh(Some(directory.path()), &mut record, &mut problems, began);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(record, theirs);
        assert_eq!(settings.load(directory.path()), Ok(theirs), "the failure did not replace it");
    }

    #[test]
    fn a_disabled_check_touches_neither_cache_nor_network() {
        let directory = tempfile::tempdir().unwrap();
        let cache = directory.path().join("cache");
        let off = Settings { disabled: Some("off".to_owned()), ..settings(Ok(cache.clone())) };
        let check = off.check(Mode::Explicit, NOW);
        assert_eq!((check.freshness, check.problems), (Freshness::Unavailable, vec!["off".to_owned()]));
        assert!(!cache.exists());
    }

    #[test]
    fn without_a_cache_that_can_be_written_only_an_explicit_check_asks() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("not-a-directory");
        std::fs::write(&file, "file").unwrap();
        for unwritable in [Ok(file), Err("no cache directory".to_owned())] {
            let settings = settings(unwritable);
            let check = settings.check(Mode::Incidental, Timestamp::now());
            assert_eq!(check.last_refresh_failed_at, None, "no request: {:?}", check.problems);
            assert!(check.problems.iter().all(|problem| problem.contains("cache")), "{:?}", check.problems);
            let check = settings.check(Mode::Explicit, Timestamp::now());
            assert!(check.last_refresh_failed_at.is_some());
            assert!(check.problems.iter().any(|problem| problem.contains("request")), "{:?}", check.problems);
        }
    }
}
