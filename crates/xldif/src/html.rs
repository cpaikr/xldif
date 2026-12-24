//! The side-by-side HTML report: one self-contained file, no external
//! resources. Each sheet pair is shown as two grids whose rows and columns
//! are aligned the way the comparison paired them, with inserted, deleted,
//! and moved rows and columns marked, changed cells tinted by status, and a
//! card for the selected change.
//!
//! The report is built from a comparison [`Listing`] and the two workbooks;
//! it adds no comparison logic of its own. It only reorders: sheets read in
//! the later workbook's order (see [`reading_order`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use dif_core::textdiff::{Marker, Marks};

use crate::cellref::{Range, cell_name, col_name};
use crate::diff::{Axis, Change, Counts, Kind, Listing, Location, SheetComparison, Status};
use crate::formula;
use crate::limits::Room;
use crate::model::{Cell, Sheet, Value, Workbook};
use crate::numfmt::Formats;
use crate::views::JsonValue;

mod words;

/// Rows with a change, plus this many neighbours, stay visible in
/// "changes only" view.
const CONTEXT_ROWS: usize = 2;
/// Above this many cells in a sheet's grid, only changed rows and their
/// context are rendered: a workbook of large sheets otherwise makes a
/// report too heavy for a browser.
const FULL_GRID_CELLS: usize = 20_000;
/// Above this many drawn cells, a sheet has no grid and its changes are
/// listed instead.
const MAX_GRID_CELLS: usize = 250_000;
/// The most changes a report lists: two versions of an audit file differ in
/// hundreds, and a browser takes four to five seconds to open 50,000. The
/// caller limits the listing to it, so that every sheet and kind keeps its
/// share, and the report says what is missing.
pub const MAX_CHANGES: usize = 20_000;
/// The most cells the grids of a whole report draw. The sheets that come after
/// that have no grid.
const REPORT_CELLS: usize = 4 * MAX_GRID_CELLS;
/// The most bytes of long texts and formulas that the grids write whole, and
/// that the changes do. A file holds a long text once, whatever number of cells
/// have it.
const TEXT_ROOM: usize = 1 << 24;
/// How many characters of a long text are left then: in a cell, which shows no
/// more of it, and in a change. A shorter text takes no room.
const CELL_START: usize = 30;
const CHANGE_START: usize = 100;
/// A column's width in pixels: wide enough for an amount of nine digits.
/// Columns as wide as their longest text left few of them on screen.
const COL_WIDTH: usize = 92;
/// The width a column takes at most, for longer numbers: fifteen digits, all
/// that Excel keeps of one, with their commas and a sign.
const MAX_COL_WIDTH: usize = 160;
/// The row-number column's width: a six-digit row number and its review
/// mark side by side.
const ROW_NUMBER_WIDTH: usize = 60;
/// A run of more than this many rows that are all only in the base, or all
/// only in the other workbook, is folded to its ends.
const FOLD_OVER: usize = 20;
/// The rows drawn at each end of a folded run.
const FOLD_KEEP: usize = 5;

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// JSON text for embedding in `<script type="application/json">`: `<` is
/// escaped so the data can never close the script element.
fn json_for_script<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("report data serializes").replace('<', "\\u003c")
}

/// What a report may still take, so that a browser opens it whatever the
/// workbooks hold. An ordinary report never comes near this.
struct Space {
    /// Cells that the grids draw.
    cells: usize,
    /// Cells that objects mark.
    marks: usize,
    /// Long texts and formulas in the grids, and in the changes.
    texts: Room,
    changes: Room,
    /// Whether a formula in the grids was cut.
    cut: bool,
}

impl Space {
    const fn new() -> Self {
        Self {
            cells: REPORT_CELLS,
            marks: REPORT_CELLS,
            texts: Room::new(TEXT_ROOM),
            changes: Room::new(TEXT_ROOM),
            cut: false,
        }
    }

    /// The texts of one place in the two grids. There is room for both or for
    /// neither: the same text, whole in one grid and cut in the other, would
    /// read as one that changed.
    fn pair<'a>(&self, texts: [Cow<'a, str>; 2], most: usize) -> ([Cow<'a, str>; 2], bool) {
        let long = texts.iter().map(|text| text.len()).filter(|len| *len > most).sum();
        if long == 0 || self.texts.take(long) {
            return (texts, false);
        }
        let mut starts = Starts::new(most);
        (texts.map(|text| Cow::Owned(starts.cut(&text))), true)
    }

    fn texts(&self, texts: [String; 2]) -> [Cow<'static, str>; 2] {
        self.pair(texts.map(Cow::Owned), CELL_START).0
    }

    fn formulas<'a>(&mut self, formulas: [&'a str; 2]) -> [Cow<'a, str>; 2] {
        let (formulas, cut) = self.pair(formulas.map(Cow::Borrowed), CHANGE_START);
        self.cut |= cut;
        formulas
    }
}

/// A text that there is no room for: its first characters, and how many it has.
fn start(text: &str, most: usize) -> Cow<'_, str> {
    match text.char_indices().nth(most) {
        None => Cow::Borrowed(text),
        Some((end, _)) => {
            let all = grouped(&text.chars().count().to_string());
            Cow::Owned(format!("{}… (이하 생략, 모두 {all}자)", &text[..end]))
        }
    }
}

/// Cuts texts that are read beside each other. Two that differ further on say
/// so, or they would read as one that did not change.
struct Starts {
    most: usize,
    /// Each text with what is left of it.
    known: Vec<(String, String)>,
}

impl Starts {
    const fn new(most: usize) -> Self {
        Self { most, known: Vec::new() }
    }

    fn cut(&mut self, text: &str) -> String {
        let mut said = start(text, self.most).into_owned();
        while self.known.iter().any(|(whole, start)| *start == said && whole != text) {
            said.push_str(" (생략한 뒤쪽이 서로 다름)");
        }
        self.known.push((text.to_owned(), said.clone()));
        said
    }
}

/// Which text of a change says what Excel's own adjustment makes of the one
/// before it, with both of them: its formula (`None`) or one of its
/// properties. What else the change says, a person did.
fn adjusted(change: &Change) -> Option<(Option<usize>, [&str; 2])> {
    let expected = change.expected.as_deref()?;
    let [base, other] = [&change.base, &change.other].map(|loc| loc.as_ref().and_then(|loc| loc.formula.as_deref()));
    let formula = base.zip(other).map(|(base, other)| (None, [base, other]));
    let properties = change.properties.iter().enumerate().map(|(k, p)| (Some(k), [&*p.base, &*p.other]));
    formula.into_iter().chain(properties).find(|(_, [_, other])| *other == expected)
}

/// The changed texts that nobody typed: what they read was deleted, and Excel
/// put `#REF!` there. Keyed as [`SheetData::marks`] is.
fn lost(changes: &[Change]) -> Vec<String> {
    let broken = |text: &str| text.matches("#REF!").count();
    let of = |(i, change): (usize, &Change)| {
        let (property, [base, other]) = adjusted(change)?;
        let key = property.map_or_else(|| i.to_string(), |k| format!("{i}.{k}"));
        (broken(base) < broken(other)).then_some(key)
    };
    changes.iter().enumerate().filter_map(of).collect()
}

/// The changes as the card shows them: in Korean, with their texts whole while
/// there is room for them, and with what they should say only where they say
/// something else.
fn on_card<'a>(changes: &'a [Change], room: &Room) -> Vec<Cow<'a, Change>> {
    let text_of = |loc: &Location| {
        let value = if let Some(JsonValue::Text(text)) = &loc.value { text.len() } else { 0 };
        value + [&loc.display, &loc.formula, &loc.text].into_iter().flatten().map(String::len).sum::<usize>()
    };
    let size = |c: &Change| {
        let places = [&c.base, &c.other].into_iter().flatten().map(text_of).sum::<usize>();
        let properties = c.properties.iter().map(|p| p.base.len() + p.other.len()).sum::<usize>();
        places + properties + c.expected.as_ref().map_or(0, String::len)
    };
    let fitted = |change: Cow<'a, Change>| {
        let size = size(&change);
        if size <= CHANGE_START || room.take(size) { change } else { Cow::Owned(starts(&change)) }
    };
    let card = |change: &'a Change| {
        if adjusted(change).is_none() {
            return fitted(words::reworded(change));
        }
        let change = Change { expected: None, ..change.clone() };
        fitted(Cow::Owned(words::reworded(&change).into_owned()))
    };
    changes.iter().map(card).collect()
}

/// A change with only the start of its long texts.
fn starts(change: &Change) -> Change {
    let mut change = change.clone();
    let mut starts = Starts::new(CHANGE_START);
    let mut cut = |text: &str| starts.cut(text);
    for loc in [&mut change.base, &mut change.other].into_iter().flatten() {
        if let Some(JsonValue::Text(text)) = &mut loc.value {
            *text = cut(text).into();
        }
        for text in [&mut loc.display, &mut loc.formula, &mut loc.text].into_iter().flatten() {
            *text = cut(text);
        }
    }
    for text in change.properties.iter_mut().flat_map(|p| [&mut p.base, &mut p.other]) {
        *text = cut(text).into();
    }
    change.expected = change.expected.map(|text| cut(&text));
    change
}

/// Which filter shows the changes a [`Counts`] key counts.
fn filter_of_key(key: &str) -> u8 {
    match key {
        "format" => FORMATS,
        "valueComputed" => RESULTS,
        "value" => INPUTS,
        "formula" => FORMULAS,
        _ => 0,
    }
}

/// How many changes of a sheet, or of all, the report had no room for.
fn missing<'a>(counts: impl IntoIterator<Item = &'a Counts>) -> usize {
    counts.into_iter().flat_map(Counts::values).sum()
}

/// What a sheet, or the workbook, says when the report has no room for some of
/// its changes: `whose` they are, and what they are missing from.
fn left_out(out: &mut String, [whose, from]: [&str; 2], listed: usize, cut: Option<&Counts>) {
    let Some(cut) = cut else { return };
    let kinds: Vec<String> = words::KINDS
        .iter()
        .filter_map(|(key, name)| Some(format!("{name} {}건", grouped(&cut.get(key)?.to_string()))))
        .collect();
    let _ = write!(
        out,
        "<p class=\"warn\">{whose} 변경 {}건 가운데 {}건만 담았습니다. {from} 없는 변경: {}.</p>",
        grouped(&(listed + missing([cut])).to_string()),
        grouped(&listed.to_string()),
        kinds.join(", ")
    );
}

/// One position in an aligned axis: the base number, the other number, or
/// both, and what happened to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    base: Option<u32>,
    other: Option<u32>,
    status: Status,
}

fn cell_value(sheet: &Sheet, row: u32, col: u32) -> Option<&crate::model::Cell> {
    let r = sheet.rows.binary_search_by_key(&row, |r| r.index).ok()?;
    let cells = &sheet.rows[r].cells;
    cells.binary_search_by_key(&col, |c| c.col).ok().map(|i| &cells[i])
}

/// Each column's width in pixels, the same in both grids so that they stay
/// aligned: what the longest number drawn in it needs. A text cut short is
/// known by its start, but an amount without its end is another amount.
fn column_widths(
    rows: &[Slot],
    cols: &[Slot],
    draw: &[bool],
    sheets: [&Sheet; 2],
    formats: [&Formats; 2],
) -> Vec<usize> {
    let mut widths = vec![COL_WIDTH; cols.len()];
    for side in [0, 1] {
        let of = |slot: &Slot| if side == 0 { slot.base } else { slot.other };
        let place: HashMap<u32, usize> = cols.iter().enumerate().filter_map(|(i, c)| Some((of(c)?, i))).collect();
        let drawn = rows.iter().zip(draw).filter(|(_, draw)| **draw).filter_map(|(row, _)| of(row));
        for cell in drawn.filter_map(|row| cell_row(sheets[side], row)).flatten() {
            if let (Value::Number(_), Some(&i)) = (&cell.value, place.get(&cell.col)) {
                widths[i] = widths[i].max(number_width(&formats[side].shown(cell.style, &cell.value)));
            }
        }
    }
    widths
}

/// The pixels a column needs to show a number whole. The reader's font is
/// unknown, so each character takes what it does in the widest of the
/// stylesheet's fonts, the Mac's system font, at the grid's 12 pixels and
/// semibold as a changed value is (measured in Chrome).
fn number_width(text: &str) -> usize {
    let hundredths = |c: char| match c {
        ',' | '.' | ':' | ' ' => 397,
        '-' | '(' | ')' | '/' => 576,
        '0'..='9' | '+' | 'E' | '$' => 789,
        _ => 1_200,
    };
    // The cell's padding and its border.
    let width = 13 + text.chars().map(hundredths).sum::<usize>().div_ceil(100);
    width.min(MAX_COL_WIDTH)
}

/// An axis's slots in display order: the paired numbers, moved items at
/// their place on the other side, and the one-sided numbers, each between
/// the pairs that surround it.
fn slots(axis: &Axis) -> Vec<Slot> {
    // Moves and other-side inserts both sit at their other-side position.
    let mut other_side: Vec<Slot> = axis
        .moves
        .iter()
        .map(|&(b, o)| Slot { base: Some(b), other: Some(o), status: Status::Moved })
        .chain(axis.lone_other.iter().map(|&o| Slot { base: None, other: Some(o), status: Status::OnlyOther }))
        .collect();
    other_side.sort_unstable_by_key(|s| s.other);
    let lb = &axis.lone_base;
    let (mut ib, mut io) = (0, 0);
    let mut out = Vec::new();
    let flush = |b_limit: u32, o_limit: u32, out: &mut Vec<Slot>, ib: &mut usize, io: &mut usize| {
        while *ib < lb.len() && lb[*ib] < b_limit {
            out.push(Slot { base: Some(lb[*ib]), other: None, status: Status::OnlyBase });
            *ib += 1;
        }
        while *io < other_side.len() && other_side[*io].other.is_some_and(|o| o < o_limit) {
            out.push(other_side[*io]);
            *io += 1;
        }
    };
    for &(b, o) in &axis.pairs {
        flush(b, o, &mut out, &mut ib, &mut io);
        out.push(Slot { base: Some(b), other: Some(o), status: Status::Same });
    }
    flush(u32::MAX, u32::MAX, &mut out, &mut ib, &mut io);
    out
}

