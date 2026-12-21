//! `xldif upgrade`: replaces a release archive's xldif executable with the
//! latest release.
//!
//! Ported from pptdif's upgrade (`cpaikr/pptdif`,
//! `crates/pptdif-cli/src/upgrade.rs`, first released in v0.0.2 and observed
//! replacing v0.0.2 with v0.0.3 on Windows), itself modeled on darty's
//! without its installation receipts: xldif has no installer, so the build
//! itself records whether it came from a release archive. The release
//! workflow sets `XLDIF_ARCHIVE_TARGET` when it builds the archive; a source
//! build lacks it and is updated through cargo instead, so `upgrade` never
//! replaces an executable cargo manages.
//!
//! Trust rests on the release manifest: its SHA-256 for this target must
//! match the downloaded archive, the archive must hold exactly the files the
//! workflow packs, and the new executable must report the manifest's
//! version before it is swapped in.

use std::{
    env::consts::EXE_SUFFIX,
    fmt::Write as _,
    fs::{self, File, TryLockError},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    envelope::Failure,
    http::{self, GetError},
    release_check::{self, Version},
};

/// The release archive target this executable was built for: set by the
/// release workflow, absent from source builds.
const ARCHIVE_TARGET: Option<&str> = option_env!("XLDIF_ARCHIVE_TARGET");
/// Debug builds only: run as a release archive build for this target, so
/// the subprocess tests can upgrade a copied test executable.
const FIXTURE_ARCHIVE_TARGET: &str = "XLDIF_FIXTURE_ARCHIVE_TARGET";
/// Debug builds only: the version the running executable claims to be.
const FIXTURE_VERSION: &str = "XLDIF_FIXTURE_VERSION";

/// The executable's name inside every release archive, whatever the
/// installed copy is called.
const ARCHIVE_EXECUTABLE: &str = "xldif.exe";
/// The other files the release workflow packs beside it.
const ARCHIVE_EXTRAS: [&str; 2] = ["README.md", "LICENSE.md"];
const LOCK_FILE: &str = ".xldif-upgrade.lock";
const STAGED_PREFIX: &str = ".xldif-new-";
const BACKUP_PREFIX: &str = ".xldif-old-";
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
const MAX_ARCHIVE_BYTES: u64 = 64 << 20;
const MAX_EXECUTABLE_BYTES: u64 = 128 << 20;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);
const STAGED_VERSION_TIMEOUT: Duration = Duration::from_secs(10);

/// The release archive target of this executable, or `None` for a source
/// build.
pub fn archive_target() -> Option<String> {
    if cfg!(debug_assertions)
        && let Ok(target) = std::env::var(FIXTURE_ARCHIVE_TARGET)
        && !target.is_empty()
    {
        return Some(target);
    }
    ARCHIVE_TARGET.map(str::to_owned)
}

/// How this xldif was installed, as `xldif version` reports it.
pub fn installation() -> &'static str {
    if archive_target().is_some() { "release_archive" } else { "source" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    UpToDate,
    /// This executable is newer than the latest release.
    Ahead,
    /// `--check` only: an upgrade would install the latest release.
    UpdateAvailable,
    /// `--check` only: the latest release lacks this target's archive.
    IncompleteDistribution,
    Upgraded,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    status: Status,
    /// The version that was running.
    current_version: Version,
    latest_version: Version,
    target: String,
    release_url: String,
    executable: String,
}

fn unmanaged() -> Failure {
    Failure::new(
        "unmanaged_installation",
        "this xldif was built from source, not installed from a release archive, so it cannot replace itself",
        Some(format!(
            "update it the way it was built: `cargo install --locked --force --git {} --tag v<version> xldif-cli`, with the version `xldif version --check` reports",
            release_check::REPOSITORY
        )),
    )
}

fn unchanged(code: &'static str, message: &str) -> Failure {
    Failure::new(code, format!("{message}; the installation was not changed"), None)
}

fn get_failure(what: &str, error: GetError) -> Failure {
    let cause = match error {
        GetError::Request => format!("the {what} request failed"),
        GetError::Status(status) => format!("the {what} request returned HTTP {status}"),
        GetError::TooLarge => format!("the {what} is larger than any xldif release should be"),
        GetError::Interrupted => format!("the {what} download was interrupted"),
    };
    let mut failure = unchanged("release_unavailable", &cause);
    if matches!(error, GetError::Request | GetError::Interrupted) {
        failure.hint = Some("check the connection to github.com and run `xldif upgrade` again".to_owned());
    }
    failure
}

