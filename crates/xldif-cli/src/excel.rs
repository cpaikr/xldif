//! Reading a workbook for a command: straight from disk, or through Excel
//! when that is the only way to get at it.
//!
//! The reader takes `.xlsx` and `.xlsm` as saved. Two cases need Excel, on
//! Windows with Excel installed:
//!
//! - **A format the reader rejects** (`.xls`, `.xlsb`, a password to open).
//!   A new, hidden Excel opens the file read-only, without recalculating it,
//!   and saves a copy as `.xlsx`, which is read instead.
//! - **A workbook open in Excel**, when `--unsaved` asks for what Excel
//!   holds now rather than the last saved state. The running Excel saves a
//!   copy (`SaveCopyAs`), which leaves the open workbook unsaved and
//!   untouched.
//!
//! Excel is a converter here, never the reader: the copy goes through the
//! same reader as any other file. Copies live in a scratch directory that is
//! removed before the command returns, and are never kept for a later run:
//! the workbooks are confidential. A warning on the workbook says which
//! route it took.
//!
//! Excel gets a time limit that grows with the file (`XLDIF_EXCEL_TIMEOUT`
//! overrides it). Past it the command fails with `excel_timeout`, and a
//! hidden Excel that xldif started is ended; the user's own Excel never is.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use dif_cli::Failure;
use xldif::model::{Warning, Workbook};
use xldif::{Error, ErrorCode};

/// What Excel is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Open a file in a new, hidden Excel and save it as `.xlsx`.
    Convert,
    /// Save a copy of a workbook that a running Excel has open.
    Snapshot,
}

impl Mode {
    #[cfg_attr(not(windows), allow(dead_code, reason = "only Windows drives Excel"))]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::Snapshot => "snapshot",
        }
    }
}

/// What became of the Excel behind a request that ran out of time.
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows drives Excel"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leftover {
    /// None was started: a snapshot asks the user's running Excel.
    NoneStarted,
    /// The hidden Excel xldif started was ended and has exited; its process
    /// id.
    Ended(u32),
    /// The hidden Excel xldif started had exited before the limit passed.
    Exited,
    /// The hidden Excel could not be named, ended, or seen to exit.
    MayRemain,
}

/// Why Excel did not produce a copy.
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows drives Excel"))]
#[derive(Debug)]
enum Refusal {
    /// No running Excel has the workbook open.
    NotOpen,
    /// Excel did not finish within `seconds`.
    TimedOut { seconds: u64, leftover: Leftover },
    /// Anything else, in the words of Excel or the script.
    Failed(String),
}

/// The environment variable that sets how long Excel gets, in seconds.
const TIMEOUT_VAR: &str = "XLDIF_EXCEL_TIMEOUT";

/// How long Excel gets to hand over a workbook of `bytes` bytes: a minute to
/// start, plus ten seconds a MiB, and never less than three minutes. The
/// fixed three minutes this replaced were too short for a large `.xlsb`
/// (issue #36).
fn default_timeout(bytes: u64) -> Duration {
    const MIB: u64 = 1 << 20;
    Duration::from_secs((60 + bytes.saturating_mul(10) / MIB).max(180))
}

/// The time Excel gets: `setting`, the value of `XLDIF_EXCEL_TIMEOUT`, in
/// whole seconds above zero, or when it is unset the default for a file of
/// `bytes` bytes.
fn timeout(setting: Option<&OsStr>, bytes: u64) -> Result<Duration, Error> {
    let Some(setting) = setting else { return Ok(default_timeout(bytes)) };
    match setting.to_str().and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(seconds) if seconds > 0 => Ok(Duration::from_secs(seconds)),
        _ => Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("{TIMEOUT_VAR} must be a whole number of seconds above 0, not {:?}", setting.to_string_lossy()),
        )
        .with_hint(format!(
            "unset {TIMEOUT_VAR} for the default, which grows with the file's size from three minutes"
        ))),
    }
}

/// The time Excel gets for the workbook at `path`. Called before Excel
/// starts, so a bad setting fails without starting it.
fn timeout_for(path: &Path) -> Result<Duration, Failure> {
    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    Ok(timeout(std::env::var_os(TIMEOUT_VAR).as_deref(), bytes)?)
}