/// How many cells a change marks on one side: all it touches, or none when it
/// is too large, and then it is listed under the grids instead. A formula
/// change may be filled over a whole table, and every cell of it holds a
/// formula; the cells of the others may all be blank.
fn marked_size(kind: Kind, loc: Option<&Location>) -> usize {
    let most = if kind == Kind::Formula { MAX_GRID_CELLS } else { 10_000 };
    let size = |r: Range| (r.last_row - r.first_row + 1) as usize * (r.last_col - r.first_col + 1) as usize;
    let all = loc.map(|loc| loc.ranges().into_iter().map(size).sum()).unwrap_or_default();
    if all > most { 0 } else { all }
}

/// The cells a change marks on one side.
fn touched(kind: Kind, loc: Option<&Location>) -> Vec<(u32, u32)> {
    let ranges = loc.filter(|loc| marked_size(kind, Some(loc)) > 0).map(Location::ranges).unwrap_or_default();
    ranges
        .iter()
        .flat_map(|r| (r.first_row..=r.last_row).flat_map(move |row| (r.first_col..=r.last_col).map(move |c| (row, c))))
        .collect()
}

/// The changes that mark no cells for want of room. A cell has one value,
/// formula, and format, but any number of objects may cover it, so a sheet's
/// objects together mark no more cells than a grid may have, nor than the
/// report still has `room` for. The widest go first, so a note keeps its mark
/// beside many wide rules.
fn unmarked(changes: &[Change], room: &mut usize) -> HashSet<usize> {
    let size = |c: &Change| marked_size(c.kind, c.base.as_ref()) + marked_size(c.kind, c.other.as_ref());
    let objects = changes.iter().enumerate().filter(|(_, c)| kind_class(c.kind) == "o");
    let mut objects: Vec<(usize, usize)> = objects.map(|(i, c)| (size(c), i)).collect();
    objects.sort_unstable();
    let most = MAX_GRID_CELLS.min(*room);
    let mut total = 0;
    let past = |(size, i)| {
        let fits = total + size <= most;
        total += if fits { size } else { 0 };
        (!fits).then_some(i)
    };
    let past = objects.into_iter().filter_map(past).collect();
    *room -= total;
    past
}

/// Which changes name each row, or each column, of one side. One change may
/// name a million rows, so a row is looked up among the runs and never listed.
struct Lines {
    /// The lines where the changes are not those of the line before, in order,
    /// each with its own.
    from: Vec<(u32, Vec<usize>)>,
}

impl Lines {
    fn new(changes: &[Change], kind: Kind, side: usize) -> Self {
        let runs = || {
            changes.iter().enumerate().filter(|(_, c)| c.kind == kind).filter_map(|(i, c)| {
                let loc = if side == 0 { &c.base } else { &c.other };
                loc.as_ref().and_then(Location::lines).map(|(first, last)| (first, last, i))
            })
        };
        let mut starts: Vec<u32> = runs().flat_map(|(first, last, _)| [first, last + 1]).collect();
        starts.sort_unstable();
        starts.dedup();
        let mut from: Vec<(u32, Vec<usize>)> = starts.into_iter().map(|line| (line, Vec::new())).collect();
        // A line came, went, or moved once, and has one layout, so the runs
        // that cover it are few.
        for (first, last, change) in runs() {
            let start = from.partition_point(|(line, _)| *line < first);
            for (_, on) in from[start..].iter_mut().take_while(|(line, _)| *line <= last) {
                on.push(change);
            }
        }
        Self { from }
    }

    /// The changes that name `line`.
    fn at(&self, line: Option<u32>) -> &[usize] {
        let before = line.map_or(0, |line| self.from.partition_point(|(from, _)| *from <= line));
        before.checked_sub(1).map_or(&[], |i| &self.from[i].1)
    }
}

fn kind_class(k: Kind) -> &'static str {
    match k {
        Kind::Value => "v",
        Kind::Formula => "f",
        Kind::Format => "m",
        _ => "o",
    }
}

/// The report's four filters, as bits of a view (the set turned on). Each
/// cell change sits behind one: formatting (`FORMATS`), a value a formula
/// produced (`RESULTS`, [`Change::computed`]), a value typed in
/// (`INPUTS`), and a formula (`FORMULAS`). Rows, columns, and objects
/// always show. The grids are written once: their classes name the
/// filters an element or row depends on (`g<bit>`, `y<bit>`), and the
/// stylesheet matches them against the body's, so a view costs no work
/// per cell.
const FORMATS: u8 = 1;
const RESULTS: u8 = 2;
const INPUTS: u8 = 4;
const FORMULAS: u8 = 8;
const FILTERS: [u8; 4] = [FORMATS, RESULTS, INPUTS, FORMULAS];
const ALL: u8 = FORMATS | RESULTS | INPUTS | FORMULAS;

/// The filter that shows a change, or 0 for one that always shows. The
/// script's `bit` decides the same way.
fn filter_of(c: &Change) -> u8 {
    if c.is_formatting() {
        FORMATS
    } else if c.kind == Kind::Value {
        if c.computed { RESULTS } else { INPUTS }
    } else if c.kind == Kind::Formula {
        FORMULAS
    } else {
        0
    }
}

const fn shows(filter: u8, view: u8) -> bool {
    filter == 0 || filter & view != 0
}

/// ` <prefix><bit>` for each filter in `mask`.
fn bit_classes(prefix: &str, mask: u8) -> String {
    let mut out = String::new();
    for bit in FILTERS.into_iter().filter(|b| mask & b != 0) {
        let _ = write!(out, " {prefix}{bit}");
    }
    out
}

/// ` h g<bit>…` for an element whose changes all sit behind filters, one
/// `g` per filter: the element is inert in a view that turns none of them
/// on. Empty when one of its changes always shows, or it has none.
fn hidden_class(filters: &[u8], ids: &[usize]) -> String {
    if ids.is_empty() || ids.iter().any(|&i| filters[i] == 0) {
        return String::new();
    }
    format!(" h{}", bit_classes("g", ids.iter().fold(0, |all, &i| all | filters[i])))
}

/// A filter's checkbox label: the kind of cell change it shows.
const fn filter_name(bit: u8) -> &'static str {
    match bit {
        FORMATS => "서식",
        RESULTS => "계산값",
        INPUTS => "입력값",
        _ => "수식",
    }
}

/// ` data-c="…"`, the changes of an element, or nothing for none.
fn change_ids(ids: &[usize]) -> String {
    if ids.is_empty() {
        return String::new();
    }
    format!(" data-c=\"{}\"", ids.iter().map(usize::to_string).collect::<Vec<_>>().join(" "))
}

/// One sheet pair's two grids and its per-cell change index, inside the
/// `<template>` its section holds. `formats` are the base and other
/// workbooks' number formats: cells show their text as Excel would.
/// `files` are the two file names, which label the panes. `cut` says how many
/// of the sheet's changes the report has no room for, and `space` what its
/// grids still have.
fn render_sheet(
    out: &mut String,
    s: &SheetComparison,
    [base, other]: [Option<&Sheet>; 2],
    formats: [&Formats; 2],
    files: [&str; 2],
    cut: Option<&Counts>,
    space: &mut Space,
) {
    let Some(axes) = &s.axes else {
        let file = if s.status == Status::OnlyBase { files[0] } else { files[1] };
        let _ = write!(out, "<template><p class=\"lone\">이 시트는 {}에만 있습니다.</p></template>", esc(file));
        return;
    };
    let (Some(base), Some(other)) = (base, other) else { return };
    // The grids are the comparison's own pairing of rows and columns, so
    // they cannot disagree with it, and filtering the listed changes
    // (--kind) never drops inserted rows or misaligns the sides.
    let (rows, cols) = (slots(&axes.rows), slots(&axes.cols));

    // Which change ids touch each cell, row, and column, by side.
    let mut on_cell: [HashMap<(u32, u32), Vec<usize>>; 2] = [HashMap::new(), HashMap::new()];
    let on_row = [0, 1].map(|side| Lines::new(&s.changes, Kind::Row, side));
    let on_col = [0, 1].map(|side| Lines::new(&s.changes, Kind::Column, side));
    // Which change ids touch a cell in each row, by side: a row's review
    // mark takes its colour from them.
    let mut in_row: [HashMap<u32, Vec<usize>>; 2] = [HashMap::new(), HashMap::new()];
    let unmarked = unmarked(&s.changes, &mut space.marks);
    for (i, c) in s.changes.iter().enumerate() {
        if matches!(c.kind, Kind::Row | Kind::Column) || unmarked.contains(&i) {
            continue;
        }
        for (side, loc) in [(0, c.base.as_ref()), (1, c.other.as_ref())] {
            for p in touched(c.kind, loc) {
                on_cell[side].entry(p).or_default().push(i);
                in_row[side].entry(p.0).or_default().push(i);
            }
        }
    }
    // Which rows have a change in each view: "changes only" keeps the rows
    // near a change the view shows.
    let filters: Vec<u8> = s.changes.iter().map(filter_of).collect();
    let rows_changed = |view: u8| -> Vec<bool> {
        let counts = |ids: &[usize]| ids.iter().any(|&i| shows(filters[i], view));
        let marked = |side: usize, row: Option<u32>| {
            counts(on_row[side].at(row)) || row.and_then(|row| in_row[side].get(&row)).is_some_and(|ids| counts(ids))
        };
        // Content in an inserted, deleted, or moved column is a change for
        // every row that has some.
        let changed_cols: [HashSet<u32>; 2] = [0, 1].map(|side| {
            cols.iter()
                .map(|c| (c.status, if side == 0 { c.base } else { c.other }))
                .filter(|&(status, col)| status != Status::Same || counts(on_col[side].at(col)))
                .filter_map(|(_, col)| col)
                .collect()
        });
        let touches_changed_col = |sheet: &Sheet, side: usize, r: Option<u32>| {
            r.and_then(|r| cell_row(sheet, r))
                .is_some_and(|cells| cells.iter().any(|c| c.has_content() && changed_cols[side].contains(&c.col)))
        };
        rows.iter()
            .map(|r| {
                r.status != Status::Same
                    || marked(0, r.base)
                    || marked(1, r.other)
                    || touches_changed_col(base, 0, r.base)
                    || touches_changed_col(other, 1, r.other)
            })
            .collect()
    };
    let near_to = |changed: &[bool]| -> Vec<bool> {
        (0..rows.len())
            .map(|i| {
                (i.saturating_sub(CONTEXT_ROWS)..=(i + CONTEXT_ROWS).min(rows.len().saturating_sub(1)))
                    .any(|j| changed[j])
            })
            .collect()
    };
    // A row is near a change some view shows when it is near one that
    // always shows (`x`) or one behind a filter that view turns on
    // (`y<bit>`): showing is a union over filters, so four passes cover
    // every view.
    let row_changed = rows_changed(ALL);
    let near_always = near_to(&rows_changed(0));
    let near_in = FILTERS.map(|bit| (bit, near_to(&rows_changed(bit))));
    let near = &near_to(&row_changed);
    // Each sheet's content sits in a `<template>`, which a browser parses
    // but does not lay out; the script moves it into the page when the
    // sheet is opened.
    out.push_str("<template>");
    left_out(out, ["이 시트의", "표에도 목록에도"], s.changes.len(), cut);
    if !near.iter().any(|n| *n) {
        let what = if s.changes.is_empty() && cut.is_none() {
            "이 시트는 바뀐 곳이 없습니다."
        } else {
            "이 시트의 변경은 셀 밖에 있어 아래 목록에 모았습니다."
        };
        let _ = write!(out, "<p class=\"lone\" data-nogrid=\"1\">{what}</p></template>");
        return;
    }
    let size = |rows: usize| rows * cols.len().max(1);
    let large = size(rows.len()) > FULL_GRID_CELLS;
    // Beside changes that the report lacks, a row would read as unchanged.
    let trimmed = large || cut.is_some() || size(rows.len()) > space.cells;
    let mut draw: Vec<bool> = near.iter().map(|n| !trimmed || *n).collect();
    // The first row a fold hides → how many it hides.
    let mut folds: HashMap<usize, usize> = HashMap::new();
    let mut i = 0;
    while i < rows.len() {
        let status = rows[i].status;
        let mut j = i + 1;
        if matches!(status, Status::OnlyBase | Status::OnlyOther) {
            while j < rows.len() && rows[j].status == status {
                j += 1;
            }
            if j - i > FOLD_OVER {
                draw[i + FOLD_KEEP..j - FOLD_KEEP].fill(false);
                folds.insert(i + FOLD_KEEP, j - i - 2 * FOLD_KEEP);
            }
        }
        i = j;
    }
    let drawn = draw.iter().filter(|d| **d).count();
    if size(drawn) > MAX_GRID_CELLS.min(space.cells) {
        let why =
            if size(drawn) > MAX_GRID_CELLS { "바뀐 범위가 너무 넓어" } else { "보고서가 너무 커서" };
        let _ = write!(
            out,
            "<p class=\"warn\" data-nogrid=\"1\">{why} 표를 그리지 않았습니다({}행 × {}열). 변경은 아래 목록에 있습니다.</p></template>",
            drawn,
            cols.len()
        );
        return;
    }
    space.cells -= size(drawn);
    if trimmed {
        let why = if large { "큰 시트라" } else { "보고서가 커서" };
        let _ = write!(out, "<p class=\"warn\">{why} 바뀐 행과 그 앞뒤 행만 그렸습니다.</p>");
    }
    // A sheet whose changes all sit behind filters says which to turn on,
    // in a view that turns none of them on.
    let mut all = filters.iter().copied().chain(cut.into_iter().flatten().map(|(key, _)| filter_of_key(key)));
    if let Some(behind @ 1..) = all.try_fold(0, |all, f| (f != 0).then_some(all | f)) {
        let names: Vec<&str> = FILTERS.into_iter().filter(|b| behind & b != 0).map(filter_name).collect();
        let switches: Vec<String> = names.iter().map(|n| format!("{n} 변경")).collect();
        let _ = write!(
            out,
            "<p class=\"lone{}\">이 시트의 변경은 모두 {} 변경입니다. {} 스위치를 켜면 보입니다.</p>",
            bit_classes("g", behind),
            names.join(", "),
            switches.join(" 또는 ")
        );
    }
    let col_class = |c: &Slot| match c.status {
        Status::OnlyBase => " cb",
        Status::OnlyOther => " co",
        Status::Moved => " cm",
        _ => "",
    };
    // Both grids have the same widths, so they stay aligned when scrolled
    // together.
    let widths = column_widths(&rows, &cols, &draw, [base, other], formats);
    let total = ROW_NUMBER_WIDTH + widths.iter().sum::<usize>();
    let sheets = [base, other];
    let mut panes = [String::new(), String::new()];
    for (side, out) in panes.iter_mut().enumerate() {
        let _ = write!(
            out,
            "<div class=\"col\"><div class=\"pane-label\"><b>{}</b><span class=\"sheet\">{}</span><span class=\"file\">{}</span></div><div class=\"pane {}\"><table class=\"grid\" width=\"{total}\"><colgroup><col width=\"{ROW_NUMBER_WIDTH}\">",
            if side == 0 { "이전" } else { "이후" },
            esc(&sheets[side].name),
            esc(files[side]),
            if side == 0 { "b" } else { "o" }
        );
        for run in widths.chunk_by(|a, b| a == b) {
            let _ = write!(out, "<col span=\"{}\" width=\"{}\">", run.len(), run[0]);
        }
        out.push_str("</colgroup><thead><tr><th class=\"rn\"></th>");
        for c in &cols {
            let n = if side == 0 { c.base } else { c.other };
            let ids = on_col[side].at(n);
            let _ = write!(
                out,
                "<th class=\"ch{}{}\"{}>{}</th>",
                col_class(c),
                hidden_class(&filters, ids),
                change_ids(ids),
                n.map(col_name).unwrap_or_default()
            );
        }
        out.push_str("</tr></thead><tbody>");
    }
    for (i, r) in rows.iter().enumerate() {
        let status = match r.status {
            Status::OnlyBase => " rb",
            Status::OnlyOther => " ro",
            Status::Moved => " rm",
            _ => "",
        };
        let numbers = [r.base, r.other];
        if let Some(&hidden) = folds.get(&i) {
            for (side, out) in panes.iter_mut().enumerate() {
                // One row stands for the hidden ones on both sides, so the
                // grids stay aligned; it carries their changes.
                let number = |slot: &Slot| if side == 0 { slot.base } else { slot.other };
                let span = cols.len().max(1);
                let _ = write!(out, "<tr class=\"r{status} chg x fold\" data-i=\"{i}\"");
                if let (Some(first), Some(last)) = (number(r), number(&rows[i + hidden - 1])) {
                    // The hidden rows' own numbers: a moved row's number can
                    // lie between them.
                    let mut ids: Vec<usize> =
                        rows[i..i + hidden].iter().flat_map(|slot| on_row[side].at(number(slot))).copied().collect();
                    ids.sort_unstable();
                    ids.dedup();
                    let _ = write!(
                        out,
                        "{}><th class=\"rn\">⋮</th><td colspan=\"{span}\">{first} ~ {last}행 사이 {hidden}개 행은 그리지 않았습니다</td></tr>",
                        change_ids(&ids)
                    );
                } else {
                    let _ = write!(out, "><th class=\"rn\"></th><td class=\"void\" colspan=\"{span}\"></td></tr>");
                }
            }
        }
        if !draw[i] {
            continue;
        }
        let mut flags = String::from(if row_changed[i] { " chg" } else { "" });
        if near_always[i] {
            flags.push_str(" x");
        } else {
            for (bit, near) in &near_in {
                if near[i] {
                    let _ = write!(flags, " y{bit}");
                }
            }
        }
        for (side, out) in panes.iter_mut().enumerate() {
            let n = numbers[side];
            let row_ids = on_row[side].at(n);
            let _ = write!(
                out,
                "<tr class=\"r{status}{flags}\" data-i=\"{i}\"{}><th class=\"rn{}{}\">{}</th>",
                change_ids(row_ids),
                hidden_class(&filters, row_ids),
                n.map(|n| row_mark(&filters, r.status, row_ids, in_row[side].get(&n))).unwrap_or_default(),
                n.map(|n| n.to_string()).unwrap_or_default()
            );
        }
        for c in &cols {
            let places = [0, 1].map(|side| numbers[side].zip([c.base, c.other][side]));
            let cells = [0, 1].map(|side| places[side].and_then(|(row, col)| cell_value(sheets[side], row, col)));
            let texts = space.texts(
                [0, 1].map(|side| cells[side].map(|c| formats[side].shown(c.style, &c.value)).unwrap_or_default()),
            );
            let formulas = cells.map(|cell| cell.and_then(|c| c.formula.as_ref()));
            let has_formula = formulas.map(|f| f.is_some());
            let formulas = space.formulas(formulas.map(|f| f.map_or("", |f| f.text.as_str())));
            for (side, out) in panes.iter_mut().enumerate() {
                let Some(place) = places[side] else {
                    out.push_str("<td class=\"void\"></td>");
                    continue;
                };
                let ids = on_cell[side].get(&place);
                let mut class = String::from(col_class(c).trim());
                if let Some(ids) = ids {
                    let mut kinds: Vec<&str> = ids.iter().map(|&i| kind_class(s.changes[i].kind)).collect();
                    kinds.sort_unstable();
                    kinds.dedup();
                    for k in kinds {
                        let _ = write!(class, " k{k}");
                    }
                    // `kc`: its value change is a formula's result.
                    if ids.iter().any(|&i| filters[i] == RESULTS) {
                        class.push_str(" kc");
                    }
                    // A cell whose changes all add (or all remove) what it
                    // holds takes that status's colour; any other, changed.
                    match ids
                        .iter()
                        .map(|&i| s.changes[i].status)
                        .reduce(|a, b| if a == b { a } else { Status::Changed })
                    {
                        Some(Status::OnlyOther) => class.push_str(" sa"),
                        Some(Status::OnlyBase) => class.push_str(" sr"),
                        _ => {}
                    }
                    class.push_str(&hidden_class(&filters, ids));
                }
                if cells[side].is_some_and(|c| matches!(c.value, Value::Number(_))) {
                    class.push_str(" num");
                }
                let _ = write!(out, "<td class=\"{}\"", class.trim());
                if let Some(ids) = ids {
                    let _ = write!(out, "{} data-a=\"{}\"", change_ids(ids), cell_name(place.0, place.1));
                }
                // A changed cell's formula is for the card, not the
                // browser's tooltip, which would cover it.
                if has_formula[side] {
                    let attribute = if ids.is_some() { "data-f" } else { "title" };
                    let _ = write!(out, " {attribute}=\"={}\"", esc(&formulas[side]));
                }
                let _ = write!(out, ">{}</td>", esc(&texts[side]));
            }
        }
        for out in &mut panes {
            out.push_str("</tr>");
        }
    }
    out.push_str("<div class=\"panes\">");
    for pane in panes {
        out.push_str(&pane);
        out.push_str("</tbody></table></div></div>");
    }
    out.push_str("</div></template>");
}