/// The fields `upgrade` needs from `release-manifest.json`.
#[derive(Debug, Deserialize)]
struct Manifest {
    version: String,
    tag: String,
    targets: Vec<ManifestTarget>,
}

#[derive(Debug, Deserialize)]
struct ManifestTarget {
    target: String,
    #[serde(default)]
    archive: String,
    #[serde(default)]
    sha256: String,
}

/// The latest release and, when it has one, this target's archive.
#[derive(Debug, PartialEq, Eq)]
struct Release {
    version: Version,
    tag: String,
    archive: Option<Archive>,
}

#[derive(Debug, PartialEq, Eq)]
struct Archive {
    name: String,
    sha256: String,
}

impl Release {
    fn url(&self) -> String {
        format!("{}{}", release_check::RELEASE_PAGE_PREFIX, self.tag)
    }

    /// The directory the release workflow packs the files under.
    fn archive_root(&self, target: &str) -> String {
        format!("xldif-{}-{target}", self.tag)
    }
}

fn parse_release(body: &[u8], target: &str) -> Result<Release, Failure> {
    let invalid = |detail: &str| unchanged("release_invalid", &format!("the latest release manifest {detail}"));
    let manifest: Manifest = serde_json::from_slice(body).map_err(|_| invalid("is not valid release-manifest JSON"))?;
    let version = Version::parse(&manifest.version)
        .filter(|version| manifest.tag == format!("v{version}"))
        .ok_or_else(|| invalid("does not name a stable v<version> release"))?;
    let archive = match manifest.targets.iter().find(|entry| entry.target == target) {
        None => None,
        Some(entry) => {
            // The name becomes part of the download URL, so it must be exactly
            // what the release workflow writes.
            if entry.archive != format!("xldif-{}-{target}.zip", manifest.tag) {
                return Err(invalid(&format!("names an unexpected archive for {target}")));
            }
            if !is_sha256(&entry.sha256) {
                return Err(invalid(&format!("has no SHA-256 for the {target} archive")));
            }
            Some(Archive { name: entry.archive.clone(), sha256: entry.sha256.clone() })
        }
    };
    Ok(Release { version, tag: manifest.tag, archive })
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// The executable from a release archive, which must hold exactly the
/// files the release workflow packs, under `root`.
// Observed in pptdif's v0.0.2 archive, packed by the same workflow step: `7z
// a` writes a root directory entry and the three files, with `/` separators.
// `\` is still accepted in case a later 7-Zip writes it.
fn executable_from_archive(archive: &[u8], root: &str) -> Result<Vec<u8>, Failure> {
    let invalid = |detail: &str| unchanged("release_invalid", &format!("the release archive {detail}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|_| invalid("is not a readable zip archive"))?;
    let mut executable = None;
    let mut extras = Vec::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|_| invalid("has an unreadable entry"))?;
        let name = entry.name().map_err(|_| invalid("has an entry with an unreadable name"))?.replace('\\', "/");
        let name = name.trim_end_matches('/');
        if entry.is_dir() && name == root {
            continue;
        }
        let file = name.strip_prefix(root).and_then(|rest| rest.strip_prefix('/')).unwrap_or_default();
        if !entry.is_file() || entry.is_symlink() {
            return Err(invalid(&format!("holds {name}, which is not a regular file")));
        }
        if file == ARCHIVE_EXECUTABLE && executable.is_none() {
            if entry.size() > MAX_EXECUTABLE_BYTES {
                return Err(invalid("holds an executable larger than any xldif release should be"));
            }
            let mut bytes = Vec::new();
            entry
                .by_ref()
                .take(MAX_EXECUTABLE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| invalid("holds an executable that cannot be extracted"))?;
            if bytes.len() as u64 > MAX_EXECUTABLE_BYTES {
                return Err(invalid("holds an executable larger than any xldif release should be"));
            }
            executable = Some(bytes);
        } else if ARCHIVE_EXTRAS.contains(&file) && !extras.contains(&file.to_owned()) {
            extras.push(file.to_owned());
        } else {
            return Err(invalid(&format!("holds an unexpected entry {name}")));
        }
    }
    if let Some(missing) = ARCHIVE_EXTRAS.iter().find(|extra| !extras.iter().any(|file| file == *extra)) {
        return Err(invalid(&format!("has no {root}/{missing}")));
    }
    executable.ok_or_else(|| invalid(&format!("has no {root}/{ARCHIVE_EXECUTABLE}")))
}

/// The running executable and what it knows about itself.
struct Installation {
    target: String,
    version: Version,
    executable: PathBuf,
    directory: PathBuf,
}

impl Installation {
    fn current() -> Result<Self, Failure> {
        let target = archive_target().ok_or_else(unmanaged)?;
        let version = running_version()?;
        let executable = std::env::current_exe()
            .map_err(|_| unchanged("upgrade_failed", "xldif cannot tell where its own executable is"))?;
        let directory = executable
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| unchanged("upgrade_failed", "xldif cannot tell which directory its executable is in"))?;
        Ok(Self { target, version, executable, directory })
    }

    fn report(&self, status: Status, release: &Release) -> Report {
        Report {
            status,
            current_version: self.version,
            latest_version: release.version,
            target: self.target.clone(),
            release_url: release.url(),
            executable: self.executable.display().to_string(),
        }
    }

    /// Excludes concurrent upgrades in this directory; released when the
    /// file is dropped or the process exits. The lock file itself stays.
    fn lock(&self) -> Result<File, Failure> {
        let file =
            File::options().create(true).truncate(false).write(true).open(self.directory.join(LOCK_FILE)).map_err(
                |_| unchanged("upgrade_failed", "could not lock the installation directory for the upgrade"),
            )?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => {
                let mut failure =
                    unchanged("upgrade_in_progress", "another xldif upgrade is running in this directory");
                failure.hint = Some("wait for it to finish, then run `xldif --version`".to_owned());
                Err(failure)
            }
            Err(TryLockError::Error(_)) => {
                Err(unchanged("upgrade_failed", "could not lock the installation directory for the upgrade"))
            }
        }
    }

    /// Removes what earlier upgrades left behind. Runs under the lock, so no
    /// other upgrade still needs them; an old executable that is still
    /// running cannot be removed on Windows and stays until a later upgrade.
    fn remove_leftovers(&self) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(STAGED_PREFIX) || name.starts_with(BACKUP_PREFIX))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Stages `executable` beside the installed one, confirms it is
    /// `version`, and swaps it in.
    fn replace(&self, executable: &[u8], version: Version) -> Result<(), Failure> {
        let staged = self.directory.join(format!("{STAGED_PREFIX}{}{EXE_SUFFIX}", std::process::id()));
        let result = self.stage(&staged, executable, version).and_then(|()| self.publish(&staged));
        // Publication moves the staged file; anything left is unused.
        let _ = fs::remove_file(&staged);
        result
    }

    fn stage(&self, staged: &Path, executable: &[u8], version: Version) -> Result<(), Failure> {
        write_new(staged, executable)
            .map_err(|_| unchanged("upgrade_failed", "could not write the new executable beside the installed one"))?;
        // A shell started by a packaged Windows app can redirect writes to
        // private storage that other programs cannot see; refuse to replace
        // an executable they would still find unchanged.
        if fs::canonicalize(staged).ok().as_deref().and_then(Path::parent)
            != fs::canonicalize(&self.directory).ok().as_deref()
        {
            let mut failure = unchanged(
                "upgrade_failed",
                "the new executable was written somewhere other programs cannot see, so they would keep running the old one",
            );
            failure.hint = Some("run `xldif upgrade` from an independently started terminal".to_owned());
            return Err(failure);
        }
        verify_staged_version(staged, version)
    }

    /// Swaps the staged executable in, restoring the installed one on
    /// failure.
    fn publish(&self, staged: &Path) -> Result<(), Failure> {
        let backup = self.directory.join(format!("{BACKUP_PREFIX}{}{EXE_SUFFIX}", std::process::id()));
        set_aside(&self.executable, &backup)
            .map_err(|_| unchanged("upgrade_failed", "could not move the installed executable aside"))?;
        if fs::rename(staged, &self.executable).is_err() {
            return Err(self.restore(&backup, "could not move the new executable into place"));
        }
        if sync_directory(&self.directory).is_err() {
            return Err(self.restore(&backup, "could not make the replacement durable"));
        }
        // Windows cannot delete the running image until this process exits;
        // a later upgrade removes it.
        let _ = fs::remove_file(&backup);
        Ok(())
    }

    fn restore(&self, backup: &Path, cause: &str) -> Failure {
        if fs::rename(backup, &self.executable).is_ok() {
            // Renaming a hard link over another link to the same file
            // succeeds without removing it.
            let _ = fs::remove_file(backup);
            return Failure::new("upgrade_failed", format!("{cause}; the previous executable was restored"), None);
        }
        Failure::new(
            "upgrade_recovery_required",
            format!("{cause}, and the previous executable could not be put back"),
            Some(format!(
                "to recover, rename {} to {}, or download the release archive again",
                backup.display(),
                self.executable.display()
            )),
        )
    }
}

