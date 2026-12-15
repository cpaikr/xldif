//! Whether a newer xldif release is published: cached, advisory, never an
//! installer (`xldif upgrade`, in `upgrade.rs`, installs on request).
//!
//! The latest release's `release-manifest.json` is fetched through GitHub's
//! documented latest-release asset link, which is served by github.com and
//! the release asset host rather than the REST API, so the unauthenticated
//! API limit does not apply. GitHub's latest release is never a draft or a
//! prerelease. Evidence is cached for a day; a failed refresh waits an hour.
//! The comparison is recomputed from the running version on every check, so
//! replacing the executable takes effect at once.
//!
//! Only a version number goes out: the request carries no workbook data,
//! paths, or names.

use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CURRENT_VERSION: &str = crate::VERSION;

/// The release target this build is published as, if it is one.
pub const TARGET: Option<&str> = if cfg!(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")) {
    Some("x86_64-pc-windows-msvc")
} else {
    None
};

pub const REPOSITORY: &str = "https://github.com/cpaikr/xldif";
const RELEASE_ORIGIN: &str = "https://github.com";
pub const LATEST_MANIFEST_PATH: &str = "/cpaikr/xldif/releases/latest/download/release-manifest.json";
pub const RELEASE_PAGE_PREFIX: &str = "https://github.com/cpaikr/xldif/releases/tag/";
pub const DOWNLOAD_PATH_PREFIX: &str = "/cpaikr/xldif/releases/download/";
const RELEASE_DOWNLOAD_PREFIX: &str = "https://github.com/cpaikr/xldif/releases/download/";
const CACHE_FILE: &str = "release-check-v1.json";
const OPT_OUT: &str = "XLDIF_NO_UPDATE_CHECK";
const REFRESH_INTERVAL_SECONDS: i64 = 24 * 60 * 60;
const RETRY_COOLDOWN_SECONDS: i64 = 60 * 60;
/// The most a refresh may add to an invocation, connection included.
const REFRESH_BUDGET: Duration = Duration::from_millis(1_500);
const MAX_MANIFEST_BYTES: u64 = 64 << 10;

/// A plain `major.minor.patch` release version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            // No signs, no leading zeros, no pre-release or build suffix.
            let plain =
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) && (part == "0" || !part.starts_with('0'));
            plain.then(|| part.parse::<u64>().ok()).flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        Self::parse(&text).ok_or_else(|| format!("not a release version: {text}"))
    }
}

impl From<Version> for String {
    fn from(version: Version) -> Self {
        version.to_string()
    }
}

/// What `.github/workflows/release.yml` publishes as `release-manifest.json`.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    tag: String,
    targets: Vec<ManifestTarget>,
}

#[derive(Debug, Deserialize)]
struct ManifestTarget {
    target: String,
    archive: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    Newer,
    Equal,
    Ahead,
    NoStableRelease,
    Uncomparable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    Fresh,
    Stale,
    Unavailable,
}

/// The latest stable release as observed at a time (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    observed_at: i64,
    latest: Option<LatestRelease>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatestRelease {
    version: Version,
    url: String,
    /// This target's archive, when the release has one.
    archive_url: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CacheRecord {
    target: Option<String>,
    /// The release origin a debug build was pointed at, absent for GitHub:
    /// a test origin's evidence must not answer for the real one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    evidence: Option<Evidence>,
    last_failure_at: Option<i64>,
}

/// The release report: `xldif version --check` prints it, and an update
/// advisory carries it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseCheck {
    current_version: &'static str,
    target: Option<&'static str>,
    comparison: Option<Comparison>,
    latest_version: Option<Version>,
    release_url: Option<String>,
    archive_url: Option<String>,
    freshness: Freshness,
    age_seconds: Option<i64>,
    problems: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// After a successful command: quiet unless an update is known.
    Incidental,
    /// `xldif version --check`: always refreshes when due and reports problems.
    Explicit,
}

struct Settings {
    disabled: Option<String>,
    manifest_url: String,
    /// A debug build's test origin, recorded with the evidence it produced.
    origin: Option<String>,
    cache_directory: Result<PathBuf, String>,
}

