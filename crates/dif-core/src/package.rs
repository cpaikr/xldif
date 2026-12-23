//! The OPC package: a bounded ZIP archive, member lookup, and relationships.
//!
//! Every read is capped so a hostile or corrupt file fails with
//! `invalid_archive` instead of exhausting memory: archive size, member
//! count, each member's decompressed size (measured while reading, since
//! declared sizes can lie), and the total decompressed across one file.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::rc::Rc;

use zip::ZipArchive;

use crate::xml::{Event, Parser};
use crate::{Error, ErrorCode};

/// The kind of file a tool reads, as its messages name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    /// The tool: `xldif`.
    pub tool: &'static str,
    /// The program that writes the files: `Excel`.
    pub app: &'static str,
    /// One file: `workbook`.
    pub noun: &'static str,
    /// The program's older format, which the tool does not read: `.xls`.
    pub legacy: &'static str,
    /// What to save such a file as: `.xlsx`.
    pub extension: &'static str,
}

/// Bounds on what one file may make the reader do. The defaults sit far
/// above real files; tests lower them to exercise each bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_members: usize,
    /// One member's decompressed size, measured while reading.
    pub max_member_bytes: u64,
    /// All members read from one file, decompressed.
    pub max_total_bytes: u64,
    /// The relationships of one part. Excel allows a sheet 65,530
    /// hyperlinks, each of which is one.
    pub max_relationships: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_file_bytes: 1 << 30,
            max_members: 20_000,
            max_member_bytes: 1 << 30,
            max_total_bytes: 4 << 30,
            max_relationships: 200_000,
        }
    }
}

/// How much of a file may be read to list its members, for each member
/// allowed. The entry of an Office member takes about a hundred bytes; the
/// least an entry can take is 47.
const DIRECTORY_BYTES_PER_MEMBER: u64 = 512;

const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
/// OLE compound files: the older binary formats, and password-protected
/// files of the newer ones.
const OLE_MAGIC: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::InvalidArchive, message)
}

/// One relationship from a `.rels` part, its target resolved to a member name.
#[derive(Debug, Clone)]
pub struct Relationship {
    pub id: String,
    /// The relationship type's last path segment, such as `slide`. The
    /// transitional and strict namespaces differ only before it.
    pub kind: String,
    /// A member name for an internal target; the address as written for an
    /// external one.
    pub target: String,
    /// Points outside the package (a web address, a linked file).
    pub external: bool,
}

/// What one part refers to, in file order. No two have the same id.
#[derive(Debug, Clone, Default)]
pub struct Relationships {
    list: Vec<Relationship>,
    /// Where each id is in `list`: a sheet can name 65,530 hyperlinks.
    by_id: HashMap<String, usize>,
}

impl Relationships {
    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.by_id.get(id).map(|&i| &self.list[i])
    }

    /// The first part of this package that is of `kind`.
    pub fn part(&self, kind: &str) -> Option<&Relationship> {
        self.list.iter().find(|r| r.kind == kind && !r.external)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Relationship> {
        self.list.iter()
    }
}

impl<'a> IntoIterator for &'a Relationships {
    type Item = &'a Relationship;
    type IntoIter = std::slice::Iter<'a, Relationship>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

pub struct Package<R> {
    archive: ZipArchive<Metered<R>>,
    /// Lower-cased member name → actual name; some generators vary case.
    names: HashMap<String, String>,
    /// Lower-cased names of which the archive has members that differ.
    ambiguous: HashSet<String>,
    read_total: u64,
    format: Format,
    limits: Limits,
}

/// A reader that gives at most `left` bytes. `ZipArchive` reads the whole
/// directory before it says how many members there are, and a member takes
/// about ten times the memory its entry takes of the file: without this, a
/// file within the size limit could exhaust memory first.
struct Metered<R> {
    inner: R,
    left: Rc<Cell<u64>>,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        let left = self.left.get().checked_sub(n as u64);
        self.left.set(left.ok_or_else(|| std::io::Error::other("its list of members is too long"))?);
        Ok(n)
    }
}

impl<R: Seek> Seek for Metered<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

