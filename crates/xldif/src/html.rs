//! The side-by-side HTML report: one self-contained file, no external
//! resources. Each sheet pair is shown as two grids whose rows and columns
//! are aligned the way the comparison paired them, with inserted, deleted,
//! and moved rows and columns marked, changed cells colored by kind, and a
//! details panel for the selected change.
//!
//! The report is built from a comparison [`Listing`] and the two workbooks;
//! it adds no comparison logic of its own.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use crate::cellref::{cell_name, col_name};
use crate::diff::{Axis, Change, Kind, Listing, Location, SheetComparison, Status};
use crate::model::{Cell, Sheet, Value, Workbook};
use crate::numfmt::Formats;
use crate::textdiff::{Marker, Marks};
use crate::views::JsonValue;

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
/// Every column's width in pixels: wide enough for a formatted amount.
/// Columns as wide as their longest text left few of them on screen.
const COL_WIDTH: usize = 92;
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

/// Every cell a change touches on one side, up to a bound; a larger object
/// marks no cells and is listed in the details panel instead.
fn touched(loc: Option<&crate::diff::Location>) -> Vec<(u32, u32)> {
    const MAX_MARKED: usize = 10_000;
    let ranges = loc.map(crate::diff::Location::ranges).unwrap_or_default();
    let area: usize =
        ranges.iter().map(|r| (r.last_row - r.first_row + 1) as usize * (r.last_col - r.first_col + 1) as usize).sum();
    if area > MAX_MARKED {
        return Vec::new();
    }
    ranges
        .iter()
        .flat_map(|r| (r.first_row..=r.last_row).flat_map(move |row| (r.first_col..=r.last_col).map(move |c| (row, c))))
        .collect()
}