impl Settings {
    fn from_environment(mode: Mode) -> Self {
        let opted_out = std::env::var_os(OPT_OUT).is_some_and(|v| !v.is_empty() && v != "0");
        let origin = release_origin(mode);
        let test_origin = origin.as_deref().filter(|o| *o != RELEASE_ORIGIN).map(str::to_owned);
        let disabled = if opted_out {
            Some(format!("release checks are disabled by {OPT_OUT}"))
        } else {
            origin.is_none().then(|| "development builds check for releases only when asked".to_owned())
        };
        Self {
            disabled,
            manifest_url: format!("{}{LATEST_MANIFEST_PATH}", origin.unwrap_or_default()),
            origin: test_origin,
            cache_directory: cache_directory(),
        }
    }
}

/// Where releases are looked up, or `None` when this invocation must not
/// look. Development builds (tests, `cargo run`) never check on their own,
/// so test suites and smoke runs stay offline; `XLDIF_RELEASE_ORIGIN` points
/// them at a test server instead, and is ignored by release builds.
fn release_origin(mode: Mode) -> Option<String> {
    if let Some(origin) = origin_override() {
        return Some(origin);
    }
    if cfg!(debug_assertions) && mode == Mode::Incidental {
        return None;
    }
    Some(RELEASE_ORIGIN.to_owned())
}

/// A debug build's local test origin from `XLDIF_RELEASE_ORIGIN`.
fn origin_override() -> Option<String> {
    std::env::var("XLDIF_RELEASE_ORIGIN")
        .ok()
        .filter(|origin| cfg!(debug_assertions) && !origin.is_empty())
        .map(|origin| origin.trim_end_matches('/').to_owned())
}

/// Where `xldif upgrade` looks for releases, and whether requests there must
/// stay on HTTPS (only a debug build's test origin is plain HTTP).
pub fn upgrade_origin() -> (String, bool) {
    origin_override().map_or_else(|| (RELEASE_ORIGIN.to_owned(), true), |origin| (origin, false))
}