/// The failure for a request that ran out of time; `doing` says what Excel
/// was asked, `next` adds to the hint.
fn timed_out(doing: &str, seconds: u64, leftover: Leftover, next: &str) -> Failure {
    let leftover = match leftover {
        Leftover::NoneStarted => String::new(),
        Leftover::Ended(pid) => format!("; xldif ended the hidden Excel it had started (process {pid})"),
        Leftover::Exited => "; the hidden Excel xldif started had already exited".to_owned(),
        Leftover::MayRemain => "; the hidden Excel xldif started may still be running".to_owned(),
    };
    let within = if seconds == 1 { "1 second".to_owned() } else { format!("{seconds} seconds") };
    Failure::new(
        "excel_timeout",
        format!("Excel did not finish {doing} within {within}{leftover}"),
        Some(format!(
            "retrying may work, since a busy machine or other Excel instances slow Excel down; or set \
             {TIMEOUT_VAR} to more seconds{next}"
        )),
    )
}

/// The failure for a workbook Excel was asked for and did not hand over.
fn not_handed_over(message: String, hint: &str) -> Failure {
    Failure::new("excel_failed", message, Some(hint.to_owned()))
}

/// A directory for the copies Excel writes, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, Failure> {
        let mut attempt = 0u32;
        loop {
            let dir = std::env::temp_dir().join(format!("xldif-{}-{attempt}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
                Err(e) => {
                    return Err(Error::new(ErrorCode::IoError, format!("creating {}: {e}", dir.display())).into());
                }
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Whether another program holds the file open and refuses writers, as
/// Excel does with a workbook it has open for editing.
#[cfg(windows)]
pub fn in_use(path: &Path) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    // Opening for writing writes nothing.
    matches!(
        std::fs::OpenOptions::new().write(true).open(path),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
    )
}

#[cfg(not(windows))]
pub fn in_use(_: &Path) -> bool {
    false
}

/// Whether the reader rejected the file for a reason Excel can remove: a
/// compound file (`.xls`, or an encrypted workbook) or a binary workbook.
fn convertible(path: &Path) -> bool {
    use std::io::Read as _;
    const OLE_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    let mut head = [0u8; 8];
    let compound = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == OLE_MAGIC;
    compound || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsb"))
}

/// What the script has said so far: the process id of the Excel it started
/// (convert mode), and its last other line, the answer.
#[cfg_attr(not(windows), allow(dead_code, reason = "only Windows drives Excel"))]
#[derive(Default)]
struct Said {
    excel: Option<u32>,
    answer: String,
}

impl Said {
    #[cfg_attr(not(windows), allow(dead_code, reason = "only Windows drives Excel"))]
    fn take(&mut self, line: String) {
        match line.strip_prefix("pid\t") {
            Some(pid) => self.excel = pid.parse().ok().filter(|&pid| pid != 0),
            None if !line.is_empty() => self.answer = line,
            None => {}
        }
    }
}

// Ending Excel goes through `taskkill` and `tasklist`, not a process handle
// (`OpenProcess`, `TerminateProcess`, `WaitForSingleObject`): the workspace
// forbids unsafe code, and `forbid` cannot be lifted for one module.

/// Whether an `EXCEL.EXE` with process id `pid` is running, or `None` when
/// `tasklist` cannot say.
#[cfg(windows)]
fn excel_running(root: &Path, pid: u32) -> Option<bool> {
    use std::process::{Command, Stdio};
    let out = Command::new(root.join(r"System32\tasklist.exe"))
        .args(["/FI", &format!("PID eq {pid}"), "/FI", "IMAGENAME eq EXCEL.EXE", "/NH", "/FO", "CSV"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| lists_excel(&String::from_utf8_lossy(&out.stdout), pid))
}

/// Whether `tasklist /NH /FO CSV` output lists an `EXCEL.EXE` with process
/// id `pid`: a line `"EXCEL.EXE","1234",...`. With no match `tasklist`
/// prints a notice in the system's language instead, and still exits 0.
#[cfg(any(windows, test))]
fn lists_excel(stdout: &str, pid: u32) -> bool {
    let pid = pid.to_string();
    stdout.lines().any(|line| {
        let mut fields = line.trim().trim_start_matches('"').split("\",\"");
        fields.next().is_some_and(|image| image.eq_ignore_ascii_case("EXCEL.EXE")) && fields.next() == Some(&pid)
    })
}

/// Ends the hidden Excel with process id `pid` that the script started, and
/// says what became of it; `running` is whether it was running when the
/// limit passed. `taskkill`'s exit status cannot say: it is 0 when its
/// filter matches nothing, and `/F` returns before the process has exited.
/// So `tasklist` decides, and Excel counts as ended only once it is gone.
///
/// The script holds this Excel through COM until the script is ended, so
/// it was running when it was named; its id could have gone to another Excel
/// only if it crashed between being named and the limit, which the
/// `IMAGENAME` filter narrows to another Excel but cannot rule out.
#[cfg(windows)]
fn end_excel(root: &Path, pid: u32, running: Option<bool>) -> Leftover {
    use std::process::{Command, Stdio};
    use std::time::Instant;

    /// How long an ended Excel gets to exit, which it normally does at once.
    const EXITING: Duration = Duration::from_secs(30);
    match running {
        Some(true) => {}
        Some(false) => return Leftover::Exited,
        None => return Leftover::MayRemain,
    }
    let _ = Command::new(root.join(r"System32\taskkill.exe"))
        .args(["/F", "/PID", &pid.to_string(), "/FI", "IMAGENAME eq EXCEL.EXE"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let started = Instant::now();
    loop {
        match excel_running(root, pid) {
            Some(false) => return Leftover::Ended(pid),
            _ if started.elapsed() >= EXITING => return Leftover::MayRemain,
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(windows)]
fn excel(mode: Mode, input: &Path, output: &Path, scratch: &Scratch, limit: Duration) -> Result<(), Refusal> {
    use std::io::BufRead as _;
    use std::process::{Command, Stdio};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Instant;

    /// How long past the limit to wait for the script to name the Excel it
    /// is starting: Excel outlives the script, so it must be named to be
    /// ended. Excel normally starts within seconds.
    const STARTING: Duration = Duration::from_secs(60);
    let failed = |message: String| Refusal::Failed(message);

    let script = scratch.0.join("excel.ps1");
    std::fs::write(&script, include_str!("excel.ps1")).map_err(|e| failed(format!("writing the Excel script: {e}")))?;
    // Windows PowerShell by its full path: it is part of Windows, and a
    // `powershell` found on PATH need not be.
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut child = Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .env("XLDIF_EXCEL_MODE", mode.as_str())
        .env("XLDIF_EXCEL_IN", input)
        .env("XLDIF_EXCEL_OUT", output)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| failed(format!("starting PowerShell: {e}")))?;
    // A thread drains the pipe line by line, so it never fills whatever the
    // script writes, while this one watches the clock. The channel closes
    // when PowerShell closes its output, as it exits.
    let stdout = child.stdout.take().expect("stdout is piped");
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            if send.send(String::from_utf8_lossy(&line).trim().to_owned()).is_err() {
                break;
            }
            line.clear();
        }
    });
    let started = Instant::now();
    // Past the limit, a conversion still waits for its Excel to be named.
    let patience = if mode == Mode::Convert { limit.saturating_add(STARTING) } else { limit };
    let until = |said: &Said| if said.excel.is_none() { patience } else { limit };
    let mut said = Said::default();
    let finished = loop {
        // Once the limit has passed this takes only what is already queued.
        match lines.recv_timeout(until(&said).saturating_sub(started.elapsed())) {
            Ok(line) => said.take(line),
            Err(RecvTimeoutError::Disconnected) => break true,
            Err(RecvTimeoutError::Timeout) => break false,
        }
        // "ok" is the script's last line: Excel has saved the copy and been
        // let go, whether or not the limit has passed meanwhile.
        if said.answer == "ok" {
            break true;
        }
    };
    // Whether the Excel was still there when the limit passed, asked before
    // PowerShell, which holds it, is ended.
    let running = match (finished, mode, said.excel) {
        (false, Mode::Convert, Some(pid)) => excel_running(&root, pid),
        _ => None,
    };
    // The answer may have come while that was asked.
    while let Ok(line) = lines.try_recv() {
        said.take(line);
    }
    if !finished && said.answer != "ok" {
        let _ = child.kill();
        let _ = child.wait();
        let leftover = match (mode, said.excel) {
            // The running Excel a snapshot asks is the user's: never ended.
            (Mode::Snapshot, _) => Leftover::NoneStarted,
            (Mode::Convert, Some(pid)) => end_excel(&root, pid, running),
            (Mode::Convert, None) => Leftover::MayRemain,
        };
        return Err(Refusal::TimedOut { seconds: limit.as_secs(), leftover });
    }
    child.wait().map_err(|e| failed(format!("waiting for PowerShell: {e}")))?;
    match said.answer.split_once('\t') {
        _ if said.answer == "ok" && output.is_file() => Ok(()),
        Some(("not_open", _)) => Err(Refusal::NotOpen),
        Some((_, message)) => Err(failed(message.to_owned())),
        None => Err(failed("PowerShell could not run the Excel script".to_owned())),
    }
}

#[cfg(not(windows))]
fn excel(_: Mode, _: &Path, _: &Path, _: &Scratch, _: Duration) -> Result<(), Refusal> {
    Err(Refusal::Failed("this needs Windows with Excel installed".to_owned()))
}

fn note(code: &'static str, message: &str) -> Warning {
    Warning { code, message: message.to_owned() }
}

/// Reads the workbook at `path`. With `unsaved`, a workbook that is open in
/// Excel is read as Excel holds it now.
pub fn read(path: &Path, unsaved: bool) -> Result<Workbook, Failure> {
    let mut notes = Vec::new();
    let mut scratch = None;
    let mut source = path.to_path_buf();
    // Another program holding the file open and refusing writers is the
    // sign of a workbook open in Excel; it is not proof either way (a file
    // that is read-only on disk never shows it), so `--unsaved` asks Excel
    // whatever it says.
    let held = in_use(path);
    if unsaved && cfg!(windows) {
        let limit = timeout_for(path)?;
        let dir = Scratch::new()?;
        // The copy keeps the workbook's format, so its extension too.
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("xlsx");
        let copy = dir.0.join(format!("open.{extension}"));
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        match excel(Mode::Snapshot, &full, &copy, &dir, limit) {
            Ok(()) => {
                source = copy;
                scratch = Some(dir);
                notes.push(note("unsaved_state", "read as Excel has it open now, unsaved edits included"));
            }
            // Nobody has it open: the file on disk is all there is.
            Err(Refusal::NotOpen) if !held => {}
            Err(Refusal::NotOpen) => {
                return Err(not_handed_over(
                    format!(
                        "{} is open in another program, but no running Excel has it open under this path",
                        path.display()
                    ),
                    "a workbook opened from OneDrive or SharePoint is known to Excel by its web address: save a local copy and compare that, or drop --unsaved to read the last saved state",
                ));
            }
            Err(Refusal::TimedOut { seconds, leftover }) => {
                return Err(timed_out(
                    &format!("handing over {} as it is open now", path.display()),
                    seconds,
                    leftover,
                    ", or drop --unsaved to read the last saved state",
                ));
            }
            Err(Refusal::Failed(message)) => {
                return Err(not_handed_over(
                    format!("Excel could not hand over {} as it is open now: {message}", path.display()),
                    "drop --unsaved to read the last saved state",
                ));
            }
        }
    } else if held {
        notes.push(note(
            "open_in_another_program",
            "the file is open in another program, probably Excel; this is its last saved state (pass --unsaved to read what Excel has now)",
        ));
    }
    let mut book = match xldif::read_path(&source) {
        Ok(book) => book,
        Err(e) if cfg!(windows) && e.code == ErrorCode::UnsupportedFormat && convertible(&source) => {
            let limit = timeout_for(&source)?;
            let dir = match scratch.take() {
                Some(dir) => dir,
                None => Scratch::new()?,
            };
            let converted = dir.0.join("converted.xlsx");
            let full = std::path::absolute(&source).unwrap_or_else(|_| source.clone());
            let rejected = |why: &str| -> Failure {
                Error { hint: None, ..e }
                    .with_hint(format!(
                        "Excel could not convert it either: {why} (for a password to open, set XLDIF_PASSWORD)"
                    ))
                    .into()
            };
            match excel(Mode::Convert, &full, &converted, &dir, limit) {
                Ok(()) => {}
                // Excel may well convert the file given longer, so the
                // reader's refusal is not the answer.
                Err(Refusal::TimedOut { seconds, leftover }) => {
                    return Err(timed_out(&format!("converting {}", path.display()), seconds, leftover, ""));
                }
                Err(Refusal::Failed(message)) => return Err(rejected(&message)),
                Err(Refusal::NotOpen) => return Err(rejected("it found no workbook to convert")),
            }
            notes.push(note(
                "converted_by_excel",
                "read through a copy Excel saved as .xlsx without recalculating it: values are as last saved in \
                 the file, and fonts and colours as Excel rewrote them",
            ));
            xldif::read_path(&converted)?
        }
        Err(e) => return Err(e.into()),
    };
    notes.append(&mut book.warnings);
    book.warnings = notes;
    Ok(book)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::time::Duration;

    use xldif::ErrorCode;

    use super::{Said, default_timeout, lists_excel, timeout};

    #[test]
    fn tasklist_output_names_an_excel_only_by_its_image_and_exact_id() {
        let listed = "\"EXCEL.EXE\",\"4242\",\"Console\",\"1\",\"98,304 K\"\r\n";
        assert!(lists_excel(listed, 4242));
        assert!(lists_excel(&listed.to_lowercase(), 4242));
        assert!(!lists_excel(listed, 424));
        assert!(!lists_excel(listed, 42_420));
        assert!(!lists_excel("\"EXCELX.EXE\",\"4242\",\"Console\",\"1\",\"1 K\"", 4242));
        assert!(!lists_excel("INFO: No tasks are running which match the specified criteria.\r\n", 4242));
        assert!(!lists_excel("", 4242));
    }

    const MIB: u64 = 1 << 20;

    #[test]
    fn the_default_grows_with_the_file_from_three_minutes() {
        let seconds = |bytes| default_timeout(bytes).as_secs();
        assert_eq!(seconds(0), 180);
        assert_eq!(seconds(12 * MIB), 180);
        assert_eq!(seconds(13 * MIB), 190);
        assert_eq!(seconds(50 * MIB), 560);
        assert_eq!(seconds(100 * MIB), 1060);
        // Never overflows.
        assert!(seconds(u64::MAX) > 180);
    }

    #[test]
    fn the_setting_overrides_the_default_in_whole_seconds() {
        let set = |value: &str| timeout(Some(OsStr::new(value)), 100 * MIB);
        assert_eq!(timeout(None, 100 * MIB).unwrap(), Duration::from_secs(1060));
        assert_eq!(set("600").unwrap(), Duration::from_secs(600));
        assert_eq!(set(" 5 ").unwrap(), Duration::from_secs(5));
        for bad in ["", "0", "-1", "1.5", "10s", "ten"] {
            let e = set(bad).unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidArgument, "{bad:?}");
            assert!(e.message.starts_with("XLDIF_EXCEL_TIMEOUT must be"), "{}", e.message);
            assert!(e.hint.is_some());
        }
    }

    #[test]
    fn the_script_names_its_excel_apart_from_its_answer() {
        let mut said = Said::default();
        for line in ["pid\t4242", "", "ok", ""] {
            said.take(line.to_owned());
        }
        assert_eq!((said.excel, said.answer.as_str()), (Some(4242), "ok"));
        let mut said = Said::default();
        said.take("pid\t0".to_owned());
        said.take("failed\tExcel cannot open the file".to_owned());
        assert_eq!((said.excel, said.answer.as_str()), (None, "failed\tExcel cannot open the file"));
    }
}