/// Classifies the first bytes of a file before treating it as a ZIP.
fn check_magic(head: &[u8], format: &Format) -> Result<(), Error> {
    let Format { tool, app, noun, legacy, extension } = format;
    if head.starts_with(ZIP_MAGIC) {
        Ok(())
    } else if head.starts_with(OLE_MAGIC) {
        Err(Error::new(
            ErrorCode::UnsupportedFormat,
            format!("this is a legacy {legacy} {noun} or a password-protected {noun}, which {tool} cannot read"),
        )
        .with_hint(format!("save it from {app} as {extension} without a password to open, then compare that copy")))
    } else {
        Err(invalid(format!("the file is not a ZIP-based {app} {noun}")))
    }
}

/// The names, in lower case, that members with different contents share in
/// the directory at `start`. Which of them is read depends on the program,
/// and `ZipArchive` keeps the last without saying which names had others.
fn ambiguous_names(mut reader: impl Read + Seek, start: u64) -> std::io::Result<HashSet<String>> {
    reader.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::new(reader);
    let mut contents = HashMap::new();
    let mut ambiguous = HashSet::new();
    loop {
        let mut signature = [0; 4];
        reader.read_exact(&mut signature)?;
        if &signature != b"PK\x01\x02" {
            return Ok(ambiguous);
        }
        let mut entry = [0; 42];
        reader.read_exact(&mut entry)?;
        let length = |at: usize| usize::from(u16::from_le_bytes([entry[at], entry[at + 1]]));
        let (name, extra, comment) = (length(24), length(26), length(28));
        let mut rest = vec![0; name + extra + comment];
        reader.read_exact(&mut rest)?;
        let name = String::from_utf8_lossy(&rest[..name]).to_ascii_lowercase();
        // The checksum and the size.
        let content = [&entry[12..16], &entry[20..24]].concat();
        if contents.insert(name.clone(), content.clone()).is_some_and(|earlier| earlier != content) {
            ambiguous.insert(name);
        }
    }
}

impl Package<File> {
    pub fn open(path: &Path, format: &Format, limits: &Limits) -> Result<Self, Error> {
        let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                Error::new(ErrorCode::FileNotFound, format!("{} does not exist", path.display()))
            }
            _ => Error::new(ErrorCode::IoError, format!("reading {}: {e}", path.display())),
        })?;
        if !meta.is_file() {
            return Err(Error::new(ErrorCode::FileNotFound, format!("{} is not a file", path.display())));
        }
        let io = |e: std::io::Error| Error::new(ErrorCode::IoError, format!("reading {}: {e}", path.display()));
        let mut file = File::open(path).map_err(io)?;
        let mut head = Vec::new();
        (&mut file).take(8).read_to_end(&mut head).map_err(io)?;
        check_magic(&head, format)?;
        Self::new(file, format, limits)
    }
}

impl Package<std::io::Cursor<Vec<u8>>> {
    /// A file held in memory, checked to start like a ZIP.
    pub fn from_bytes(bytes: Vec<u8>, format: &Format, limits: &Limits) -> Result<Self, Error> {
        check_magic(&bytes[..bytes.len().min(8)], format)?;
        Self::new(std::io::Cursor::new(bytes), format, limits)
    }
}

impl<R: Read + Seek> Package<R> {
    pub fn new(mut reader: R, format: &Format, limits: &Limits) -> Result<Self, Error> {
        let io = |e: std::io::Error| Error::new(ErrorCode::IoError, format!("reading the {}: {e}", format.noun));
        if reader.seek(SeekFrom::End(0)).map_err(io)? > limits.max_file_bytes {
            return Err(invalid(format!("the file is larger than {} bytes", limits.max_file_bytes)));
        }
        reader.rewind().map_err(io)?;
        let directory = (limits.max_members as u64).saturating_mul(DIRECTORY_BYTES_PER_MEMBER);
        // With room for finding where the directory is.
        let left = Rc::new(Cell::new(directory.saturating_add(1 << 16)));
        let unreadable = |e: &dyn std::fmt::Display| invalid(format!("the ZIP container is unreadable: {e}"));
        let metered = Metered { inner: reader, left: Rc::clone(&left) };
        let mut archive = ZipArchive::new(metered).map_err(|e| unreadable(&e))?;
        // The members have bounds of their own.
        left.set(u64::MAX);
        if archive.len() > limits.max_members {
            return Err(invalid(format!("the archive has more than {} members", limits.max_members)));
        }
        let mut names = HashMap::new();
        for name in archive.file_names() {
            let name = name.map_err(|e| invalid(format!("a member name is unreadable: {e}")))?.into_owned();
            names.insert(name.to_ascii_lowercase(), name);
        }
        let mut ambiguous = HashSet::new();
        if archive.has_duplicate_names() || names.len() < archive.len() {
            let start = archive.central_directory_start();
            let mut reader = archive.into_inner();
            ambiguous = ambiguous_names(&mut reader, start).map_err(|e| unreadable(&e))?;
            archive = ZipArchive::new(reader).map_err(|e| unreadable(&e))?;
        }
        Ok(Self { archive, names, ambiguous, read_total: 0, format: *format, limits: *limits })
    }

