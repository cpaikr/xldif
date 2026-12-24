//! Reads a workbook package into the [`Workbook`] model: sheet order,
//! visibility and kind, defined names, calculation settings, the date
//! system, the files external links name, and every written cell's value,
//! formula, and style index, with the sheet objects
//! [`crate::sheet_objects`] parses.
//!
//! Content the model has no place for (charts, pivot tables, protection of a
//! workbook, and the rest of [`Notes::unread`]) is counted while reading
//! and reported as one `not_compared` warning, so "no changes" never
//! silently covers it.

use std::collections::{BTreeMap, HashMap, HashSet, btree_map, hash_map};
use std::io::{Read, Seek};
use std::path::Path;
use std::sync::Arc;

use dif_core::package::{Format, Package, Relationships};
use dif_core::xml::{Element, Event, Parser};

use crate::cellref::{MAX_COL, MAX_ROW, Range, cell_name, parse_cell};
use crate::limits::{Budget, Limits, MAX_NAME, short};
use crate::model::{
    BookFormat, CalcMode, Calculation, Cell, Comment, DefinedName, Formula, FormulaKind, LineProps, RangeRule, Row,
    Sheet, SheetKind, Value, Visibility, Warning, Workbook,
};
use crate::rich::{self, TextRun};
use crate::sheet_objects::{ConditionalFormats, People};
use crate::xstring::decode_xstring;
use crate::{Error, ErrorCode};

/// The files xldif reads, as its messages name them.
const WORKBOOK: Format = Format { tool: "xldif", app: "Excel", noun: "workbook", legacy: ".xls", extension: ".xlsx" };

pub fn read_path(path: &Path) -> Result<Workbook, Error> {
    read_path_with(path, &Limits::default())
}

pub fn read_path_with(path: &Path, limits: &Limits) -> Result<Workbook, Error> {
    read_package(&mut Package::open(path, &WORKBOOK, &limits.package)?, limits)
}

pub fn read_bytes(bytes: Vec<u8>) -> Result<Workbook, Error> {
    read_bytes_with(bytes, &Limits::default())
}

pub fn read_bytes_with(bytes: Vec<u8>, limits: &Limits) -> Result<Workbook, Error> {
    read_package(&mut Package::from_bytes(bytes, &WORKBOOK, &limits.package)?, limits)
}

fn missing(part: &str) -> Error {
    Error::new(ErrorCode::InvalidXml, format!("the workbook has no {part} part"))
}

/// A warning reading may leave: its code, and what it says of the things it
/// lists.
type Note = (&'static str, &'static str);

const UNREADABLE_VALUE: Note = ("unreadable_value", "cell values could not be read as their type");
const SHEET_PART_MISSING: Note = ("sheet_part_missing", "sheets without a readable part are read as empty");
const NAME_SCOPE_INVALID: Note =
    ("defined_name_scope_invalid", "defined names of a sheet that does not exist are left out");
const DUPLICATE_ENTRY: Note =
    ("duplicate_entry", "of entries that repeat where there can be one, only the first is read");
const FORMULA_MISSING: Note =
    ("formula_missing", "cells share a formula with a cell that is not there, so their formula is unknown");
const PART_MISSING: Note =
    ("part_missing", "the workbook refers to parts that its file does not hold, so what they held reads as absent");
const NOT_COMPARED: Note =
    ("not_compared", "the workbook has content xldif does not read, so changes to it are never reported");

/// What reading leaves for the caller besides the model. A workbook gets one
/// warning of each code, however often its cause is met: a small file could
/// ask for any number otherwise.
#[derive(Default)]
struct Notes {
    /// Things a warning points at: the first, and how many there were.
    places: BTreeMap<Note, (String, usize)>,
    /// Kinds of thing a warning counts.
    kinds: BTreeMap<Note, BTreeMap<&'static str, usize>>,
}

impl Notes {
    fn place(&mut self, note: Note, place: impl FnOnce() -> String) {
        self.places.entry(note).or_insert_with(|| (place(), 0)).1 += 1;
    }

    fn kind(&mut self, note: Note, what: &'static str) {
        *self.kinds.entry(note).or_default().entry(what).or_default() += 1;
    }

    /// Each warning says what it is about, and after a colon which. The
    /// report reads them so (`html.rs`).
    fn finish(self) -> Vec<Warning> {
        let places = self.places.into_iter().map(|(note, (first, count))| match count - 1 {
            0 => (note, first),
            more => (note, format!("{first} and {more} more")),
        });
        let kinds = self.kinds.into_iter().map(|(note, kinds)| {
            let list: Vec<String> = kinds.iter().map(|(what, n)| format!("{what} ({n})")).collect();
            (note, list.join(", "))
        });
        places.chain(kinds).map(|((code, says), which)| Warning { code, message: format!("{says}: {which}") }).collect()
    }
}

/// A cell as a warning names it.
fn cell_of(sheet: &str, row: u32, col: u32) -> String {
    format!("{} on sheet {sheet:?}", cell_name(row, col))
}

/// An element the model does not hold, by what it is: a child of the
/// worksheet, or of an `<ext>` in its `extension` list, whose names are from
/// [MS-XLSX] 2.2.4.12, not seen in saved files but for those of the rules.
///
/// Autofilters are left out on purpose: most working files have one, so
/// naming them would make the warning routine, and what a filter does is
/// compared anyway (its range is a defined name, the rows it hides are row
/// layout).
fn unread_element(name: &str, extension: bool) -> Option<&'static str> {
    match name {
        "sparklineGroups" => Some("sparklines"),
        "slicerList" => Some("slicers"),
        "timelineRefs" => Some("timelines"),
        "protectedRanges" => Some("protected ranges"),
        "scenarios" => Some("scenarios"),
        "ignoredErrors" => None,
        _ => extension.then_some("other extensions"),
    }
}

/// The relationship an element names. Some programs leave the id empty where
/// there is none.
fn related(e: &Element) -> Option<&str> {
    e.attr("id").filter(|id| !id.is_empty())
}