fn cache_directory() -> Result<PathBuf, String> {
    if let Some(directory) = std::env::var_os("XLDIF_CACHE_DIR").filter(|v| !v.is_empty()) {
        let directory = PathBuf::from(directory);
        return if directory.is_absolute() {
            Ok(directory)
        } else {
            Err("XLDIF_CACHE_DIR must be an absolute directory path".to_owned())
        };
    }
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let directory = if cfg!(windows) {
        absolute("LOCALAPPDATA").map(|root| root.join("xldif").join("cache"))
    } else if cfg!(target_os = "macos") {
        absolute("HOME").map(|root| root.join("Library/Caches/xldif"))
    } else {
        absolute("XDG_CACHE_HOME")
            .map(|root| root.join("xldif"))
            .or_else(|| absolute("HOME").map(|root| root.join(".cache/xldif")))
    };
    directory.ok_or_else(|| "no user cache directory is available; set XLDIF_CACHE_DIR".to_owned())
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The advisory to attach to a successful command's envelope, if any.
/// `files` are the files the command read or wrote: when one of them is the
/// cache file (a cache directory override pointed at the user's files), the
/// check stays away rather than replace it.
pub fn incidental_advisory(files: &[PathBuf]) -> Option<Value> {
    let settings = Settings::from_environment(Mode::Incidental);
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
    run_check(&settings, Mode::Incidental, unix_now()).advisory()
}

/// The report for `xldif version --check`; evidence problems are part of it.
pub fn explicit_check() -> ReleaseCheck {
    run_check(&Settings::from_environment(Mode::Explicit), Mode::Explicit, unix_now())
}

fn run_check(settings: &Settings, mode: Mode, now: i64) -> ReleaseCheck {
    if let Some(reason) = &settings.disabled {
        return report(None, now, vec![reason.clone()]);
    }
    let mut problems = Vec::new();
    let directory = match &settings.cache_directory {
        Ok(directory) => Some(directory.as_path()),
        Err(problem) => {
            problems.push(problem.clone());
            None
        }
    };
    let mut record = directory
        .map(|directory| {
            load(directory, settings.origin.as_deref()).unwrap_or_else(|problem| {
                problems.push(problem);
                CacheRecord::default()
            })
        })
        .unwrap_or_default();
    // Asking explicitly skips the failure cooldown: the answer then says
    // why it could not tell, not just that it did not look.
    if refresh_due(&record, now) || (mode == Mode::Explicit && !has_fresh_evidence(&record, now)) {
        // Record the attempt before any network work. It doubles as the
        // failure cooldown if this process dies mid-refresh, and proves the
        // cache persists: incidental checks refresh only then, so a cache
        // that cannot be written never turns every invocation into a
        // request.
        let attempt = CacheRecord {
            target: TARGET.map(str::to_owned),
            origin: settings.origin.clone(),
            evidence: record.evidence.clone(),
            last_failure_at: Some(now),
        };
        let persisted = directory.is_some_and(|d| save(d, &attempt).map_err(|p| problems.push(p)).is_ok());
        if persisted || mode == Mode::Explicit {
            record = attempt;
            refresh(settings, directory.filter(|_| persisted), &mut record, &mut problems, now);
        }
    }
    // Report by the clock after any fetch: evidence another process saved
    // meanwhile is newer than `now` and would read as from the future.
    report(Some(&record), now.max(unix_now()), problems)
}

fn refresh(
    settings: &Settings,
    directory: Option<&Path>,
    record: &mut CacheRecord,
    problems: &mut Vec<String>,
    now: i64,
) {
    match fetch_within_budget(&settings.manifest_url, now) {
        Ok(evidence) => {
            record.evidence = Some(evidence);
            record.last_failure_at = None;
        }
        Err(problem) => {
            problems.push(problem);
            // A concurrent process may have saved fresh evidence since this
            // one loaded the cache; keep it rather than overwrite it. It was
            // observed during this fetch, so judge it by the clock now, not
            // by `now`, which would take it for a time in the future.
            let after = now.max(unix_now());
            if let Some(directory) = directory
                && let Ok(current) = load(directory, settings.origin.as_deref())
                && current.evidence.as_ref().is_some_and(|e| within(e.observed_at, after, REFRESH_INTERVAL_SECONDS))
            {
                *record = current;
                return;
            }
            // Otherwise the attempt already recorded `now` as the last failure.
        }
    }
    if let Some(directory) = directory
        && let Err(problem) = save(directory, record)
    {
        problems.push(problem);
    }
}

fn has_fresh_evidence(record: &CacheRecord, now: i64) -> bool {
    record.evidence.as_ref().is_some_and(|e| within(e.observed_at, now, REFRESH_INTERVAL_SECONDS))
}

fn refresh_due(record: &CacheRecord, now: i64) -> bool {
    let cooling_down = record.last_failure_at.is_some_and(|at| within(at, now, RETRY_COOLDOWN_SECONDS));
    !has_fresh_evidence(record, now) && !cooling_down
}

/// A time in the future is not trusted; it would otherwise suppress refreshes.
fn within(then: i64, now: i64, seconds: i64) -> bool {
    then <= now && now.saturating_sub(then) < seconds
}

fn report(record: Option<&CacheRecord>, now: i64, problems: Vec<String>) -> ReleaseCheck {
    let evidence = record.and_then(|r| r.evidence.as_ref());
    let latest = evidence.and_then(|e| e.latest.as_ref());
    let freshness = match evidence {
        None => Freshness::Unavailable,
        Some(e) if within(e.observed_at, now, REFRESH_INTERVAL_SECONDS) => Freshness::Fresh,
        Some(_) => Freshness::Stale,
    };
    let comparison = match Version::parse(CURRENT_VERSION) {
        None => Some(Comparison::Uncomparable),
        Some(current) => evidence.map(|e| match &e.latest {
            None => Comparison::NoStableRelease,
            Some(latest) => match latest.version.cmp(&current) {
                std::cmp::Ordering::Greater => Comparison::Newer,
                std::cmp::Ordering::Equal => Comparison::Equal,
                std::cmp::Ordering::Less => Comparison::Ahead,
            },
        }),
    };
    ReleaseCheck {
        current_version: CURRENT_VERSION,
        target: TARGET,
        comparison,
        latest_version: latest.map(|l| l.version),
        release_url: latest.map(|l| l.url.clone()),
        archive_url: latest.and_then(|l| l.archive_url.clone()),
        freshness,
        age_seconds: evidence.filter(|e| e.observed_at <= now).map(|e| now.saturating_sub(e.observed_at)),
        problems,
    }
}

impl ReleaseCheck {
    /// How to update, when a newer release is known: `xldif upgrade` for a
    /// release archive build, cargo for a source build.
    pub fn update_help(&self) -> Option<String> {
        self.update_help_for(crate::upgrade::archive_target().is_some())
    }

    fn update_help_for(&self, archive_build: bool) -> Option<String> {
        if self.comparison != Some(Comparison::Newer) {
            return None;
        }
        let latest = self.latest_version.map(|v| v.to_string()).unwrap_or_default();
        let url = self.release_url.as_deref().unwrap_or_default();
        Some(match (archive_build, &self.archive_url) {
            (true, Some(_)) => {
                format!("xldif {latest} is available; this is {CURRENT_VERSION}. Run `xldif upgrade` to install it.")
            }
            (true, None) => format!(
                "xldif {latest} is available at {url}; this is {CURRENT_VERSION}. It has no archive for this platform yet: keep this version until it does."
            ),
            (false, _) => format!(
                "xldif {latest} is available at {url}; this is {CURRENT_VERSION}, built from source. Update it with `cargo install --locked --force --git {REPOSITORY} --tag v{latest} xldif-cli`."
            ),
        })
    }

    /// The one advisory an incidental check adds: only a known update.
    /// Missing or stale evidence stays silent here, so a machine without
    /// network access is not told so on every command; `xldif version
    /// --check` reports it.
    fn advisory(&self) -> Option<Value> {
        let mut message = self.update_help()?;
        if let (Freshness::Stale, Some(age)) = (self.freshness, self.age_seconds) {
            let days = age / 86_400;
            let unit = if days == 1 { "day" } else { "days" };
            let _ = write!(message, " (Checked {days} {unit} ago; newer releases may exist.)");
        }
        let mut check = serde_json::to_value(self).expect("release checks serialize");
        // Cache problems name local paths (the user's profile); they belong
        // to `xldif version --check`, not to every command's output.
        check.as_object_mut().expect("an object").remove("problems");
        Some(json!({"code": "update_available", "message": message, "check": check}))
    }
}

/// `fetch_evidence` on a worker thread, abandoned at the budget. ureq's own
/// timeout bounds the network, but not certificate revocation checks on
/// Windows, which may wait seconds on a network that drops them. An
/// abandoned thread ends with the process.
fn fetch_within_budget(manifest_url: &str, now: i64) -> Result<Evidence, String> {
    let (send, receive) = std::sync::mpsc::channel();
    let url = manifest_url.to_owned();
    std::thread::spawn(move || {
        let _ = send.send(fetch_evidence(&url, now));
    });
    match receive.recv_timeout(REFRESH_BUDGET) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(over_budget()),
        // The worker panicked; the process-wide hook kept stderr empty.
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err("the release check failed".to_owned()),
    }
}