/// The review mark in a row's number cell: ` tk` plus its colour classes.
/// An inserted, deleted, or moved row takes its status colour; another row
/// a class for each kind of change on it: a typed value (`tv`), a
/// calculated one (`tc`), a formula (`tx`), an object (`tj`), formatting
/// (`tf`). The stylesheet shows the mark while a filter shows one of them
/// and colours it by the first shown, value before formula before object
/// before format. A row with no change has no mark.
fn row_mark(filters: &[u8], status: Status, on_row: &[usize], in_row: Option<&Vec<usize>>) -> String {
    match status {
        Status::OnlyBase => return " tk tb".into(),
        Status::OnlyOther => return " tk to".into(),
        Status::Moved => return " tk tm".into(),
        _ => {}
    }
    let mut classes = String::new();
    for (filter, class) in [(INPUTS, " tv"), (RESULTS, " tc"), (FORMULAS, " tx"), (0, " tj"), (FORMATS, " tf")] {
        if on_row.iter().chain(in_row.into_iter().flatten()).any(|&i| filters[i] == filter) {
            classes.push_str(class);
        }
    }
    if classes.is_empty() { classes } else { format!(" tk{classes}") }
}

fn cell_row(sheet: &Sheet, row: u32) -> Option<&[Cell]> {
    sheet.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| &sheet.rows[i].cells[..])
}

/// The report's embedded data: every change, by sheet, for the card.
#[derive(serde::Serialize)]
struct Data<'a> {
    /// What kinds of change and properties are called.
    kinds: BTreeMap<&'static str, &'static str>,
    names: BTreeMap<&'static str, &'static str>,
    sheets: Vec<SheetData<'a>>,
    /// The workbook's own changes.
    workbook: SheetData<'a>,
}

#[derive(serde::Serialize)]
struct SheetData<'a> {
    changes: &'a [Cow<'a, Change>],
    /// How many more changes the sheet has that the report has no room for, by
    /// the filter that would show them (0 for none).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    left: BTreeMap<u8, usize>,
    /// A change's two texts read as one, where they share enough for
    /// that to help: keyed by the change's index for its value or
    /// formula, and by `index.property` for one of its properties.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    marks: BTreeMap<String, Marks>,
    /// What tells two texts apart that read the same ([`alike`]), keyed as
    /// `marks` is.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    alike: BTreeMap<String, &'static str>,
    /// What Excel broke by itself ([`lost`]), keyed as `marks` is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    lost: Vec<String>,
    /// The indices of the changes that are formatting, which the formats
    /// toggle hides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fmt: Vec<usize>,
    /// The differences of value changes between plain numbers, keyed by
    /// the change's index.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    dif: BTreeMap<usize, Dif>,
    /// What the cells of a folded formula change read as when that is not
    /// the first cell's, which the change itself holds: keyed by the
    /// change's index.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    cells: BTreeMap<usize, GroupCells>,
}

/// The most bytes of `expected` formulas a report writes for the cells of
/// folded changes.
const EXPECTED_ROOM: usize = 1 << 25;

/// The cells of a folded formula change after its first. Their formulas are
/// in the grids (`data-f`); this is the rest of what the card shows.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
struct GroupCells {
    /// Each cell's `expected`, from the second cell on; empty when the
    /// change has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    expected: Vec<String>,
    /// The cells whose marks differ from those of the cell before, by place
    /// in the group (the first is 0), row by row. Filled formulas mostly share
    /// their marks; they part where a row number gains a digit.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    marks: Vec<(usize, Option<Marks>)>,
}

/// [`GroupCells`] of a folded formula change whose cells the grids mark, if
/// there is any; `first` holds its first cell's marks. Where the grids have a
/// formula cut (`cut`), marks would be those of another text, so there are none.
fn group_cells(
    change: &Change,
    sheets: [&Sheet; 2],
    first: Option<&Marks>,
    cut: bool,
    marker: &mut Marker,
    room: &Room,
) -> Option<GroupCells> {
    let [base, other] = [&change.base, &change.other].map(|loc| touched(change.kind, loc.as_ref()));
    let cells: Vec<_> = base.into_iter().zip(other).collect();
    let (&(_, start), rest) = cells.split_first()?;
    let mut group = GroupCells::default();
    // Every cell's expected formula has one position-free form, so the
    // first cell's, filled down, is each cell's own.
    if let Some(expected) = &change.expected {
        let tokens = formula::tokenize(expected);
        let filled = |&(_, (row, col)): &(_, (u32, u32))| {
            let (down, right) = (i64::from(row) - i64::from(start.0), i64::from(col) - i64::from(start.1));
            room.place(formula::render(&formula::shift(&tokens, down, right)))
        };
        group.expected = rest.iter().map(filled).collect();
    }
    let mut marks = |(base, other): ((u32, u32), (u32, u32))| {
        let text = |side: usize, (row, col)| {
            cell_value(sheets[side], row, col)?.formula.as_ref().map(|f| format!("={}", f.text))
        };
        if cut { None } else { marker.marks(&text(0, base)?, &text(1, other)?) }
    };
    let mut last = first.cloned();
    for (n, &cell) in cells.iter().enumerate().skip(1) {
        let own = marks(cell);
        if own != last {
            group.marks.push((n, own.clone()));
            last = own;
        }
    }
    (group != GroupCells::default()).then_some(group)
}

/// The report's data for each sheet, in the order its sections come.
/// `books` are the pair's sheets, where both workbooks have it, `cut` says what
/// the report has no room for of each, and `formulas_cut` whether that is so of
/// a formula in the grids.
fn sheet_data<'a>(
    sheets: &[&'a [Cow<'a, Change>]],
    books: &[Option<[&Sheet; 2]>],
    cut: &[Option<&Counts>],
    formulas_cut: bool,
    formats: [&Formats; 2],
) -> Vec<SheetData<'a>> {
    let by_filter = |cut: &Counts| {
        let mut left = BTreeMap::new();
        for (key, n) in cut {
            *left.entry(filter_of_key(key)).or_default() += n;
        }
        left
    };
    let mut data: Vec<SheetData<'_>> = sheets
        .iter()
        .zip(books)
        .zip(cut)
        .map(|((&changes, sheets), cut)| SheetData {
            changes,
            left: cut.map(by_filter).unwrap_or_default(),
            marks: BTreeMap::new(),
            alike: BTreeMap::new(),
            lost: Vec::new(),
            fmt: changes.iter().enumerate().filter(|(_, c)| c.is_formatting()).map(|(i, _)| i).collect(),
            dif: sheets.map_or_else(BTreeMap::new, |sheets| {
                changes.iter().enumerate().filter_map(|(i, c)| Some((i, number_dif(c, sheets, formats)?))).collect()
            }),
            cells: BTreeMap::new(),
        })
        .collect();
    let mut marker = Marker::default();
    for Pair { sheet, key, base, other } in text_pairs(sheets) {
        if let Some(why) = alike(&base, &other) {
            data[sheet].alike.insert(key.clone(), why);
        }
        if let Some(marks) = marker.marks(&base, &other) {
            data[sheet].marks.insert(key, marks);
        }
    }
    // Then the other cells of folded formula changes, in such an order too.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for (sheet, changes) in sheets.iter().enumerate() {
        groups.extend((0..changes.len()).filter(|&i| changes[i].kind == Kind::Formula).map(|i| (sheet, i)));
    }
    let texts = |(sheet, i): (usize, usize)| {
        let of = |loc: &'a Option<Location>| loc.as_ref().and_then(|loc| loc.formula.as_deref()).unwrap_or_default();
        unordered(of(&sheets[sheet][i].base), of(&sheets[sheet][i].other))
    };
    groups.sort_by(|&x, &y| texts(x).cmp(&texts(y)));
    let room = Room::new(EXPECTED_ROOM);
    for (sheet, i) in groups {
        let Some(books) = books[sheet] else { continue };
        let first = data[sheet].marks.get(&i.to_string());
        if let Some(cells) = group_cells(&sheets[sheet][i], books, first, formulas_cut, &mut marker, &room) {
            data[sheet].cells.insert(i, cells);
        }
    }
    data
}