/// What a worksheet element names by relationship id that is not read, but
/// is missed when the id leads nowhere.
fn related_element(name: &str) -> Option<&'static str> {
    match name {
        "drawing" => Some("drawings (charts, pictures, shapes)"),
        "legacyDrawing" => Some("comment boxes and form controls"),
        "tablePart" => Some("tables"),
        _ => None,
    }
}

/// A part related to the workbook that the model does not hold. The kinds of
/// the caches and of Python code are from [MS-XLSX] 2.1, the others from
/// ECMA-376 and, for the data model, from memory. Only `vbaProject` was seen in
/// a saved file.
fn unread_workbook_part(kind: &str) -> Option<&'static str> {
    match kind.to_ascii_lowercase().as_str() {
        "vbaproject" => Some("VBA macros"),
        // The formula that runs it names it by number.
        "python" => Some("Python code"),
        "connections" => Some("data connections"),
        "powerpivotdata" => Some("data model"),
        "slicercache" => Some("slicer caches"),
        "timelinecache" => Some("timeline caches"),
        _ => None,
    }
}

/// A part related to a worksheet, or to a table on it, that the model does not
/// hold. Excel was seen to write `ctrlProp` for a form control and `package`
/// for an embedded Office document; `oleObject`, `control` (for `ActiveX`
/// controls), and `queryTable` are from ECMA-376, unverified.
fn unread_sheet_part(kind: &str) -> Option<&'static str> {
    match kind {
        "drawing" => Some("drawings (charts, pictures, shapes)"),
        "pivotTable" => Some("pivot tables"),
        "queryTable" => Some("query tables"),
        "oleObject" | "package" | "control" | "ctrlProp" => Some("embedded objects and form controls"),
        _ => None,
    }
}

/// Counts the parts among `rels`, of a worksheet or of a table on it, that the
/// model does not hold.
fn note_unread(rels: &Relationships, notes: &mut Notes) {
    rels.iter().filter_map(|r| unread_sheet_part(&r.kind)).for_each(|what| notes.kind(NOT_COMPARED, what));
}

/// A `<sheet>` entry of `workbook.xml` before its part is read.
struct SheetEntry {
    name: String,
    visibility: Visibility,
    rel_id: String,
}

/// Defined names keep their raw `localSheetId` until sheet names are known.
struct NameEntry {
    name: String,
    local_sheet: Option<String>,
    refers_to: String,
    hidden: bool,
}

struct WorkbookPart {
    sheets: Vec<SheetEntry>,
    names: Vec<NameEntry>,
    /// The relationship id of each `<externalReference>`, in order.
    external: Vec<String>,
    date1904: bool,
    calculation: Calculation,
    protected: bool,
}

