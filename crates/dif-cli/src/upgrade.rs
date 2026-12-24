//! `upgrade`: replaces a release archive's executable with the latest
//! release's.
//!
//! There is no installer, so the build itself records whether it came from a
//! release archive ([`App::archive_target`]). A source build is updated
//! through cargo instead, so `upgrade` never replaces an executable cargo
//! manages.
//!
//! Trust rests on the release manifest: its SHA-256 for this target must match
//! the downloaded archive, and the new executable must report the manifest's
//! version before it is swapped in.
//!
//! Every release upgrades by the rules it shipped with, so a rule made looser
//! here helps only the releases after it (PLAN.md, "Upgrade").

use std::cmp::Ordering;
use std::env::consts::EXE_SUFFIX;
use std::fs::{self, File, TryLockError};
use std::io::{self, Cursor, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::http::{self, GetError};
use crate::release::{self, Release, Version};
use crate::{App, Failure};

/// The kinds of file that may stand beside the executable in an archive:
/// documents, which an upgrade can leave out because the tool runs without
/// them.
const DOCUMENTS: [&str; 3] = ["md", "txt", "html"];
/// Far more than the folder, the executable, and its documents.
const MAX_ARCHIVE_ENTRIES: usize = 32;
const MAX_MANIFEST_BYTES: u64 = 64 << 10;
const MAX_ARCHIVE_BYTES: u64 = 64 << 20;
const MAX_EXECUTABLE_BYTES: u64 = 128 << 20;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);
/// Antivirus checks a new executable before its first run: 2 to 7 seconds were
/// observed on Windows 11.
const VERSION_TIMEOUT: Duration = Duration::from_secs(60);
/// How long to wait for a program, usually an antivirus or an indexer, to let
/// go of a file. Putting the old executable back matters most.
const SWAP_PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 10 });
const RESTORE_PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 30 });

/// The release archive this executable came in, by its target, or `None` for
/// a source build.
pub(crate) fn archive_target(app: &App) -> Option<String> {
    app.fixture("FIXTURE_ARCHIVE_TARGET").or_else(|| app.archive_target.map(str::to_owned))
}