fn running_version() -> Result<Version, Failure> {
    let claimed = std::env::var(FIXTURE_VERSION).ok().filter(|_| cfg!(debug_assertions));
    let version = claimed.as_deref().unwrap_or(release_check::CURRENT_VERSION);
    Version::parse(version).ok_or_else(|| {
        Failure::new(
            "version_uncomparable",
            format!("running version {version} is not a plain release version and cannot be compared with releases"),
            None,
        )
    })
}

/// Runs `xldif upgrade`, or with `check`, reports what it would do without
/// downloading the archive.
pub fn run(check: bool) -> Result<Report, Failure> {
    let installation = Installation::current()?;
    // A real upgrade reads the manifest under the lock, so one that waited
    // on another never installs an older release than that one did.
    let _lock = if check { None } else { Some(installation.lock()?) };
    // Leftovers go even when no upgrade follows; `--check` changes nothing.
    if !check {
        installation.remove_leftovers();
    }
    let (origin, https_only) = release_check::upgrade_origin();
    let manifest_url = format!("{origin}{}", release_check::LATEST_MANIFEST_PATH);
    let body = http::get(&manifest_url, https_only, MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES)
        .map_err(|error| get_failure("release manifest", error))?
        .ok_or_else(|| unchanged("release_unavailable", "no published xldif release has a release manifest"))?;
    let release = parse_release(&body, &installation.target)?;
    match release.version.cmp(&installation.version) {
        std::cmp::Ordering::Less => return Ok(installation.report(Status::Ahead, &release)),
        std::cmp::Ordering::Equal => return Ok(installation.report(Status::UpToDate, &release)),
        std::cmp::Ordering::Greater => {}
    }
    let Some(archive) = &release.archive else {
        if check {
            return Ok(installation.report(Status::IncompleteDistribution, &release));
        }
        let mut failure = unchanged(
            "release_incomplete",
            &format!("xldif {} has no {} archive", release.version, installation.target),
        );
        failure.hint = Some(format!("keep {} until {} is complete", installation.version, release.url()));
        return Err(failure);
    };
    if check {
        return Ok(installation.report(Status::UpdateAvailable, &release));
    }

    let archive_url = format!("{origin}{}{}/{}", release_check::DOWNLOAD_PATH_PREFIX, release.tag, archive.name);
    let bytes = http::get(&archive_url, https_only, ARCHIVE_TIMEOUT, MAX_ARCHIVE_BYTES)
        .map_err(|error| get_failure("release archive", error))?
        .ok_or_else(|| {
            unchanged("release_invalid", &format!("the release lists {}, but it is missing", archive.name))
        })?;
    if sha256_hex(&bytes) != archive.sha256 {
        return Err(unchanged(
            "verification_failed",
            &format!("the downloaded {} does not match the release's SHA-256", archive.name),
        ));
    }
    let executable = executable_from_archive(&bytes, &release.archive_root(&installation.target))?;
    installation.replace(&executable, release.version)?;
    Ok(installation.report(Status::Upgraded, &release))
}