fn read_package<R: Read + Seek>(pkg: &mut Package<R>, limits: &Limits) -> Result<Workbook, Error> {
    let workbook_part = pkg
        .relationships("")?
        .part("officeDocument")
        .map(|r| r.target.clone())
        .ok_or_else(|| missing("officeDocument relationship"))?;
    let content_type = pkg.content_type(&workbook_part)?.unwrap_or_default();
    if workbook_part.to_ascii_lowercase().ends_with(".bin") || content_type.contains("sheet.binary") {
        return Err(Error::new(ErrorCode::UnsupportedFormat, "binary .xlsb workbooks are not supported")
            .with_hint("save the workbook from Excel as .xlsx, then compare that copy"));
    }
    let format = if content_type.contains("macroEnabled") { BookFormat::Xlsm } else { BookFormat::Xlsx };

    let mut budget = Budget::new(limits);
    let text = pkg.read_text(&workbook_part)?.ok_or_else(|| missing(&workbook_part))?;
    let wb = parse_workbook(&text, &workbook_part, &mut budget)?;
    let rels = pkg.relationships(&workbook_part)?;

    let mut notes = Notes::default();
    let shared = related_part(pkg, &rels, "sharedStrings", "shared strings", &mut notes, |text, part| {
        parse_shared_strings(text, part, &mut budget)
    })?;
    let styles = related_part(pkg, &rels, "styles", "cell styles", &mut notes, |text, part| {
        crate::styles::parse_styles(text, part, &mut budget)
    })?;
    let theme =
        related_part(pkg, &rels, "theme", "theme", &mut notes, |text, part| theme_colors(text, part).map(Some))?;
    let people = related_part(pkg, &rels, "person", "comment authors", &mut notes, |text, part| {
        crate::sheet_objects::persons(text, part, &mut budget)
    })?;

    if wb.protected {
        notes.kind(NOT_COMPARED, "workbook protection");
    }
    rels.iter().filter_map(|r| unread_workbook_part(&r.kind)).for_each(|what| notes.kind(NOT_COMPARED, what));
    // Formulas keep `[1]Sheet!A1`; which file `[1]` names is here. A link part
    // is read once, however often it is listed. Each listing is charged for the
    // address it holds, or counted in the warning of what it lacks.
    let mut external_links = Vec::with_capacity(wb.external.len());
    let mut targets = HashMap::new();
    for rel_id in &wb.external {
        let part = rels.get(rel_id).filter(|r| !r.external).map(|r| r.target.as_str());
        let target = match targets.entry(part) {
            hash_map::Entry::Occupied(known) => Clone::clone(known.get()),
            hash_map::Entry::Vacant(new) => new.insert(external_target(pkg, part)?).clone(),
        };
        let target = target.unwrap_or_else(|(note, what)| {
            notes.kind(note, what);
            String::new()
        });
        budget.take_n(target.len() / 8)?;
        external_links.push(target);
    }
    let mut sheets = Vec::with_capacity(wb.sheets.len());
    // The parts of tables that were read, and the names of the tables.
    let (mut table_parts, mut table_names) = (HashSet::new(), HashSet::new());
    // The cells of each pivot table that was read, by its part.
    let mut pivots: HashMap<String, Option<Range>> = HashMap::new();
    for entry in &wb.sheets {
        let rel = rels.get(&entry.rel_id).filter(|r| !r.external);
        let kind = match rel.map(|r| r.kind.as_str()) {
            Some("chartsheet") => SheetKind::Chartsheet,
            Some("dialogsheet") => SheetKind::Dialogsheet,
            Some("xlMacrosheet" | "xlIntlMacrosheet" | "macrosheet") => SheetKind::Macrosheet,
            _ => SheetKind::Worksheet,
        };
        let mut sheet = Sheet {
            name: entry.name.clone(),
            kind,
            visibility: entry.visibility,
            protection: None,
            dimension: None,
            rows: Vec::new(),
            layout: crate::model::Layout::default(),
            merges: Vec::new(),
            comments: Vec::new(),
            validations: Vec::new(),
            conditional_formats: Vec::new(),
            hyperlinks: Vec::new(),
            tables: Vec::new(),
            pivots: Vec::new(),
            text_runs: HashMap::new(),
        };
        let text = match rel {
            Some(rel) => pkg.read_text(&rel.target)?,
            None => None,
        };
        match (text, rel) {
            (Some(text), Some(rel)) if kind != SheetKind::Chartsheet => {
                let sheet_rels = pkg.relationships(&rel.target)?;
                let context =
                    SheetContext { shared: &shared, rels: &sheet_rels, styles: &styles, date1904: wb.date1904 };
                parse_sheet(&text, &rel.target, &context, &mut sheet, &mut budget, &mut notes)?;
                sheet.comments = read_comments(pkg, &sheet_rels, &people, &mut budget, &mut notes)?;
                note_unread(&sheet_rels, &mut notes);
                for part in parts(&sheet_rels, "table") {
                    // Each is read once, however many sheets name it.
                    if !table_parts.insert(part.to_owned()) {
                        notes.kind(DUPLICATE_ENTRY, "tables");
                        continue;
                    }
                    // A query that fills a table is related to the table.
                    note_unread(&pkg.relationships(part)?, &mut notes);
                    let Some(text) = part_text(pkg, part, "tables", &mut notes)? else { continue };
                    let Some(table) = crate::tables::read(&text, part, &mut budget)? else {
                        notes.kind(NOT_COMPARED, "tables");
                        continue;
                    };
                    // Which of two of one name a formula reads, nothing says.
                    if table_names.insert(table.name.to_lowercase()) {
                        sheet.tables.push(table);
                    } else {
                        notes.kind(DUPLICATE_ENTRY, "tables");
                    }
                }
                for part in parts(&sheet_rels, "pivotTable") {
                    let cells = match pivots.entry(part.to_owned()) {
                        hash_map::Entry::Occupied(read) => *read.get(),
                        hash_map::Entry::Vacant(unread) => {
                            let text = part_text(pkg, part, "pivot tables", &mut notes)?;
                            *unread.insert(text.map_or(Ok(None), |text| pivot_cells(&text, part))?)
                        }
                    };
                    sheet.pivots.extend(cells);
                }
            }
            (Some(_), Some(_)) => notes.kind(NOT_COMPARED, "chart sheets"),
            (None, _) => notes.place(SHEET_PART_MISSING, || format!("{:?}", entry.name)),
            _ => {}
        }
        sheets.push(sheet);
    }

    let mut defined_names = Vec::with_capacity(wb.names.len());
    let mut known = HashSet::new();
    for n in wb.names {
        let scope = match n.local_sheet.map(|id| id.parse().ok().filter(|&i: &usize| i < sheets.len())) {
            // Promoting it to workbook scope could collide with a real
            // workbook-level name of the same spelling.
            Some(None) => {
                notes.place(NAME_SCOPE_INVALID, || format!("{:?}", n.name));
                continue;
            }
            scope => scope.flatten(),
        };
        if !known.insert((n.name.to_lowercase(), scope)) {
            notes.kind(DUPLICATE_ENTRY, "defined names");
            continue;
        }
        defined_names.push(DefinedName { name: n.name, scope, refers_to: n.refers_to, hidden: n.hidden });
    }
    Ok(Workbook {
        format,
        date1904: wb.date1904,
        calculation: wb.calculation,
        sheets,
        defined_names,
        styles,
        theme,
        external_links,
        warnings: notes.finish(),
    })
}

/// Reads a part something refers to, and notes `what` when the file does not
/// hold it. That is no error: a sound file may refer to a part that is not
/// there.
fn part_text<R: Read + Seek>(
    pkg: &mut Package<R>,
    part: &str,
    what: &'static str,
    notes: &mut Notes,
) -> Result<Option<String>, Error> {
    let text = pkg.read_text(part)?;
    if text.is_none() {
        notes.kind(PART_MISSING, what);
    }
    Ok(text)
}

/// The cells a pivot table fills: its `<location>`, which stands before
/// everything else. Seen in two that Excel saved. The filters above a pivot
/// table, which someone picks, are not in it ([MS-XLS] 2.2.5.4.10.1).
fn pivot_cells(text: &str, part: &str) -> Result<Option<Range>, Error> {
    let mut p = Parser::new(text, part);
    p.root(&["pivotTableDefinition"])?;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "location" => return Ok(e.attr("ref").and_then(Range::parse)),
            Event::Start(_) => p.skip_element()?,
            Event::Eof => return Ok(None),
            _ => {}
        }
    }
}

/// The part of `kind` among `rels`, read by `parse`, or what a workbook
/// without one has.
fn related_part<R: Read + Seek, T: Default>(
    pkg: &mut Package<R>,
    rels: &Relationships,
    kind: &str,
    what: &'static str,
    notes: &mut Notes,
    parse: impl FnOnce(&str, &str) -> Result<T, Error>,
) -> Result<T, Error> {
    let Some(rel) = rels.part(kind) else { return Ok(T::default()) };
    part_text(pkg, &rel.target, what, notes)?.map_or_else(|| Ok(T::default()), |text| parse(&text, &rel.target))
}