/// How this executable was installed, as the `version` command reports it.
pub fn installation(app: &App) -> &'static str {
    if archive_target(app).is_some() { "release_archive" } else { "source" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    UpToDate,
    /// This executable is newer than the latest release.
    Ahead,
    /// Asked only to check: an upgrade would install the latest release.
    UpdateAvailable,
    /// Asked only to check: the latest release lacks this target's archive.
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

/// Installs the latest release over the running executable, or with `check`,
/// reports what that would do without downloading its archive.
pub fn run(app: &App, check: bool) -> Result<Report, Failure> {
    let name = app.name;
    let installation = Installation::current(app)?;
    // A real upgrade reads the manifest under the lock, so one that waited on
    // another never installs an older release than that one did.
    let _lock = if check { None } else { Some(installation.lock()?) };
    // Leftovers go even when no upgrade follows; a check changes nothing.
    if !check {
        installation.remove_leftovers();
    }
    let (origin, https_only) = release::origin(app);
    let get = |what: &str, path: String, timeout, most| {
        http::get(app, &format!("{origin}{path}"), https_only, timeout, most)
            .map_err(|error| unavailable(app, what, error))
    };
    let manifest = get("release manifest", release::latest_manifest_path(app), MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES)?
        .ok_or_else(|| {
        unchanged("release_unavailable", &format!("no published {name} release has a release manifest"))
    })?;
    let invalid = |detail: &str| unchanged("release_invalid", &format!("the latest release manifest {detail}"));
    let release = Release::read(&manifest).map_err(invalid)?;
    let latest = release.version;
    match latest.cmp(&installation.version) {
        Ordering::Less => return Ok(installation.report(Status::Ahead, latest)),
        Ordering::Equal => return Ok(installation.report(Status::UpToDate, latest)),
        Ordering::Greater => {}
    }
    let target = installation.target.as_str();
    let Some(archive) = release.archive(target) else {
        if check {
            return Ok(installation.report(Status::IncompleteDistribution, latest));
        }
        let mut failure = unchanged("release_incomplete", &format!("{name} {latest} has no {target} archive"));
        failure.hint = Some(format!("keep {} until {} is complete", installation.version, release::page(app, latest)));
        return Err(failure);
    };
    if !is_sha256(&archive.sha256) {
        return Err(invalid(&format!("has no SHA-256 for the {target} archive")));
    }
    if check {
        return Ok(installation.report(Status::UpdateAvailable, latest));
    }

    let root = release::archive_name(app, latest, target);
    let path = release::archive_path(app, latest, target);
    let bytes = get("release archive", path, ARCHIVE_TIMEOUT, MAX_ARCHIVE_BYTES)?.ok_or_else(|| {
        unchanged("release_invalid", &format!("the release lists an archive for {target}, but {root}.zip is missing"))
    })?;
    if sha256_hex(&bytes) != archive.sha256 {
        return Err(unchanged(
            "verification_failed",
            &format!("the downloaded {root}.zip does not match the release's SHA-256"),
        ));
    }
    installation.replace(&executable_from_archive(app, &bytes, &root)?, latest)?;
    Ok(installation.report(Status::Upgraded, latest))
}

fn unchanged(code: &'static str, message: &str) -> Failure {
    Failure::new(code, format!("{message}; the installation was not changed"), None)
}

/// An `upgrade_failed` that changed nothing, with what the system said.
fn failed(message: &str, error: &io::Error, hint: Option<String>) -> Failure {
    let mut failure = unchanged("upgrade_failed", &format!("{message} ({error})"));
    failure.hint = hint;
    failure
}

fn unavailable(app: &App, what: &str, error: GetError) -> Failure {
    let name = app.name;
    let cause = match error {
        GetError::Request => format!("the {what} request failed"),
        GetError::TimedOut => format!("the {what} request timed out"),
        GetError::Status(status) => format!("the {what} request returned HTTP {status}"),
        GetError::TooLarge => format!("the {what} is larger than any {name} release should be"),
        GetError::Interrupted => format!("the {what} download was interrupted"),
    };
    let mut failure = unchanged("release_unavailable", &cause);
    if matches!(error, GetError::Request | GetError::TimedOut | GetError::Interrupted) {
        failure.hint = Some(format!("check the connection to github.com and run `{name} upgrade` again"));
    }
    failure
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes).iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

/// The executable from a release archive. Beside it, directly under `root`,
/// may stand documents of any name, so a later release can add or drop one and
/// this version still upgrades to it. Anything else is refused: a library or a
/// second program would mean that the release needs more than the one file an
/// upgrade installs, and a file elsewhere that this is not a release of the
/// tool. Only the executable is read.
// `7z a` writes a root directory entry and the files, with `/` separators
// (observed in pptdif's v0.0.2 archive). `\` is still accepted in case a later
// 7-Zip writes it.
fn executable_from_archive(app: &App, archive: &[u8], root: &str) -> Result<Vec<u8>, Failure> {
    let App { name: tool, .. } = app;
    let expected = format!("{tool}.exe");
    let invalid = |detail: &str| unchanged("release_invalid", &format!("the release archive {detail}"));
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|_| invalid("is not a readable zip archive"))?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(invalid(&format!("holds more files than any {tool} release should")));
    }
    let mut executable = None;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|_| invalid("has an unreadable entry"))?;
        let name = entry.name().map_err(|_| invalid("has an entry with an unreadable name"))?.replace('\\', "/");
        if entry.is_dir() && name.trim_end_matches('/') == root {
            continue;
        }
        if !entry.is_file() || entry.is_symlink() {
            return Err(invalid(&format!("holds {name}, which is not a regular file")));
        }
        // A file directly under the root has no further `/`.
        let file = name.strip_prefix(root).and_then(|rest| rest.strip_prefix('/')).filter(|file| !file.contains('/'));
        let document = |file: &str| {
            file.rsplit_once('.').is_some_and(|(stem, kind)| !stem.is_empty() && DOCUMENTS.contains(&kind))
        };
        match file {
            Some(file) if file == expected && executable.is_none() => {
                // The size an archive states need not be true.
                let mut bytes = Vec::new();
                entry
                    .take(MAX_EXECUTABLE_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| invalid("holds an executable that cannot be extracted"))?;
                if bytes.len() as u64 > MAX_EXECUTABLE_BYTES {
                    return Err(invalid(&format!("holds {name}, which is larger than any {tool} release should be")));
                }
                executable = Some(bytes);
            }
            Some(file) if document(file) => {}
            _ => return Err(invalid(&format!("holds an unexpected entry {name}"))),
        }
    }
    executable.ok_or_else(|| invalid(&format!("has no {root}/{expected}")))
}

/// The running executable and what it knows about itself.
struct Installation {
    app: App,
    target: String,
    version: Version,
    executable: PathBuf,
    directory: PathBuf,
}