/// Creates `path` with `bytes`, flushed to disk; removes it on failure.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o755);
    }
    let result = options.open(path).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Requires the staged executable to print exactly `xldif <version>` for
/// `--version`.
fn verify_staged_version(path: &Path, version: Version) -> Result<(), Failure> {
    let invalid = |detail: &str| unchanged("verification_failed", &format!("the downloaded executable {detail}"));
    let mut child = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| invalid("could not start"))?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.take(256).read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + STAGED_VERSION_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid("did not report its version in time"));
            }
        }
    };
    let output = reader.join().unwrap_or_default();
    if status.success() && String::from_utf8_lossy(&output).trim_end() == format!("xldif {version}") {
        Ok(())
    } else {
        Err(invalid(&format!("does not report xldif {version}")))
    }
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(not(windows))]
fn set_aside(executable: &Path, backup: &Path) -> std::io::Result<()> {
    // A hard link leaves the installed path in place until the rename
    // replaces it atomically.
    fs::hard_link(executable, backup)
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(windows)]
fn set_aside(executable: &Path, backup: &Path) -> std::io::Result<()> {
    // Windows cannot overwrite a running image, but it can rename it within
    // its volume.
    fs::rename(executable, backup)
}

/// Makes renames in `directory` durable; Windows has no directory flush.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn sync_directory(directory: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(directory)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "x86_64-pc-windows-msvc";
    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn manifest(version: &str, entry: &serde_json::Value) -> Vec<u8> {
        serde_json::json!({"version": version, "tag": format!("v{version}"), "sourceRevision": "0", "targets": [entry]})
            .to_string()
            .into_bytes()
    }

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, zip::write::SimpleFileOptions::default()).unwrap();
            } else {
                writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                writer.write_all(bytes).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_manifest_yields_this_targets_archive_only_when_it_is_exactly_the_workflows() {
        let entry =
            |archive: &str, sha256: &str| serde_json::json!({"target": TARGET, "archive": archive, "sha256": sha256});
        let release =
            parse_release(&manifest("1.2.3", &entry("xldif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST)), TARGET)
                .unwrap();
        assert_eq!(release.version, Version::parse("1.2.3").unwrap());
        assert_eq!(
            release.archive,
            Some(Archive { name: "xldif-v1.2.3-x86_64-pc-windows-msvc.zip".to_owned(), sha256: DIGEST.to_owned() })
        );
        assert_eq!(release.url(), "https://github.com/cpaikr/xldif/releases/tag/v1.2.3");

        let other =
            parse_release(&manifest("1.2.3", &entry("xldif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST)), "aarch64")
                .unwrap();
        assert_eq!(other.archive, None);

        for (archive, sha256) in [
            ("../xldif-v1.2.3-x86_64-pc-windows-msvc.zip", DIGEST),
            ("xldif-v1.2.2-x86_64-pc-windows-msvc.zip", DIGEST),
            ("xldif-v1.2.3-x86_64-pc-windows-msvc.zip", "0"),
            ("xldif-v1.2.3-x86_64-pc-windows-msvc.zip", &DIGEST.to_uppercase()),
        ] {
            let failure = parse_release(&manifest("1.2.3", &entry(archive, sha256)), TARGET).unwrap_err();
            assert_eq!(failure.code, "release_invalid", "{archive} {sha256}");
        }
        let mismatched = br#"{"version": "1.2.3", "tag": "v1.2.4", "targets": []}"#;
        assert_eq!(parse_release(mismatched, TARGET).unwrap_err().code, "release_invalid");
        assert_eq!(parse_release(b"{", TARGET).unwrap_err().code, "release_invalid");
    }

    #[test]
    fn an_archive_yields_its_executable_only_with_exactly_the_packed_files() {
        let root = "xldif-v1.2.3-x86_64-pc-windows-msvc";
        let packed = |extra: &[(&str, &[u8])]| {
            let mut entries: Vec<(String, &[u8])> = vec![
                (format!("{root}/"), b""),
                (format!("{root}/xldif.exe"), b"exe"),
                (format!("{root}/README.md"), b"readme"),
                (format!("{root}/LICENSE.md"), b"license"),
            ];
            entries.extend(extra.iter().map(|(name, bytes)| ((*name).to_owned(), *bytes)));
            let entries: Vec<(&str, &[u8])> = entries.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
            zip(&entries)
        };
        assert_eq!(executable_from_archive(&packed(&[]), root).unwrap(), b"exe");
        let without_directory = zip(&[
            (&format!("{root}/xldif.exe"), b"exe"),
            (&format!("{root}/README.md"), b"readme"),
            (&format!("{root}/LICENSE.md"), b"license"),
        ]);
        assert_eq!(executable_from_archive(&without_directory, root).unwrap(), b"exe");
        let without_license = zip(&[(&format!("{root}/xldif.exe"), b"exe"), (&format!("{root}/README.md"), b"readme")]);
        assert_eq!(executable_from_archive(&without_license, root).unwrap_err().code, "release_invalid");

        for (extra, why) in [
            ((format!("{root}/other.dll")), "an unexpected file"),
            (("xldif.exe".to_owned()), "a file outside the root"),
            ((format!("{root}/sub/")), "a nested directory"),
        ] {
            let failure = executable_from_archive(&packed(&[(&extra, b"x")]), root).unwrap_err();
            assert_eq!(failure.code, "release_invalid", "{why}");
        }
        let missing = zip(&[(&format!("{root}/README.md"), b"readme")]);
        assert_eq!(executable_from_archive(&missing, root).unwrap_err().code, "release_invalid");
        assert_eq!(executable_from_archive(b"not a zip", root).unwrap_err().code, "release_invalid");
        let other_root = zip(&[("xldif-v1.2.2-x86_64-pc-windows-msvc/xldif.exe", b"exe")]);
        assert_eq!(executable_from_archive(&other_root, root).unwrap_err().code, "release_invalid");
    }

    #[test]
    fn sha256_is_lowercase_hex_of_the_bytes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(is_sha256(&sha256_hex(b"")));
    }
}
