//! `xldif upgrade` as an external process: a copied test executable, posing as
//! an older release archive build, upgrades itself from a local release origin.
//!
//! The origin and the pose (`XLDIF_RELEASE_ORIGIN`,
//! `XLDIF_FIXTURE_ARCHIVE_TARGET`, `XLDIF_FIXTURE_VERSION`) are honored by debug
//! builds only, so these tests run only in debug builds.
#![cfg(debug_assertions)]

mod common;

use std::env::consts::EXE_SUFFIX;
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest as _, Sha256};

use common::{Answer, CURRENT, DEAD_PROXY, LATEST_MANIFEST, Origin, TARGET, manifest};

const OLDER: &str = "0.0.0";
const NEWER: &str = "999.0.0";

/// A release origin and a copied xldif in a folder of its own.
struct Fixture {
    origin: Origin,
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_xldif"), directory.path().join(format!("xldif{EXE_SUFFIX}"))).unwrap();
        Self { origin: Origin::start(), directory }
    }

    fn executable(&self) -> PathBuf {
        self.directory.path().join(format!("xldif{EXE_SUFFIX}"))
    }

    fn installed(&self) -> Vec<u8> {
        std::fs::read(self.executable()).unwrap()
    }

    /// Publishes `version` with an archive that holds `executable`; `sha256`
    /// replaces the archive's true digest when given.
    fn publish(&self, version: &str, executable: &[u8], sha256: Option<&str>) {
        let name = format!("xldif-v{version}-{TARGET}");
        let archive = archive(&name, executable);
        let digest = sha256.map_or_else(|| sha256_hex(&archive), str::to_owned);
        self.origin.answer(LATEST_MANIFEST, Answer::Body(manifest(version, &[(TARGET, &digest)])));
        self.origin.answer(&format!("/cpaikr/xldif/releases/download/v{version}/{name}.zip"), Answer::Body(archive));
    }

    /// Runs the copied xldif posing as `version` of a release archive build, or
    /// as a source build when `version` is `None`.
    fn run(&self, version: Option<&str>, args: &[&str]) -> Output {
        self.run_as(&self.executable(), version, args)
    }

    /// As [`Self::run`], started by the name `executable`.
    fn run_as(&self, executable: &Path, version: Option<&str>, args: &[&str]) -> Output {
        let mut command = Command::new(executable);
        command
            .args(args)
            .current_dir(self.directory.path())
            .env("XLDIF_RELEASE_ORIGIN", &self.origin.address)
            .env("XLDIF_CACHE_DIR", self.directory.path().join("cache"))
            .env("XLDIF_NO_UPDATE_CHECK", "1")
            .env(DEAD_PROXY.0, DEAD_PROXY.1)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env_remove("XLDIF_FIXTURE_ARCHIVE_TARGET")
            .env_remove("XLDIF_FIXTURE_VERSION");
        if let Some(version) = version {
            command.env("XLDIF_FIXTURE_ARCHIVE_TARGET", TARGET).env("XLDIF_FIXTURE_VERSION", version);
        }
        // Linux refuses to run a file while another test's child, forked as it
        // was being copied, still holds it open for writing (ETXTBSY); that
        // clears within moments.
        for _ in 0..50 {
            match command.output() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                result => return result.unwrap(),
            }
        }
        command.output().unwrap()
    }

    fn downloads(&self) -> usize {
        self.origin.requests("/releases/download/")
    }

    /// The files upgrades leave beside the executable, but for the lock.
    fn leftovers(&self) -> Vec<String> {
        let kept = [format!("xldif{EXE_SUFFIX}"), ".xldif-upgrade.lock".to_owned()];
        let entries = std::fs::read_dir(self.directory.path()).unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.filter(|name| !kept.contains(name)).collect()
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").unwrap();
        hex
    })
}

/// The files the release workflow packs, as its Package step lists and checks
/// them.
fn packed_files() -> Vec<&'static str> {
    let workflow = include_str!("../../../.github/workflows/release.yml");
    let files = workflow.lines().find_map(|line| line.trim().strip_prefix("files=(")?.strip_suffix(')'));
    files.expect("the Package step lists its files").split_whitespace().collect()
}