impl Installation {
    fn current(app: &App) -> Result<Self, Failure> {
        let App { name, .. } = app;
        let target = archive_target(app).ok_or_else(|| {
            let cargo = release::cargo_install(app, "<version>");
            Failure::new(
                "unmanaged_installation",
                format!("this {name} was built from source, not installed from a release archive, so it cannot replace itself"),
                Some(format!("update it the way it was built: `{cargo}`, with the version `{name} version --check` reports")),
            )
        })?;
        let version = app.fixture("FIXTURE_VERSION").unwrap_or_else(|| app.version.to_owned());
        let version = Version::parse(&version).ok_or_else(|| {
            let message = format!(
                "running version {version} is not a plain release version and cannot be compared with releases"
            );
            Failure::new("version_uncomparable", message, None)
        })?;
        let executable = std::env::current_exe()
            .and_then(|path| linked_file(&path))
            .map_err(|error| failed(&format!("{name} cannot tell where its own executable is"), &error, None))?;
        let directory = executable.parent().map(Path::to_path_buf).ok_or_else(|| {
            unchanged("upgrade_failed", &format!("{name} cannot tell which directory its executable is in"))
        })?;
        let installation = Self { app: *app, target, version, executable, directory };
        installation.refuse_leftover()?;
        Ok(installation)
    }

    /// Someone may run what an upgrade that was cut off left behind, to recover.
    /// Upgrading that file in place would leave the installed one missing.
    fn refuse_leftover(&self) -> Result<(), Failure> {
        let own = self.executable.file_name().unwrap_or_default().to_string_lossy();
        if !self.is_leftover(&own) {
            return Ok(());
        }
        let name = self.app.name;
        let mut failure =
            unchanged("upgrade_recovery_required", &format!("an earlier {name} upgrade left {own} behind"));
        failure.hint = Some(format!(
            "run {} instead; if there is none, rename {} to it first",
            self.directory.join(format!("{name}{EXE_SUFFIX}")).display(),
            self.executable.display()
        ));
        Err(failure)
    }

    fn report(&self, status: Status, latest: Version) -> Report {
        Report {
            status,
            current_version: self.version,
            latest_version: latest,
            target: self.target.clone(),
            release_url: release::page(&self.app, latest),
            executable: self.executable.display().to_string(),
        }
    }