/// The file an external link part names: the target of the relationship its
/// `<externalBook r:id>` points at, as written but with percent-escapes
/// decoded. A link that is no workbook or lacks one of its parts has a kind of
/// thing to note instead.
///
/// Observed in workbooks Excel saved (2026-11-11): `workbook.xml` lists the
/// links as `<externalReferences><externalReference r:id>`, and `[1]` in a
/// formula is the first of them; each link part holds `<externalBook
/// r:id="rId1">`, whose `externalLinkPath` relationship has
/// `TargetMode="External"` and a target relative to the workbook's folder
/// (`Rates.xlsx`, `elsewhere/Far%20Away.xlsx`; a source outside that folder
/// was not tried). That Excel adds a second relationship with the absolute
/// address (`xxl21:absoluteUrl`), which is not read. DDE and OLE links
/// (`<ddeLink>`, `<oleLink>`, without `externalBook`) are from ECMA-376,
/// unverified.
fn external_target<R: Read + Seek>(
    pkg: &mut Package<R>,
    part: Option<&str>,
) -> Result<Result<String, (Note, &'static str)>, Error> {
    const MISSING: (Note, &str) = (PART_MISSING, "external links");
    let Some(part) = part else { return Ok(Err(MISSING)) };
    let Some(text) = pkg.read_text(part)? else { return Ok(Err(MISSING)) };
    let mut p = Parser::new(&text, part);
    p.root(&["externalLink"])?;
    let rel_id = loop {
        match p.next()? {
            Event::Start(e) if e.name == "externalBook" => break e.attr("id").map(str::to_owned),
            Event::Start(_) => p.skip_element()?,
            Event::Eof => break None,
            _ => {}
        }
    };
    let Some(rel_id) = rel_id else {
        return Ok(Err((NOT_COMPARED, "external links that name no workbook file")));
    };
    Ok(pkg.relationships(part)?.get(&rel_id).map(|r| percent_decode(&r.target)).ok_or(MISSING))
}

/// A relationship target with its `%XX` escapes decoded, so a file name
/// reads as Excel shows it; left as written when that is not UTF-8.
fn percent_decode(target: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16)).and_then(|d| u8::try_from(d).ok());
    let bytes = target.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let (b'%', Some(hi), Some(lo)) = (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            out.push(hi * 16 + lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| target.to_owned())
}

fn truthy(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true"))
}

fn parse_workbook(text: &str, part: &str, budget: &mut Budget) -> Result<WorkbookPart, Error> {
    let mut p = Parser::new(text, part);
    let mut sheet_names = HashSet::new();
    let mut wb = WorkbookPart {
        sheets: Vec::new(),
        names: Vec::new(),
        external: Vec::new(),
        date1904: false,
        calculation: Calculation {
            mode: CalcMode::Auto,
            full_calc_on_load: false,
            iterative: false,
            precision_as_displayed: false,
        },
        protected: false,
    };
    // A Word or PowerPoint file is no damaged workbook.
    if p.root(&["workbook", "document", "presentation"])?.name != "workbook" {
        return Err(Error::new(ErrorCode::UnsupportedFormat, "the file is an Office document but not a workbook")
            .with_hint("xldif compares Excel workbooks (.xlsx, .xlsm)"));
    }
    loop {
        match p.next()? {
            Event::Start(e) => match e.name.as_str() {
                "workbookPr" => wb.date1904 = truthy(e.attr("date1904")),
                "calcPr" => {
                    wb.calculation.mode = match e.attr("calcMode") {
                        Some("manual") => CalcMode::Manual,
                        Some("autoNoTable") => CalcMode::AutoNoTable,
                        _ => CalcMode::Auto,
                    };
                    wb.calculation.full_calc_on_load = truthy(e.attr("fullCalcOnLoad"));
                    // Both are from ECMA-376 (Part 1, 18.2.2), not seen in a
                    // saved file.
                    wb.calculation.iterative = truthy(e.attr("iterate"));
                    wb.calculation.precision_as_displayed =
                        e.attr("fullPrecision").is_some_and(|full| !truthy(Some(full)));
                }
                "sheet" => {
                    budget.take()?;
                    let (Some(name), Some(rel_id)) = (e.attr("name"), e.attr("id")) else {
                        return Err(Error::new(ErrorCode::InvalidXml, format!("{part}: a sheet lacks name or r:id")));
                    };
                    let name = short(format_args!("a sheet name in {part}"), name, MAX_NAME)?;
                    // A formula names a sheet without regard to case, so with
                    // two of one name nothing says which of them it reads.
                    if !sheet_names.insert(name.to_lowercase()) {
                        let twice = format!("{part} lists two sheets named {name:?}");
                        return Err(Error::new(ErrorCode::InvalidXml, twice)
                            .with_hint("Excel ignores case in a sheet's name and gives no two sheets one name"));
                    }
                    let visibility = match e.attr("state") {
                        Some("hidden") => Visibility::Hidden,
                        Some("veryHidden") => Visibility::VeryHidden,
                        _ => Visibility::Visible,
                    };
                    wb.sheets.push(SheetEntry { name, visibility, rel_id: rel_id.to_owned() });
                }
                "definedName" => {
                    budget.take()?;
                    let name = e.attr("name").unwrap_or_default();
                    let name = short(format_args!("a defined name in {part}"), name, MAX_NAME)?;
                    let local_sheet = e.attr("localSheetId").map(str::to_owned);
                    let hidden = truthy(e.attr("hidden"));
                    let refers_to = p.text_until_end(&[])?;
                    wb.names.push(NameEntry { name, local_sheet, refers_to, hidden });
                }
                "externalReference" => {
                    budget.take()?;
                    wb.external.push(e.attr("id").unwrap_or_default().to_owned());
                }
                // Nothing else in workbook.xml matters yet; skip whole subtrees
                // so their children (extLst, fileVersion…) cost nothing.
                "sheets" | "definedNames" | "externalReferences" => {}
                // openpyxl writes one that locks nothing into every workbook.
                "workbookProtection" => {
                    wb.protected = ["lockStructure", "lockWindows", "lockRevision"].iter().any(|l| truthy(e.attr(l)));
                    p.skip_element()?;
                }
                _ => p.skip_element()?,
            },
            Event::Eof if wb.sheets.is_empty() => {
                return Err(Error::new(ErrorCode::InvalidXml, format!("{part} lists no sheets")));
            }
            Event::Eof => return Ok(wb),
            _ => {}
        }
    }
}