/// A release archive as the workflow packs it, with a document no release has
/// yet: a later one may add it.
fn archive(root: &str, executable: &[u8]) -> Vec<u8> {
    let options = zip::write::SimpleFileOptions::default();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer.add_directory(format!("{root}/"), options).unwrap();
    for name in packed_files().into_iter().chain(["CHANGELOG.md"]) {
        writer.start_file(format!("{root}/{name}"), options).unwrap();
        writer.write_all(if name == "xldif.exe" { executable } else { b"document" }).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The test executable with bytes appended, which still runs and reports this
/// version but is distinguishable from the installed copy.
fn new_executable() -> Vec<u8> {
    let mut bytes = std::fs::read(env!("CARGO_BIN_EXE_xldif")).unwrap();
    bytes.extend_from_slice(b"xldif-upgrade-fixture");
    bytes
}

fn envelope(output: &Output, ok: bool) -> Value {
    assert_eq!(output.status.success(), ok, "{}", String::from_utf8_lossy(&output.stdout));
    assert!(output.stderr.is_empty(), "{}", String::from_utf8_lossy(&output.stderr));
    let value: Value = serde_json::from_slice(&output.stdout).expect("one JSON envelope");
    assert_eq!((&value["ok"], &value["command"]), (&Value::Bool(ok), &Value::from("upgrade")));
    value
}

/// xldif 0.2.0 to 0.4.1 upgrade only to an archive of exactly these files.
#[test]
fn the_release_workflow_packs_what_released_versions_accept() {
    assert_eq!(packed_files(), ["xldif.exe", "README.md", "LICENSE.md"]);
}

#[test]
fn upgrade_replaces_the_running_executable_after_verifying_it() {
    let fixture = Fixture::new();
    let installed = fixture.installed();
    let new = new_executable();
    fixture.publish(CURRENT, &new, None);
    std::fs::write(fixture.directory.path().join(".xldif-old-1.exe"), "left").unwrap();

    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "update_available");
    assert_eq!(check["result"]["currentVersion"], OLDER);
    assert_eq!(check["result"]["latestVersion"], CURRENT);
    assert_eq!(check["result"]["target"], TARGET);
    assert_eq!(fixture.downloads(), 0, "--check downloads no archive");
    assert_eq!(fixture.installed(), installed);
    assert!(!fixture.directory.path().join(".xldif-upgrade.lock").exists(), "--check writes nothing");
    assert_eq!(fixture.leftovers(), [".xldif-old-1.exe"], "--check removes nothing");

    let upgraded = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
    assert_eq!(upgraded["result"]["releaseUrl"], format!("https://github.com/cpaikr/xldif/releases/tag/v{CURRENT}"));
    assert_eq!(fixture.installed(), new);
    // Windows keeps the replaced image until a later upgrade removes it.
    let only_a_backup = |names: Vec<String>| {
        assert!(names.len() <= usize::from(cfg!(windows)), "{names:?}");
        assert!(names.iter().all(|name| name.starts_with(".xldif-old-")), "{names:?}");
    };
    only_a_backup(fixture.leftovers());

    // The replaced executable runs, and a later upgrade removes leftovers, also
    // those of releases that staged under another name.
    std::fs::write(fixture.directory.path().join(".xldif-new-1.exe"), "left").unwrap();
    let again = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(again["result"]["status"], "upgraded");
    only_a_backup(fixture.leftovers());

    let current = envelope(&fixture.run(Some(CURRENT), &["upgrade"]), true);
    assert_eq!(current["result"]["status"], "up_to_date");
    // The replaced image no longer runs, so even an upgrade with nothing to
    // install removes it.
    assert_eq!(fixture.leftovers(), [""; 0]);
    let ahead = envelope(&fixture.run(Some(NEWER), &["upgrade"]), true);
    assert_eq!(ahead["result"]["status"], "ahead");
}

#[test]
fn an_upgrade_started_through_a_link_replaces_the_file_it_leads_to() {
    let fixture = Fixture::new();
    let new = new_executable();
    fixture.publish(CURRENT, &new, None);
    let elsewhere = tempfile::tempdir().unwrap();
    let link = elsewhere.path().join(format!("xldif{EXE_SUFFIX}"));
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(fixture.executable(), &link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(fixture.executable(), &link);
    if cfg!(windows) && made.is_err() {
        eprintln!("skipped: this account may not create symbolic links");
        return;
    }
    made.unwrap();
    let upgraded = envelope(&fixture.run_as(&link, Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink(), "the link stays");
    assert_eq!(fixture.installed(), new);
    assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 1, "nothing is left beside the link");
}

/// An upgrade that was cut off between its two moves left these and no xldif.
#[test]
fn a_file_an_upgrade_left_behind_is_not_upgraded_in_its_place() {
    let fixture = Fixture::new();
    fixture.publish(CURRENT, &new_executable(), None);
    let left = [format!(".xldif-old-1{EXE_SUFFIX}"), ".xnew.exe".to_owned(), ".xldif-new-1.exe".to_owned()];
    for name in &left {
        std::fs::copy(fixture.executable(), fixture.directory.path().join(name)).unwrap();
    }
    std::fs::remove_file(fixture.executable()).unwrap();
    for name in &left {
        let started = fixture.directory.path().join(name);
        for args in [&["upgrade"][..], &["upgrade", "--check"]] {
            let refused = envelope(&fixture.run_as(&started, Some(OLDER), args), false);
            assert_eq!(refused["error"]["code"], "upgrade_recovery_required", "{refused}");
            let hint = refused["error"]["hint"].as_str().unwrap();
            assert!(hint.contains(&format!("{name} to it first")), "{hint}");
        }
    }
    assert_eq!(fixture.origin.heads().len(), 0);
    let mut kept = fixture.leftovers();
    kept.sort();
    assert_eq!(kept, [".xldif-new-1.exe", &left[0], ".xnew.exe"], "nothing was removed");

    std::fs::rename(fixture.directory.path().join(&left[0]), fixture.executable()).unwrap();
    let upgraded = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
    assert_eq!(fixture.installed(), new_executable());
}

#[test]
fn a_failed_verification_leaves_the_installation_unchanged() {
    let fixture = Fixture::new();
    let installed = fixture.installed();
    let refused = |version: &str, executable: &[u8], sha256: Option<&str>, why: &str| {
        fixture.publish(version, executable, sha256);
        let envelope = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
        assert_eq!(envelope["error"]["code"], "verification_failed", "{why}");
        assert!(envelope["error"]["message"].as_str().unwrap().contains(why), "{envelope}");
        assert_eq!(fixture.installed(), installed, "{why}");
        assert_eq!(fixture.leftovers(), [""; 0], "{why}");
    };
    refused(CURRENT, &new_executable(), Some(&"0".repeat(64)), "does not match the release's SHA-256");
    // The archive's executable reports this version, not the release's.
    refused(NEWER, &new_executable(), None, "does not report xldif 999.0.0");
    // The digest matches, but the file is no program.
    refused(CURRENT, b"not a program", None, "the downloaded executable");
}

#[test]
fn a_second_upgrade_in_the_same_folder_is_refused_before_any_request() {
    let fixture = Fixture::new();
    let installed = fixture.installed();
    fixture.publish(CURRENT, &new_executable(), None);
    let lock = std::fs::File::create(fixture.directory.path().join(".xldif-upgrade.lock")).unwrap();
    lock.lock().unwrap();
    let refused = envelope(&fixture.run(Some(OLDER), &["upgrade"]), false);
    assert_eq!(refused["error"]["code"], "upgrade_in_progress");
    assert_eq!(fixture.origin.heads().len(), 0);
    assert_eq!(fixture.installed(), installed);
    // --check changes nothing, so it needs no lock.
    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "update_available");
    // The lock goes with its holder; the file it left does not block.
    drop(lock);
    let upgraded = envelope(&fixture.run(Some(OLDER), &["upgrade"]), true);
    assert_eq!(upgraded["result"]["status"], "upgraded");
}

#[test]
fn a_release_that_cannot_be_installed_is_refused() {
    let fixture = Fixture::new();
    let failed = |args: &[&str], code: &str| {
        let envelope = envelope(&fixture.run(Some(OLDER), args), false);
        assert_eq!(envelope["error"]["code"], code, "{envelope}");
    };
    failed(&["upgrade", "--check"], "release_unavailable");
    let latest = |manifest: Vec<u8>| fixture.origin.answer(LATEST_MANIFEST, Answer::Body(manifest));
    // No archive for this target.
    latest(manifest(CURRENT, &[("aarch64-apple-darwin", &"0".repeat(64))]));
    let check = envelope(&fixture.run(Some(OLDER), &["upgrade", "--check"]), true);
    assert_eq!(check["result"]["status"], "incomplete_distribution");
    failed(&["upgrade"], "release_incomplete");
    // No digest to verify one by, as in xldif's first release.
    latest(manifest(CURRENT, &[(TARGET, "")]));
    failed(&["upgrade", "--check"], "release_invalid");
    failed(&["upgrade"], "release_invalid");
    latest(b"{}".to_vec());
    failed(&["upgrade"], "release_invalid");
    assert_eq!(fixture.downloads(), 0);
    // Listed, but not there.
    latest(manifest(CURRENT, &[(TARGET, &"0".repeat(64))]));
    failed(&["upgrade"], "release_invalid");
    assert_eq!(fixture.downloads(), 1);
}

#[test]
fn a_source_build_never_replaces_itself_or_asks_github() {
    let fixture = Fixture::new();
    fixture.publish(CURRENT, &new_executable(), None);
    for args in [&["upgrade"][..], &["upgrade", "--check"]] {
        let output = envelope(&fixture.run(None, args), false);
        assert_eq!(output["error"]["code"], "unmanaged_installation");
        assert!(output["error"]["hint"].as_str().unwrap().contains("cargo install"));
    }
    assert_eq!(fixture.origin.heads().len(), 0);
    for (version, installation) in [(None, "source"), (Some(OLDER), "release_archive")] {
        let version: Value = serde_json::from_slice(&fixture.run(version, &["version"]).stdout).unwrap();
        assert_eq!(version["result"]["installation"], installation);
    }
}