    /// Excludes concurrent upgrades in this directory; released when the file
    /// is dropped or the process exits. The lock file itself stays.
    fn lock(&self) -> Result<File, Failure> {
        let name = self.app.name;
        let cannot = |error: &io::Error| {
            failed("could not lock the installation directory for the upgrade", error, self.write_hint(error))
        };
        let path = self.directory.join(format!(".{name}-upgrade.lock"));
        let options = File::options().create(true).truncate(false).write(true).open(path);
        let file = options.map_err(|error| cannot(&error))?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => {
                let message = format!("another {name} upgrade is running in this directory");
                let mut failure = unchanged("upgrade_in_progress", &message);
                failure.hint = Some(format!("wait for it to finish, then run `{name} --version`"));
                Err(failure)
            }
            Err(TryLockError::Error(error)) => Err(cannot(&error)),
        }
    }

    /// The new executable while it is checked. Windows starts no program whose
    /// path has 260 characters or more, so the name is no longer than the
    /// installed one's (`.xnew.exe` for `xldif.exe`), and it differs from tool
    /// to tool, since two of them may share a folder. One name is enough under
    /// the lock, and cleaning up then removes exactly this file.
    fn staged(&self) -> PathBuf {
        self.directory.join(self.staged_name())
    }

    fn staged_name(&self) -> String {
        let initial = self.app.name.chars().next().unwrap_or_default();
        format!(".{initial}new.exe")
    }

    /// The installed executable while the new one takes its place, and on
    /// Windows after that, since a running image cannot be deleted.
    fn backup(&self) -> PathBuf {
        self.directory.join(format!(".{}-old-{}{EXE_SUFFIX}", self.app.name, std::process::id()))
    }

    /// Whether a file of this name is one that an upgrade puts beside the
    /// executable: the new one while it is checked, or the replaced one.
    fn is_leftover(&self, name: &str) -> bool {
        // Windows runs a file whatever the case its name is typed in.
        let name = name.to_ascii_lowercase();
        // `-new-` is what earlier releases called the new executable.
        name == self.staged_name()
            || ["old", "new"].iter().any(|kind| name.starts_with(&format!(".{}-{kind}-", self.app.name)))
    }

    /// Removes what earlier upgrades left behind. Runs under the lock, so no
    /// other upgrade still needs them; an old executable that is still running
    /// cannot be removed on Windows and stays until a later upgrade.
    fn remove_leftovers(&self) {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(|name| self.is_leftover(name)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Stages `executable` beside the installed one, confirms that it is
    /// `version`, and swaps it in.
    fn replace(&self, executable: &[u8], version: Version) -> Result<(), Failure> {
        let staged = self.staged();
        let result = self.stage(&staged, executable, version).and_then(|()| self.publish(&staged));
        // Publication moves the staged file; anything left is unused.
        let _ = fs::remove_file(&staged);
        result
    }

    fn stage(&self, staged: &Path, executable: &[u8], version: Version) -> Result<(), Failure> {
        // An antivirus may still hold the one that an earlier upgrade staged.
        patiently(SWAP_PATIENCE, || {
            match fs::remove_file(staged) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
            write_new(staged, executable)
        })
        .map_err(|error| {
            failed("could not write the new executable beside the installed one", &error, self.swap_hint(&error))
        })?;
        // A shell started by a packaged Windows app can redirect writes to
        // private storage that other programs cannot see; refuse to replace an
        // executable they would still find unchanged.
        if fs::canonicalize(staged).ok().as_deref().and_then(Path::parent)
            != fs::canonicalize(&self.directory).ok().as_deref()
        {
            let mut failure = unchanged(
                "upgrade_failed",
                "the new executable was written somewhere other programs cannot see, so they would keep running the old one",
            );
            failure.hint = Some(format!("run `{} upgrade` from an independently started terminal", self.app.name));
            return Err(failure);
        }
        verify_version(staged, &format!("{} {version}", self.app.name), VERSION_TIMEOUT)
    }

    /// Swaps the staged executable in, restoring the installed one on failure.
    fn publish(&self, staged: &Path) -> Result<(), Failure> {
        const NOT_MOVED_IN: &str = "could not move the new executable into place";
        // On Windows no executable is installed between the two moves below, so
        // whatever holds the new one, most likely an antivirus that saw it run,
        // is waited for before the first. Renaming a file to its own name changes
        // nothing, and fails while the file cannot be moved.
        patiently(SWAP_PATIENCE, || fs::rename(staged, staged))
            .map_err(|error| failed(NOT_MOVED_IN, &error, self.swap_hint(&error)))?;
        let backup = self.backup();
        patiently(SWAP_PATIENCE, || set_aside(&self.executable, &backup))
            .map_err(|error| failed("could not move the installed executable aside", &error, self.swap_hint(&error)))?;
        if let Err(error) = patiently(SWAP_PATIENCE, || fs::rename(staged, &self.executable)) {
            return Err(self.restore(&backup, NOT_MOVED_IN, &error));
        }
        if let Err(error) = sync_directory(&self.directory) {
            return Err(self.restore(&backup, "could not make the replacement durable", &error));
        }
        // Windows cannot delete the running image until this process exits; a
        // later upgrade removes it.
        let _ = fs::remove_file(&backup);
        Ok(())
    }

    fn restore(&self, backup: &Path, message: &str, cause: &io::Error) -> Failure {
        let Err(error) = patiently(RESTORE_PATIENCE, || fs::rename(backup, &self.executable)) else {
            // Renaming a hard link over another link to the same file succeeds
            // without removing it.
            let _ = fs::remove_file(backup);
            let message = format!("{message} ({cause}); the previous executable was restored");
            return Failure::new("upgrade_failed", message, self.swap_hint(cause));
        };
        Failure::new(
            "upgrade_recovery_required",
            format!("{message} ({cause}), and the previous executable could not be put back ({error})"),
            Some(format!(
                "to recover, rename {} to {}, or download the release archive again",
                backup.display(),
                self.executable.display()
            )),
        )
    }

    /// What to do when the installation directory may not be written to.
    fn write_hint(&self, error: &io::Error) -> Option<String> {
        let (name, directory) = (self.app.name, self.directory.display());
        (error.kind() == io::ErrorKind::PermissionDenied).then(|| {
            format!(
                "run `{name} upgrade` from a terminal that may write to {directory}, or move {name} to a folder you may write to"
            )
        })
    }

    /// What to do when a file could not be replaced: something may have held it,
    /// or the user may not replace it. Windows says the same (5) of both.
    fn swap_hint(&self, error: &io::Error) -> Option<String> {
        let name = self.app.name;
        let held = may_be_held(error).then(|| {
            format!(
                "another program, such as an antivirus or another {name}, may have been using the file: run `{name} upgrade` again"
            )
        });
        match (held, self.write_hint(error)) {
            (Some(held), Some(write)) => Some(format!("{held}; if that does not help, {write}")),
            (held, write) => held.or(write),
        }
    }
}

/// Whether another program may be holding the file: Windows refuses to rename
/// or start one opened without sharing (32, 33), or denies access (5) while
/// one is being scanned or deleted.
fn may_be_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Runs `action`, again while another program may be holding its file, for at
/// most `patience`.
fn patiently<T>(patience: Duration, mut action: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let deadline = Instant::now() + patience;
    loop {
        match action() {
            Err(error) if may_be_held(&error) && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            result => return result,
        }
    }
}

/// The file at `path`, or the one a link there leads to: replacing the link
/// would leave that file as it was. Linked folders need nothing, since the
/// file in them is the same one.
fn linked_file(path: &Path) -> io::Result<PathBuf> {
    if fs::symlink_metadata(path)?.is_symlink() {
        return fs::canonicalize(path).map(without_verbatim_prefix);
    }
    Ok(path.to_owned())
}

/// Windows resolves a link to a `\\?\` path, which other programs may not take
/// from the result or a hint; the usual form, when it names the same file.
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let usual = path.to_str().and_then(|text| {
        let rest = text.strip_prefix(r"\\?\")?;
        Some(PathBuf::from(rest.strip_prefix(r"UNC\").map_or_else(|| rest.to_owned(), |share| format!(r"\\{share}"))))
    });
    usual.filter(|usual| fs::canonicalize(usual).is_ok_and(|same| same == path)).unwrap_or(path)
}

/// Creates `path` with `bytes`, flushed to disk; removes it on failure.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o755);
    }
    let mut file = options.open(path)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

/// Requires the program at `path` to print exactly `expected` for `--version`.
fn verify_version(path: &Path, expected: &str, patience: Duration) -> Result<(), Failure> {
    let invalid = |detail: &str| unchanged("verification_failed", &format!("the downloaded executable {detail}"));
    let mut command = Command::new(path);
    command.arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child =
        patiently(SWAP_PATIENCE, || command.spawn()).map_err(|error| invalid(&format!("could not start ({error})")))?;
    let stdout = child.stdout.take().expect("stdout is piped");
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.take(256).read_to_end(&mut output);
        output
    });
    let deadline = Instant::now() + patience;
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
    if status.success() && String::from_utf8_lossy(&output).trim_end() == expected {
        Ok(())
    } else {
        Err(invalid(&format!("does not report {expected}")))
    }
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(not(windows))]
fn set_aside(executable: &Path, backup: &Path) -> io::Result<()> {
    // A hard link leaves the installed path in place until the rename replaces
    // it atomically.
    fs::hard_link(executable, backup)
}

/// Keeps the installed executable reachable at `backup` for a rollback.
#[cfg(windows)]
fn set_aside(executable: &Path, backup: &Path) -> io::Result<()> {
    // Windows cannot overwrite a running image, but it can rename it within its
    // volume.
    fs::rename(executable, backup)
}

/// Makes renames in `directory` durable; Windows has no directory flush.
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
fn sync_directory(directory: &Path) -> io::Result<()> {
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
    use crate::TEST;

    const ROOT: &str = "tooldif-v1.2.4-x86_64-pc-windows-msvc";

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, bytes) in entries {
            if name.ends_with('/') {
                writer.add_directory(*name, options).unwrap();
            } else {
                writer.start_file(*name, options).unwrap();
                writer.write_all(bytes).unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    fn refused(archive: &[u8]) -> String {
        let failure = executable_from_archive(&TEST, archive, ROOT).unwrap_err();
        assert_eq!(failure.code, "release_invalid");
        assert!(failure.message.ends_with("; the installation was not changed"), "{}", failure.message);
        failure.message
    }

    #[test]
    fn an_archive_as_the_workflow_packs_it_yields_its_executable() {
        for separator in ["/", "\\"] {
            let names = ["tooldif.exe", "README.md", "LICENSE.md"].map(|file| format!("{ROOT}{separator}{file}"));
            let directory = format!("{ROOT}/");
            let entries: [(&str, &[u8]); 4] =
                [(&directory, b""), (&names[0], b"exe"), (&names[1], b"readme"), (&names[2], b"license")];
            for entries in [&entries[..], &entries[1..]] {
                assert_eq!(executable_from_archive(&TEST, &zip(entries), ROOT).unwrap(), b"exe", "{separator}");
            }
        }
    }

    #[test]
    fn an_archive_may_add_or_drop_documents_and_nothing_else() {
        let with = |extra: &str| {
            zip(&[(&format!("{ROOT}/tooldif.exe"), b"exe"), (&format!("{ROOT}/README.md"), b"readme"), (extra, b"x")])
        };
        for extra in ["CHANGELOG.md", "guide.ko.html", "NOTICE.txt"] {
            let archive = with(&format!("{ROOT}/{extra}"));
            assert_eq!(executable_from_archive(&TEST, &archive, ROOT).unwrap(), b"exe", "{extra}");
        }
        let alone = zip(&[(&format!("{ROOT}/tooldif.exe"), b"exe")]);
        assert_eq!(executable_from_archive(&TEST, &alone, ROOT).unwrap(), b"exe");
        for extra in [
            format!("{ROOT}/other.dll"),
            format!("{ROOT}/TOOLDIF.EXE"),
            format!("{ROOT}/tool.exe"),
            format!("{ROOT}/LICENSE"),
            format!("{ROOT}/.md"),
            format!("{ROOT}/docs/guide.md"),
            format!("{ROOT}/../README.md"),
            format!("{ROOT}/docs/"),
            format!("{ROOT}-other/README.md"),
            "README.md".to_owned(),
            "tooldif.exe".to_owned(),
        ] {
            let message = refused(&with(&extra));
            assert!(message.contains(extra.trim_end_matches('/')), "{extra}: {message}");
        }
    }

    #[test]
    fn an_archive_that_is_not_a_release_is_refused() {
        assert!(refused(&zip(&[(&format!("{ROOT}/README.md"), b"readme")])).contains("has no"));
        assert!(refused(b"not a zip").contains("not a readable zip"));
        let other = zip(&[("tooldif-v1.2.2-x86_64-pc-windows-msvc/tooldif.exe", b"exe")]);
        assert!(refused(&other).contains("unexpected entry"));
        let twice = [format!("{ROOT}/tooldif.exe"), format!("{ROOT}\\tooldif.exe")];
        assert!(refused(&zip(&[(&twice[0], b"exe"), (&twice[1], b"other")])).contains("unexpected entry"));
        let names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES).map(|n| format!("{ROOT}/{n}.md")).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), b"".as_slice())).collect();
        assert!(refused(&zip(&many)).contains("more files"));
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        writer.add_symlink(format!("{ROOT}/tooldif.exe"), "README.md", options).unwrap();
        assert!(refused(&writer.finish().unwrap().into_inner()).contains("not a regular file"));
        // A few hundred KB that unpack to more than any executable.
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file(format!("{ROOT}/tooldif.exe"), options.compression_level(Some(1))).unwrap();
        io::copy(&mut io::repeat(0).take(MAX_EXECUTABLE_BYTES + 1), &mut writer).unwrap();
        assert!(refused(&writer.finish().unwrap().into_inner()).contains("larger than any"));
    }

    /// An installation in a new scratch directory, whose executable is not a
    /// real one.
    fn installation() -> (tempfile::TempDir, Installation) {
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("tooldif.exe");
        fs::write(&executable, "installed").unwrap();
        let installation = Installation {
            app: TEST,
            target: "x86_64-pc-windows-msvc".to_owned(),
            version: Version::parse(TEST.version).unwrap(),
            executable,
            directory: directory.path().to_owned(),
        };
        (directory, installation)
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            fs::read_dir(directory).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_failed_swap_restores_the_installed_executable() {
        let (directory, installation) = installation();
        // Nothing is staged, which shows before the installed one moves.
        let failure = installation.publish(&installation.staged()).unwrap_err();
        assert_eq!(failure.code, "upgrade_failed");
        assert!(failure.message.ends_with("; the installation was not changed"), "{}", failure.message);
        assert_eq!(files(directory.path()), ["tooldif.exe"]);
        // Only here does a folder that can be moved not take a file's place.
        #[cfg(unix)]
        {
            let folder = directory.path().join("folder");
            fs::create_dir(&folder).unwrap();
            let failure = installation.publish(&folder).unwrap_err();
            assert_eq!(failure.code, "upgrade_failed");
            assert!(failure.message.ends_with("; the previous executable was restored"), "{}", failure.message);
            assert_eq!(fs::read_to_string(&installation.executable).unwrap(), "installed");
            fs::remove_dir(&folder).unwrap();
            assert_eq!(files(directory.path()), ["tooldif.exe"]);
        }

        // Windows renames it aside, so for a moment none is installed.
        let cause = io::Error::other("why");
        let backup = installation.backup();
        fs::rename(&installation.executable, &backup).unwrap();
        let failure = installation.restore(&backup, "cause", &cause);
        assert!(failure.message.ends_with("; the previous executable was restored"), "{}", failure.message);
        assert_eq!(files(directory.path()), ["tooldif.exe"]);

        // When even that fails, the hint names the rename that recovers it.
        let failure = installation.restore(&directory.path().join("gone.exe"), "cause", &cause);
        assert_eq!(failure.code, "upgrade_recovery_required");
        assert!(failure.message.starts_with("cause (why), and the previous"), "{}", failure.message);
        assert!(failure.message.contains("os error 2"), "{}", failure.message);
        let hint = failure.hint.unwrap();
        assert!(hint.contains("gone.exe") && hint.contains("tooldif.exe"), "{hint}");
    }

    /// Opens `path` as a scanner may, so that Windows refuses to rename it, and
    /// lets go after `time`.
    #[cfg(windows)]
    fn hold(path: &Path, time: Duration) -> std::thread::JoinHandle<()> {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_SHARE_READ: u32 = 1;
        let file = File::options().read(true).share_mode(FILE_SHARE_READ).open(path).unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(time);
            drop(file);
        })
    }

    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_is_waited_for() {
        for held in ["tooldif.exe", ".tnew.exe"] {
            let (directory, installation) = installation();
            let staged = installation.staged();
            fs::write(&staged, "new").unwrap();
            let holder = hold(&directory.path().join(held), Duration::from_millis(700));
            installation.publish(&staged).unwrap();
            assert_eq!(fs::read_to_string(&installation.executable).unwrap(), "new", "{held}");
            holder.join().unwrap();
        }
    }

    #[test]
    fn what_an_earlier_upgrade_staged_is_replaced() {
        let (_directory, installation) = installation();
        let staged = installation.staged();
        fs::write(&staged, "left").unwrap();
        #[cfg(windows)]
        let holder = hold(&staged, Duration::from_millis(700));
        // It is written and then run, which this one cannot be.
        let failure = installation.stage(&staged, b"no program", installation.version).unwrap_err();
        assert_eq!(failure.code, "verification_failed", "{}", failure.message);
        assert_eq!(fs::read(&staged).unwrap(), b"no program");
        #[cfg(windows)]
        holder.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_file_held_for_long_leaves_the_installed_executable() {
        // The old executable cannot be moved aside.
        let (_directory, held) = installation();
        let staged = held.staged();
        fs::write(&staged, "new").unwrap();
        let holder = hold(&held.executable, SWAP_PATIENCE * 2);
        let failure = held.publish(&staged).unwrap_err();
        holder.join().unwrap();
        assert_eq!(failure.code, "upgrade_failed");
        assert!(failure.message.contains("os error 32"), "{}", failure.message);
        assert!(failure.message.ends_with("; the installation was not changed"), "{}", failure.message);
        assert!(failure.hint.unwrap().contains("run `tooldif upgrade` again"));
        assert_eq!(fs::read_to_string(&held.executable).unwrap(), "installed");

        // The new one cannot be moved in. That shows while the old one is still
        // in its place, so none is missing however long the wait is.
        let holder = hold(&staged, SWAP_PATIENCE * 2);
        let failure = held.publish(&staged).unwrap_err();
        assert!(
            failure.message.contains("into place") && failure.message.contains("os error 32"),
            "{}",
            failure.message
        );
        assert!(failure.message.ends_with("; the installation was not changed"), "{}", failure.message);
        assert_eq!(fs::read_to_string(&held.executable).unwrap(), "installed");
        holder.join().unwrap();

        // The old one, already set aside, is held for longer than a swap waits:
        // putting it back waits longer.
        let (_directory, swapped) = installation();
        let backup = swapped.backup();
        fs::rename(&swapped.executable, &backup).unwrap();
        let holder = hold(&backup, SWAP_PATIENCE + Duration::from_secs(1));
        let failure = swapped.restore(&backup, "cause", &io::Error::from_raw_os_error(32));
        holder.join().unwrap();
        assert_eq!(failure.code, "upgrade_failed");
        assert!(failure.message.ends_with("; the previous executable was restored"), "{}", failure.message);
        assert_eq!(fs::read_to_string(&swapped.executable).unwrap(), "installed");
    }

    #[test]
    fn a_folder_that_may_not_be_written_to_is_named() {
        let (directory, installation) = installation();
        let hint = installation.write_hint(&io::ErrorKind::PermissionDenied.into()).unwrap();
        assert!(hint.contains(&directory.path().display().to_string()) && hint.contains("move tooldif"), "{hint}");
        assert_eq!(installation.write_hint(&io::ErrorKind::StorageFull.into()), None);
        assert_eq!(installation.swap_hint(&io::ErrorKind::StorageFull.into()), None);
        assert_eq!(installation.swap_hint(&io::ErrorKind::PermissionDenied.into()), Some(hint.clone()));
        // Windows denies access to a file that something holds, and to one that
        // the user may not replace.
        if cfg!(windows) {
            let either = installation.swap_hint(&io::Error::from_raw_os_error(5)).unwrap();
            assert!(either.contains("run `tooldif upgrade` again; ") && either.ends_with(&hint), "{either}");
        }
    }

    #[test]
    fn a_link_leads_to_the_file_it_names() {
        let (directory, installation) = installation();
        let resolved = fs::canonicalize(&installation.executable).unwrap();
        let usual = without_verbatim_prefix(resolved.clone());
        assert!(!usual.display().to_string().starts_with(r"\\?\"), "{}", usual.display());
        assert_eq!(fs::canonicalize(&usual).unwrap(), resolved);
        assert_eq!(linked_file(&installation.executable).unwrap(), installation.executable);
        let link = directory.path().join("link.exe");
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&installation.executable, &link);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&installation.executable, &link);
        if cfg!(windows) && made.is_err() {
            eprintln!("skipped: this account may not create symbolic links");
            return;
        }
        made.unwrap();
        let file = linked_file(&link).unwrap();
        assert_eq!(file.file_name().unwrap(), "tooldif.exe");
        assert_eq!(fs::canonicalize(&file).unwrap(), resolved);
        assert!(!file.display().to_string().starts_with(r"\\?\"), "{}", file.display());
    }

    #[test]
    fn leftovers_go_and_are_never_upgraded_themselves() {
        let (directory, mut installation) = installation();
        let staged = installation.staged_name();
        assert!(staged.len() <= "tooldif.exe".len(), "it starts wherever the installed one does");
        let leftovers = [".tooldif-old-1.exe", ".tooldif-new-3.exe", &staged];
        for name in leftovers.into_iter().chain([".tooldif-notes.txt", ".xnew.exe"]) {
            fs::write(directory.path().join(name), "x").unwrap();
        }
        installation.remove_leftovers();
        assert_eq!(files(directory.path()), [".tooldif-notes.txt", ".xnew.exe", "tooldif.exe"]);

        installation.refuse_leftover().unwrap();
        for name in leftovers.into_iter().chain([".TNEW.EXE"]) {
            installation.executable = directory.path().join(name);
            let failure = installation.refuse_leftover().unwrap_err();
            assert_eq!(failure.code, "upgrade_recovery_required");
            assert!(failure.message.contains(name), "{}", failure.message);
            let hint = failure.hint.unwrap();
            assert!(hint.contains(&format!("{name} to it first")) && hint.contains("tooldif"), "{hint}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_new_executable_must_report_its_version() {
        let (directory, _) = installation();
        let script = |text: &str, patience| {
            let path = directory.path().join("new");
            let _ = fs::remove_file(&path);
            write_new(&path, format!("#!/bin/sh\n{text}\n").as_bytes()).unwrap();
            verify_version(&path, "tooldif 1.2.4", Duration::from_secs(patience))
        };
        script("echo tooldif 1.2.4", 60).unwrap();
        for (text, patience, why) in [
            ("echo tooldif 1.2.3", 60, "does not report tooldif 1.2.4"),
            ("echo tooldif 1.2.4; exit 1", 60, "does not report tooldif 1.2.4"),
            ("exec sleep 60", 1, "did not report its version in time"),
        ] {
            let failure = script(text, patience).unwrap_err();
            assert_eq!(failure.code, "verification_failed");
            assert!(failure.message.contains(why), "{text}: {}", failure.message);
        }
    }

    #[test]
    fn sha256_is_lowercase_hex_of_the_bytes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert!(is_sha256(&sha256_hex(b"")));
        for bad in ["", "0", &"A".repeat(64), &"0".repeat(65)] {
            assert!(!is_sha256(bad), "{bad}");
        }
    }
}