/// The shared string table.
#[derive(Default)]
struct SharedStrings {
    texts: Vec<Arc<str>>,
    /// The pieces of each text that has some with a font of their own, by its
    /// place in `texts`.
    runs: HashMap<usize, Arc<[TextRun]>>,
}

fn parse_shared_strings(text: &str, part: &str, budget: &mut Budget) -> Result<SharedStrings, Error> {
    let mut p = Parser::new(text, part);
    p.root(&["sst"])?;
    let mut out = SharedStrings::default();
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "si" => {
                budget.take()?;
                let (text, runs) = rich::read(&mut p, budget)?;
                if !runs.is_empty() {
                    out.runs.insert(out.texts.len(), runs.into());
                }
                out.texts.push(text.into());
            }
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// The parts of one `<c>` element as read, before typing its value.
#[derive(Default)]
struct RawCell {
    value: Option<String>,
    inline: Option<String>,
    /// The pieces of `inline`.
    runs: Vec<TextRun>,
    formula: Option<Formula>,
}

/// The parts of one kind that `rels` names, each once, however many of them
/// name it.
fn parts<'a>(rels: &'a Relationships, kind: &str) -> Vec<&'a str> {
    let mut seen = HashSet::new();
    let targets = rels.iter().filter(|r| r.kind == kind && !r.external).map(|r| r.target.as_str());
    targets.filter(|t| seen.insert(*t)).collect()
}

/// A sheet's notes and threaded comments, one for a cell, in row order.
/// Excel also saves a legacy note for each threaded comment (for older
/// versions); a cell with a thread keeps only the thread, so one comment is
/// not reported twice.
fn read_comments<R: Read + Seek>(
    pkg: &mut Package<R>,
    rels: &Relationships,
    people: &People,
    budget: &mut Budget,
    notes: &mut Notes,
) -> Result<Vec<Comment>, Error> {
    let mut threads = BTreeMap::new();
    for part in parts(rels, "threadedComment") {
        if let Some(text) = part_text(pkg, part, "threaded comments", notes)? {
            crate::sheet_objects::threaded_comments(&text, part, people, &mut threads, budget)?;
        }
    }
    let mut comments = BTreeMap::new();
    for part in parts(rels, "comments") {
        let Some(text) = part_text(pkg, part, "comments", notes)? else { continue };
        for note in crate::sheet_objects::legacy_comments(&text, part, budget)? {
            let cell = (note.row, note.col);
            if threads.contains_key(&cell) {
                continue;
            }
            match comments.entry(cell) {
                btree_map::Entry::Vacant(entry) => _ = entry.insert(note),
                btree_map::Entry::Occupied(_) => notes.kind(DUPLICATE_ENTRY, "notes"),
            }
        }
    }
    comments.append(&mut threads);
    Ok(comments.into_values().collect())
}

/// What a sheet part refers to outside itself.
struct SheetContext<'a> {
    shared: &'a SharedStrings,
    rels: &'a Relationships,
    styles: &'a crate::styles::Styles,
    date1904: bool,
}

/// The theme's color scheme as one fingerprint: each named slot and its
/// color. Other parts of the theme (fonts, effects, generator-specific
/// extensions) differ between writers without changing what cells look like.
fn theme_colors(text: &str, part: &str) -> Result<u64, Error> {
    let mut p = Parser::new(text, part);
    p.root(&["theme"])?;
    loop {
        match p.next()? {
            Event::Start(e) if e.name == "clrScheme" => {
                let described = p.describe_rest()?;
                return Ok(dif_core::align::fnv(&[described.as_bytes()]));
            }
            Event::Eof => return Ok(0),
            _ => {}
        }
    }
}