    /// The member as text (see [`decode`]), or `None` when absent.
    pub fn read_text(&mut self, name: &str) -> Result<Option<String>, Error> {
        let Some((actual, bytes)) = self.read_member(name)? else {
            return Ok(None);
        };
        decode(bytes)
            .map(Some)
            .ok_or_else(|| Error::new(ErrorCode::InvalidXml, format!("{actual} is not UTF-8 or UTF-16 text")))
    }

    /// The member's bytes (a picture), or `None` when absent, under the same
    /// bounds as text.
    pub fn read_bytes(&mut self, name: &str) -> Result<Option<Vec<u8>>, Error> {
        Ok(self.read_member(name)?.map(|(_, bytes)| bytes))
    }

    fn read_member(&mut self, name: &str) -> Result<Option<(String, Vec<u8>)>, Error> {
        let key = name.to_ascii_lowercase();
        let Some(actual) = self.names.get(&key).cloned() else {
            return Ok(None);
        };
        if self.ambiguous.contains(&key) {
            return Err(invalid(format!("the archive has members named {actual} that differ")));
        }
        let Limits { max_member_bytes, max_total_bytes, .. } = self.limits;
        let room = max_member_bytes.min(max_total_bytes.saturating_sub(self.read_total));
        let mut member = self.archive.by_name(&actual).map_err(|e| invalid(format!("{actual}: {e}")))?;
        let mut bytes = Vec::new();
        (&mut member)
            .take(room.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| invalid(format!("{actual} cannot be decompressed: {e}")))?;
        drop(member);
        let len = bytes.len() as u64;
        // Charged before any rejection, so retries cannot decompress past
        // the file's budget.
        self.read_total += len;
        if len > max_member_bytes {
            return Err(invalid(format!("{actual} decompresses to more than {max_member_bytes} bytes")));
        }
        if len > room {
            let noun = self.format.noun;
            return Err(invalid(format!("the {noun} decompresses to more than {max_total_bytes} bytes")));
        }
        Ok(Some((actual, bytes)))
    }

    /// The relationships of `part` (from `<dir>/_rels/<file>.rels`), with
    /// internal targets resolved against the part's directory and external
    /// ones (hyperlinks, linked files) kept as written.
    pub fn relationships(&mut self, part: &str) -> Result<Relationships, Error> {
        let (dir, file) = part.rsplit_once('/').map_or(("", part), |(d, f)| (d, f));
        let rels_name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let Some(text) = self.read_text(&rels_name)? else {
            return Ok(Relationships::default());
        };
        let mut parser = Parser::new(&text, &rels_name);
        parser.root(&["Relationships"])?;
        let mut out = Relationships::default();
        loop {
            match parser.next()? {
                Event::Start(e) if e.name == "Relationship" => {
                    let external = e.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External"));
                    let (Some(id), Some(kind), Some(target)) = (e.attr("Id"), e.attr("Type"), e.attr("Target")) else {
                        continue;
                    };
                    let most = self.limits.max_relationships;
                    if out.list.len() == most {
                        return Err(invalid(format!("{rels_name} has more than {most} relationships")));
                    }
                    if out.by_id.insert(id.to_owned(), out.list.len()).is_some() {
                        let twice = format!("{rels_name} has two relationships with the id {id:?}");
                        return Err(Error::new(ErrorCode::InvalidXml, twice));
                    }
                    out.list.push(Relationship {
                        id: id.to_owned(),
                        kind: kind.rsplit('/').next().unwrap_or(kind).to_owned(),
                        target: if external { target.to_owned() } else { resolve(dir, target) },
                        external,
                    });
                }
                Event::Eof => return Ok(out),
                _ => {}
            }
        }
    }

