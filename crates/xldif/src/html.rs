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

/// What a filter shows, and its checkbox's label.
const fn filter_name(bit: u8) -> (&'static str, &'static str) {
    match bit {
        FORMATS => ("formatting", "Formats"),
        RESULTS => ("calculated values", "Calculated"),
        INPUTS => ("input values", "Inputs"),
        _ => ("formulas", "Formulas"),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn listed(items: &[&str], last: &str) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., end] => format!("{} {last} {end}", rest.join(", ")),
    }
}

fn join_ids(ids: &[usize]) -> String {
    ids.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")
}

/// One sheet pair's two grids and its per-cell change index.
/// `formats` are the base and other workbooks' number formats: cells show
/// their text as Excel would.
fn render_sheet(
    out: &mut String,
    s: &SheetComparison,
    base: Option<&Sheet>,
    other: Option<&Sheet>,
    formats: [&Formats; 2],
    index: usize,
) {
    let Some(axes) = &s.axes else {
        let what =
            if s.status == Status::OnlyBase { "only in the base workbook" } else { "only in the other workbook" };
        let _ = write!(
            out,
            "<section class=\"sheet\" data-s=\"{index}\"><template><p class=\"lone\">This sheet is {what}.</p></template></section>"
        );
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
    let _ = write!(out, "<section class=\"sheet\" data-s=\"{index}\"><template>");
    if !near.iter().any(|n| *n) {
        let what = if s.changes.is_empty() {
            "This sheet has no changes."
        } else {
            "This sheet's changes are not in its cells; they are listed in the details."
        };
        let _ = write!(out, "<p class=\"lone\" data-nogrid=\"1\">{what}</p></template></section>");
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
            "<p class=\"warn\" data-nogrid=\"1\">This sheet's changes span too much of it to draw ({} rows × {} columns); every change is listed below.</p></template></section>",
            drawn,
            cols.len()
        );
        return;
    }
    if trimmed {
        out.push_str("<p class=\"warn\">This sheet is large; only changed rows and their neighbours are shown.</p>");
    }
    // A sheet whose changes all sit behind filters says which to turn on,
    // in a view that turns none of them on.
    if let Some(behind @ 1..) = filters.iter().try_fold(0, |all, &f| (f != 0).then_some(all | f)) {
        let names: Vec<(&str, &str)> = FILTERS.into_iter().filter(|b| behind & b != 0).map(filter_name).collect();
        let what: Vec<&str> = names.iter().map(|n| n.0).collect();
        let turn_on: Vec<&str> = names.iter().map(|n| n.1).collect();
        let _ = write!(
            out,
            "<p class=\"lone{}\">This sheet's changes are all {}; turn on {} to see them.</p>",
            bit_classes("g", behind),
            listed(&what, "and"),
            listed(&turn_on, "or")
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
            "<div class=\"pane {}\"><table class=\"grid\" style=\"width:{total}px\"><colgroup><col style=\"width:{ROW_NUMBER_WIDTH}px\">",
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
                        "><th class=\"rn\">⋮</th><td colspan=\"{span}\">{hidden} more rows between {first} and {last}, not drawn</td></tr>"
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
                    class.push_str(&hidden_class(&filters, ids));
                }
                if cell.is_some_and(|c| matches!(c.value, Value::Number(_))) {
                    class.push_str(" num");
                }
                let _ = write!(out, "<td class=\"{}\"", class.trim());
                if let Some(ids) = ids {
                    let _ = write!(out, " data-c=\"{}\" data-a=\"{}\"", join_ids(ids), cell_name(row, col));
                }
                let title = cell
                    .and_then(|c| c.formula.as_ref())
                    .map(|f| format!(" title=\"={}\"", esc(&f.text)))
                    .unwrap_or_default();
                let _ = write!(out, "{title}>{}</td>", esc(&text));
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div>");
    }
    out.push_str("</div></template></section>");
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

const STYLE: &str = r#"
:root{
--ground:#f3f2ee;--paper:#fff;--ink:#22252b;--muted:#5f636b;--line:#d9d7d0;--rule:#e6e4de;--hd:#eeede8;--void:#ebe9e3;
--del:#fbe4e1;--del-ink:#a8261d;--ins:#dcefe2;--ins-ink:#1c6a3d;--mov:#f8ecc9;--mov-ink:#80560a;
--fx:#8b2fa8;--fmt:#3b6584;--obj:#1d6c73;
--tick:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 12 12'%3E%3Cpath d='M1.6 6.9 4.7 9.7 10.6 2.3' fill='none' stroke='%23000' stroke-width='2.3' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E")}
*{box-sizing:border-box}
html,body{height:100%}
body{margin:0;display:flex;flex-direction:column;overflow:hidden;background:var(--ground);color:var(--ink);font:13px/1.5 "Malgun Gothic","맑은 고딕","Apple SD Gothic Neo",system-ui,sans-serif;accent-color:var(--ink)}
::selection{background:#d8d4c8;color:var(--ink)}
*{scrollbar-color:#c4c1b8 transparent}
:focus-visible{outline:2px solid var(--ink);outline-offset:1px}
.bar{flex:none;display:grid;grid-template-columns:minmax(0,1fr) auto;grid-template-areas:"title ctl" "tally legend";align-items:center;gap:2px 24px;padding:10px 16px 8px;background:var(--paper);border-bottom:1px solid var(--line)}
.bar h1{grid-area:title;display:flex;align-items:baseline;gap:8px;min-width:0;margin:0;font-size:16px;font-weight:700;line-height:1.3}
.bar h1 span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.bar h1 .vs{flex:none;font-size:12px;font-weight:400;color:var(--muted)}
.tally{grid-area:tally;display:flex;flex-wrap:wrap;gap:0 14px;margin:0;color:var(--muted);font-size:12px;font-variant-numeric:tabular-nums}
.tally span{white-space:nowrap}
.ctl{grid-area:ctl;display:flex;flex-wrap:wrap;align-items:center;justify-content:flex-end;gap:6px}
.nav{display:flex;align-items:center;gap:6px;margin-right:10px}
.ctl button,.ctl .check{display:inline-flex;align-items:center;gap:6px;height:28px;font:inherit;font-size:12px;padding:0 10px;border:1px solid var(--line);border-radius:5px;background:var(--paper);color:var(--ink);cursor:pointer;transition:background-color .15s ease-out,border-color .15s ease-out}
.ctl button:hover,.ctl .check:hover{border-color:#a9a69d;background:#faf9f6}
.ctl button:active{background:var(--hd)}
.ctl button[aria-pressed=true]{background:var(--hd);border-color:#a9a69d;box-shadow:inset 0 1px 2px rgba(34,37,43,.12)}
.ctl button.primary{font-weight:700;border-color:var(--ink);box-shadow:0 1px 0 var(--ink)}
.ctl .check input,.show input{margin:0}
.show{display:inline-flex;align-items:stretch;height:28px;font-size:12px;border:1px solid var(--line);border-radius:5px;background:var(--paper)}
.show>span{display:flex;align-items:center;padding:0 2px 0 10px;color:var(--muted)}
.show label{display:inline-flex;align-items:center;gap:6px;padding:0 10px;cursor:pointer;transition:background-color .15s ease-out}
.show label+label{border-left:1px solid var(--rule)}
.show label:hover{background:#faf9f6}
.show label:last-child{border-radius:0 4px 4px 0}
kbd{display:inline-block;min-width:1.6em;padding:0 4px;border:1px solid #c9c6bd;border-bottom-width:2px;border-radius:3px;background:var(--ground);font:600 10px/1.5 ui-monospace,Consolas,monospace;text-align:center;color:var(--muted)}
#at{min-width:76px;text-align:center;font-variant-numeric:tabular-nums;color:var(--muted)}
.legend{grid-area:legend;display:flex;justify-content:flex-end;gap:14px;font-size:11px;color:var(--muted)}
.legend span::before{content:"";display:inline-block;width:12px;height:12px;margin-right:5px;vertical-align:-2px;border-radius:2px;background:var(--paper);box-shadow:inset 0 0 0 1px var(--line)}
.legend .lb::before{background:var(--del);box-shadow:inset 0 0 0 1px var(--del-ink)}.legend .lo::before{background:var(--ins);box-shadow:inset 0 0 0 1px var(--ins-ink)}.legend .lm::before{background:var(--mov);box-shadow:inset 0 0 0 1px var(--mov-ink)}.legend .lf::before{box-shadow:inset 0 0 0 2px var(--fx)}.legend .lt::before{box-shadow:none;outline:1px dashed var(--fmt);outline-offset:-2px}.legend .lj::before{box-shadow:inset 0 0 0 1px var(--obj)}
body>.warn{flex:none;max-height:7.5em;overflow:auto;margin:0;padding:6px 16px;background:#fbf3dc;border-bottom:1px solid #ecdcae;color:#5c4206;font-size:12px}
.warn p{margin:0}
.warn b{margin-right:8px;font-weight:700;color:#6e4c00}
body:not(.fmt) .tally .f1,body:not(.res) .tally .f2,body:not(.inp) .tally .f4,body:not(.frm) .tally .f8,body:not(.frm) .legend .lf,body:not(.fmt) .legend .lt{display:none}
.lone:is(body.fmt .g1,body.res .g2,body.inp .g4,body.frm .g8){display:none}
body:not(.fmt) td.km{outline:none}
body:not(.frm) td.kf:not(.ko){box-shadow:none}
.grid .h:not(:is(body.fmt .g1,body.res .g2,body.inp .g4,body.frm .g8)){cursor:auto}
.grid thead th.h:not(:is(body.fmt .g1,body.res .g2,body.inp .g4,body.frm .g8)){color:var(--muted);font-weight:400}
.grid thead th.h:not(:is(body.fmt .g1,body.res .g2,body.inp .g4,body.frm .g8))::after{display:none}
.work{flex:1;min-height:0;display:flex;flex-direction:column}
.names{flex:none;display:flex;background:var(--ground);border-bottom:1px solid var(--line)}
.names div{flex:1 1 0;min-width:0;padding:5px 12px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.names div+div{border-left:1px solid var(--line)}
.names small{margin-right:8px;font-size:11px;font-weight:700}
.names .b small{color:var(--del-ink)}.names .o small{color:var(--ins-ink)}
.sheet{display:none;flex:1;min-height:0}
.sheet.on{display:flex;flex-direction:column}
.panes{flex:1;min-height:0;display:flex}
.pane{flex:1 1 0;min-width:0;overflow:auto;background:var(--paper)}
.pane+.pane{border-left:1px solid var(--line)}
table.grid{border-collapse:separate;border-spacing:0;font-size:12px;table-layout:fixed}
.grid th,.grid td{height:22px;padding:0 6px;border-right:1px solid var(--rule);border-bottom:1px solid var(--rule);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.grid thead th{position:sticky;top:0;z-index:2;background:var(--hd);border-color:var(--line);font-weight:400;color:var(--muted);text-align:center}
.grid th.rn{position:sticky;left:0;z-index:1;background:var(--hd);border-color:var(--line);color:var(--muted);font-weight:400;text-align:right;font-variant-numeric:tabular-nums}
.grid thead th.rn{z-index:3}
.grid td.num{text-align:right;font-variant-numeric:tabular-nums}
.grid th.tk::before,.grid thead th[data-c]::after{content:"";position:absolute;width:11px;height:11px;-webkit-mask:var(--tick) center/contain no-repeat;mask:var(--tick) center/contain no-repeat;background:var(--ink)}
.grid th.tk::before{left:4px;top:5px}
.grid thead th[data-c]::after{right:4px;top:5px}
.grid th.tk::before{display:none}
.grid th.tk.tb::before,.grid th.tk.to::before,.grid th.tk.tm::before,.grid th.tk.tj::before,body.inp .grid th.tv::before,body.res .grid th.tc::before,body.frm .grid th.tx::before,body.fmt .grid th.tf::before{display:block}
.grid th.tk.tb,.grid th.tk.to,.grid th.tk.tm,.grid th.tk.tj,body.inp .grid th.tv,body.res .grid th.tc,body.frm .grid th.tx,body.fmt .grid th.tf{color:var(--ink)}
/* A mark takes the colour of the first kind shown, value before formula before object before format: each rule here outranks the one before. */
body.fmt .grid th.tf::before{background:var(--fmt)}
.grid th.tk.tj.tj::before{background:var(--obj)}
body.frm .grid th.tk.tx::before{background:var(--fx)}
body.inp .pane.b th.tv::before,body.res .pane.b th.tc::before{background:var(--del-ink)}body.inp .pane.o th.tv::before,body.res .pane.o th.tc::before{background:var(--ins-ink)}
th.tb::before,thead th.cb::after{background:var(--del-ink)!important}th.to::before,thead th.co::after{background:var(--ins-ink)!important}th.tm::before,thead th.cm::after{background:var(--mov-ink)!important}
.grid tr.rb td{background:var(--del)}.grid tr.ro td{background:var(--ins)}.grid tr.rm td{background:var(--mov)}
.grid tr.fold td{color:var(--muted);font-style:italic}
.grid tr td.void{background:var(--void)}
.grid .cb{background:var(--del)}.grid .co{background:var(--ins)}.grid .cm{background:var(--mov)}
body.inp .pane.b td.kv:not(.kc),body.res .pane.b td.kv.kc{background:var(--del);color:var(--del-ink);font-weight:700}
body.inp .pane.o td.kv:not(.kc),body.res .pane.o td.kv.kc{background:var(--ins);color:var(--ins-ink);font-weight:700}
td.kf{box-shadow:inset 0 0 0 2px var(--fx)}
td.km{outline:1px dashed var(--fmt);outline-offset:-3px}
td.ko{box-shadow:inset 0 0 0 1px var(--obj)}
td[data-c],th[data-c],tr.fold[data-c]{cursor:pointer}
.grid thead th[data-c]{color:var(--ink);font-weight:700}
.grid thead th.cb{color:var(--del-ink)}.grid thead th.co{color:var(--ins-ink)}.grid thead th.cm{color:var(--mov-ink)}
.grid td[data-c]:hover{filter:brightness(.97)}
td.hot,th.hot{outline:2px solid var(--ink)!important;outline-offset:-2px}
body.only .grid tbody tr:not(.x){display:none}
body.only.fmt .grid tbody tr.y1,body.only.res .grid tbody tr.y2,body.only.inp .grid tbody tr.y4,body.only.frm .grid tbody tr.y8{display:table-row}
.sheet .warn,.lone{margin:10px 16px;color:var(--muted)}
.sheet .warn{color:#6e4c00}
#info{display:none;flex:none;max-height:38vh;overflow:auto;padding:0 0 10px;background:var(--paper);border-top:1px solid #a9a69d}
body.info #info{display:block}
#info>*{margin-left:16px;margin-right:16px}
#info>h3{margin-top:10px;margin-bottom:4px;font-size:13px;font-weight:700}
#info .empty{color:var(--muted)}
#info .ch{padding:8px 0 6px}
#info .ch+.ch{border-top:1px solid var(--rule)}
#info .ch h3{display:flex;flex-wrap:wrap;align-items:baseline;gap:2px 10px;margin:0 0 6px;font-size:13px;font-weight:400;line-height:1.5}
#info .ch h3 .st{color:var(--muted)}
#info .ch h3 .at{font-weight:700;font-variant-numeric:tabular-nums}
#info .ch h3 .d{font-weight:700;font-variant-numeric:tabular-nums}
#info small{flex:none;width:76px;padding-top:1px;color:var(--muted);font-size:11px;font-weight:400;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#info .ch h3 .d small{width:auto;margin-right:6px}
#info .one,#info .mt{display:flex;gap:8px;min-width:0;padding:2px 0}
#info .one{font-size:13px;line-height:1.65}
#info .pr{display:grid;grid-template-columns:1fr 1fr;margin:0 -16px;font-size:13px;line-height:1.6}
#info .pr>div{display:flex;gap:8px;min-width:0;padding:2px 16px}
#info .pr>div+div{border-left:1px solid var(--rule)}
#info .cx{padding:6px 0 4px;border-top:1px solid var(--rule)}
#info .cx:first-child{border-top:0}
#info .tx{min-width:0;white-space:pre-wrap;word-break:keep-all;overflow-wrap:anywhere;font-variant-numeric:tabular-nums}
#info .pr.diff .b>.tx,#info .pr.diff .b>code{color:var(--del-ink)}#info .pr.diff .o>.tx,#info .pr.diff .o>code{color:var(--ins-ink)}
#info del,#info ins{text-decoration:none;border-radius:2px;padding:0 1px}
#info del{background:var(--del);color:var(--del-ink)}#info ins{background:var(--ins);color:var(--ins-ink)}
#info .one del{text-decoration:line-through;text-decoration-thickness:1px}
#info .k,table.cl .k{display:inline-block;margin-right:2px;padding:0 6px;border:1px solid var(--line);border-radius:4px;font-size:11px;font-weight:400;color:var(--muted);line-height:1.6}
#info .k-value{border-color:#a9a69d;color:var(--ink)}#info .k-formula{border-color:#c9bfe6;color:var(--fx)}
table.cl{border-collapse:collapse;width:calc(100% - 32px);margin-top:4px;margin-bottom:4px;font-size:12px}
table.cl th,table.cl td{border-bottom:1px solid var(--rule);padding:3px 6px;text-align:left;vertical-align:top}
table.cl th{width:130px;color:var(--muted);font-weight:400}
table.cl tr[data-n]{cursor:pointer}
table.cl tr[data-n]:hover td{background:#f6f5f1}
code{font:12px ui-monospace,Consolas,monospace;white-space:pre-wrap;word-break:break-all}
#toc{flex:none;display:flex;align-items:stretch;gap:0;overflow-x:auto;padding:0 8px;background:var(--hd);border-top:1px solid var(--line);font-size:12px}
#toc a{flex:none;display:flex;align-items:center;gap:8px;max-width:260px;padding:5px 14px 6px;border-right:1px solid var(--line);color:var(--ink);text-decoration:none;cursor:pointer;transition:background-color .15s ease-out}
#toc a:first-child{border-left:1px solid var(--line)}
#toc a span{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#toc a:hover{background:#f7f6f2}
#toc a.on{margin-top:-1px;background:var(--paper);font-weight:700;border-top:1px solid var(--paper)}
#toc a b{font-weight:700;font-variant-numeric:tabular-nums}
#toc a b i{font-style:normal}
#toc a b .sb{color:var(--del-ink)}#toc a b .so{color:var(--ins-ink)}
#toc a.c b{color:var(--muted);font-weight:400}
#toc .wb{flex:none;align-self:center;margin:0 0 0 12px;color:var(--muted);white-space:nowrap}
@media (max-width:900px){.bar{grid-template-columns:1fr;grid-template-areas:"title" "tally" "legend" "ctl";gap:4px}.ctl,.legend{justify-content:flex-start}.legend{flex-wrap:wrap;gap:2px 12px}.ctl kbd{display:none}#info small{width:64px}}
@media (max-width:600px){.panes{flex-direction:column}.pane+.pane{border-left:0;border-top:2px solid var(--line)}.names div{flex:none;padding:4px 10px}.names{flex-direction:column}.names div+div{border-left:0}.tally{flex-wrap:nowrap;overflow-x:auto;gap:0 10px}.pane::before{display:block;position:sticky;left:0;padding:2px 10px;background:var(--ground);font-size:11px;font-weight:700}.pane.b::before{content:"Base";color:var(--del-ink)}.pane.o::before{content:"Other";color:var(--ins-ink)}#info .pr{grid-template-columns:1fr}#info .pr>div+div{border-left:0}#info .pr>div::before{flex:none;font-size:11px;font-weight:700;padding-top:1px}#info .pr .b::before{content:"Base";color:var(--del-ink)}#info .pr .o::before{content:"Other";color:var(--ins-ink)}}
"#;

const SCRIPT: &str = r#"
(function(){
  var body=document.body, data=JSON.parse(document.getElementById('data').textContent);
  var info=document.getElementById('info'), counter=document.getElementById('at');
  var sheets=[].slice.call(document.querySelectorAll('section.sheet')), links=[].slice.call(document.querySelectorAll('#toc a'));
  var current=0, stops=[], at=-1;
  // Each cell change shows only while its filter is on: formatting (1),
  // a calculated value (2), a typed value (4), a formula (8). `mask` is
  // the filters on, as the page's classes number them; `bit` decides as
  // the report's `filter_of` does.
  var filters=[[1,'fmt','fmtck'],[2,'res','resck'],[4,'inp','inpck'],[8,'frm','frmck']].map(function(f){ return {bit:f[0],cls:f[1],box:document.getElementById(f[2])}; });
  var mask=0;
  filters.forEach(function(f){ if(body.classList.contains(f.cls)) mask|=f.bit; });
  var fmt=data.sheets.map(function(x){ var set={}; (x.fmt||[]).forEach(function(i){ set[i]=1; }); return set; });
  function bit(s,i){ var c=data.sheets[s].changes[i]; return fmt[s][i]?1:c.kind==='value'?(c.computed?2:4):c.kind==='formula'?8:0; }
  function shown(s,i){ if(!data.sheets[s]||!data.sheets[s].changes[i]) return true; var b=bit(s,i); return !b||(mask&b)!==0; }
  // A row near a change the view shows.
  function near(tr){ return tr.classList.contains('x')||filters.some(function(f){ return (mask&f.bit)&&tr.classList.contains('y'+f.bit); }); }
  function esc(s){return String(s).replace(/[&<>"]/g,function(c){return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]})}
  function val(l){ if(!l) return ''; if(l.formula!==undefined) return '='+l.formula; if(l.value!==undefined) return typeof l.value==='string'?l.value:String(l.value); return l.text||''; }
  function where(l){ if(!l) return '–'; return l.range||l.cell||(l.row!==undefined?'row '+l.row:'')||(l.column?'column '+l.column:'')||''; }
  // Where a change is on each side, once when the two agree.
  function span(c){ var b=where(c.base), o=where(c.other); return b===o?b:b+' → '+o; }
  // Text in the note: a formula as code, anything else in the body face
  // (Korean set in a monospace face falls back and spaces out).
  function wrap(html,code){ return code?'<code>'+html+'</code>':'<span class="tx">'+html+'</span>'; }
  function blank(t){ return t===''||t==null?'–':String(t); }
  // The two texts as one (`parts` from the comparison: 0 both have it,
  // 1 only the base, 2 only the other): removed parts struck through,
  // added parts after them.
  function merged(b,o,parts){
    return parts.map(function(p){ return p[0]===2?'<ins>'+esc(o.slice(p[1],p[2]))+'</ins>':p[0]===1?'<del>'+esc(b.slice(p[1],p[2]))+'</del>':esc(b.slice(p[1],p[2])); }).join('');
  }
  // One property of a change. Texts that share enough read as one merged
  // line; otherwise the base's sits on the left, under its grid, and the
  // other's on the right, each coloured whole when `diff`. `name` is left
  // out where the change's chip already says it.
  function pair(name,b,o,diff,parts,code){
    var label=name?'<small title="'+esc(name)+'">'+esc(name)+'</small>':'';
    if(parts) return '<div class="one">'+label+wrap(merged(String(b),String(o),parts),code)+'</div>';
    function half(side,text){ return '<div class="'+side+'">'+(side==='b'?label:'')+wrap(esc(blank(text)),code)+'</div>'; }
    return '<div class="pr'+(diff?' diff':'')+'">'+half('b',b)+half('o',o)+'</div>';
  }
  // A delta with thousands separators, unless that would round it to 0
  // (floating-point noise such as 5.55e-17 is still a change).
  function amount(n){ var t=n.toLocaleString('en-US',{maximumFractionDigits:15}); return Number(t.replace(/,/g,''))===0&&n!==0?String(n):t; }
  function meta(name,html){ return '<div class="mt"><small>'+esc(name)+'</small>'+html+'</div>'; }
  function isFormula(c){ return !!((c.base&&c.base.formula!==undefined)||(c.other&&c.other.formula!==undefined)); }
  // A change: one heading line (kind, status, where, the delta), then
  // what changed.
  function describe(c,marks,i){
    var h='<div class="ch"><h3><span class="k k-'+esc(c.kind)+'">'+esc(c.kind)+'</span><span class="st">'+esc(c.status)+'</span><span class="at">'+esc(span(c))+'</span>'+(c.delta!==undefined?'<span class="d"><small>delta</small>'+esc((c.delta>0?'+':'')+amount(c.delta))+'</span>':'')+'</h3>';
    if(c.kind==='value'||c.kind==='formula'){
      h+=pair('',val(c.base),val(c.other),true,marks[i],isFormula(c));
      if(c.expected) h+=meta('expected','<code>='+esc(c.expected)+'</code>');
    }
    (c.properties||[]).forEach(function(p,k){ h+=pair(p.name,p.base,p.other,true,marks[i+'.'+k]); });
    if(!(c.properties||[]).length && c.kind!=='value' && c.kind!=='formula'){ var t=(c.other&&c.other.text)||(c.base&&c.base.text); if(t) h+=meta('content',wrap(esc(t))); }
    return h+'</div>';
  }
  // The selected cell as each grid has it, where that adds to the changes
  // `cs` described above it: its address when no heading names it, its
  // formula when no change shows one, and the text it shows when that is
  // not the changed value (an amount's `(1,234)` for its -1234).
  function cell(stop,cs){
    if(!stop||stop.row<0||stop.col<1) return '';
    var view=sheets[current].view, sides={b:null,o:null};
    (view.rows[stop.row]||[]).forEach(function(tr){
      var td=tr.children[stop.col];
      if(!td||td.classList.contains('void')||tr.classList.contains('fold')) return;
      var head=tr.closest('table').tHead.rows[0].children[stop.col];
      sides[tr.closest('.pane').classList.contains('b')?'b':'o']={at:head.textContent+tr.firstChild.textContent,formula:td.tip?td.formula:td.title,text:td.textContent};
    });
    function get(side,key){ return sides[side]?blank(sides[side][key]):'–'; }
    if(!sides.b&&!sides.o) return '';
    var h='', vf=cs.filter(function(c){ return c.kind==='value'||c.kind==='formula'; });
    if(!cs.some(function(c){ return where(c.base)===get('b','at')&&where(c.other)===get('o','at'); })) h+=pair('cell',get('b','at'),get('o','at'));
    // A value change on a formula cell (its result moved) has no formula,
    // and a change folded over a range has its first cell's.
    if(((sides.b&&sides.b.formula)||(sides.o&&sides.o.formula))&&!vf.some(function(c){ return isFormula(c)&&blank(val(c.base))===get('b','formula')&&blank(val(c.other))===get('o','formula'); })) h+=pair('formula',get('b','formula'),get('o','formula'),false,null,true);
    var tb=get('b','text'), to=get('o','text');
    if((tb!=='–'||to!=='–')&&!vf.some(function(c){ return blank(val(c.base))===tb&&blank(val(c.other))===to; })) h+=pair('shown',tb,to);
    return h?'<div class="cx">'+h+'</div>':'';
  }
  function show(ids,s,stop){
    var sheet=data.sheets[s]; if(!sheet) return;
    var more=ids.length-50, marks=sheet.marks||{}, cs=ids.slice(0,50);
    info.innerHTML=(cs.map(function(i){return describe(sheet.changes[i],marks,i)}).join('') || '<p class="empty">No changes here.</p>')+cell(stop,cs.map(function(i){return sheet.changes[i]}))+(more>0?'<p>… and '+more+' more changes here.</p>':'');
    if(!body.classList.contains('info')) document.getElementById('infobtn').click();
  }
  function line(c,i){ return '<tr data-n="'+i+'"><td><span class="k">'+esc(c.kind)+'</span>'+esc(c.status)+'</td><td>'+esc(span(c))+'</td></tr>'; }
  function objects(s){
    // Every change the grid does not mark (objects, formatting on rows with
    // no values, changes too large to mark) is listed here.
    var sheet=data.sheets[s], sec=sheets[s], all=sec&&sec.querySelector('[data-nogrid]'), rest=[], marked=sec?load(sec,s).marked:{};
    (sheet?sheet.changes:[]).forEach(function(c,i){ if((all||!marked[i])&&shown(s,i)) rest.push(i); });
    var h='';
    if(rest.length) h+='<h3>'+(all?'Changes on this sheet':'Changes not marked in the grid')+'</h3><table class="cl">'+rest.map(function(i){return line(sheet.changes[i],i)}).join('')+'</table>';
    if(data.objects.length) h+='<h3>Workbook</h3><table class="cl">'+data.objects.map(function(c){
      var detail=(c.properties||[]).map(function(p){return p.name+': '+p.base+' → '+p.other}).join('; ')||val(c.other)||val(c.base);
      return '<tr><td><span class="k">'+esc(c.kind)+'</span>'+esc(c.status)+'</td><td>'+esc(c.id)+'</td><td>'+esc(detail)+'</td></tr>'}).join('')+'</table>';
    return h;
  }
  // A sheet's content waits in a <template> until the sheet is first
  // opened; its grids are then read once into `sec.view`:
  // - stops: every place a change shows, on either side (column headers,
  //   row headers, cells), top to bottom, left to right. A place on both
  //   sides is one stop (the other side's element); a change only on the
  //   base side (a removed comment) still gets a stop.
  // - index: 'row:col' → its stop; rows: row → its <tr> in each pane;
  //   heads: each pane's header row; marked: the changes the grid marks.
  // Only the changes shown count, so a sheet has one view for each set of
  // filters; `sec.view` is the one in use.
  function load(sec,s){
    sec.views=sec.views||{};
    var mode=mask;
    if(sec.views[mode]) return sec.view=sec.views[mode];
    var t=sec.firstElementChild;
    if(t&&t.tagName==='TEMPLATE'){ sec.appendChild(t.content); sec.removeChild(t); }
    var view=sec.view=sec.views[mode]={stops:[],index:{},rows:{},heads:[],marked:{}}, seen={};
    function add(el,owner,row,col){
      var ids=owner.getAttribute('data-c').split(' ').filter(function(i){ return shown(s,Number(i)); });
      if(!ids.length) return;
      ids.forEach(function(i){ view.marked[i]=1; });
      var k=row+':'+col; if(seen[k]) return; seen[k]=1; view.stops.push({el:el,row:row,col:col});
    }
    ['.pane.o','.pane.b'].forEach(function(p){
      var pane=sec.querySelector(p); if(!pane) return;
      var head=pane.querySelector('thead tr'); view.heads.push(head);
      [].forEach.call(head.children,function(th,col){ if(th.hasAttribute('data-c')) add(th,th,-1,col); });
      [].forEach.call(pane.querySelectorAll('tbody tr'),function(tr){
        var i=Number(tr.getAttribute('data-i'));
        (view.rows[i]=view.rows[i]||[]).push(tr);
        if(tr.hasAttribute('data-c')) add(tr.firstChild,tr,i,0);
        // Only a changed row has marked cells.
        if(tr.classList.contains('chg')) [].forEach.call(tr.children,function(td,col){ if(td.hasAttribute('data-c')) add(td,td,i,col); });
      });
    });
    view.stops.sort(function(a,b){ return a.row-b.row||a.col-b.col; });
    view.stops.forEach(function(st,k){ view.index[st.row+':'+st.col]=k; });
    return view;
  }
  function open(s){
    current=s;
    sheets.forEach(function(x,i){x.classList.toggle('on',i===s)});
    links.forEach(function(a,i){ a.classList.toggle('on',i===s); if(i===s) a.setAttribute('aria-current','page'); else a.removeAttribute('aria-current'); });
    // With many sheets the tab strip scrolls; keep the open sheet's tab in view.
    if(links[s]) links[s].scrollIntoView({block:'nearest',inline:'nearest'});
    var sec=sheets[s];
    stops=sec?load(sec,s).stops:[];
    hot(null);
    at=-1; counter.textContent=stops.length?stops.length+(stops.length===1?' mark':' marks'):'No marks in the grid';
    info.innerHTML=objects(s)||'';
    var o=sec&&sec.querySelector('.pane.o'), b=sec&&sec.querySelector('.pane.b');
    if(o&&b&&!o.linked){ o.linked=true; follow(o,b); follow(b,o); }
  }
  function follow(src,dst){
    src.addEventListener('scroll',function(){
      var echo=src.echo; src.echo=null;
      if(echo&&echo[0]===src.scrollTop&&echo[1]===src.scrollLeft) return;
      if(dst.scrollTop!==src.scrollTop||dst.scrollLeft!==src.scrollLeft){ dst.scrollTop=src.scrollTop; dst.scrollLeft=src.scrollLeft; dst.echo=[dst.scrollTop,dst.scrollLeft]; }
    },{passive:true});
  }
  var lit=[];
  function hot(stop){
    lit.forEach(function(x){x.classList.remove('hot')}); lit=[];
    if(!stop) return;
    var view=sheets[current].view;
    (stop.row<0?view.heads:view.rows[stop.row]||[]).forEach(function(tr){ var c=tr.children[stop.col]; if(c){ c.classList.add('hot'); lit.push(c); } });
  }
  function ids(el){ return (el.getAttribute('data-c')||(el.parentNode&&el.parentNode.getAttribute('data-c'))||'').split(' ').filter(Boolean).map(Number).filter(function(i){ return shown(current,i); }); }
  function select(k){
    if(!stops.length) return;
    at=(k+stops.length)%stops.length;
    var stop=stops[at], el=stop.el, pane=el.closest('.pane');
    var tr=el.closest('tr');
    if(stop.row>=0&&body.classList.contains('only')&&!near(tr)) document.getElementById('only').click();
    var r=el.getBoundingClientRect(), p=pane.getBoundingClientRect();
    if(stop.row>=0) pane.scrollTop+=r.top-p.top-pane.clientHeight/3;
    if(r.left<p.left||r.right>p.right) pane.scrollLeft+=r.left-p.left-pane.clientWidth/3;
    hot(stop);
    counter.textContent=(at+1)+' of '+stops.length;
    show(ids(el),current,stop);
  }
  // Next or previous mark (`d` is 1 or -1). Past the sheet's last mark, or
  // before its first, the next sheet with changes in that direction opens
  // at its first mark (last going back). A sheet whose changes the grid
  // does not mark opens with nothing selected and its list showing; with
  // no other changed sheet the marks wrap around this one.
  // A tab's `data-t`: 0 the same, 1 changed whatever the filters, 2
  // changed in a view that shows one of its changes.
  function count(s){ var n=0, cs=data.sheets[s]?data.sheets[s].changes:[]; for(var i=0;i<cs.length;i++) if(shown(s,i)) n++; return n; }
  function changed(s){ var t=links[s].getAttribute('data-t'); return t==='1'||(t==='2'&&count(s)>0); }
  // The tabs' counts and the sheets changed, for the view.
  var nsheets=document.getElementById('nsheets');
  function tally(){
    var n=Number(nsheets.getAttribute('data-n'));
    links.forEach(function(a,s){
      var on=changed(s), i=a.querySelector('i.n');
      a.classList.toggle('c',!on);
      if(i) i.textContent=count(s);
      if(!on&&a.getAttribute('data-t')==='2') n--;
    });
    nsheets.textContent=n+(n===1?' sheet changed':' sheets changed'); nsheets.hidden=n===0;
  }
  function step(d){
    var k=at<0?(d>0?0:-1):at+d;
    if(k>=0&&k<stops.length) return select(k);
    for(var j=1;j<=links.length;j++){
      var s=((current+d*j)%links.length+links.length)%links.length;
      if(!changed(s)) continue;
      open(s);
      if(stops.length) select(d>0?0:stops.length-1);
      return;
    }
  }
  // The first mark of the next changed sheet in direction `d` (Shift+N,
  // Shift+P), skipping the rest of this one's marks: going back too, the
  // previous sheet opens at its first mark. With no other changed sheet,
  // this one's first mark.
  function stepSheet(d){
    for(var j=1;j<=links.length;j++){
      var s=((current+d*j)%links.length+links.length)%links.length;
      if(!changed(s)) continue;
      open(s);
      if(stops.length) select(0);
      return;
    }
  }
  document.getElementById('next').onclick=function(){step(1)};
  document.getElementById('prev').onclick=function(){step(-1)};
  function toggle(button,cls,invert){
    button.onclick=function(){ var on=body.classList.toggle(cls); button.setAttribute('aria-pressed',String(invert?!on:on)); };
    button.setAttribute('aria-pressed',String(invert?!body.classList.contains(cls):body.classList.contains(cls)));
  }
  toggle(document.getElementById('infobtn'),'info',false);
  document.getElementById('only').onchange=function(e){ body.classList.toggle('only',e.target.checked); };
  filters.forEach(function(f){
    f.box.checked=(mask&f.bit)!==0;
    f.box.onchange=function(){
      mask=f.box.checked?mask|f.bit:mask&~f.bit;
      body.classList.toggle(f.cls,f.box.checked);
      tally();
      // Keep the selected place when the other view has a stop there too.
      var was=at>=0?stops[at]:null;
      open(current);
      var k=was?sheets[current].view.index[was.row+':'+was.col]:undefined;
      if(k!==undefined) select(k);
    };
  });
  links.forEach(function(a,i){ a.onclick=function(e){e.preventDefault(); open(i);}; });
  document.addEventListener('click',function(e){
    var el=e.target.closest('td[data-c], th[data-c], tr[data-c] th.rn');
    var fold=!el&&e.target.closest('tr.fold[data-c]'); if(fold) el=fold.firstChild;
    if(el&&el.closest('section.sheet')){
      var tr=el.parentNode, row=tr.parentNode.tagName==='THEAD'?-1:Number(tr.getAttribute('data-i'));
      var k=sheets[current].view.index[row+':'+[].indexOf.call(tr.children,el)];
      if(k!==undefined) select(k); else if(ids(el).length) show(ids(el),current);
      return;
    }
    var row=e.target.closest('#info tr[data-n]');
    if(row) show([Number(row.getAttribute('data-n'))],current);
  });
  // A cell too narrow for its text shows all of it as a tooltip, above
  // its formula. A title written in the file is the cell's formula; `tip`
  // marks one set here, and `formula` keeps what the file had.
  document.addEventListener('mouseover',function(e){
    var td=e.target;
    if(td.tagName!=='TD'||td.tip||!td.closest('.grid')||td.scrollWidth<=td.clientWidth) return;
    td.tip=1; td.formula=td.title; td.title=td.textContent+(td.formula?'\n'+td.formula:'');
  });
  // The letter typed, or with a Korean input method on (which reports N
  // as ㅜ or Process) the key's place on the keyboard. A focused checkbox
  // (a filter, once clicked) takes no text, so it keeps the shortcuts.
  function letter(e){ return /^[a-z]$/i.test(e.key)?e.key.toLowerCase():/^Key[A-Z]$/.test(e.code||'')?e.code.slice(3).toLowerCase():''; }
  function typing(t){ return t.isContentEditable||t.tagName==='TEXTAREA'||t.tagName==='SELECT'||(t.tagName==='INPUT'&&t.type!=='checkbox'); }
  document.addEventListener('keydown',function(e){
    if(typing(e.target)||e.ctrlKey||e.metaKey||e.altKey) return;
    var k=letter(e);
    // Shift is read from the event, so Caps Lock does not change the step.
    var go=e.shiftKey?stepSheet:step;
    if(k==='n'||k==='j') go(1);
    else if(k==='p'||k==='k') go(-1);
    else if(k==='i') document.getElementById('infobtn').click();
    else{ var f={f:1,c:2,v:4,x:8}[k]; if(f) filters.forEach(function(x){ if(x.bit===f) x.box.click(); }); }
  });
  tally();
  var first=links.findIndex(function(a,s){ return changed(s); });
  open(first<0?0:first);
})();
"#;

/// The report for a comparison of `base` and `other`: every sheet and
/// change in `cmp` (the caller chooses its filters; a limit would hide
/// changes from the report).
///
/// `warnings` are the comparison's, shown under the header: a reader of the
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
    let title = format!("{} ↔ {}", cmp.base.file, cmp.other.file);
    let _ = write!(
        out,
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>xldif — {}</title><style>{STYLE}</style></head><body class=\"only inp frm{}\">",
        esc(&title),
        if show_formats { " fmt" } else { "" }
    );
    // The report opens on the edits themselves: typed values and formulas,
    // and formatting when asked for.
    let initial = INPUTS | FORMULAS | if show_formats { FORMATS } else { 0 };
    let s = &cmp.summary;
    let _ = write!(
        out,
        "<header class=\"bar\"><h1><span class=\"fb\">{}</span><span class=\"vs\">vs</span><span class=\"fo2\">{}</span></h1><p class=\"tally\">",
        esc(&cmp.base.file),
        esc(&cmp.other.file)
    );
    // A changed sheet whose changes a view hides all of is the same in
    // that view (`data-t="2"` on its tab; the script counts them again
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
    // `label` is "one|many"; `class` the filter that shows the count.
    let label = |n: usize, label: &str| {
        let (one, many) = label.split_once('|').unwrap_or((label, label));
        format!("{n} {}", if n == 1 { one } else { many })
    };
    let count = |n: usize, text: &str, class: &str| match (n, class) {
        (0, _) => String::new(),
        (_, "") => format!("<span>{}</span>", label(n, text)),
        _ => format!("<span class=\"{class}\">{}</span>", label(n, text)),
    };
    let sheets_now = s.sheets_changed - cmp.sheets.iter().filter(|x| hidden_in(x, initial)).count();
    let _ = write!(
        out,
        "<span id=\"nsheets\" data-n=\"{}\"{}>{}</span>",
        s.sheets_changed,
        if sheets_now == 0 { " hidden" } else { "" },
        label(sheets_now, "sheet changed|sheets changed")
    );
    let tally = [
        (s.rows_only_other, "row added|rows added", ""),
        (s.rows_only_base, "row removed|rows removed", ""),
        (s.rows_moved, "row moved|rows moved", ""),
        (s.columns_only_other + s.columns_only_base, "column added or removed|columns added or removed", ""),
        (s.value_input, "input value|input values", "f4"),
        (s.value_computed, "calculated value|calculated values", "f2"),
        (s.formula, "formula|formulas", "f8"),
        (s.objects, "object|objects", ""),
        (s.format, "format|formats", "f1"),
    ];
    for (n, text, class) in tally {
        out.push_str(&count(n, text, class));
    }
    // Every control is a plain button or checkbox named for its action;
    // the key that does the same sits beside it. The filters share one
    // box, one per kind of cell change: a typed value, a value a formula
    // recalculated, a formula, formatting.
    out.push_str("</p><div class=\"ctl\"><div class=\"nav\"><button id=\"prev\" title=\"Previous change (P or K); Shift+P goes to the previous changed sheet\">Previous<kbd>P</kbd></button><span id=\"at\" aria-live=\"polite\"></span><button id=\"next\" class=\"primary\" title=\"Next change (N or J); Shift+N goes to the next changed sheet\">Next<kbd>N</kbd></button></div><label class=\"check\"><input type=\"checkbox\" id=\"only\" checked> Changes only</label><div class=\"show\" role=\"group\" aria-labelledby=\"showl\"><span id=\"showl\">Show</span>");
    let boxes = [
        ("inpck", INPUTS, "Show or hide changed values typed into cells, not filled by a formula (V)", 'V'),
        (
            "resck",
            RESULTS,
            "Show or hide changed values in cells a formula fills: results recalculated after an edit (C)",
            'C',
        ),
        ("frmck", FORMULAS, "Show or hide formula changes (X)", 'X'),
        ("fmtck", FORMATS, "Show or hide formatting changes (F)", 'F'),
    ];
    for (id, bit, title, key) in boxes {
        let _ = write!(
            out,
            "<label title=\"{title}\"><input type=\"checkbox\" id=\"{id}\"{}> {}<kbd>{key}</kbd></label>",
            if initial & bit != 0 { " checked" } else { "" },
            filter_name(bit).1
        );
    }
    out.push_str("</div><button id=\"infobtn\" title=\"Show or hide the details of the selected change (I)\">Details<kbd>I</kbd></button></div>");
    out.push_str("<div class=\"legend\"><span class=\"lb\">Base, removed</span><span class=\"lo\">Other, added</span><span class=\"lm\">Moved</span><span class=\"lf\">Formula</span><span class=\"lj\" title=\"Comments, validation, conditional formatting, links, and other objects\">Object</span><span class=\"lt\">Format</span></div></header>");

    if !warnings.is_empty() {
        out.push_str("<div class=\"warn\">");
        for w in warnings {
            let _ = write!(out, "<p><b>{}</b> {}</p>", esc(w.code), esc(&w.message));
        }
        out.push_str("</div>");
    }

    out.push_str("<div class=\"work\">");
    let _ = write!(
        out,
        "<div class=\"names\"><div class=\"b\"><small>Base</small>{}</div><div class=\"o\"><small>Other</small>{}</div></div>",
        esc(&cmp.base.file),
        esc(&cmp.other.file)
    );
    let find = |book: &'_ Workbook, name: &Option<String>| -> Option<usize> {
        name.as_ref().and_then(|n| book.sheets.iter().position(|s| &s.name == n))
    };
    let (fb, fo) = (Formats::new(&base.styles, base.date1904), Formats::new(&other.styles, other.date1904));
    for (i, sheet) in cmp.sheets.iter().enumerate() {
        let b = find(base, &sheet.base).map(|k| &base.sheets[k]);
        let o = find(other, &sheet.other).map(|k| &other.sheets[k]);
        render_sheet(&mut out, sheet, b, o, [&fb, &fo], i);
    }
    out.push_str("<div id=\"info\"></div></div>");
    // Sheet tabs along the bottom edge, as in Excel.
    out.push_str("<nav id=\"toc\" aria-label=\"Sheets\">");
    for sheet in &cmp.sheets {
        let name = match (&sheet.base, &sheet.other) {
            (Some(b), Some(o)) if b != o => format!("{b} → {o}"),
            (Some(n), _) | (None, Some(n)) => n.clone(),
            _ => String::new(),
        };
        // `n`: how many changes the view shows, which the script keeps
        // up to date.
        let count = match sheet.status {
            Status::OnlyBase => "<i class=\"sb\">removed</i>".to_owned(),
            Status::OnlyOther => "<i class=\"so\">added</i>".to_owned(),
            _ => {
                format!("<i class=\"n\">{}</i>", sheet.changes.iter().filter(|c| shows(filter_of(c), initial)).count())
            }
        };
        let kind = if sheet.status == Status::Same {
            0
        } else if hideable(sheet) {
            2
        } else {
            1
        };
        // `c`: nothing to show in the view.
        let clean = if kind == 0 || hidden_in(sheet, initial) { " class=\"c\"" } else { "" };
        // A long name is cut short on its tab; the title holds all of it.
        let _ = write!(
            out,
            "<a href=\"#\"{clean} data-t=\"{kind}\" title=\"{0}\"><span>{0}</span><b>{count}</b></a>",
            esc(&name)
        );
    }
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<p class=\"wb\">{} workbook {}, in the details</p>",
            cmp.objects.len(),
            if cmp.objects.len() == 1 { "change" } else { "changes" }
        );
    }
    out.push_str("</nav>");
    let mut marker = Marker::new();
    let data = Data {
        sheets: cmp
            .sheets
            .iter()
            .map(|s| SheetData {
                changes: &s.changes,
                marks: text_marks(&s.changes, &mut marker),
                fmt: s.changes.iter().enumerate().filter(|(_, c)| c.is_formatting()).map(|(i, _)| i).collect(),
            })
            .collect(),
        objects: &cmp.objects,
    };
    let _ = write!(out, "<script type=\"application/json\" id=\"data\">{}</script>", json_for_script(&data));
    let _ = write!(out, "<script>{SCRIPT}</script></body></html>");
    out
}

#[cfg(test)]
mod tests {
    use super::{Slot, slots, text_marks};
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
}