fn parse_sheet(
    text: &str,
    part: &str,
    context: &SheetContext<'_>,
    sheet: &mut Sheet,
    budget: &mut Budget,
    notes: &mut Notes,
) -> Result<(), Error> {
    let mut p = Parser::new(text, part);
    // Macro and dialog sheets share the worksheet's cell layout (their roots
    // are unverified against an Excel-saved file).
    p.root(&["worksheet", "macrosheet", "dialogsheet"])?;
    // Addresses by relationship id, which many links may name.
    let mut addresses: HashMap<&str, [Arc<str>; 2]> = HashMap::new();
    let mut conditional_formats = ConditionalFormats::default();
    // Inside an `<ext>`, where newer Excel keeps rules that its older versions
    // don't know. Which ones is said by its child: the case of its `uri`
    // differs from the specification's.
    let mut extension = false;
    let mut row: Option<Row> = None;
    let mut next_row = 1u32;
    let mut next_col = 1u32;
    // Rows without cells carry only formatting, which M3 reads; they are
    // not kept, so a part full of empty `<row/>` costs no memory.
    let finish = |row: Option<Row>, rows: &mut Vec<Row>| {
        if let Some(done) = row.filter(|r| !r.cells.is_empty()) {
            rows.push(done);
        }
    };
    let out_of_grid = |what: &str| Error::new(ErrorCode::InvalidXml, format!("{part}: {what} is outside the grid"));
    loop {
        match p.next()? {
            Event::Start(e) => match e.name.as_str() {
                "dimension" => sheet.dimension = e.attr("ref").map(str::to_owned),
                "sheetProtection" => sheet.protection = crate::sheet_objects::protection(&e),
                "row" => {
                    budget.take()?;
                    finish(row.take(), &mut sheet.rows);
                    let index = match e.attr("r") {
                        Some(r) => r.parse().map_err(|_| out_of_grid(&format!("row number {r:?}")))?,
                        None => next_row,
                    };
                    if !(1..=MAX_ROW).contains(&index) {
                        return Err(out_of_grid(&format!("row {index}")));
                    }
                    next_row = index + 1;
                    next_col = 1;
                    if let Some(props) = crate::sheet_objects::row_props(&e, index)? {
                        sheet.layout.rows.push(props);
                    }
                    row = Some(Row { index, cells: Vec::new() });
                }
                "c" => {
                    budget.take()?;
                    let (row_index, col) = match e.attr("r").map(|r| (r, parse_cell(r))) {
                        Some((_, Some(rc))) => rc,
                        Some((r, None)) => {
                            return Err(Error::new(ErrorCode::InvalidXml, format!("{part}: bad cell reference {r:?}")));
                        }
                        None => (row.as_ref().map_or(next_row, |r| r.index), next_col),
                    };
                    if !(1..=MAX_ROW).contains(&row_index) || col > MAX_COL {
                        return Err(out_of_grid(&format!("a cell in row {row_index}, column {col}")));
                    }
                    next_col = col + 1;
                    if row.as_ref().is_some_and(|r| r.index != row_index) {
                        // A cell reference naming another row than its <row>:
                        // the reference wins (unverified against Excel).
                        finish(row.take(), &mut sheet.rows);
                    }
                    let current = row.get_or_insert_with(|| Row { index: row_index, cells: Vec::new() });
                    let style = e.attr("s").and_then(|s| s.parse().ok()).unwrap_or(0);
                    let kind = e.attr("t").unwrap_or("n").to_owned();
                    let mut raw = parse_cell_children(&mut p, budget)?;
                    // Excel gives the cell of a dynamic array formula an entry
                    // of `metadata.xml`, by its number from 1, and none to one
                    // that was entered as an array (both observed). So the entry
                    // itself is not read.
                    if let Some(f) = &mut raw.formula {
                        f.spills = f.kind == FormulaKind::Array && e.attr("cm").is_some_and(|entry| entry != "0");
                    }
                    let runs = match raw.value.as_deref() {
                        Some(v) if kind == "s" && !context.shared.runs.is_empty() => {
                            v.trim().parse().ok().and_then(|i: usize| context.shared.runs.get(&i)).cloned()
                        }
                        _ => Some(raw.runs).filter(|runs| kind == "inlineStr" && !runs.is_empty()).map(Arc::from),
                    };
                    if let Some(runs) = runs {
                        // Many cells may name one text, and each is compared.
                        budget.take_n(runs.len())?;
                        sheet.text_runs.insert((row_index, col), runs);
                    }
                    // Excel shows a picture placed in a cell, or a linked data
                    // type, from its index into the value metadata, and gives
                    // the cell an error for programs that know neither (from
                    // memory, not seen in a saved file). A formula with such a
                    // result is compared, and an error that Excel tells more of
                    // (`#SPILL!`) has an index too.
                    if kind == "e" && raw.formula.is_none() && e.attr("vm").is_some_and(|vm| vm != "0") {
                        notes.kind(NOT_COMPARED, "pictures in cells and linked data types");
                    }
                    let value = match type_value(&kind, raw.value, raw.inline, context) {
                        Ok(v) => v,
                        Err(raw) => {
                            notes.place(UNREADABLE_VALUE, || cell_of(&sheet.name, row_index, col));
                            Value::Text(raw.into())
                        }
                    };
                    current.cells.push(Cell { col, value, formula: raw.formula, style });
                }
                "sheetData"
                | "cols"
                | "mergeCells"
                | "hyperlinks"
                | "dataValidations"
                | "tableParts"
                | "extLst"
                | "conditionalFormattings" => {}
                "ext" => extension = true,
                "col" => {
                    budget.take()?;
                    if let Some(props) = crate::sheet_objects::col_props(&e)? {
                        sheet.layout.cols.push(props);
                    }
                }
                "mergeCell" => {
                    budget.take()?;
                    if let Some(range) = e.attr("ref").and_then(Range::parse) {
                        sheet.merges.push(range);
                    }
                }
                "hyperlink" => {
                    budget.take()?;
                    let rel = related(&e).map(|id| context.rels.get(id));
                    if rel.is_some_and(|rel| rel.is_none()) {
                        notes.kind(PART_MISSING, "hyperlink addresses");
                    }
                    let address = rel.flatten().map(|rel| {
                        &*addresses.entry(rel.id.as_str()).or_insert_with(|| crate::sheet_objects::address(&rel.target))
                    });
                    if let Some(range) = e.attr("ref").and_then(Range::parse) {
                        let rule = crate::sheet_objects::hyperlink(&e, address, budget)?;
                        let ranges = [range].into();
                        let (formulas, priority, joins) = (Vec::new(), None, false);
                        sheet.hyperlinks.push(RangeRule { ranges, rule, formulas, priority, joins });
                    }
                }
                "dataValidation" => {
                    let rule = crate::sheet_objects::data_validation(&e, &mut p)?;
                    budget.take_n(1 + rule.ranges.len())?;
                    sheet.validations.push(rule);
                }
                "conditionalFormatting" => {
                    budget.take()?;
                    conditional_formats.read(&e, &mut p, extension, context.styles, budget)?;
                }
                other => {
                    if let Some(what) = unread_element(other, extension) {
                        notes.kind(NOT_COMPARED, what);
                    }
                    if let Some(what) = related_element(other)
                        && related(&e).is_some_and(|id| context.rels.get(id).is_none())
                    {
                        notes.kind(PART_MISSING, what);
                    }
                    p.skip_element()?;
                }
            },
            Event::End(name) if name == "sheetData" => finish(row.take(), &mut sheet.rows),
            Event::End(name) if name == "ext" => extension = false,
            Event::Eof => break,
            _ => {}
        }
    }
    finish(row.take(), &mut sheet.rows);
    sheet.conditional_formats = conditional_formats.finish();
    normalize(&mut sheet.rows);
    sheet.layout.rows = disjoint_lines(std::mem::take(&mut sheet.layout.rows));
    sheet.layout.cols = disjoint_lines(std::mem::take(&mut sheet.layout.cols));
    expand_shared_formulas(sheet, budget, notes)?;
    Ok(())
}