    /// The content type declared for `part` in `[Content_Types].xml`.
    pub fn content_type(&mut self, part: &str) -> Result<Option<String>, Error> {
        let Some(text) = self.read_text("[Content_Types].xml")? else {
            return Ok(None);
        };
        let wanted = format!("/{part}");
        let ext = part.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        let mut parser = Parser::new(&text, "[Content_Types].xml");
        parser.root(&["Types"])?;
        let mut by_default = None;
        let mut overridden = None;
        // Read to the end, so a truncated part fails rather than answering
        // from its first half.
        loop {
            match parser.next()? {
                Event::Start(e) if e.name == "Override" => {
                    if overridden.is_none() && e.attr("PartName").is_some_and(|p| p.eq_ignore_ascii_case(&wanted)) {
                        overridden = Some(e.attr("ContentType").map(str::to_owned));
                    }
                }
                Event::Start(e) if e.name == "Default" => {
                    if e.attr("Extension").map(str::to_ascii_lowercase) == ext {
                        by_default = e.attr("ContentType").map(str::to_owned);
                    }
                }
                Event::Eof => return Ok(overridden.unwrap_or(by_default)),
                _ => {}
            }
        }
    }
}

/// A part's text: UTF-8 (a leading BOM dropped), or UTF-16 when a BOM says
/// so, which XML allows. Office writes UTF-8; other writers may not. `None`
/// for malformed text.
fn decode(bytes: Vec<u8>) -> Option<String> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        if !rest.len().is_multiple_of(2) {
            return None;
        }
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16(&units).ok()
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let mut text = String::from_utf8(bytes).ok()?;
            if text.starts_with('\u{feff}') {
                text.drain(..'\u{feff}'.len_utf8());
            }
            Some(text)
        }
    }
}