/// What tells two texts apart that read as the same word twice, or nothing
/// where a reader can see it: Hangul stored as whole syllables or as their
/// letters, spaces, line breaks, and characters without a shape.
fn alike(base: &str, other: &str) -> Option<&'static str> {
    type Way = fn(&str) -> String;
    if base == other || seen(base) != seen(other) {
        return None;
    }
    let ways: [(Way, &str); 7] = [
        (|t| t.trim_end().to_owned(), "글자는 같고 끝의 공백이나 줄 바꿈만 다릅니다."),
        (|t| t.trim_start().to_owned(), "글자는 같고 앞의 공백이나 줄 바꿈만 다릅니다."),
        (one_break, "글자는 같고 줄 바꿈의 저장 방식만 다릅니다."),
        (plain_spaces, "글자는 같고 공백의 종류만 다릅니다(보통 공백과 줄 바꿈 없는 공백 등)."),
        (composed, "글자는 같고 한글의 저장 방식(완성형과 조합형)만 다릅니다."),
        (without_shapeless, "글자는 같고 보이지 않는 문자만 다릅니다."),
        (one_space, "글자는 같고 공백의 수만 다릅니다."),
    ];
    let one = ways.into_iter().find(|(way, _)| way(base) == way(other)).map(|(_, why)| why);
    Some(one.unwrap_or("글자는 같고 공백이나 보이지 않는 문자만 다릅니다."))
}

/// A text as it reads: runs of spaces as one, with their line breaks, and none
/// at its ends.
fn seen(text: &str) -> String {
    let text = composed(&plain_spaces(&one_break(&without_shapeless(text))));
    let lines: Vec<String> =
        text.trim().lines().map(|line| line.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    lines.join("\n")
}

/// Every form of a line break as one.
fn one_break(text: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], "\n")
}

/// Plain spaces in a row as one.
fn one_space(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    out
}

/// Every kind of space as the plain one.
fn plain_spaces(text: &str) -> String {
    text.chars().map(|c| if c.is_whitespace() && c != '\n' && c != '\r' { ' ' } else { c }).collect()
}

/// Without the characters that take no room: joiners, direction marks, a soft
/// hyphen, a byte order mark, and the rest that Unicode calls default
/// ignorable, with the fillers among the Hangul letters.
fn without_shapeless(text: &str) -> String {
    let shapeless = |c: char| {
        matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
    };
    text.replace(shapeless, "")
}

/// Hangul syllables put together from their letters, as Unicode composes them:
/// a file that came from a Mac may hold them apart.
fn composed(text: &str) -> String {
    let place = |c: char, first: char, count: u32| u32::from(c).checked_sub(u32::from(first)).filter(|i| *i < count);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let last = out.chars().next_back();
        let joined = last.and_then(|last| {
            // A consonant and a vowel, or such a syllable and a final consonant.
            let open = place(last, '\u{1100}', 19).zip(place(c, '\u{1161}', 21)).map(|(l, v)| (l * 21 + v) * 28);
            let closed = place(last, '가', 11_172).filter(|s| s % 28 == 0).zip(place(c, '\u{11a8}', 27));
            char::from_u32(u32::from('가') + open.or_else(|| closed.map(|(s, t)| s + t + 1))?)
        });
        if joined.is_some() {
            out.pop();
        }
        out.push(joined.unwrap_or(c));
    }
    out
}

/// One side of a value or formula change as the card shows it,
/// when that is text: the formula, else a text value. The script's `val`
/// chooses the same way, and the marks index what it returns.
fn shown(loc: Option<&Location>) -> Option<Cow<'_, str>> {
    let loc = loc?;
    match (&loc.formula, &loc.value) {
        (Some(formula), _) => Some(Cow::Owned(format!("={formula}"))),
        (None, Some(JsonValue::Text(text))) => Some(Cow::Borrowed(text)),
        (None, _) => None,
    }
}

/// Two texts of one change, as the card shows them.
struct Pair<'a> {
    sheet: usize,
    /// The change's index for its value or formula, `index.property` for one
    /// of its properties.
    key: String,
    base: Cow<'a, str>,
    other: Cow<'a, str>,
}

/// The pairs of texts of every sheet's changes, shortest first. Marking them
/// shares one budget, so this order decides which it reaches: it is the same
/// whichever file is the base.
fn text_pairs<'a>(sheets: &[&'a [Cow<'a, Change>]]) -> Vec<Pair<'a>> {
    let mut pairs = Vec::new();
    for (sheet, changes) in sheets.iter().enumerate() {
        for (i, change) in changes.iter().enumerate() {
            if matches!(change.kind, Kind::Value | Kind::Formula)
                && let (Some(base), Some(other)) = (shown(change.base.as_ref()), shown(change.other.as_ref()))
            {
                pairs.push(Pair { sheet, key: i.to_string(), base, other });
            }
            pairs.extend(change.properties.iter().enumerate().map(|(k, property)| Pair {
                sheet,
                key: format!("{i}.{k}"),
                base: Cow::Borrowed(&property.base),
                other: Cow::Borrowed(&property.other),
            }));
        }
    }
    pairs.sort_by(|x, y| unordered(&x.base, &x.other).cmp(&unordered(&y.base, &y.other)));
    pairs
}

/// Two texts as a key that is the same for either order of them.
fn unordered<'a>(base: &'a str, other: &'a str) -> (usize, &'a str, &'a str) {
    (base.len() + other.len(), base.min(other), base.max(other))
}

// The report's look and behaviour follow pptdif's report (DESIGN.md,
// "Numbered Changes"): a white page, a pale blue panel of switches and
// sheets, one tone per status, and a card for the current change.
const STYLE: &str = include_str!("html/report.css");
const SCRIPT: &str = include_str!("html/report.js");
/// Their SHA-256 in base64, by which the page's policy allows them and nothing
/// else: whatever a browser made of a workbook's text, it could neither run
/// nor load anything. A test checks them, and prints the new ones after an
/// edit.
const STYLE_HASH: &str = "oJw7g1OM2mz+t+JOHZN4aVP0wrtYaZHRFpN1QxaWUa0=";
const SCRIPT_HASH: &str = "QbhSrCE8UOQmno+L6PtDEGspRAp+i8Q2jc0L7bJbL30=";

/// A plain number change's difference as the report writes it.
#[derive(Debug, PartialEq, serde::Serialize)]
struct Dif {
    /// The other value minus the base, signed, in the other cell's number
    /// format: `+1,234`, `-0.5%p`.
    text: String,
    /// That difference over the base value's magnitude, as a percentage;
    /// absent when the base value is 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pct: Option<String>,
}

/// The difference of a value change between two plain numbers, or `None`
/// for any other change. Both cells must hold a number and neither may
/// show it as a date, a time, or a duration, whose difference is not an
/// amount. Numbers stored as text, booleans, errors, and a value that
/// appears or disappears have none. The difference is the comparison's
/// own `delta`, so the report and the JSON agree on it.
fn number_dif(c: &Change, sheets: [&Sheet; 2], formats: [&Formats; 2]) -> Option<Dif> {
    if c.kind != Kind::Value || c.status != Status::Changed {
        return None;
    }
    let delta = c.delta.filter(|d| d.is_finite() && *d != 0.0)?;
    let number = |side: usize, loc: Option<&Location>| {
        let (row, col) = crate::cellref::parse_cell(&loc?.cell()?)?;
        let cell = cell_value(sheets[side], row, col)?;
        let Value::Number(n) = &cell.value else { return None };
        (!formats[side].get(cell.style).is_time()).then_some((*n, cell.style))
    };
    let (base, _) = number(0, c.base.as_ref())?;
    let (_, style) = number(1, c.other.as_ref())?;
    let shown = |v: f64| formats[1].shown(style, &Value::Number(v));
    let mut text = shown(delta.abs());
    // A difference the format rounds away (0.004 under `#,##0`) or hides
    // (`;;;`) reads as 0 does: it is written in General instead, so that a
    // change never reads as none, as a percentage under a percentage
    // format. (Under a scaling format such as `#,##0,` this General text
    // is in the cell's own units, not the thousands it shows.)
    if text == shown(0.0) {
        text = if shown(1.0).ends_with('%') {
            format!("{}%", crate::numfmt::general(delta.abs() * 100.0))
        } else {
            crate::numfmt::general(delta.abs())
        };
    }
    // A difference between two percentages is in percentage points.
    if text.ends_with('%') {
        text.push('p');
    }
    // The sign is ours; a format's own literal `+` would double it.
    let text = text.trim_start_matches('+');
    let sign = if delta > 0.0 { '+' } else { '-' };
    let ratio = delta / base.abs() * 100.0;
    Some(Dif { text: format!("{sign}{text}"), pct: (base != 0.0 && ratio.is_finite()).then(|| percent(ratio)) })
}

/// A signed percentage with thousands separators: one decimal place, or
/// two significant digits below 0.1 so a small change never reads as 0.
fn percent(p: f64) -> String {
    let size = p.abs();
    let mut places = 1usize;
    if size < 0.1 {
        let mut scale = 100.0;
        while size * scale < 10.0 && places < 20 {
            scale *= 10.0;
            places += 1;
        }
        places += 1;
    }
    let digits = format!("{size:.places$}");
    let (int, frac) = digits.split_once('.').unwrap_or((&digits, ""));
    format!("{}{}.{frac}%", if p < 0.0 { '-' } else { '+' }, grouped(int))
}