fn parse_cell_children(p: &mut Parser<'_>, budget: &mut Budget) -> Result<RawCell, Error> {
    let mut raw = RawCell::default();
    loop {
        match p.next()? {
            Event::Start(e) => match e.name.as_str() {
                "v" => raw.value = Some(p.text_until_end(&[])?),
                "is" => {
                    let (text, runs) = rich::read(p, budget)?;
                    (raw.inline, raw.runs) = (Some(text), runs);
                }
                "f" => {
                    let kind = match e.attr("t") {
                        Some("shared") => FormulaKind::Shared,
                        Some("array") => FormulaKind::Array,
                        Some("dataTable") => FormulaKind::DataTable,
                        _ => FormulaKind::Normal,
                    };
                    let shared_index = e.attr("si").and_then(|v| v.parse().ok());
                    let range = e.attr("ref").map(str::to_owned);
                    let stored = p.text_until_end(&[])?;
                    let text = if kind == FormulaKind::DataTable { table_formula(&e) } else { stored };
                    raw.formula = Some(Formula { kind, text, shared_index, range, spills: false });
                }
                _ => p.skip_element()?,
            },
            Event::End(_) => return Ok(raw),
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a cell is not closed")),
        }
    }
}

/// The formula of a data table as Excel shows it, `TABLE(row input, column
/// input)`. The file has only the input cells: `r1` and `r2` of a table with
/// two (`dt2D`), and otherwise `r1`, a row input when `dtr` says so. A deleted
/// one is flagged (`del1`, `del2`). That Excel saves these attributes was
/// observed; which of the inputs is the row's is from ECMA-376 (Part 1,
/// 18.3.1.40), unverified.
fn table_formula(e: &Element) -> String {
    let input = |cell: &str, deleted: &str| {
        if truthy(e.attr(deleted)) { "#REF!" } else { e.attr(cell).unwrap_or_default() }
    };
    let first = input("r1", "del1");
    let [row, column] = if truthy(e.attr("dt2D")) {
        [first, input("r2", "del2")]
    } else if truthy(e.attr("dtr")) {
        [first, ""]
    } else {
        ["", first]
    };
    format!("TABLE({row},{column})")
}

/// Types a cell's stored value by its `t` attribute. `Err` carries raw text
/// that does not fit the declared type.
fn type_value(
    kind: &str,
    value: Option<String>,
    inline: Option<String>,
    context: &SheetContext,
) -> Result<Value, String> {
    let shared = &context.shared.texts;
    if kind == "inlineStr" {
        return Ok(inline.map_or(Value::Empty, |t| Value::Text(t.into())));
    }
    let Some(v) = value else {
        return Ok(Value::Empty);
    };
    match kind {
        // Cells share the table's string rather than copying it, so many
        // cells naming one long string cost one copy.
        "s" => v.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).map(|s| Value::Text(Arc::clone(s))).ok_or(v),
        "str" => Ok(Value::Text(decode_xstring(&v).into())),
        "b" => match v.trim() {
            "1" | "true" => Ok(Value::Bool(true)),
            "0" | "false" => Ok(Value::Bool(false)),
            _ => Err(v),
        },
        "e" => Ok(Value::Error(v)),
        // An ISO 8601 date, which a Strict Open XML save writes where the
        // usual save writes a serial number (observed in Excel:
        // `<c t="d"><v>2024-01-01</v></c>`). It becomes that serial, so the
        // two saves of one workbook compare equal. Text Excel would not
        // write here stays text.
        "d" => Ok(crate::numfmt::serial_from_iso(v.trim(), context.date1904)
            .map_or_else(|| Value::Text(v.into()), Value::Number)),
        _ => match v.trim() {
            "" => Ok(Value::Empty),
            t => t.parse::<f64>().ok().filter(|n| n.is_finite()).map(Value::Number).ok_or(v),
        },
    }
}

/// A shared formula's anchor: where it is written and its tokens.
struct Anchor {
    row: u32,
    col: u32,
    tokens: Vec<crate::formula::Token>,
    /// The anchor's rendered length and its reference count, which bound
    /// every follower's length.
    len: u64,
    refs: u64,
}

impl Anchor {
    /// The most a reference's text grows when shifted: each point at most
    /// from `A1` to `$XFD$1048576` (2 to 12 bytes), or the whole reference
    /// to `#REF!`, which is shorter than two points.
    const REF_GROWTH: u64 = 2 * 10 + 1;

    fn new(row: u32, col: u32, text: &str) -> Self {
        let tokens = crate::formula::tokenize(text);
        let len = crate::formula::render(&tokens).len() as u64;
        let refs = tokens.iter().filter(|t| matches!(t, crate::formula::Token::Ref(_))).count() as u64;
        Anchor { row, col, tokens, len, refs }
    }

    /// An upper bound on a follower's text length, and so on what its
    /// shifted tokens hold.
    fn max_len(&self) -> u64 {
        self.len + self.refs * Self::REF_GROWTH
    }
}