/// Resolves a relationship target against the source part's directory.
fn resolve(dir: &str, target: &str) -> String {
    let joined = if let Some(abs) = target.strip_prefix('/') {
        abs.to_owned()
    } else if dir.is_empty() {
        target.to_owned()
    } else {
        format!("{dir}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::{Format, Limits, Package, resolve};
    use crate::{Error, ErrorCode};

    const WORKBOOK: Format =
        Format { tool: "xldif", app: "Excel", noun: "workbook", legacy: ".xls", extension: ".xlsx" };

    type InMemory = Package<std::io::Cursor<Vec<u8>>>;

    fn open_with(bytes: Vec<u8>, limits: &Limits) -> Result<InMemory, Error> {
        Package::from_bytes(bytes, &WORKBOOK, limits)
    }

    fn open(members: &[(&str, &str)]) -> InMemory {
        open_with(zipped(members), &Limits::default()).unwrap()
    }

    fn zipped(members: &[(&str, &str)]) -> Vec<u8> {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, text) in members {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn targets_resolve_relative_and_absolute() {
        assert_eq!(resolve("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(resolve("xl/worksheets", "../comments1.xml"), "xl/comments1.xml");
        assert_eq!(resolve("xl", "/xl/styles.xml"), "xl/styles.xml");
        assert_eq!(resolve("", "xl/workbook.xml"), "xl/workbook.xml");
    }

    #[test]
    fn parts_may_be_utf16() {
        let le: Vec<u8> =
            [0xFF, 0xFE].into_iter().chain("<a>é</a>".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> =
            [0xFE, 0xFF].into_iter().chain("<a>é</a>".encode_utf16().flat_map(u16::to_be_bytes)).collect();
        assert_eq!(super::decode(le).as_deref(), Some("<a>é</a>"));
        assert_eq!(super::decode(be).as_deref(), Some("<a>é</a>"));
        assert_eq!(super::decode(vec![0xFF, 0xFE, 0x41]), None);
        assert_eq!(super::decode(b"\xEF\xBB\xBF<a/>".to_vec()).as_deref(), Some("<a/>"));
        assert_eq!(super::decode(vec![0xC3]), None);
    }

    #[test]
    fn any_reader_is_held_to_the_file_size_bound() {
        let bytes = zipped(&[("a.xml", "<a/>")]);
        let limits = Limits { max_file_bytes: bytes.len() as u64 - 1, ..Limits::default() };
        let err = Package::new(std::io::Cursor::new(bytes), &WORKBOOK, &limits).err().unwrap();
        assert_eq!((err.code, err.message.contains("larger than")), (ErrorCode::InvalidArchive, true), "{err}");
    }

    #[test]
    fn a_rejected_member_still_spends_the_budget() {
        let bytes = zipped(&[("big.xml", &"x".repeat(100))]);
        let limits = Limits { max_member_bytes: 50, max_total_bytes: 120, ..Limits::default() };
        let mut pkg = open_with(bytes, &limits).unwrap();
        // Each failed read decompresses up to the member bound and is charged.
        assert!(pkg.read_bytes("big.xml").is_err());
        assert!(pkg.read_bytes("big.xml").is_err());
        let err = pkg.read_bytes("big.xml").unwrap_err();
        assert!(err.message.contains("the workbook decompresses"), "{err}");
    }

    /// A ZIP of nothing but a directory: empty members with these names.
    fn directory_of(names: impl ExactSizeIterator<Item = String>) -> Vec<u8> {
        let mut out = b"PK\x03\x04".to_vec();
        let start = u32::try_from(out.len()).unwrap();
        let count = u16::try_from(names.len()).unwrap();
        for name in names {
            out.extend_from_slice(b"PK\x01\x02\x14\0\x14\0");
            out.extend_from_slice(&[0; 20]);
            out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
            out.extend_from_slice(&[0; 16]);
            out.extend_from_slice(name.as_bytes());
        }
        let size = u32::try_from(out.len()).unwrap() - start;
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        for n in [count, count] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for n in [size, start] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.extend_from_slice(&[0; 2]);
        out
    }

    #[test]
    fn a_long_list_of_members_is_refused_before_it_is_read_whole() {
        let limits = Limits { max_members: 100, ..Limits::default() };
        let open = |count: u16| {
            let names = (0..count).map(|i| format!("{i:x}"));
            open_with(directory_of(names), &limits).err().map(|e| (e.code, e.message))
        };
        assert_eq!(open(100), None);
        let (code, message) = open(101).unwrap();
        assert_eq!((code, message.contains("more than 100 members")), (ErrorCode::InvalidArchive, true), "{message}");
        // Past the room 100 members need, the count is never reached.
        let (code, message) = open(60_000).unwrap();
        assert_eq!((code, message.contains("list of members")), (ErrorCode::InvalidArchive, true), "{message}");
    }

    #[test]
    fn the_bound_on_the_list_of_members_does_not_bound_the_members() {
        // Hardly compressible, and longer than the room one member's entry has.
        let word = |i: u32| format!("{:08x}", i.wrapping_mul(2_654_435_761));
        let text = (0..20_000).map(word).collect::<Vec<_>>().concat();
        let bytes = zipped(&[("a.xml", &text)]);
        assert!(bytes.len() > (1 << 16) + 512);
        let mut pkg = open_with(bytes, &Limits { max_members: 1, ..Limits::default() }).unwrap();
        assert_eq!(pkg.read_text("a.xml").unwrap(), Some(text));
    }

    #[test]
    fn members_of_one_name_are_refused_where_it_matters_which_is_read() {
        // The writer has no name twice, so the last is renamed in the bytes.
        let book = |last: &str, text: &str| {
            let mut bytes = zipped(&[("a.xml", "<a/>"), ("b.xml", "<b/>"), ("c.xml", text)]);
            let mut at = 0;
            while let Some(found) = bytes[at..].windows(5).position(|w| w == b"c.xml") {
                at += found;
                bytes[at..at + 5].copy_from_slice(last.as_bytes());
            }
            open_with(bytes, &Limits::default()).unwrap()
        };
        for last in ["a.xml", "A.xml"] {
            let mut pkg = book(last, "<other/>");
            let err = pkg.read_text("a.xml").unwrap_err();
            assert_eq!((err.code, err.message.contains("that differ")), (ErrorCode::InvalidArchive, true), "{err}");
            assert_eq!(pkg.read_text("b.xml").unwrap().as_deref(), Some("<b/>"));
            // One written twice is the same whichever is read.
            assert_eq!(book(last, "<a/>").read_text("a.xml").unwrap().as_deref(), Some("<a/>"));
        }
    }

    fn rels(entries: &[(&str, &str, &str, &str)]) -> String {
        let entry = |(id, kind, target, mode): &(&str, &str, &str, &str)| {
            format!(r#"<Relationship Id="{id}" Type="a/b/{kind}" Target="{target}" TargetMode="{mode}"/>"#)
        };
        format!("<Relationships>{}</Relationships>", entries.iter().map(entry).collect::<Vec<_>>().concat())
    }

    #[test]
    fn relationships_are_found_by_id_and_by_kind() {
        let text = rels(&[
            ("r3", "theme", "http://example.com/theme.xml", "External"),
            ("r1", "worksheet", "w/1.xml", "Internal"),
            ("r2", "theme", "/xl/theme1.xml", "Internal"),
            ("r4", "theme", "theme2.xml", "Internal"),
        ]);
        let found = open(&[("xl/_rels/workbook.xml.rels", &text)]).relationships("xl/workbook.xml").unwrap();
        assert_eq!(found.get("r1").map(|r| (r.kind.as_str(), r.target.as_str())), Some(("worksheet", "xl/w/1.xml")));
        assert_eq!(
            found.get("r3").map(|r| (r.external, r.target.as_str())),
            Some((true, "http://example.com/theme.xml"))
        );
        assert_eq!(found.part("theme").map(|r| r.target.as_str()), Some("xl/theme1.xml"));
        assert_eq!((found.get("r5").is_none(), found.part("styles").is_none()), (true, true));
        assert_eq!(found.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r3", "r1", "r2", "r4"]);
        let none = open(&[("a.xml", "<a/>")]).relationships("a.xml").unwrap();
        assert_eq!(none.iter().count(), 0);
    }

    #[test]
    fn a_damaged_relationships_part_is_refused() {
        let limits = Limits { max_relationships: 2, ..Limits::default() };
        let read = |text: &str| {
            let mut pkg = open_with(zipped(&[("_rels/a.xml.rels", text)]), &limits).unwrap();
            pkg.relationships("a.xml").map(|r| r.iter().count()).map_err(|e| e.code)
        };
        let entry = |id| (id, "t", "t", "Internal");
        let two = rels(&[entry("r1"), entry("r2")]);
        assert_eq!(read(&two), Ok(2));
        assert_eq!(read(&rels(&[entry("r1"), entry("r2"), entry("r3")])), Err(ErrorCode::InvalidArchive));
        // An empty part would otherwise read as a file without sheets, and
        // of two parts with one id only one could be found.
        for bad in ["", " ", "<Types/>", &format!("{two}{two}"), &rels(&[entry("r1"), entry("r1")])] {
            assert_eq!(read(bad), Err(ErrorCode::InvalidXml), "{bad:?}");
        }
    }

    #[test]
    fn a_damaged_content_types_part_fails_even_after_a_match() {
        for types in [r#"<Types><Override PartName="/xl/workbook.xml" ContentType="x"/><Default"#, "<html/>", ""] {
            let err = open(&[("[Content_Types].xml", types)]).content_type("xl/workbook.xml").unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidXml, "{types:?}");
        }
        let whole = r#"<Types><Override PartName="/xl/workbook.xml" ContentType="x"/></Types>"#;
        let mut pkg = open(&[("[Content_Types].xml", whole)]);
        assert_eq!(pkg.content_type("xl/workbook.xml").unwrap().as_deref(), Some("x"));
    }

    #[test]
    fn the_largest_byte_limits_do_not_overflow() {
        let limits = Limits { max_member_bytes: u64::MAX, max_total_bytes: u64::MAX, ..Limits::default() };
        let mut pkg = open_with(zipped(&[("a.xml", "<a/>")]), &limits).unwrap();
        assert_eq!(pkg.read_text("a.xml").unwrap().as_deref(), Some("<a/>"));
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let path = std::path::Path::new("no/such/workbook.xlsx");
        let err = Package::open(path, &WORKBOOK, &Limits::default()).err().unwrap();
        assert_eq!(err.code, ErrorCode::FileNotFound);
    }

    #[test]
    fn non_zip_input_is_classified_in_the_tools_words() {
        let ole = [0xD0u8, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0];
        let err = open_with(ole.to_vec(), &Limits::default()).err().unwrap();
        assert_eq!(err.code, ErrorCode::UnsupportedFormat);
        assert_eq!(
            err.message,
            "this is a legacy .xls workbook or a password-protected workbook, which xldif cannot read"
        );
        let hint = "save it from Excel as .xlsx without a password to open, then compare that copy";
        assert_eq!(err.hint.as_deref(), Some(hint));
        let err = open_with(b"hello".to_vec(), &Limits::default()).err().unwrap();
        assert_eq!(
            (err.code, err.message.as_str()),
            (ErrorCode::InvalidArchive, "the file is not a ZIP-based Excel workbook")
        );
    }
}