/// The row (or column) numbers a row or column change covers on one side.
fn lines(loc: Option<&crate::diff::Location>) -> Vec<u32> {
    loc.and_then(crate::diff::Location::lines).map(|(a, b)| (a..=b).take(20_000).collect()).unwrap_or_default()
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
/// on. Empty when one of its changes always shows.
fn hidden_class(filters: &[u8], ids: &[usize]) -> String {
    if ids.iter().any(|&i| filters[i] == 0) {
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

fn join_ids(ids: &[usize]) -> String {
    ids.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")
}

/// One sheet pair's two grids and its per-cell change index, inside the
/// `<template>` its section holds. `formats` are the base and other
/// workbooks' number formats: cells show their text as Excel would.
/// `files` are the two file names, which label the panes.
fn render_sheet(
    out: &mut String,
    s: &SheetComparison,
    base: Option<&Sheet>,
    other: Option<&Sheet>,
    formats: [&Formats; 2],
    files: [&str; 2],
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
    let mut on_row: [HashMap<u32, Vec<usize>>; 2] = [HashMap::new(), HashMap::new()];
    let mut on_col: [HashMap<u32, Vec<usize>>; 2] = [HashMap::new(), HashMap::new()];
    // Which change ids touch a cell in each row, by side: a row's review
    // mark takes its colour from them.
    let mut in_row: [HashMap<u32, Vec<usize>>; 2] = [HashMap::new(), HashMap::new()];
    for (i, c) in s.changes.iter().enumerate() {
        for (side, loc) in [(0, c.base.as_ref()), (1, c.other.as_ref())] {
            match c.kind {
                Kind::Row => {
                    for n in lines(loc) {
                        on_row[side].entry(n).or_default().push(i);
                    }
                }
                Kind::Column => {
                    for n in lines(loc) {
                        on_col[side].entry(n).or_default().push(i);
                    }
                }
                _ => {
                    for p in touched(loc) {
                        on_cell[side].entry(p).or_default().push(i);
                        in_row[side].entry(p.0).or_default().push(i);
                    }
                }
            }
        }
    }
    // Which rows have a change in each view: "changes only" keeps the rows
    // near a change the view shows.
    let filters: Vec<u8> = s.changes.iter().map(filter_of).collect();
    let rows_changed = |view: u8| -> Vec<bool> {
        let counts = |ids: &Vec<usize>| ids.iter().any(|&i| shows(filters[i], view));
        let marked_rows: [std::collections::HashSet<u32>; 2] =
            [0, 1].map(|side| on_cell[side].iter().filter(|(_, ids)| counts(ids)).map(|(k, _)| k.0).collect());
        let on_row: [std::collections::HashSet<u32>; 2] =
            [0, 1].map(|side| on_row[side].iter().filter(|(_, ids)| counts(ids)).map(|(k, _)| *k).collect());
        // Content in an inserted, deleted, or moved column is a change for
        // every row that has some.
        let changed_cols: [std::collections::HashSet<u32>; 2] = [0, 1].map(|side| {
            cols.iter()
                .filter(|c| c.status != Status::Same)
                .filter_map(|c| if side == 0 { c.base } else { c.other })
                .chain(on_col[side].iter().filter(|(_, ids)| counts(ids)).map(|(k, _)| *k))
                .collect()
        });
        let touches_changed_col = |sheet: &Sheet, side: usize, r: Option<u32>| {
            r.and_then(|r| cell_row(sheet, r))
                .is_some_and(|cells| cells.iter().any(|c| c.has_content() && changed_cols[side].contains(&c.col)))
        };
        rows.iter()
            .map(|r| {
                r.status != Status::Same
                    || r.base.is_some_and(|b| on_row[0].contains(&b) || marked_rows[0].contains(&b))
                    || r.other.is_some_and(|o| on_row[1].contains(&o) || marked_rows[1].contains(&o))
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
    if !near.iter().any(|n| *n) {
        let what = if s.changes.is_empty() {
            "이 시트는 바뀐 곳이 없습니다."
        } else {
            "이 시트의 변경은 셀 밖에 있어 아래 목록에 모았습니다."
        };
        let _ = write!(out, "<p class=\"lone\" data-nogrid=\"1\">{what}</p></template>");
        return;
    }
    let trimmed = rows.len() * cols.len().max(1) > FULL_GRID_CELLS;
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
    if drawn * cols.len().max(1) > MAX_GRID_CELLS {
        let _ = write!(
            out,
            "<p class=\"warn\" data-nogrid=\"1\">바뀐 범위가 너무 넓어 표를 그리지 않았습니다({}행 × {}열). 변경은 모두 아래 목록에 있습니다.</p></template>",
            drawn,
            cols.len()
        );
        return;
    }
    if trimmed {
        out.push_str("<p class=\"warn\">큰 시트라 바뀐 행과 그 앞뒤 행만 그렸습니다.</p>");
    }
    // A sheet whose changes all sit behind filters says which to turn on,
    // in a view that turns none of them on.
    if let Some(behind @ 1..) = filters.iter().try_fold(0, |all, &f| (f != 0).then_some(all | f)) {
        let names: Vec<&str> = FILTERS.into_iter().filter(|b| behind & b != 0).map(filter_name).collect();
        // Every filter's name ends in a consonant, so it takes 을.
        let _ = write!(
            out,
            "<p class=\"lone{}\">이 시트의 변경은 모두 {} 변경입니다. 위의 {}을 켜면 보입니다.</p>",
            bit_classes("g", behind),
            names.join(", "),
            names.join(" 또는 ")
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
    let total = ROW_NUMBER_WIDTH + COL_WIDTH * cols.len();
    out.push_str("<div class=\"panes\">");
    for (side, sheet) in [(0usize, base), (1usize, other)] {
        let _ = write!(
            out,
            "<div class=\"col\"><div class=\"pane-label\"><span class=\"file\">{}</span><span class=\"no\">{}</span></div><div class=\"pane {}\"><table class=\"grid\" style=\"width:{total}px\"><colgroup><col style=\"width:{ROW_NUMBER_WIDTH}px\">",
            esc(files[side]),
            esc(&sheet.name),
            if side == 0 { "b" } else { "o" }
        );
        if !cols.is_empty() {
            let _ = write!(out, "<col span=\"{}\" style=\"width:{COL_WIDTH}px\">", cols.len());
        }
        out.push_str("</colgroup><thead><tr><th class=\"rn\"></th>");
        for c in &cols {
            let n = if side == 0 { c.base } else { c.other };
            let ids = n.and_then(|n| on_col[side].get(&n));
            let hidden = ids.map(|ids| hidden_class(&filters, ids)).unwrap_or_default();
            let _ = write!(out, "<th class=\"ch{}{hidden}\"", col_class(c));
            if let Some(ids) = ids {
                let _ = write!(out, " data-c=\"{}\"", join_ids(ids));
            }
            let _ = write!(out, ">{}</th>", n.map(col_name).unwrap_or_default());
        }
        out.push_str("</tr></thead><tbody>");
        for (i, r) in rows.iter().enumerate() {
            let status = match r.status {
                Status::OnlyBase => " rb",
                Status::OnlyOther => " ro",
                Status::Moved => " rm",
                _ => "",
            };
            if let Some(&hidden) = folds.get(&i) {
                // One row stands for the hidden ones on both sides, so the
                // grids stay aligned; it carries their changes.
                let number = |slot: &Slot| if side == 0 { slot.base } else { slot.other };
                let span = cols.len().max(1);
                let _ = write!(out, "<tr class=\"r{status} chg x fold\" data-i=\"{i}\"");
                if let (Some(first), Some(last)) = (number(r), number(&rows[i + hidden - 1])) {
                    // The hidden rows' own numbers: a moved row's number can
                    // lie between them.
                    let mut ids: Vec<usize> = rows[i..i + hidden]
                        .iter()
                        .filter_map(|slot| on_row[side].get(&number(slot)?))
                        .flatten()
                        .copied()
                        .collect();
                    ids.sort_unstable();
                    ids.dedup();
                    if !ids.is_empty() {
                        let _ = write!(out, " data-c=\"{}\"", join_ids(&ids));
                    }
                    let _ = write!(
                        out,
                        "><th class=\"rn\">⋮</th><td colspan=\"{span}\">{first}–{last}행 사이 {hidden}개 행은 그리지 않았습니다</td></tr>"
                    );
                } else {
                    let _ = write!(out, "><th class=\"rn\"></th><td class=\"void\" colspan=\"{span}\"></td></tr>");
                }
            }
            if !draw[i] {
                continue;
            }
            let n = if side == 0 { r.base } else { r.other };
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
            let _ = write!(out, "<tr class=\"r{status}{flags}\" data-i=\"{i}\"");
            let row_ids = n.and_then(|n| on_row[side].get(&n));
            if let Some(ids) = row_ids {
                let _ = write!(out, " data-c=\"{}\"", join_ids(ids));
            }
            let _ = write!(
                out,
                "><th class=\"rn{}{}\">{}</th>",
                row_ids.map(|ids| hidden_class(&filters, ids)).unwrap_or_default(),
                if n.is_some() {
                    row_mark(&filters, r.status, [row_ids, n.and_then(|n| in_row[side].get(&n))])
                } else {
                    String::new()
                },
                n.map(|n| n.to_string()).unwrap_or_default()
            );
            for c in &cols {
                let col = if side == 0 { c.base } else { c.other };
                let (Some(row), Some(col)) = (n, col) else {
                    out.push_str("<td class=\"void\"></td>");
                    continue;
                };
                let cell = cell_value(sheet, row, col);
                let text = cell.map(|c| formats[side].shown(c.style, &c.value)).unwrap_or_default();
                let ids = on_cell[side].get(&(row, col));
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
                if cell.is_some_and(|c| matches!(c.value, Value::Number(_))) {
                    class.push_str(" num");
                }
                let _ = write!(out, "<td class=\"{}\"", class.trim());
                if let Some(ids) = ids {
                    let _ = write!(out, " data-c=\"{}\" data-a=\"{}\"", join_ids(ids), cell_name(row, col));
                }
                // A changed cell's formula is for the tooltip, not the
                // browser's own, which would cover it.
                let title = cell
                    .and_then(|c| c.formula.as_ref())
                    .map(|f| format!(" {}=\"={}\"", if ids.is_some() { "data-f" } else { "title" }, esc(&f.text)))
                    .unwrap_or_default();
                let _ = write!(out, "{title}>{}</td>", esc(&text));
            }
            out.push_str("</tr>");
        }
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
fn row_mark(filters: &[u8], status: Status, ids: [Option<&Vec<usize>>; 2]) -> String {
    match status {
        Status::OnlyBase => return " tk tb".into(),
        Status::OnlyOther => return " tk to".into(),
        Status::Moved => return " tk tm".into(),
        _ => {}
    }
    let ids: Vec<usize> = ids.into_iter().flatten().flatten().copied().collect();
    let mut classes = String::new();
    for (filter, class) in [(INPUTS, " tv"), (RESULTS, " tc"), (FORMULAS, " tx"), (0, " tj"), (FORMATS, " tf")] {
        if ids.iter().any(|&i| filters[i] == filter) {
            classes.push_str(class);
        }
    }
    if classes.is_empty() { classes } else { format!(" tk{classes}") }
}

fn cell_row(sheet: &Sheet, row: u32) -> Option<&[Cell]> {
    sheet.rows.binary_search_by_key(&row, |r| r.index).ok().map(|i| &sheet.rows[i].cells[..])
}

/// The report's embedded data: every change, by sheet, for the details panel.
#[derive(serde::Serialize)]
struct Data<'a> {
    sheets: Vec<SheetData<'a>>,
    objects: &'a [Change],
}

#[derive(serde::Serialize)]
struct SheetData<'a> {
    changes: &'a [Change],
    /// A change's two texts read as one, where they share enough for
    /// that to help: keyed by the change's index for its value or
    /// formula, and by `index.property` for one of its properties.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    marks: BTreeMap<String, Marks>,
    /// The indices of the changes that are formatting, which the formats
    /// toggle hides.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fmt: Vec<usize>,
    /// The differences of value changes between plain numbers, keyed by
    /// the change's index.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    dif: BTreeMap<usize, Dif>,
}

/// One side of a value or formula change as the details panel shows it,
/// when that is text: the formula, else a text value. The script's `val`
/// chooses the same way, and the marks index what it returns.
fn shown(loc: Option<&Location>) -> Option<String> {
    let loc = loc?;
    match (&loc.formula, &loc.value) {
        (Some(formula), _) => Some(format!("={formula}")),
        (None, Some(JsonValue::Text(text))) => Some(text.clone()),
        (None, _) => None,
    }
}

fn text_marks(changes: &[Change], marker: &mut Marker) -> BTreeMap<String, Marks> {
    let mut out = BTreeMap::new();
    for (i, change) in changes.iter().enumerate() {
        if matches!(change.kind, Kind::Value | Kind::Formula)
            && let (Some(base), Some(other)) = (shown(change.base.as_ref()), shown(change.other.as_ref()))
            && let Some(marks) = marker.marks(&base, &other)
        {
            out.insert(i.to_string(), marks);
        }
        for (k, property) in change.properties.iter().enumerate() {
            if let Some(marks) = marker.marks(&property.base, &property.other) {
                out.insert(format!("{i}.{k}"), marks);
            }
        }
    }
    out
}

// The report's look and behaviour follow pptdif's report (its DESIGN.md,
// "The Metro Sign"): a navy sign band, a metro line of sheets, status
// colours, and a pinned tooltip for the current change.
const STYLE: &str = include_str!("html/report.css");
const SCRIPT: &str = include_str!("html/report.js");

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
    let mut grouped = String::new();
    for (k, ch) in int.chars().enumerate() {
        if k > 0 && (int.len() - k) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}{grouped}.{frac}%", if p < 0.0 { '-' } else { '+' })
}

/// A sheet's place on the metro line: its station's class and its status
/// word.
fn station(sheet: &SheetComparison) -> (&'static str, &'static str) {
    match sheet.status {
        Status::Same => ("same", "같음"),
        Status::OnlyBase => ("removed", "삭제"),
        Status::OnlyOther => ("added", "추가"),
        Status::Moved => ("moved", "이동"),
        Status::Changed if sheet.moved && !sheet.renamed && sheet.changes.is_empty() => ("moved", "이동"),
        Status::Changed => ("changed", "변경"),
    }
}

/// The report for a comparison of `base` and `other`: every sheet and
/// change in `cmp` (the caller chooses its filters; a limit would hide
/// changes from the report).
///
/// `warnings` are the comparison's, shown in the header: a reader of the
/// report has no envelope to find them in.
///
/// Every cell change sits behind one of four filters: typed values and
/// formulas start on; values a formula produced ([`Change::computed`])
/// start off, since one edit can recalculate thousands of cells and the
/// report opens on the edits themselves; formatting
/// ([`Change::is_formatting`]) starts as `show_formats` says. `cmp` should
/// be listed with formatting, or that filter has nothing to show.
pub fn render_html(
    cmp: &Listing,
    base: &Workbook,
    other: &Workbook,
    warnings: &[crate::model::Warning],
    show_formats: bool,
) -> String {
    let mut out = String::with_capacity(1 << 16);
    let files = [cmp.base.file.as_str(), cmp.other.file.as_str()];
    let _ = write!(
        out,
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{} → {}</title><style>{STYLE}</style></head><body class=\"only inp frm{}\">",
        esc(files[0]),
        esc(files[1]),
        if show_formats { " fmt" } else { "" }
    );
    // The report opens on the edits themselves: typed values and formulas,
    // and formatting when asked for.
    let initial = INPUTS | FORMULAS | if show_formats { FORMATS } else { 0 };
    let s = &cmp.summary;
    let _ = write!(
        out,
        "<header><div class=\"files\"><span class=\"file\">{}</span><span class=\"arrow\">→</span><span class=\"file\">{}</span></div><div class=\"counts\">",
        esc(files[0]),
        esc(files[1])
    );
    // A changed sheet whose changes a view hides all of is the same in
    // that view (`data-t="2"` on its station; the script counts them again
    // when the filters change). One renamed or moved, or whose other
    // changes the listing left out, is not (`1`), nor a sheet only in one
    // workbook; one the same throughout is `0`.
    let hideable = |sheet: &SheetComparison| {
        let name = sheet.other.as_ref().or(sheet.base.as_ref());
        sheet.status == Status::Changed
            && !sheet.renamed
            && !sheet.moved
            && name.is_none_or(|n| !cmp.omitted.contains_key(n))
    };
    let hidden_in =
        |sheet: &SheetComparison, view: u8| hideable(sheet) && sheet.changes.iter().all(|c| !shows(filter_of(c), view));
    let sheets_now = s.sheets_changed - cmp.sheets.iter().filter(|x| hidden_in(x, initial)).count();
    let _ = write!(
        out,
        "<span class=\"count changed\" id=\"nsheets\" data-n=\"{}\"{}><b>{sheets_now}</b> 시트 변경</span>",
        s.sheets_changed,
        if sheets_now == 0 { " hidden" } else { "" },
    );
    // Each count: its station class, its words, and the filter that shows
    // it (empty when it always shows).
    let tally = [
        (s.rows_only_other, "added", "행 추가", ""),
        (s.rows_only_base, "removed", "행 삭제", ""),
        (s.rows_moved, "moved", "행 이동", ""),
        (s.columns_only_other, "added", "열 추가", ""),
        (s.columns_only_base, "removed", "열 삭제", ""),
        (s.columns_moved, "moved", "열 이동", ""),
        (s.value_input, "changed", "입력값", " f4"),
        (s.value_computed, "changed", "계산값", " f2"),
        (s.formula, "changed", "수식", " f8"),
        (s.objects, "changed", "개체", ""),
        (s.format, "changed", "서식", " f1"),
    ];
    for (n, station, text, class) in tally {
        if n > 0 {
            let _ = write!(out, "<span class=\"count {station}{class}\"><b>{n}</b> {text}</span>");
        }
    }
    // The ride through the changes, then the toggles: which rows show,
    // and one checkbox per kind of cell change (a typed value, a value a
    // formula recalculated, a formula, formatting), each with its key.
    out.push_str("</div><div class=\"ride\"><button type=\"button\" id=\"prev\" title=\"이전 변경 (P), Shift+P는 이전 변경 시트\">이전</button><output id=\"pos\" aria-live=\"polite\"></output><button type=\"button\" id=\"next\" title=\"다음 변경 (N), Shift+N은 다음 변경 시트\">다음</button></div><div class=\"toggles\"><label><input type=\"checkbox\" id=\"only\" checked> 변경된 행만</label></div><div class=\"filters\" role=\"group\" aria-label=\"표시할 변경\">");
    let boxes = [
        ("inpck", INPUTS, "셀에 직접 입력한 값의 변경 (V)", 'V'),
        ("resck", RESULTS, "수식이 다시 계산한 값의 변경 (C)", 'C'),
        ("frmck", FORMULAS, "수식의 변경 (X)", 'X'),
        ("fmtck", FORMATS, "서식의 변경 (F)", 'F'),
    ];
    for (id, bit, title, key) in boxes {
        let _ = write!(
            out,
            "<label title=\"{title}\"><input type=\"checkbox\" id=\"{id}\"{}> {}<kbd>{key}</kbd></label>",
            if initial & bit != 0 { " checked" } else { "" },
            filter_name(bit)
        );
    }
    out.push_str("</div>");
    if !warnings.is_empty() {
        out.push_str("<div class=\"warns\">");
        for w in warnings {
            let _ = write!(out, "<p class=\"warn\"><b>{}</b> {}</p>", esc(w.code), esc(&w.message));
        }
        out.push_str("</div>");
    }
    out.push_str("</header><main><div class=\"side\"><nav aria-label=\"시트\">");

    // The metro line: a station per sheet, runs of unchanged sheets folded
    // into one dashed segment, and the workbook's own changes last.
    let mut k = 0;
    while k < cmp.sheets.len() {
        let run = cmp.sheets[k..].iter().take_while(|x| x.status == Status::Same).count();
        if run >= 2 {
            let _ = write!(
                out,
                "<details class=\"run\"><summary><span class=\"t\">같은 시트 {run}개</span><span class=\"n\">{}–{}</span></summary>",
                k + 1,
                k + run
            );
        }
        for (i, sheet) in cmp.sheets.iter().enumerate().skip(k).take(run.max(1)) {
            let name = sheet_name(sheet);
            let (class, _) = station(sheet);
            let kind = if sheet.status == Status::Same {
                0
            } else if hideable(sheet) {
                2
            } else {
                1
            };
            // `c`: nothing to show in the view. `n`: how many changes the
            // view shows, which the script keeps up to date.
            let clean = if kind == 0 || hidden_in(sheet, initial) { " c" } else { "" };
            let count = if matches!(sheet.status, Status::OnlyBase | Status::OnlyOther) {
                String::new()
            } else {
                let n = sheet.changes.iter().filter(|c| shows(filter_of(c), initial)).count();
                format!("<span class=\"n\">{}</span>", if n == 0 { String::new() } else { n.to_string() })
            };
            let _ = write!(
                out,
                "<a href=\"#\" class=\"{class}{clean}\" data-t=\"{kind}\" title=\"{0}\"><span class=\"no\">{1}</span><span class=\"t\">{0}</span>{count}</a>",
                esc(&name),
                i + 1
            );
        }
        if run >= 2 {
            out.push_str("</details>");
        }
        k += run.max(1);
    }
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<a href=\"#\" class=\"changed wb\" data-t=\"1\" title=\"통합 문서\"><span class=\"no\">·</span><span class=\"t\">통합 문서</span><span class=\"n\">{}</span></a>",
            cmp.objects.len()
        );
    }
    out.push_str("</nav><div class=\"keys\" role=\"group\" aria-label=\"단축키\"><dl><dt><kbd>N</kbd></dt><dd>다음 변경</dd><dt><kbd>P</kbd></dt><dd>이전 변경</dd><dt><kbd>Shift</kbd> + <kbd>N</kbd></dt><dd>다음 변경 시트</dd><dt><kbd>Shift</kbd> + <kbd>P</kbd></dt><dd>이전 변경 시트</dd><dt><kbd>V</kbd> <kbd>C</kbd> <kbd>X</kbd> <kbd>F</kbd></dt><dd>입력값, 계산값, 수식, 서식 표시</dd><dt><kbd>Esc</kbd></dt><dd>설명 닫기</dd></dl><dl class=\"cues\"><dt><span class=\"cue v\">12</span></dt><dd>값 변경</dd><dt><span class=\"cue f\">12</span></dt><dd>수식 변경</dd><dt><span class=\"cue m\">12</span></dt><dd>서식 변경</dd><dt><span class=\"cue o\">12</span></dt><dd>메모, 유효성 등 개체 변경</dd></dl></div></div><div id=\"work\">");

    let find = |book: &'_ Workbook, name: &Option<String>| -> Option<usize> {
        name.as_ref().and_then(|n| book.sheets.iter().position(|s| &s.name == n))
    };
    let (fb, fo) = (Formats::new(&base.styles, base.date1904), Formats::new(&other.styles, other.date1904));
    let mut marker = Marker::new();
    let mut sheet_data = Vec::with_capacity(cmp.sheets.len());
    for (i, sheet) in cmp.sheets.iter().enumerate() {
        let b = find(base, &sheet.base).map(|k| &base.sheets[k]);
        let o = find(other, &sheet.other).map(|k| &other.sheets[k]);
        let (class, word) = station(sheet);
        let _ = write!(
            out,
            "<section class=\"sheet {class}\" data-s=\"{i}\"><h2><span class=\"no\">{}</span> <span class=\"name\">{}</span> <span class=\"status\">{word}</span></h2>",
            i + 1,
            esc(&sheet_name(sheet))
        );
        render_sheet(&mut out, sheet, b, o, [&fb, &fo], files);
        out.push_str("<ul class=\"off\" hidden></ul></section>");
        let dif = match (b, o) {
            (Some(b), Some(o)) => sheet
                .changes
                .iter()
                .enumerate()
                .filter_map(|(k, c)| Some((k, number_dif(c, [b, o], [&fb, &fo])?)))
                .collect(),
            _ => BTreeMap::new(),
        };
        sheet_data.push(SheetData {
            changes: &sheet.changes,
            marks: text_marks(&sheet.changes, &mut marker),
            fmt: sheet.changes.iter().enumerate().filter(|(_, c)| c.is_formatting()).map(|(i, _)| i).collect(),
            dif,
        });
    }
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<section class=\"sheet changed wb\" data-s=\"{}\"><h2><span class=\"no\">·</span> <span class=\"name\">통합 문서</span> <span class=\"status\">변경</span></h2><ul class=\"off\" hidden></ul></section>",
            cmp.sheets.len()
        );
    }
    out.push_str("</div></main><div id=\"tip\" role=\"tooltip\" hidden></div><div id=\"desc\" hidden></div>");
    let data = Data { sheets: sheet_data, objects: &cmp.objects };
    let _ = write!(out, "<script type=\"application/json\" id=\"data\">{}</script>", json_for_script(&data));
    let _ = write!(out, "<script>{SCRIPT}</script></body></html>");
    out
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
    use super::{Slot, percent, slots, text_marks};
    use crate::diff::{Axis, Change, Kind, Property, Status};
    use crate::textdiff::{Marker, Part};

    #[test]
    fn a_changed_property_is_marked_under_its_own_key() {
        let property = |name: &str, base: &str, other: &str| Property {
            name: name.to_owned(),
            base: base.to_owned(),
            other: other.to_owned(),
        };
        let change = |properties: Vec<Property>| Change {
            id: String::new(),
            kind: Kind::Comment,
            status: Status::Changed,
            base: None,
            other: None,
            delta: None,
            computed: false,
            expected: None,
            properties,
        };
        let changes = [
            change(vec![]),
            change(vec![
                property("author", "Kim", "Lee"),
                property("text", "Agreed to the ledger at year end", "Agreed to the ledger at period end"),
            ]),
        ];
        let marks = text_marks(&changes, &mut Marker::new());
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
    fn a_percentage_keeps_two_significant_digits_below_a_tenth() {
        assert_eq!(percent(5.297), "+5.3%");
        assert_eq!(percent(-0.04), "-0.040%");
        assert_eq!(percent(0.000_4), "+0.00040%");
        assert_eq!(percent(0.099_9), "+0.100%");
        assert_eq!(percent(12_345.67), "+12,345.7%");
        assert_eq!(percent(-100.0), "-100.0%");
    }
}