fn over_budget() -> String {
    format!("the release manifest request exceeded {} ms", REFRESH_BUDGET.as_millis())
}

fn fetch_evidence(manifest_url: &str, now: i64) -> Result<Evidence, String> {
    // Never follow a redirect off TLS; only test origins are plain HTTP.
    let agent = crate::http::agent(!cfg!(debug_assertions), REFRESH_BUDGET);
    let mut response = agent.get(manifest_url).call().map_err(|e| match e {
        ureq::Error::Timeout(_) => over_budget(),
        e => format!("the release manifest request failed: {e}"),
    })?;
    // GitHub answers 404 when no published release provides a manifest.
    if response.status() == 404 {
        return Ok(Evidence { observed_at: now, latest: None });
    }
    if !response.status().is_success() {
        return Err(format!("the release manifest request returned HTTP {}", response.status().as_u16()));
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_MANIFEST_BYTES)
        .read_to_vec()
        .map_err(|e| format!("the release manifest could not be read: {e}"))?;
    let manifest: Manifest = serde_json::from_slice(&body)
        .map_err(|_| "the latest release manifest is not valid release-manifest JSON".to_owned())?;
    Ok(Evidence { observed_at: now, latest: Some(assess(&manifest, TARGET)?) })
}

fn assess(manifest: &Manifest, target: Option<&str>) -> Result<LatestRelease, String> {
    let version = Version::parse(&manifest.version)
        .filter(|v| manifest.tag == format!("v{v}"))
        .ok_or_else(|| "the latest release manifest does not name a stable v<version> release".to_owned())?;
    let archive = manifest.targets.iter().find(|t| Some(t.target.as_str()) == target);
    Ok(LatestRelease {
        version,
        url: format!("{RELEASE_PAGE_PREFIX}{}", manifest.tag),
        archive_url: archive.map(|t| format!("{RELEASE_DOWNLOAD_PREFIX}{}/{}", manifest.tag, t.archive)),
    })
}