/// Row or column records made sorted and disjoint, so a lookup is one
/// binary search and listing their lines costs at most the grid's extent.
/// Excel writes no overlapping records; where a file does, the record
/// written first keeps the lines it covers and later ones take what is
/// left (a choice, unverified against Excel).
fn disjoint_lines(records: Vec<LineProps>) -> Vec<LineProps> {
    // Covered spans, merged regardless of their records: start to end.
    let mut covered: std::collections::BTreeMap<u32, u32> = std::collections::BTreeMap::new();
    let mut out = Vec::with_capacity(records.len());
    for rec in records {
        let (a, b) = (rec.index, rec.last);
        let mut overlap: Vec<(u32, u32)> =
            covered.range(..a).next_back().filter(|(_, e)| **e >= a).map(|(s, e)| (*s, *e)).into_iter().collect();
        overlap.extend(covered.range(a..=b).map(|(s, e)| (*s, *e)));
        let mut cursor = a;
        for &(s, e) in &overlap {
            if s > cursor {
                out.push(LineProps { index: cursor, last: s - 1, ..rec.clone() });
            }
            cursor = cursor.max(e.saturating_add(1));
        }
        if cursor <= b {
            out.push(LineProps { index: cursor, last: b, ..rec.clone() });
        }
        // Every span visited merges into one, so the work is amortized.
        for (s, _) in &overlap {
            covered.remove(s);
        }
        let start = overlap.first().map_or(a, |o| o.0.min(a));
        let end = overlap.last().map_or(b, |o| o.1.max(b));
        covered.insert(start, end);
    }
    out.sort_by_key(|l| l.index);
    out
}

/// Gives every cell of a shared formula its own text. Excel stores the text
/// once, on the anchor cell (the one with `ref`), and the other cells name
/// it by `si`; each reads as the anchor's formula shifted by its offset.
/// A follower whose anchor is missing keeps its empty text, and is noted.
fn expand_shared_formulas(sheet: &mut Sheet, budget: &mut Budget, notes: &mut Notes) -> Result<(), Error> {
    let mut anchors: HashMap<u32, Anchor> = HashMap::new();
    for row in &sheet.rows {
        for cell in &row.cells {
            if let Some(f) = &cell.formula
                && f.kind == FormulaKind::Shared
                && !f.text.is_empty()
                && let Some(si) = f.shared_index
            {
                anchors.entry(si).or_insert_with(|| Anchor::new(row.index, cell.col, &f.text));
            }
        }
    }
    for row in &mut sheet.rows {
        for cell in &mut row.cells {
            let Some(f) = &mut cell.formula else { continue };
            if f.kind != FormulaKind::Shared || !f.text.is_empty() {
                continue;
            }
            let Some(a) = f.shared_index.and_then(|si| anchors.get(&si)) else {
                notes.place(FORMULA_MISSING, || cell_of(&sheet.name, row.index, cell.col));
                continue;
            };
            // Charge the most this follower can take before allocating its
            // tokens and text, then give back what it did not use.
            let bound = a.max_len();
            budget.formula_bytes_left = budget.formula_bytes_left.checked_sub(bound).ok_or_else(|| {
                Error::new(
                    ErrorCode::InvalidArchive,
                    "the workbook's shared formulas expand to more formula text than xldif reads",
                )
            })?;
            let shifted = crate::formula::shift(
                &a.tokens,
                i64::from(row.index) - i64::from(a.row),
                i64::from(cell.col) - i64::from(a.col),
            );
            f.text = crate::formula::render(&shifted);
            debug_assert!(f.text.len() as u64 <= bound, "a shifted formula outgrew its bound");
            budget.formula_bytes_left += bound.saturating_sub(f.text.len() as u64);
        }
    }
    Ok(())
}

/// Sorts rows and cells in place, merging rows split by out-of-order
/// references; a later duplicate of the same cell wins (the sorts are stable).
fn normalize(rows: &mut Vec<Row>) {
    rows.sort_by_key(|r| r.index);
    rows.dedup_by(|later, earlier| {
        if later.index == earlier.index {
            earlier.cells.append(&mut later.cells);
            true
        } else {
            false
        }
    });
    for row in rows.iter_mut() {
        row.cells.sort_by_key(|c| c.col);
        // `dedup_by` keeps the first of a run; reverse so the last written wins.
        row.cells.reverse();
        row.cells.dedup_by_key(|c| c.col);
        row.cells.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(index: u32, last: u32, style: u32) -> LineProps {
        LineProps { index, last, size: None, hidden: false, style: Some(style) }
    }

    fn spans(lines: &[LineProps]) -> Vec<(u32, u32, u32)> {
        lines.iter().map(|l| (l.index, l.last, l.style.unwrap())).collect()
    }

    #[test]
    fn the_first_overlapping_record_keeps_its_lines() {
        let got = disjoint_lines(vec![line(1, 10, 1), line(2, 2, 2), line(3, 3, 3)]);
        assert_eq!(spans(&got), [(1, 10, 1)]);
        let got = disjoint_lines(vec![line(5, 5, 1), line(8, 9, 2), line(1, 10, 3)]);
        assert_eq!(spans(&got), [(1, 4, 3), (5, 5, 1), (6, 7, 3), (8, 9, 2), (10, 10, 3)]);
    }

    #[test]
    fn touching_and_unordered_records_stay_apart() {
        let got = disjoint_lines(vec![line(4, 6, 1), line(1, 3, 2), line(7, 7, 3), line(2, 5, 4)]);
        assert_eq!(spans(&got), [(1, 3, 2), (4, 6, 1), (7, 7, 3)]);
    }

    #[test]
    fn repeated_full_width_records_collapse() {
        let records = (0..10_000).map(|i| line(1, MAX_COL, i)).collect();
        assert_eq!(spans(&disjoint_lines(records)), [(1, MAX_COL, 0)]);
    }

    #[test]
    fn a_follower_never_outgrows_its_anchors_bound() {
        for text in ["A1", "B1:C2+$D$3", "Sheet2!1:1+A:A+SUM(A1,'My sheet'!B2:C3)", "A1048576+XFD1"] {
            let a = Anchor::new(1, 1, text);
            for (rows, cols) in [(0, 0), (1, 1), (1_048_575, 16_383), (2_000_000, 0), (0, 20_000)] {
                let len = crate::formula::render(&crate::formula::shift(&a.tokens, rows, cols)).len() as u64;
                assert!(len <= a.max_len(), "{text} shifted by ({rows}, {cols}): {len} > {}", a.max_len());
            }
        }
    }
}