/// Digits with thousands separators.
fn grouped(digits: &str) -> String {
    let mut out = String::new();
    for (k, digit) in digits.chars().enumerate() {
        if k > 0 && (digits.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A sheet's status class and word: its tone in the list and its heading.
fn sheet_status(sheet: &SheetComparison) -> (&'static str, &'static str) {
    match sheet.status {
        Status::Same => ("same", "같음"),
        Status::OnlyBase => ("removed", "삭제"),
        Status::OnlyOther => ("added", "추가"),
        Status::Moved => ("moved", "이동"),
        Status::Changed if sheet.moved && !sheet.renamed && sheet.changes.is_empty() => ("moved", "이동"),
        Status::Changed => ("changed", "변경"),
    }
}

/// What happened to a sheet as a whole, which the stepper reads while the
/// sheet has no change to step through.
fn sheet_event(sheet: &SheetComparison) -> Option<&'static str> {
    match sheet.status {
        Status::OnlyOther => Some("시트 추가"),
        Status::OnlyBase => Some("시트 삭제"),
        _ if sheet.renamed && sheet.moved => Some("이름 변경, 이동"),
        _ if sheet.renamed => Some("이름 변경"),
        _ if sheet.moved => Some("시트 이동"),
        _ => None,
    }
}

/// Where a sheet pair sits in the two workbooks: its `(base, other)`
/// positions, counted from 0.
type Place = (Option<usize>, Option<usize>);

/// The sheet pairs as the report lists them, as indices into `places` (the
/// comparison's order): in the later workbook's order, each sheet only in
/// the earlier one after the sheet it followed there. The comparison lists
/// them by the earlier workbook, sheets only in the later one last. pptdif's
/// report reads its slides the same way.
fn reading_order(places: &[Place]) -> Vec<usize> {
    let in_order = |of: fn(&Place) -> Option<usize>| -> Vec<usize> {
        let mut present: Vec<usize> = (0..places.len()).filter(|&i| of(&places[i]).is_some()).collect();
        present.sort_by_key(|&i| of(&places[i]));
        present
    };
    // The removed sheets after each one that is still there, and those
    // before any.
    let mut removed: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    let mut followed = None;
    for i in in_order(|p| p.0) {
        if places[i].1.is_some() {
            followed = Some(i);
        } else {
            removed.entry(followed).or_default().push(i);
        }
    }
    let mut order = removed.remove(&None).unwrap_or_default();
    for i in in_order(|p| p.1) {
        order.push(i);
        order.extend(removed.remove(&Some(i)).unwrap_or_default());
    }
    order
}

/// A sheet's number in the later workbook; a sheet only in the earlier one
/// has its old number.
fn sheet_number(place: Place) -> String {
    match place {
        (_, Some(o)) => (o + 1).to_string(),
        (Some(b), None) => format!("이전 {}", b + 1),
        (None, None) => String::new(),
    }
}

/// A sheet's number in its heading: both numbers where its place changed.
fn heading_number(place: Place) -> String {
    match place {
        (Some(b), Some(o)) if b != o => format!("{} → {}", b + 1, o + 1),
        _ => sheet_number(place),
    }
}

/// Whether a view can hide all of a sheet's changes, so that it reads as
/// unchanged there (`data-t="2"` on its link; the script counts again when
/// the filters change). One renamed or moved, or whose other changes a filter
/// of the listing left out, cannot (`1`), nor a sheet only in one workbook;
/// one the same throughout is `0`. What the report had no room for sits behind
/// the same filters as the rest.
fn hideable(cmp: &Listing, sheet: &SheetComparison) -> bool {
    let name = sheet.other.as_ref().or(sheet.base.as_ref());
    let omitted = name.and_then(|name| cmp.omitted.get(name));
    sheet.status == Status::Changed
        && !sheet.renamed
        && !sheet.moved
        && missing(omitted) == missing(cmp.over_limit.get(&sheet.id))
}

fn hidden_in(cmp: &Listing, sheet: &SheetComparison, view: u8) -> bool {
    let mut left = cmp.over_limit.get(&sheet.id).into_iter().flatten();
    hideable(cmp, sheet)
        && sheet.changes.iter().all(|c| !shows(filter_of(c), view))
        && left.all(|(key, _)| !shows(filter_of_key(key), view))
}

/// The report for a comparison of `base` and `other`: every sheet and
/// change in `cmp`. The caller chooses its filters, and limits it to
/// [`MAX_CHANGES`]; the report says how many the limit left out, and where.
///
/// `warnings` are the comparison's, shown over the grids in Korean (see
/// [`notice`]): a reader of the report has no envelope to find them in.
///
/// Every cell change sits behind one of four filters: typed values and
/// formulas start on; values a formula produced ([`Change::computed`])
/// start off, since one edit can recalculate thousands of cells and the
/// report opens on the edits themselves; formatting
/// ([`Change::is_formatting`]) starts as `show_formats` says. A comparison
/// with no change those would show opens on the kinds it has instead, and
/// a filter for a kind it lacks is disabled. `cmp` should be listed with
/// formatting, or that filter has nothing to show.
pub fn render_html(
    cmp: &Listing,
    base: &Workbook,
    other: &Workbook,
    warnings: &[crate::model::Warning],
    show_formats: bool,
) -> String {
    render_within(Space::new(), cmp, [base, other], warnings, show_formats)
}

fn render_within(
    mut space: Space,
    cmp: &Listing,
    [base, other]: [&Workbook; 2],
    warnings: &[crate::model::Warning],
    show_formats: bool,
) -> String {
    let mut out = String::with_capacity(1 << 16);
    let files = [cmp.base.file.as_str(), cmp.other.file.as_str()];
    // The filters the report's changes need; a switch for any other would
    // do nothing, so it is disabled.
    let present = cmp.sheets.iter().flat_map(|x| &x.changes).fold(0, |all, c| all | filter_of(c));
    // The report opens on the edits themselves: typed values and formulas,
    // and formatting when asked for. A comparison with none of those (only
    // recalculated values, or only formatting) opens on what it has
    // instead, rather than looking unchanged.
    let mut initial = INPUTS | FORMULAS | if show_formats { FORMATS } else { 0 };
    if present & initial == 0 {
        initial |= present;
    }
    let classes: String = [(INPUTS, " inp"), (FORMULAS, " frm"), (RESULTS, " res"), (FORMATS, " fmt")]
        .into_iter()
        .filter(|(bit, _)| initial & bit != 0)
        .map(|(_, class)| class)
        .collect();
    let _ = write!(
        out,
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'sha256-{STYLE_HASH}'; script-src 'sha256-{SCRIPT_HASH}'; base-uri 'none'; form-action 'none'\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{} → {}</title><style>{STYLE}</style></head><body class=\"only{classes}\">",
        esc(files[0]),
        esc(files[1]),
    );
    let [in_base, in_other] = [base, other].map(|book| -> HashMap<&str, usize> {
        book.sheets.iter().enumerate().map(|(i, s)| (s.name.as_str(), i)).collect()
    });
    let find = |places: &HashMap<&str, usize>, name: &Option<String>| places.get(name.as_deref()?).copied();
    let places: Vec<Place> = cmp.sheets.iter().map(|x| (find(&in_base, &x.base), find(&in_other, &x.other))).collect();
    let order = reading_order(&places);

    header(&mut out, cmp, files, initial);
    out.push_str("<main><div class=\"side\" id=\"side\">");
    toggles(&mut out, initial, present);
    sheet_list(&mut out, cmp, &order, &places, initial);
    key_list(&mut out);
    out.push_str("</div><div id=\"work\">");
    warning_list(&mut out, no_room(cmp).as_deref(), warnings);

    let (fb, fo) = (Formats::new(&base.styles, base.date1904), Formats::new(&other.styles, other.date1904));
    for (k, &i) in order.iter().enumerate() {
        let sheet = &cmp.sheets[i];
        let pair = [places[i].0.map(|p| &base.sheets[p]), places[i].1.map(|p| &other.sheets[p])];
        let (class, word) = sheet_status(sheet);
        let _ = write!(
            out,
            "<section class=\"sheet {class}\" data-s=\"{k}\"{}><h2><span class=\"no\">{}</span> <span class=\"name\">{}</span> <span class=\"status{}\">{word}</span></h2>",
            sheet_event(sheet).map_or_else(String::new, |w| format!(" data-w=\"{w}\"")),
            esc(&heading_number(places[i])),
            esc(&sheet_name(sheet)),
            if sheet.status == Status::Same { String::new() } else { format!(" tone {class}") }
        );
        render_sheet(&mut out, sheet, pair, [&fb, &fo], files, cmp.over_limit.get(&sheet.id), &mut space);
        out.push_str("<ul class=\"off\" hidden></ul></section>");
    }
    let of_workbook = cmp.over_limit.get("");
    if !cmp.objects.is_empty() || of_workbook.is_some() {
        let _ = write!(
            out,
            "<section class=\"sheet changed wb\" data-s=\"{}\"><h2><span class=\"name\">통합 문서 전체</span> <span class=\"status tone changed\">변경</span></h2>",
            order.len()
        );
        left_out(&mut out, ["통합 문서 전체의", "목록에"], cmp.objects.len(), of_workbook);
        out.push_str("<ul class=\"off\" hidden></ul></section>");
    }
    out.push_str("</div></main><div id=\"tip\" role=\"tooltip\" hidden></div><div id=\"desc\" hidden></div>");
    // The sheets' changes, then the workbook's own.
    let of_sheets = order.iter().map(|&i| &cmp.sheets[i]);
    let changes: Vec<&[Change]> = of_sheets.clone().map(|s| &s.changes[..]).chain([&cmp.objects[..]]).collect();
    let cards: Vec<_> = changes.iter().map(|changes| on_card(changes, &space.changes)).collect();
    let cards: Vec<_> = cards.iter().map(Vec::as_slice).collect();
    let pair = |&i: &usize| Some([&base.sheets[places[i].0?], &other.sheets[places[i].1?]]);
    let pairs: Vec<_> = order.iter().map(pair).chain([None]).collect();
    let cut: Vec<_> = of_sheets.map(|s| cmp.over_limit.get(&s.id)).chain([of_workbook]).collect();
    let mut sheets = sheet_data(&cards, &pairs, &cut, space.cut, [&fb, &fo]);
    for (data, changes) in sheets.iter_mut().zip(changes) {
        data.lost = lost(changes);
    }
    let workbook = sheets.pop().expect("the workbook's changes come last");
    let data = Data {
        kinds: words::KINDS.iter().copied().collect(),
        names: words::NAMES.iter().copied().collect(),
        sheets,
        workbook,
    };
    let _ = write!(out, "<script type=\"application/json\" id=\"data\">{}</script>", json_for_script(&data));
    let _ = write!(out, "<script>{SCRIPT}</script></body></html>");
    out
}

/// The header: the panel's button, the two files, the counts, the search,
/// and the stepper.
fn header(out: &mut String, cmp: &Listing, files: [&str; 2], initial: u8) {
    let _ = write!(
        out,
        "<header><button type=\"button\" id=\"panel\" aria-expanded=\"true\" aria-controls=\"side\" aria-label=\"왼쪽 패널\" title=\"왼쪽 패널 숨기기 또는 보이기 (B)\"><svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.4\" aria-hidden=\"true\"><rect x=\"1.5\" y=\"2.5\" width=\"13\" height=\"11\" rx=\"1.5\"/><path d=\"M6 2.5v11\"/></svg></button><div class=\"files\"><span class=\"file\" title=\"{0}\">{0}</span><svg viewBox=\"0 0 14 14\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" role=\"img\" aria-label=\"에서\"><path d=\"M1 7h11M8 3l4 4-4 4\"/></svg><span class=\"file\" title=\"{1}\">{1}</span></div><div class=\"counts\">",
        esc(files[0]),
        esc(files[1])
    );
    let s = &cmp.summary;
    // Changed sheets are counted for the view: the script counts again
    // when the filters change.
    let sheets_now = s.sheets_changed - cmp.sheets.iter().filter(|x| hidden_in(cmp, x, initial)).count();
    let _ = write!(
        out,
        "<span class=\"group\"><span>시트</span><span class=\"count tone changed\" id=\"nsheets\" data-n=\"{}\"{}>변경 <b>{sheets_now}</b></span>",
        s.sheets_changed,
        if sheets_now == 0 { " hidden" } else { "" },
    );
    let count = |out: &mut String, n: usize, what: &str, tone: &str, class: &str| {
        if n > 0 {
            let _ = write!(out, "<span class=\"count tone {tone}{class}\">{what} <b>{n}</b></span>");
        }
    };
    count(out, s.sheets_only_other, "추가", "added", "");
    count(out, s.sheets_only_base, "삭제", "removed", "");
    out.push_str("</span>");
    for (what, [added, removed, moved]) in [
        ("행", [s.rows_only_other, s.rows_only_base, s.rows_moved]),
        ("열", [s.columns_only_other, s.columns_only_base, s.columns_moved]),
    ] {
        if added + removed + moved > 0 {
            let _ = write!(out, "<span class=\"group\"><span>{what}</span>");
            count(out, added, "추가", "added", "");
            count(out, removed, "삭제", "removed", "");
            count(out, moved, "이동", "moved", "");
            out.push_str("</span>");
        }
    }
    // Cell changes, each counted while its filter is on.
    count(out, s.value_input, "입력값", "changed", " f4");
    count(out, s.value_computed, "계산값", "changed", " f2");
    count(out, s.formula, "수식", "changed", " f8");
    count(out, s.format, "서식", "fmt", " f1");
    count(out, s.objects, "개체", "changed", "");
    out.push_str("</div>");
    // The search finds what the report draws; DESIGN.md says why that is
    // not every cell.
    out.push_str("<div class=\"find\" role=\"search\"><svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" aria-hidden=\"true\"><circle cx=\"7\" cy=\"7\" r=\"4.5\"/><path d=\"m10.5 10.5 3.5 3.5\"/></svg><input type=\"search\" id=\"find\" placeholder=\"표시된 셀 검색 (/)\" aria-label=\"표시된 셀 검색\" title=\"보고서에 그린 셀에서만 찾습니다. 바뀌지 않은 시트, 큰 시트에서 바뀐 행 주변이 아닌 행, 접어 둔 행은 그리지 않아 찾지 못합니다. 이하 생략이라고 적은 텍스트는 적힌 앞부분에서만 찾습니다.\" autocomplete=\"off\" spellcheck=\"false\"><output id=\"found\" aria-live=\"polite\"></output><span class=\"go\" title=\"다음 결과 (Enter), 이전 결과 (Shift+Enter)\"><kbd>Enter</kbd> 다음</span><label title=\"변경된 셀에서만 검색 (Alt+C)\"><input type=\"checkbox\" role=\"switch\" id=\"findin\" aria-keyshortcuts=\"Alt+C\"> 변경 내역만<kbd aria-hidden=\"true\">Alt+C</kbd></label></div>");
    out.push_str("<div class=\"ride\"><button type=\"button\" id=\"prev\" title=\"이전 변경 (K), Shift+K는 이전 변경 시트\">이전</button><output id=\"pos\" aria-live=\"polite\"></output><button type=\"button\" id=\"next\" title=\"다음 변경 (J), Shift+J는 다음 변경 시트\">다음</button></div></header>");
}

/// The switches over the sheet list, each naming its key: 변경된 행만, then
/// one filter per kind of cell change (a typed value, a value a formula
/// recalculated, a formula, formatting). A filter for a kind the comparison
/// does not have is disabled (`present` lacks it), and says so; the script
/// disables 변경된 행만 where it would hide nothing.
fn toggles(out: &mut String, initial: u8, present: u8) {
    let switch = |out: &mut String, id: &str, on: bool, live: bool, label: &str, title: &str, key: char| {
        let _ = write!(
            out,
            "<label title=\"{title}\"><input type=\"checkbox\" role=\"switch\" id=\"{id}\"{}{} aria-keyshortcuts=\"{key}\"> {label}<kbd aria-hidden=\"true\">{key}</kbd></label>",
            if on { " checked" } else { "" },
            if live { "" } else { " disabled" }
        );
    };
    out.push_str("<div class=\"toggles\" role=\"group\" aria-label=\"보기\">");
    switch(out, "only", true, true, "변경된 행만", "변경된 행과 그 앞뒤 행만 보기 (O)", 'O');
    out.push_str("<div class=\"filters\" role=\"group\" aria-label=\"표시할 변경\">");
    for (id, bit, title, key) in [
        ("inpck", INPUTS, "셀에 직접 입력한 값의 변경 표시 (V)", 'V'),
        ("resck", RESULTS, "수식이나 피벗 테이블이 계산한 값의 변경 표시 (C)", 'C'),
        ("frmck", FORMULAS, "수식의 변경 표시 (X)", 'X'),
        ("fmtck", FORMATS, "서식의 변경 표시 (F)", 'F'),
    ] {
        let name = filter_name(bit);
        let live = present & bit != 0;
        let title = if live { title.to_owned() } else { format!("이 비교에는 {name} 변경이 없습니다") };
        switch(out, id, initial & bit != 0, live, &format!("{name} 변경"), &title, key);
    }
    out.push_str("</div></div>");
}

/// The sheet list: sheets only, never their changes, in reading order. A
/// run of two or more unchanged sheets is one line that opens on click; the
/// workbook's own changes are a last line.
fn sheet_list(out: &mut String, cmp: &Listing, order: &[usize], places: &[Place], initial: u8) {
    out.push_str("<nav aria-label=\"시트\">");
    let same = |i: &usize| cmp.sheets[*i].status == Status::Same;
    for run in order.chunk_by(|a, b| same(a) && same(b)) {
        let folded = run.len() > 1 && same(&run[0]);
        if folded {
            let _ = write!(
                out,
                "<details class=\"run\"><summary class=\"fold\"><span class=\"no\">{} ~ {}</span><span class=\"t\">같은 시트 {}개</span></summary>",
                esc(&sheet_number(places[run[0]])),
                esc(&sheet_number(places[run[run.len() - 1]])),
                run.len()
            );
        }
        for &i in run {
            let sheet = &cmp.sheets[i];
            let name = sheet_name(sheet);
            let (class, word) = sheet_status(sheet);
            let kind = if sheet.status == Status::Same {
                0
            } else if hideable(cmp, sheet) {
                2
            } else {
                1
            };
            // `c`: nothing to show in the view, so it reads as unchanged.
            let clean = if kind == 0 || hidden_in(cmp, sheet, initial) { " c" } else { "" };
            // The status word where the sheet itself came, went, or moved,
            // then how many changes the view shows (`k`, which the script
            // keeps up to date).
            let word = if matches!(class, "added" | "removed" | "moved") {
                format!("<span class=\"tone {class}\">{word}</span>")
            } else {
                String::new()
            };
            let count = if matches!(sheet.status, Status::OnlyBase | Status::OnlyOther) {
                String::new()
            } else {
                let left = cmp.over_limit.get(&sheet.id).into_iter().flatten();
                let n = sheet.changes.iter().filter(|c| shows(filter_of(c), initial)).count()
                    + left.filter(|(key, _)| shows(filter_of_key(key), initial)).map(|(_, n)| n).sum::<usize>();
                format!("<span class=\"k\">{}</span>", if n == 0 { String::new() } else { n.to_string() })
            };
            let _ = write!(
                out,
                "<a href=\"#\" class=\"{class}{clean}\" data-t=\"{kind}\" title=\"{0}\"><span class=\"no\">{1}</span><span class=\"t\">{0}</span><span class=\"n\">{word}{count}</span></a>",
                esc(&name),
                esc(&sheet_number(places[i]))
            );
        }
        if folded {
            out.push_str("</details>");
        }
    }
    let objects = cmp.objects.len() + missing(cmp.over_limit.get(""));
    if objects > 0 {
        let _ = write!(
            out,
            "<a href=\"#\" class=\"changed wb\" data-t=\"1\" title=\"통합 문서 전체\"><span class=\"no\">전체</span><span class=\"t\">통합 문서</span><span class=\"n\"><span class=\"k\">{objects}</span></span></a>"
        );
    }
    out.push_str("</nav>");
}

/// The keys `report.js` answers to, under the sheet list, and what the cues
/// on a changed cell mean. The switches show their own keys.
fn key_list(out: &mut String) {
    out.push_str("<div class=\"keys\" role=\"group\" aria-label=\"단축키\"><dl>");
    for (keys, action) in [
        (&["J"][..], "다음 변경"),
        (&["K"], "이전 변경"),
        (&["Shift", "J"], "다음 변경 시트"),
        (&["Shift", "K"], "이전 변경 시트"),
        (&["/"], "검색"),
        (&["Enter"], "다음 검색 결과"),
        (&["Alt", "C"], "변경 내역만 검색"),
        (&["B"], "왼쪽 패널 숨기기"),
        (&["Esc"], "설명, 검색 닫기"),
    ] {
        let caps: Vec<String> = keys.iter().map(|key| format!("<kbd>{key}</kbd>")).collect();
        let _ = write!(out, "<dt>{}</dt><dd>{action}</dd>", caps.join(" + "));
    }
    out.push_str("</dl><dl class=\"cues\"><dt><span class=\"cue v\">12</span></dt><dd>값 변경</dd><dt><span class=\"cue f\">12</span></dt><dd>수식 변경</dd><dt><span class=\"cue m\">12</span></dt><dd>서식 변경</dd><dt><span class=\"cue o\">12</span></dt><dd>메모, 유효성 등 개체 변경</dd></dl></div>");
}

/// That the report has no room for all of the changes, if that is so.
fn no_room(cmp: &Listing) -> Option<String> {
    let left = Some(missing(cmp.over_limit.values())).filter(|left| *left > 0)?;
    Some(format!(
        "변경이 너무 많아 {}건 가운데 {}건만 담았습니다. 시트와 종류마다 앞에서부터 나누어 담았고, 빠진 건수는 시트마다 적었습니다. 위의 건수는 빠진 것까지 센 것입니다. compare에 --sheet나 --kind를 주면 그 시트나 종류를 더 담습니다.",
        grouped(&(cmp.listed + left).to_string()),
        grouped(&cmp.listed.to_string())
    ))
}

/// What a reader must know first, over the grids: what the report leaves out,
/// then the comparison's warnings in Korean, each naming the workbook it is
/// about. One that both workbooks give is said once. The originals are the
/// tooltips.
fn warning_list(out: &mut String, no_room: Option<&str>, warnings: &[crate::model::Warning]) {
    if no_room.is_none() && warnings.is_empty() {
        return;
    }
    let notes: Vec<(Option<usize>, String, &str)> = warnings
        .iter()
        .map(|w| {
            let (side, text) = notice(w.code, &w.message);
            (side, text, w.message.as_str())
        })
        .collect();
    let mut said = vec![false; notes.len()];
    out.push_str("<div class=\"warns\">");
    if let Some(text) = no_room {
        let _ = write!(out, "<p class=\"warn\">{text}</p>");
    }
    for (i, (side, text, original)) in notes.iter().enumerate() {
        if said[i] {
            continue;
        }
        let twin = (*side == Some(0))
            .then(|| (i + 1..notes.len()).find(|&j| !said[j] && notes[j].0 == Some(1) && notes[j].1 == *text))
            .flatten();
        let (whose, title) = match (side, twin) {
            (_, Some(j)) => {
                said[j] = true;
                ("두 파일 모두: ", format!("{original}\n{}", notes[j].2))
            }
            (Some(0), None) => ("이전 파일: ", (*original).to_owned()),
            (Some(_), None) => ("이후 파일: ", (*original).to_owned()),
            (None, None) => ("", (*original).to_owned()),
        };
        let _ = write!(out, "<p class=\"warn\" title=\"{}\">{whose}{}</p>", esc(&title), esc(text));
    }
    out.push_str("</div>");
}

/// A warning as the report's reader needs it: the workbook it is about (0
/// the earlier, 1 the later, none for the pair) and what it says, in
/// Korean. A warning this does not know, or whose message it cannot read,
/// is shown as it came, for the pair.
fn notice(code: &str, message: &str) -> (Option<usize>, String) {
    // A workbook's own warnings name it first (`diff::compare`).
    let (side, rest) = match message.split_once(": ") {
        Some(("base", rest)) => (Some(0), rest),
        Some(("other", rest)) => (Some(1), rest),
        _ => (None, message),
    };
    // The reader's own say after a colon which things they mean (`reader.rs`):
    // kinds of thing with counts, or the first of them and how many more.
    let which = rest.split_once(": ").map(|(_, which)| which);
    let counted = |what: &str| {
        let which = which?;
        let more = which.strip_suffix(" more").and_then(|w| w.rsplit_once(" and "));
        let (first, more) = more.and_then(|(w, n)| Some((w, n.parse::<usize>().ok()?))).unwrap_or((which, 0));
        // A cell says its sheet. A sheet or a name stands in quotes.
        let first = match first.split_once(" on sheet ").filter(|(cell, _)| !cell.starts_with('"')) {
            Some((cell, sheet)) => format!("{sheet} 시트의 {cell}"),
            None => first.to_owned(),
        };
        let label = if more > 0 { "첫 번째: " } else { "" };
        Some(format!("{what} {}개 있습니다({label}{first}).", more + 1))
    };
    let text = match code {
        "full_calc_on_load" => {
            Some("열 때 다시 계산하도록 설정되어 있어, 저장된 값이 실제 결과가 아닐 수 있습니다.".to_owned())
        }
        "manual_calculation" => Some("수동 계산으로 설정되어 있어, 저장된 값이 최신이 아닐 수 있습니다.".to_owned()),
        "iterative_calculation" => {
            Some("반복 계산으로 설정되어 있어, 순환 참조가 있어도 Excel이 알리지 않고 계산합니다.".to_owned())
        }
        "precision_as_displayed" => Some(
            "표시된 정밀도로 계산하도록 설정되어 있어, 저장된 값이 표시 형식에 보이는 자릿수로 반올림되어 있습니다."
                .to_owned(),
        ),
        "formula_without_value" => rest
            .split_once(' ')
            .and_then(|(n, _)| n.parse::<usize>().ok())
            .map(|n| format!("저장된 값이 없는 수식 셀이 {n}개 있습니다.")),
        "not_compared" => {
            which.map(|list| format!("읽지 않는 내용이 있어, 그 변경은 보고하지 않습니다: {}.", kinds_named(list)))
        }
        "date_system_mismatch" => Some(
            "두 통합 문서의 날짜 체계(1900, 1904)가 달라 같은 날짜도 일련번호가 다릅니다. 양쪽 모두 날짜 서식인 셀은 보이는 날짜로 비교했습니다."
                .to_owned(),
        ),
        "alignment_fallback" => Some(rest.strip_prefix("sheet ").and_then(|r| r.rsplit_once(": part of")).map_or_else(
            || {
                "이름이 같은 상대가 없는 시트가 너무 많아 내용으로 짝짓지 못했습니다. 이름과 내용이 함께 바뀐 시트는 삭제와 추가로 나올 수 있습니다."
                    .to_owned()
            },
            |(q, _)| {
                format!("{q} 시트: 너무 커서 내용으로 다 맞추지 못한 부분이 있어, 그곳의 행이나 열은 잘못 짝지어졌을 수 있습니다.")
            },
        )),
        "duplicate_entry" => {
            which.map(|list| format!("하나만 있어야 할 항목이 겹쳐 있어, 첫 번째만 읽었습니다: {}.", kinds_named(list)))
        }
        "part_missing" => which
            .map(|list| format!("파일에 빠진 부분이 있어, 그 내용이 없는 것으로 보았습니다: {}.", kinds_named(list))),
        "formula_missing" => counted("공유 수식의 첫 셀이 없어 수식을 읽지 못한 셀이"),
        "unreadable_value" => counted("형식대로 읽지 못한 셀 값이"),
        "sheet_part_missing" => counted("내용을 읽을 수 없어 빈 시트로 본 시트가"),
        "defined_name_scope_invalid" => counted("없는 시트에 속해 비교에서 뺀 이름 정의가"),
        _ => None,
    };
    text.map_or_else(|| (None, message.to_owned()), |t| (side, t))
}

/// The reader's names for the kinds of thing its warnings count
/// (`reader.rs`), in Korean, each count kept as it came. A name this does not
/// know stays as it is. Longer names go first, so `tables` cannot match
/// inside `pivot tables`.
fn kinds_named(list: &str) -> String {
    [
        ("external links that name no workbook file", "파일 이름이 없는 외부 연결"),
        ("external links", "외부 연결"),
        ("embedded objects and form controls", "포함된 개체와 양식 컨트롤"),
        ("comment boxes and form controls", "메모 상자와 양식 컨트롤"),
        ("drawings (charts, pictures, shapes)", "그리기 개체(차트, 그림, 도형)"),
        ("workbook protection", "통합 문서 보호"),
        ("pivot tables", "피벗 테이블"),
        ("query tables", "쿼리 테이블"),
        ("chart sheets", "차트 시트"),
        ("VBA macros", "VBA 매크로"),
        ("defined names", "이름 정의"),
        ("shared strings", "공유 문자열"),
        ("cell styles", "셀 서식"),
        ("theme", "테마"),
        ("comment authors", "댓글 작성자"),
        ("threaded comments", "댓글"),
        ("comments", "메모"),
        ("hyperlink addresses", "하이퍼링크 주소"),
        ("tables", "표"),
        ("notes", "메모"),
        ("sparklines", "스파크라인"),
        ("slicers", "슬라이서"),
        ("timelines", "시간 표시 막대"),
        ("slicer caches", "슬라이서 캐시"),
        ("timeline caches", "시간 표시 막대 캐시"),
        ("pictures in cells and linked data types", "셀에 넣은 그림과 연결된 데이터 형식"),
        ("data connections", "데이터 연결"),
        ("data model", "데이터 모델"),
        ("scenarios", "시나리오"),
        ("Python code", "Python 코드"),
        ("protected ranges", "편집을 허용한 범위"),
        ("other extensions", "그 밖의 확장 기능"),
    ]
    .iter()
    .fold(list.to_owned(), |text, (en, ko)| text.replace(en, ko))
}

/// A sheet's name, both of them when it was renamed.
fn sheet_name(sheet: &SheetComparison) -> String {
    match (&sheet.base, &sheet.other) {
        (Some(b), Some(o)) if b != o => format!("{b} → {o}"),
        (Some(n), _) | (None, Some(n)) => n.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::collections::HashSet;

    use dif_core::textdiff::Part;
    use sha2::Digest as _;

    use super::{
        COL_WIDTH, Counts, FORMATS, FORMULAS, INPUTS, Lines, Listing, MAX_COL_WIDTH, RESULTS, SCRIPT, SCRIPT_HASH,
        STYLE, STYLE_HASH, SheetData, Slot, Space, alike, composed, heading_number, hidden_in, lost, notice,
        number_width, on_card, percent, reading_order, render_html, render_sheet, render_within, sheet_data,
        sheet_number, slots, start, text_pairs, unmarked, warning_list,
    };
    use crate::cellref::Range;
    use crate::diff::{Axis, Change, Filter, Kind, Location, Place, Property, Status};
    use crate::limits::Room;
    use crate::model::{Sheet, Warning, Workbook};
    use crate::numfmt::Formats;
    use crate::styles::{CellFormat, Styles};

    /// A change of `kind` with these properties and no place.
    fn change(kind: Kind, properties: Vec<Property>) -> Change {
        Change {
            id: String::new(),
            kind,
            status: Status::Changed,
            base: None,
            other: None,
            delta: None,
            computed: false,
            expected: None,
            properties,
        }
    }

    fn in_order<const N: usize>(changes: [Change; N]) -> [Cow<'static, Change>; N] {
        changes.map(Cow::Owned)
    }

    /// The report's data for these sheets' changes, without their workbooks.
    fn data_of<'a>(sheets: &[&'a [Cow<'a, Change>]]) -> Vec<SheetData<'a>> {
        let styles = Styles::default();
        let formats = Formats::new(&styles, false);
        let books: Vec<Option<[&Sheet; 2]>> = vec![None; sheets.len()];
        sheet_data(sheets, &books, &vec![None; sheets.len()], false, [&formats, &formats])
    }

    #[test]
    fn a_changed_property_is_marked_under_its_own_key() {
        let changes = in_order([
            change(Kind::Comment, vec![]),
            change(
                Kind::Comment,
                vec![
                    Property::new("author", "Kim", "Lee"),
                    Property::new("text", "Agreed to the ledger at year end", "Agreed to the ledger at period end"),
                ],
            ),
        ]);
        let data = data_of(&[&changes]);
        let marks = &data[0].marks;
        // The script looks a property's marks up as `change.property`.
        assert_eq!(marks.keys().collect::<Vec<_>>(), ["1.1"]);
        assert_eq!(
            marks["1.1"].0,
            [(Part::Same, 0, 24), (Part::Removed, 24, 28), (Part::Added, 24, 30), (Part::Same, 28, 32)]
        );
    }

    fn axis(pairs: &[(u32, u32)], moves: &[(u32, u32)], lone_base: &[u32], lone_other: &[u32]) -> Axis {
        Axis {
            pairs: pairs.to_vec(),
            moves: moves.to_vec(),
            lone_base: lone_base.to_vec(),
            lone_other: lone_other.to_vec(),
        }
    }

    #[test]
    fn moves_and_inserts_in_one_gap_keep_the_other_sides_order() {
        // The demo: pairs 1-1, 3-2, 4-3, 5-6, 6-7, 7-8; base 2 moved to other 5; other 4 inserted.
        let got = slots(&axis(&[(1, 1), (3, 2), (4, 3), (5, 6), (6, 7), (7, 8)], &[(2, 5)], &[], &[4]));
        let others: Vec<Option<u32>> = got.iter().map(|s| s.other).collect();
        assert_eq!(others, [Some(1), Some(2), Some(3), Some(4), Some(5), Some(6), Some(7), Some(8)]);
    }

    #[test]
    fn slots_interleave_one_sided_and_moved_rows() {
        // Base 1,2,3,5 paired with other 1,2,4,5; base 4 deleted, other 3 inserted; base 6 moved to other 0? none.
        let got = slots(&axis(&[(1, 1), (2, 2), (3, 4), (5, 5)], &[], &[4], &[3]));
        let s = |b: Option<u32>, o: Option<u32>, st| Slot { base: b, other: o, status: st };
        assert_eq!(
            got,
            [
                s(Some(1), Some(1), Status::Same),
                s(Some(2), Some(2), Status::Same),
                s(None, Some(3), Status::OnlyOther),
                s(Some(3), Some(4), Status::Same),
                s(Some(4), None, Status::OnlyBase),
                s(Some(5), Some(5), Status::Same),
            ]
        );
    }

    #[test]
    fn texts_are_marked_shortest_first_whichever_file_is_the_base() {
        let texts =
            [("a loan from a bank", "a loan from the bank"), ("b", "a"), ("a", "b"), ("note", "note 2"), ("aa", "b")];
        let of = |swapped: bool| {
            in_order(texts.map(|(base, other)| {
                let (base, other) = if swapped { (other, base) } else { (base, other) };
                change(Kind::Comment, vec![Property::new("text", base, other)])
            }))
        };
        let order =
            |changes: &[Cow<'_, Change>]| text_pairs(&[changes]).into_iter().map(|pair| pair.key).collect::<Vec<_>>();
        assert_eq!(order(&of(false)), ["1.0", "2.0", "4.0", "3.0", "0.0"]);
        assert_eq!(order(&of(true)), order(&of(false)));
    }

    #[test]
    fn a_row_finds_the_changes_that_name_it() {
        let named = |first, last| Change {
            other: Some(Location { place: Place::Rows { first, last }, ..Location::default() }),
            ..change(Kind::Row, vec![])
        };
        // A million rows inserted at once, some of them with a layout of their
        // own, and a run right after them.
        let changes = [named(5, 1_000_000), named(700_000, 700_009), named(1_000_001, 1_000_002)];
        let lines = Lines::new(&changes, Kind::Row, 1);
        for (row, on) in [
            (4, &[][..]),
            (5, &[0]),
            (699_999, &[0]),
            (700_000, &[0, 1]),
            (700_009, &[0, 1]),
            (700_010, &[0]),
            (1_000_000, &[0]),
            (1_000_001, &[2]),
            (1_000_003, &[]),
        ] {
            assert_eq!(lines.at(Some(row)), on, "row {row}");
        }
        assert!(lines.at(None).is_empty());
        // The other side has none of them, and columns are asked for apart.
        assert!(Lines::new(&changes, Kind::Row, 0).at(Some(5)).is_empty());
        assert!(Lines::new(&changes, Kind::Column, 1).at(Some(5)).is_empty());
    }

    #[test]
    fn a_change_without_room_keeps_the_start_of_its_texts() {
        let long = "가".repeat(200);
        let ends = |end: &str| format!("{long}{end}");
        let texts = [("author", "Kim".to_owned(), "Lee".to_owned()), ("text", ends("끝"), ends("End"))];
        let text = |s: &str| Some(s.to_owned());
        let changes: Vec<Change> = (0..3)
            .map(|_| Change {
                expected: Some(ends("!")),
                other: Some(Location { text: text(&ends("End")), ..Location::default() }),
                ..change(Kind::Comment, texts.iter().map(|(n, b, o)| Property::new(n, &**b, &**o)).collect())
            })
            .collect();
        // Room for one of them.
        let room = Room::new(3_000);
        let shown = on_card(&changes, &room);
        assert_eq!(*shown[0], changes[0]);
        for cut in &shown[1..] {
            let [author, text] = &cut.properties[..] else { panic!("{cut:?}") };
            assert_eq!((&*author.base, &*author.other), ("Kim", "Lee"));
            let start = format!("{}… (이하 생략, 모두 ", "가".repeat(100));
            assert_eq!(*text.base, format!("{start}201자)"));
            assert_eq!(*text.other, format!("{start}203자)"));
            // The same text is the same again, and one that differs is not.
            assert_eq!(cut.other.as_ref().unwrap().text.as_deref(), Some(&*text.other));
            let expected = cut.expected.as_deref().unwrap();
            assert_eq!(expected, format!("{start}201자) (생략한 뒤쪽이 서로 다름)"));
        }
    }

    #[test]
    fn a_report_without_room_draws_less() {
        let book = |v: &str| {
            let rows: Vec<[String; 2]> =
                (0..40).map(|r| [format!("item {r}"), format!("{r}{}", "x".repeat(60))]).collect();
            let mut rows: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
            rows[20][1] = v;
            let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
            crate::read_bytes(xldif_fixtures::grid_book(&[("S", &rows)])).unwrap()
        };
        let (base, other) = (book("a"), book("b"));
        let c = crate::diff::compare("a", &base, "b", &other, crate::diff::CompareOptions::default());
        let styles = Styles::default();
        let formats = Formats::new(&styles, false);
        let draw = |space: &mut Space| {
            let mut out = String::new();
            let sheets = [Some(&base.sheets[0]), Some(&other.sheets[0])];
            render_sheet(&mut out, &c.sheets[0], sheets, [&formats, &formats], ["a", "b"], None, space);
            out
        };
        let rows = |html: &str| html.matches("<tr class=\"r").count();
        let whole = draw(&mut Space::new());
        assert!(rows(&whole) == 2 * 40 && !whole.contains("이하 생략") && !whole.contains("보고서가"));
        // 40 rows of two columns don't fit, the changed row and its context do.
        let mut space = Space { cells: 79, ..Space::new() };
        let trimmed = draw(&mut space);
        assert!(rows(&trimmed) == 2 * 5 && trimmed.contains("보고서가 커서 바뀐 행과 그 앞뒤 행만"), "{trimmed}");
        assert_eq!(space.cells, 79 - 5 * 2);
        let none = draw(&mut Space { cells: 9, ..Space::new() });
        assert!(rows(&none) == 0 && none.contains("보고서가 너무 커서 표를 그리지 않았습니다(5행 × 2열)"), "{none}");
        // The first long text fits, in both grids, and the short ones always do.
        let cut = draw(&mut Space { texts: Room::new(140), ..Space::new() });
        assert_eq!(cut.matches(&"x".repeat(60)).count(), 2);
        assert_eq!(cut.matches("xxx… (이하 생략, 모두 ").count(), 2 * 38);
        assert!(cut.contains(">a</td>") && cut.contains(">item 39</td>"));
    }

    #[test]
    fn a_place_is_whole_in_both_grids_or_in_neither() {
        let long = |end: &str| format!("{}{end}", "가".repeat(100));
        let both = |room, texts: [&str; 2]| {
            let space = Space { texts: Room::new(room), ..Space::new() };
            space.texts(texts.map(str::to_owned)).map(Cow::into_owned)
        };
        let start = format!("{}… (이하 생략, 모두 101자)", "가".repeat(30));
        // Room for one of them.
        assert_eq!(both(400, [&long("끝"), &long("끝")]), [&*start, &*start]);
        assert_eq!(both(606, [&long("끝"), &long("끝")]), [long("끝"), long("끝")]);
        // Two that differ after what is left of them say so.
        let other = format!("{start} (생략한 뒤쪽이 서로 다름)");
        assert_eq!(both(400, [&long("앞"), &long("뒤")]), [&*start, &*other]);
        assert_eq!(both(400, ["", &long("끝")]), [String::new(), long("끝")]);
    }

    #[test]
    fn only_what_excel_broke_is_said_to_be_so() {
        let formula = |text: &str| Some(Location { formula: Some(text.to_owned()), ..Location::default() });
        let of = |base: &str, other: &str, expected: &str, properties: Vec<Property>| Change {
            base: formula(base),
            other: formula(other),
            expected: Some(expected.to_owned()),
            ..change(Kind::Formula, properties)
        };
        let array = || vec![Property::new("arrayRange", "F2:F3", "F2:F4")];
        let rule = |text: &str| format!("type=cellIs; operator=equal; formula={text}");
        let changes = [
            // A cell it read was deleted.
            of("B2+B4", "B2+#REF!", "B2+#REF!", vec![]),
            // A person has changed it since.
            of("B2+B4", "B3+#REF!", "B2+#REF!", vec![]),
            // Its rows moved, and a person made the array longer.
            of("C3:C6*2", "C2:C5*2", "C2:C5*2", array()),
            // Both.
            of("C3*#REF!*2", "#REF!*#REF!*2", "#REF!*#REF!*2", array()),
            // Of a rule's two changes, Excel made the second.
            Change {
                expected: Some(rule("#REF!")),
                ..change(
                    Kind::ConditionalFormat,
                    vec![Property::new("ranges", "B2:B3", "B2:B4"), Property::new("rule", rule("B9"), rule("#REF!"))],
                )
            },
            Change {
                expected: Some(rule("B8")),
                ..change(Kind::ConditionalFormat, vec![Property::new("rule", rule("B9"), rule("B8"))])
            },
        ];
        assert_eq!(lost(&changes), ["0", "3", "4.1"]);
        // Only the second doesn't say what it should.
        let card = on_card(&changes, &Room::new(0));
        let expected: Vec<_> = card.iter().map(|change| change.expected.as_deref()).collect();
        assert_eq!(expected, [None, Some("B2+#REF!"), None, None, None, None]);
        assert_eq!(&*card[4].properties[1].other, "셀 값 = #REF!");
    }

    #[test]
    fn the_objects_of_a_report_share_the_marks() {
        let wide = |rows: u32| Change {
            other: Some(Location {
                place: Place::Ranges(vec![Range { first_row: 1, first_col: 1, last_row: rows, last_col: 10 }]),
                ..Location::default()
            }),
            ..change(Kind::Validation, vec![])
        };
        let changes = [wide(1_000), wide(3), wide(900)];
        let mut room = 9_100;
        assert_eq!(unmarked(&changes, &mut room), HashSet::from([0]));
        assert_eq!(room, 9_100 - 9_030);
        // The next sheet's.
        assert_eq!(unmarked(&changes, &mut room), HashSet::from([0, 2]));
        assert_eq!(room, 40);
    }

    /// Two versions of a workbook with a long formula in each of ten rows, a
    /// typed amount, and three names, all of which change.
    fn long_formulas() -> [Workbook; 2] {
        [2, 3].map(|factor| {
            let mut book = xldif_fixtures::Workbook::new();
            let sheet = book.add_worksheet();
            for row in 0..10 {
                let formula = format!("=SUM({}A{}*{factor})", "$A$1,".repeat(100), row + 1);
                sheet.write_formula(row, 1, xldif_fixtures::formula(&formula, "1")).unwrap();
            }
            sheet.write_number(0, 0, factor).unwrap();
            for name in ["가", "나", "다"] {
                book.define_name(name, &format!("=Sheet1!$A${factor}")).unwrap();
            }
            crate::read_bytes(book.save_to_buffer().unwrap()).unwrap()
        })
    }

    /// The data that a report's script reads.
    fn data_in(html: &str) -> serde_json::Value {
        let (_, data) = html.split_once("<script type=\"application/json\" id=\"data\">").unwrap();
        serde_json::from_str(data.split_once("</script>").unwrap().0).unwrap()
    }

    #[test]
    fn a_report_whose_grids_lack_a_formula_has_no_marks_for_its_group() {
        let [base, other] = long_formulas();
        let c = crate::diff::compare("a", &base, "b", &other, crate::diff::CompareOptions::default());
        let listing = c.list(&Filter::default());
        let marks = |texts| {
            let space = Space { texts: Room::new(texts), ..Space::new() };
            let data = data_in(&render_within(space, &listing, [&base, &other], &[], false));
            let cells = data["sheets"][0]["cells"].as_object().unwrap();
            cells.values().next().unwrap()["marks"].clone()
        };
        // The tenth row's number has a digit more.
        assert!(marks(1 << 20)[0][0] == 9 && marks(1 << 20)[0][1].is_array());
        assert_eq!(marks(0), serde_json::json!([[1, null]]));
    }

    #[test]
    fn a_report_says_which_of_the_workbooks_own_changes_it_lacks() {
        let [base, other] = long_formulas();
        let compare = || crate::diff::compare("a", &base, "b", &other, crate::diff::CompareOptions::default());
        let report =
            |limit| render_html(&compare().list(&Filter { limit, ..Filter::default() }), &base, &other, &[], false);
        let html = report(Some(3));
        let count = |n: u32| format!("통합 문서</span><span class=\"n\"><span class=\"k\">{n}</span>");
        assert!(html.contains(&count(3)), "{html}");
        assert!(html.contains("통합 문서 전체의 변경 3건 가운데 1건만 담았습니다. 목록에 없는 변경: 이름 정의 2건."));
        let data = data_in(&html);
        assert_eq!(data["workbook"]["changes"].as_array().unwrap().len(), 1);
        assert_eq!(data["workbook"]["left"], serde_json::json!({"0": 2}));
        let html = report(None);
        assert!(html.contains(&count(3)) && !html.contains("건만 담았습니다"));
    }

    #[test]
    fn a_filter_hides_a_sheet_whatever_the_report_lacks_of_it() {
        let [base, other] = [2, 3].map(|n| {
            let mut book = xldif_fixtures::Workbook::new();
            book.add_worksheet().write_number(0, 0, n).unwrap();
            let sheet = book.add_worksheet();
            for row in 0..4 {
                let formula = format!("=Sheet1!$A$1*{}", row + 5);
                let result = (n * (row + 5)).to_string();
                sheet.write_formula(row, 0, xldif_fixtures::formula(&formula, &result)).unwrap();
            }
            crate::read_bytes(book.save_to_buffer().unwrap()).unwrap()
        });
        let c = crate::diff::compare("a", &base, "b", &other, crate::diff::CompareOptions::default());
        let mut listing = c.clone().list(&Filter { limit: Some(2), ..Filter::default() });
        let hidden = |listing: &Listing, view| hidden_in(listing, &listing.sheets[1], view);
        assert_eq!(listing.over_limit[&listing.sheets[1].id], Counts::from([("valueComputed", 3)]));
        assert!(hidden(&listing, INPUTS | FORMULAS | FORMATS) && !hidden(&listing, RESULTS));
        // One of those that it lacks would show.
        listing.over_limit.get_mut(&listing.sheets[1].id).unwrap().insert("formula", 1);
        listing.omitted.get_mut("Sheet2").unwrap().insert("formula", 1);
        assert!(hidden(&listing, INPUTS) && !hidden(&listing, FORMULAS));
        // What a filter of the listing left out is behind no switch.
        let listing = c.list(&Filter { without_computed: true, all: true, ..Filter::default() });
        assert!(!hidden(&listing, INPUTS));
    }

    #[test]
    fn a_formula_that_is_cut_has_no_marks() {
        let long = format!("SUM({})", "A1,".repeat(100));
        let mut space = Space { texts: Room::new(long.len()), ..Space::new() };
        assert!(space.formulas(["A1", &long]) == ["A1", &long] && !space.cut);
        assert!(space.formulas(["A1*2", ""]) == ["A1*2", ""] && !space.cut);
        assert_eq!(space.formulas(["A1", &long]), ["A1".into(), start(&long, 100)]);
        assert!(space.cut);

        // Formulas filled over two rows, where the second row number gains a
        // digit and so has marks of its own.
        let book = |factor: u32| {
            let mut book = xldif_fixtures::Workbook::new();
            let sheet = book.add_worksheet();
            for row in 0..12 {
                let formula = xldif_fixtures::formula(&format!("=SUM(A{0}:B{0})+ROUND(A{0}/{factor},0)", row + 1), "1");
                sheet.write_string(row, 0, format!("item {row}")).unwrap();
                sheet.write_formula(row, 2, formula).unwrap();
            }
            crate::read_bytes(book.save_to_buffer().unwrap()).unwrap()
        };
        let (base, other) = (book(3), book(4));
        let c = crate::diff::compare("a", &base, "b", &other, crate::diff::CompareOptions::default());
        let changes: Vec<_> = c.sheets[0].changes.iter().map(Cow::Borrowed).collect();
        let styles = Styles::default();
        let formats = Formats::new(&styles, false);
        let marks = |cut| {
            let books = [Some([&base.sheets[0], &other.sheets[0]])];
            let data = sheet_data(&[&changes], &books, &[None], cut, [&formats, &formats]);
            assert!(changes.len() == 1 && data[0].marks.contains_key("0"));
            data[0].cells[&0].marks.clone()
        };
        assert!(marks(false).iter().all(|(_, marks)| marks.is_some()));
        assert_eq!(marks(true), [(1, None)]);
    }

    #[test]
    fn a_column_is_as_wide_as_its_longest_number_needs() {
        assert!(number_width("123,456,789") <= COL_WIDTH, "nine digits fit today's width");
        assert!(number_width("1,204,500,000") > COL_WIDTH);
        assert!(number_width("-1,204,500,000,000") <= MAX_COL_WIDTH);
        assert_eq!(number_width(&"9".repeat(40)), MAX_COL_WIDTH);
        // A won sign or a Korean unit is wider than a digit.
        assert!(number_width("₩1,204,500") > number_width("$1,204,500"));
    }

    #[test]
    fn texts_that_read_alike_say_what_differs() {
        let nfd = "\u{1112}\u{1161}\u{11ab}\u{1100}\u{116e}\u{11a8}";
        for (base, other, why) in [
            ("합계", "합계 ", Some("끝의 공백")),
            ("합계", "합계\n", Some("끝의 공백")),
            (" 합계", "합계", Some("앞의 공백")),
            ("가\r\n나", "가\n나", Some("줄 바꿈의 저장 방식")),
            ("매출 원가", "매출\u{a0}원가", Some("공백의 종류")),
            ("한국", nfd, Some("한글의 저장 방식")),
            ("합계", "합\u{200b}계", Some("보이지 않는 문자")),
            // An isolate, a filler, and a variation selector.
            ("합계", "\u{2067}합\u{3164}계\u{fe0e}", Some("보이지 않는 문자")),
            ("매출 원가", "매출  원가", Some("공백의 수")),
            // Two of these at once.
            ("매출 원가", "매출\u{a0}원가 ", Some("공백이나 보이지 않는 문자")),
            // What a reader can see says itself.
            ("매출 원가", "매출원가", None),
            ("가\n나", "가 나", None),
            ("합계", "합계", None),
            ("합계", "총계", None),
            ("", "합계", None),
        ] {
            for said in [alike(base, other), alike(other, base)] {
                assert_eq!(said.is_some(), why.is_some(), "{base:?} {other:?}: {said:?}");
                assert!(why.is_none_or(|why| said.unwrap().contains(why)), "{base:?} {other:?}: {said:?}");
            }
        }
    }

    #[test]
    fn hangul_is_put_together_as_unicode_composes_it() {
        // Open and closed syllables, one whose final consonant follows it, and
        // letters that make no syllable.
        for (apart, whole) in [
            ("\u{1100}\u{1161}", "가"),
            ("\u{1112}\u{1175}\u{11c2}", "힣"),
            ("가\u{11a8}", "각"),
            ("각\u{11a8}", "각\u{11a8}"),
            ("\u{1161}\u{1100}", "\u{1161}\u{1100}"),
            ("ㄱㅏ", "ㄱㅏ"),
            ("a\u{1161}", "a\u{1161}"),
        ] {
            assert_eq!(composed(apart), whole, "{apart:?}");
        }
    }

    /// Standard base64, as a policy writes a hash.
    fn base64(bytes: &[u8]) -> String {
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0, |n, b| n << 8 | usize::from(*b)) << (8 * (3 - chunk.len()));
            for k in 0..4 {
                out.push(if k <= chunk.len() { ABC[n >> (18 - 6 * k) & 63].into() } else { '=' });
            }
        }
        out
    }

    #[test]
    fn the_policy_names_the_style_and_script_by_their_hashes() {
        assert_eq!([base64(b"fo"), base64(b"foo"), base64(b"foob")], ["Zm8=", "Zm9v", "Zm9vYg=="]);
        let hash = |text: &str| base64(&sha2::Sha256::digest(text.as_bytes()));
        assert_eq!((STYLE_HASH, SCRIPT_HASH), (hash(STYLE).as_str(), hash(SCRIPT).as_str()), "the constants are stale");
    }

    #[test]
    fn a_percentage_keeps_two_significant_digits_below_a_tenth() {
        assert_eq!(percent(5.297), "+5.3%");
        assert_eq!(percent(-0.04), "-0.040%");
        assert_eq!(percent(0.000_4), "+0.00040%");
        assert_eq!(percent(0.099_9), "+0.100%");
        assert_eq!(percent(12_345.67), "+12,345.7%");
        assert_eq!(percent(-100.0), "-100.0%");
    }

    #[test]
    fn sheets_read_in_the_later_workbooks_order() {
        // Earlier: A B C D; later: A N C B. B moved after C, D was removed,
        // N was added; the comparison lists A B C D N.
        let places = [(Some(0), Some(0)), (Some(1), Some(3)), (Some(2), Some(2)), (Some(3), None), (None, Some(1))];
        // D followed C, the sheet before it that is furthest along.
        assert_eq!(reading_order(&places), [0, 4, 2, 3, 1]);
        // A sheet removed from the front comes first.
        assert_eq!(reading_order(&[(Some(0), None), (Some(1), Some(0))]), [0, 1]);
        let numbers: Vec<String> = places.iter().map(|&p| sheet_number(p)).collect();
        assert_eq!(numbers, ["1", "4", "3", "이전 4", "2"]);
        assert_eq!(heading_number(places[1]), "2 → 4");
        assert_eq!(heading_number(places[2]), "3");
    }

    #[test]
    fn every_property_has_a_korean_name() {
        let of_objects = [
            "ranges",
            "rule",
            "priority",
            "text",
            "author",
            "refersTo",
            "target",
            "visibility",
            "height",
            "width",
            "hidden",
            "resolved",
            "arrayRange",
            "text.runs",
            "protection",
            "name",
            "range",
            "headerRow",
            "columns",
            "totalsRow",
        ];
        let of_formats = CellFormat::default().properties();
        for name in of_objects.into_iter().chain(of_formats.iter().map(|(name, _)| *name)) {
            assert!(super::words::NAMES.iter().any(|(named, _)| *named == name), "no name for {name}");
        }
    }

    #[test]
    fn warnings_read_in_korean_and_keep_the_original() {
        assert_eq!(
            notice(
                "not_compared",
                "other: this workbook has parts xldif does not read: tables (2), workbook protection (1)"
            ),
            (Some(1), "읽지 않는 내용이 있어, 그 변경은 보고하지 않습니다: 표 (2), 통합 문서 보호 (1).".to_owned())
        );
        for (message, text) in [
            (r#"sheet "Data": part of the sheet was too large"#, r#""Data" 시트: 너무 커서"#),
            ("too many sheets have no counterpart", "이름이 같은 상대가 없는 시트가 너무 많아"),
        ] {
            let (side, said) = notice("alignment_fallback", message);
            assert!(side.is_none() && said.starts_with(text), "{said}");
        }
        for (code, message, text) in [
            (
                "duplicate_entry",
                "base: of entries that repeat where there can be one, only the first is read: defined names (2), notes (1)",
                "하나만 있어야 할 항목이 겹쳐 있어, 첫 번째만 읽었습니다: 이름 정의 (2), 메모 (1).",
            ),
            (
                "not_compared",
                "base: this workbook has parts xldif does not read: other extensions (1), protected ranges (1), slicers (2), sparklines (3), timelines (1)",
                "읽지 않는 내용이 있어, 그 변경은 보고하지 않습니다: 그 밖의 확장 기능 (1), 편집을 허용한 범위 (1), 슬라이서 (2), 스파크라인 (3), 시간 표시 막대 (1).",
            ),
            (
                "not_compared",
                "base: this workbook has parts xldif does not read: Python code (1), data connections (1), data model (1), pictures in cells and linked data types (4), pivot tables (1), query tables (2), scenarios (1), slicer caches (2), tables (3), timeline caches (1)",
                "읽지 않는 내용이 있어, 그 변경은 보고하지 않습니다: Python 코드 (1), 데이터 연결 (1), 데이터 모델 (1), 셀에 넣은 그림과 연결된 데이터 형식 (4), 피벗 테이블 (1), 쿼리 테이블 (2), 시나리오 (1), 슬라이서 캐시 (2), 표 (3), 시간 표시 막대 캐시 (1).",
            ),
            (
                "part_missing",
                "base: the workbook refers to parts that its file does not hold, so what they held reads as absent: cell styles (1), comment authors (1), comments (3), external links (1), hyperlink addresses (4), shared strings (1), theme (1), threaded comments (2)",
                "파일에 빠진 부분이 있어, 그 내용이 없는 것으로 보았습니다: 셀 서식 (1), 댓글 작성자 (1), 메모 (3), 외부 연결 (1), 하이퍼링크 주소 (4), 공유 문자열 (1), 테마 (1), 댓글 (2).",
            ),
            (
                "iterative_calculation",
                "base: the workbook is set to iterative calculation, so Excel does not report circular references",
                "반복 계산으로 설정되어 있어, 순환 참조가 있어도 Excel이 알리지 않고 계산합니다.",
            ),
            (
                "precision_as_displayed",
                "base: the workbook is set to precision as displayed, so stored values are rounded",
                "표시된 정밀도로 계산하도록 설정되어 있어, 저장된 값이 표시 형식에 보이는 자릿수로 반올림되어 있습니다.",
            ),
            (
                "formula_missing",
                r#"base: cells share a formula with a cell that is not there, so their formula is unknown: B2 on sheet "S" and 2 more"#,
                r#"공유 수식의 첫 셀이 없어 수식을 읽지 못한 셀이 3개 있습니다(첫 번째: "S" 시트의 B2)."#,
            ),
            (
                "unreadable_value",
                r#"base: cell values could not be read as their type: B2 on sheet "Q1: net" and 3 more"#,
                r#"형식대로 읽지 못한 셀 값이 4개 있습니다(첫 번째: "Q1: net" 시트의 B2)."#,
            ),
            (
                "sheet_part_missing",
                r#"base: sheets without a readable part are read as empty: "Data on sheet 2""#,
                r#"내용을 읽을 수 없어 빈 시트로 본 시트가 1개 있습니다("Data on sheet 2")."#,
            ),
            (
                "defined_name_scope_invalid",
                r#"base: defined names of a sheet that does not exist are left out: "Rate" and 1 more"#,
                r#"없는 시트에 속해 비교에서 뺀 이름 정의가 2개 있습니다(첫 번째: "Rate")."#,
            ),
        ] {
            assert_eq!(notice(code, message), (Some(0), text.to_owned()));
        }
        // One it does not know is shown as it came, for the pair.
        assert_eq!(notice("something_new", "base: odd"), (None, "base: odd".to_owned()));

        let warn = |code, message: &str| Warning { code, message: message.to_owned() };
        let mut out = String::new();
        warning_list(
            &mut out,
            None,
            &[
                warn("full_calc_on_load", "base: the workbook asks Excel to recalculate every formula when it opens"),
                warn("full_calc_on_load", "other: the workbook asks Excel to recalculate every formula when it opens"),
                warn("manual_calculation", "other: the workbook is set to calculate manually"),
            ],
        );
        // Both workbooks' same warning is said once, with both originals.
        assert_eq!(out.matches("<p class=\"warn\"").count(), 2, "{out}");
        assert!(
            out.contains("title=\"base: the workbook asks Excel to recalculate every formula when it opens\nother: ")
        );
        assert!(out.contains(">두 파일 모두: 열 때 다시 계산하도록"), "{out}");
        assert!(out.contains(">이후 파일: "), "{out}");
    }
}