/// An unreadable or corrupt cache is reported and treated as absent.
fn load(directory: &Path, origin: Option<&str>) -> Result<CacheRecord, String> {
    let path = directory.join(CACHE_FILE);
    // Only a regular file is read: opening a named pipe would block.
    if std::fs::metadata(&path).is_ok_and(|metadata| !metadata.is_file()) {
        return Err(format!("ignored the release check cache {}: it is not a regular file", path.display()));
    }
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CacheRecord::default()),
        Err(_) => return Err(format!("could not read the release check cache {}", path.display())),
    };
    let record: CacheRecord = serde_json::from_slice(&bytes)
        .map_err(|_| format!("ignored a corrupt release check cache {}; it will be replaced", path.display()))?;
    // Evidence assessed for another target or origin says nothing about this
    // one.
    Ok(if record.target.as_deref() == TARGET && record.origin.as_deref() == origin {
        record
    } else {
        CacheRecord::default()
    })
}

/// Atomic replace: concurrent processes may refresh redundantly but never
/// read a partial file.
fn save(directory: &Path, record: &CacheRecord) -> Result<(), String> {
    let path = directory.join(CACHE_FILE);
    let temporary = directory.join(format!("{CACHE_FILE}.{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec(record).expect("cache records serialize");
    let result = std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(&temporary, bytes))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result.map_err(|_| format!("could not write the release check cache {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str, tag: &str, target: &str) -> Manifest {
        Manifest {
            version: version.to_owned(),
            tag: tag.to_owned(),
            targets: vec![ManifestTarget { target: target.to_owned(), archive: format!("xldif-{tag}-{target}.zip") }],
        }
    }

    #[test]
    fn versions_order_numerically_and_reject_other_identities() {
        assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
        assert_eq!(Version::parse("1.2.3").map(|v| v.to_string()).as_deref(), Some("1.2.3"));
        for bad in ["1.2", "1.2.3.4", "1.2.3-rc.1", "01.2.3", "+1.2.3", "", "v1.2.3"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version::parse(CURRENT_VERSION).is_some(), "the workspace version is a plain release");
    }

    #[test]
    fn a_manifest_names_a_stable_tag_and_this_targets_archive() {
        let release =
            assess(&manifest("0.2.0", "v0.2.0", "x86_64-pc-windows-msvc"), Some("x86_64-pc-windows-msvc")).unwrap();
        assert_eq!(release.url, "https://github.com/cpaikr/xldif/releases/tag/v0.2.0");
        assert_eq!(
            release.archive_url.as_deref(),
            Some("https://github.com/cpaikr/xldif/releases/download/v0.2.0/xldif-v0.2.0-x86_64-pc-windows-msvc.zip")
        );
        assert_eq!(assess(&manifest("0.2.0", "v0.2.0", "x86_64-pc-windows-msvc"), None).unwrap().archive_url, None);
        assert!(assess(&manifest("0.2.0", "v0.3.0", "t"), None).is_err());
        assert!(assess(&manifest("0.2.0-rc.1", "v0.2.0-rc.1", "t"), None).is_err());
    }

    #[test]
    fn the_manifest_release_yml_writes_parses() {
        // The shape the "Write the release manifest" step produces, and the
        // shape v0.1.0 published before it carried digests.
        let current = r#"{"version":"0.0.2","tag":"v0.0.2","sourceRevision":"abc123","targets":[{"target":"x86_64-pc-windows-msvc","archive":"xldif-v0.0.2-x86_64-pc-windows-msvc.zip","sha256":"98ea6e4f216f2fb4b69fff9b3a44842c38686ca685f3f55dc48c5d3fb1107be4"}]}"#;
        let first = r#"{"version":"0.0.2","tag":"v0.0.2","targets":[{"target":"x86_64-pc-windows-msvc","archive":"xldif-v0.0.2-x86_64-pc-windows-msvc.zip"}]}"#;
        for text in [current, first] {
            let manifest: Manifest = serde_json::from_str(text).unwrap();
            let release = assess(&manifest, Some("x86_64-pc-windows-msvc")).unwrap();
            assert_eq!(release.version, Version(0, 0, 2));
            assert!(release.archive_url.unwrap().ends_with("/v0.0.2/xldif-v0.0.2-x86_64-pc-windows-msvc.zip"));
        }
    }

    fn record(observed_at: i64, version: Option<&str>) -> CacheRecord {
        CacheRecord {
            target: TARGET.map(str::to_owned),
            evidence: Some(Evidence {
                observed_at,
                latest: version.map(|v| LatestRelease {
                    version: Version::parse(v).unwrap(),
                    url: format!("{RELEASE_PAGE_PREFIX}v{v}"),
                    archive_url: Some("https://example.invalid/a.zip".to_owned()),
                }),
            }),
            ..CacheRecord::default()
        }
    }

    #[test]
    fn freshness_and_comparison_are_separate() {
        let now = 10 * REFRESH_INTERVAL_SECONDS;
        let fresh = report(Some(&record(now - 60, Some("999.0.0"))), now, vec![]);
        assert_eq!((fresh.comparison, fresh.freshness), (Some(Comparison::Newer), Freshness::Fresh));
        assert_eq!(fresh.advisory().unwrap()["code"], "update_available");

        let stale = report(Some(&record(now - 2 * REFRESH_INTERVAL_SECONDS, Some("999.0.0"))), now, vec![]);
        assert_eq!(stale.freshness, Freshness::Stale);
        let advisory = stale.advisory().unwrap();
        assert!(advisory["message"].as_str().unwrap().contains("Checked 2 days ago"));
        assert!(advisory["check"].get("problems").is_none());

        let equal = report(Some(&record(now, Some(CURRENT_VERSION))), now, vec![]);
        assert_eq!(equal.comparison, Some(Comparison::Equal));
        assert!(equal.advisory().is_none());

        let ahead = report(Some(&record(now, Some("0.0.0"))), now, vec![]);
        assert_eq!(ahead.comparison, Some(Comparison::Ahead));
        assert!(ahead.advisory().is_none());

        let none = report(Some(&record(now, None)), now, vec![]);
        assert_eq!(none.comparison, Some(Comparison::NoStableRelease));
        assert!(none.advisory().is_none());

        let unavailable = report(None, now, vec!["offline".to_owned()]);
        assert_eq!((unavailable.comparison, unavailable.freshness), (None, Freshness::Unavailable));
        assert!(unavailable.advisory().is_none(), "missing evidence is reported only when asked");
    }

    #[test]
    fn the_update_help_names_the_way_this_build_updates() {
        let now = 10 * REFRESH_INTERVAL_SECONDS;
        let newer = report(Some(&record(now, Some("999.0.0"))), now, vec![]);
        let archive = newer.update_help_for(true).unwrap();
        assert!(archive.starts_with("xldif 999.0.0 is available") && archive.contains("`xldif upgrade`"), "{archive}");
        let source = newer.update_help_for(false).unwrap();
        assert!(
            source.contains("cargo install --locked --force --git") && source.contains("--tag v999.0.0"),
            "{source}"
        );
        let incomplete =
            LatestRelease { archive_url: None, ..record(now, Some("999.0.0")).evidence.unwrap().latest.unwrap() };
        let mut record = record(now, None);
        record.evidence.as_mut().unwrap().latest = Some(incomplete);
        let incomplete = report(Some(&record), now, vec![]).update_help_for(true).unwrap();
        assert!(incomplete.contains("no archive for this platform yet"), "{incomplete}");
    }

    #[test]
    fn refresh_waits_for_the_interval_and_the_failure_cooldown() {
        let now = 10 * REFRESH_INTERVAL_SECONDS;
        assert!(refresh_due(&CacheRecord::default(), now));
        assert!(!refresh_due(&record(now - 60, None), now));
        assert!(refresh_due(&record(now - REFRESH_INTERVAL_SECONDS, None), now));
        let failed = CacheRecord { last_failure_at: Some(now - 60), ..CacheRecord::default() };
        assert!(!refresh_due(&failed, now));
        let cooled = CacheRecord { last_failure_at: Some(now - RETRY_COOLDOWN_SECONDS), ..CacheRecord::default() };
        assert!(refresh_due(&cooled, now));
        // A future timestamp does not hold refreshes off, and no timestamp
        // overflows the arithmetic.
        assert!(refresh_due(&record(now + 60, None), now));
        assert!(refresh_due(&record(i64::MIN, None), now));
        assert_eq!(report(Some(&record(i64::MIN, Some("1.0.0"))), now, vec![]).freshness, Freshness::Stale);
    }

    #[test]
    fn evidence_saved_during_a_failed_fetch_is_kept_and_reported_fresh() {
        let directory = std::env::temp_dir().join(format!("xldif-release-concurrent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        // This check started at `started`; another process saved evidence a
        // few seconds later, while this one's fetch was failing.
        let started = unix_now() - 10;
        let saved = record(started + 5, Some("1.2.3"));
        save(&directory, &saved).unwrap();
        let settings = Settings {
            disabled: None,
            // Not a URL: the fetch fails at once.
            manifest_url: "http://[::1".to_owned(),
            origin: None,
            cache_directory: Ok(directory.clone()),
        };
        let check = run_check(&settings, Mode::Explicit, started);
        assert_eq!(check.freshness, Freshness::Fresh);
        assert_eq!(check.latest_version, Version::parse("1.2.3"));
        assert!(check.age_seconds.is_some_and(|age| age >= 5));
        assert_eq!(load(&directory, None).unwrap().evidence, saved.evidence);

        // `refresh` itself: this process loaded no evidence and recorded its
        // attempt; the other process's save lands while the fetch runs.
        let attempt =
            CacheRecord { target: TARGET.map(str::to_owned), last_failure_at: Some(started), ..CacheRecord::default() };
        save(&directory, &saved).unwrap();
        let (mut record, mut problems) = (attempt, Vec::new());
        refresh(&settings, Some(&directory), &mut record, &mut problems, started);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(record.evidence, saved.evidence);
        assert_eq!(load(&directory, None).unwrap(), saved, "the failure did not overwrite it");
        assert_eq!(report(Some(&record), started.max(unix_now()), problems).freshness, Freshness::Fresh);
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_corrupt_cache_is_a_problem_and_saves_round_trip() {
        let directory = std::env::temp_dir().join(format!("xldif-release-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(load(&directory, None).unwrap(), CacheRecord::default());
        let saved = record(42, Some("1.2.3"));
        save(&directory, &saved).unwrap();
        assert_eq!(load(&directory, None).unwrap(), saved);
        std::fs::write(directory.join(CACHE_FILE), b"{not json").unwrap();
        assert!(load(&directory, None).unwrap_err().contains("corrupt"));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn evidence_from_a_test_origin_does_not_answer_for_github() {
        let directory = std::env::temp_dir().join(format!("xldif-release-origin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let saved = CacheRecord { origin: Some("http://127.0.0.1:1".to_owned()), ..record(42, Some("1.2.3")) };
        save(&directory, &saved).unwrap();
        assert_eq!(load(&directory, Some("http://127.0.0.1:1")).unwrap(), saved);
        assert_eq!(load(&directory, None).unwrap(), CacheRecord::default());
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn a_cache_that_is_not_a_regular_file_is_not_read() {
        let directory = std::env::temp_dir().join(format!("xldif-release-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join(CACHE_FILE)).unwrap();
        assert!(load(&directory, None).unwrap_err().contains("not a regular file"));
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
