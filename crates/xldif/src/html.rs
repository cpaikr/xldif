//! The side-by-side HTML report: one self-contained file, no external
//! resources. Each sheet pair is shown as two grids whose rows and columns
//! are aligned the way the comparison paired them, with inserted, deleted,
//! and moved rows and columns marked, changed cells tinted by status, and a
//! card for the selected change.
//!
//! The report is built from a comparison [`Listing`] and the two workbooks;
//! it adds no comparison logic of its own. It only reorders: sheets read in
//! the later workbook's order (see [`reading_order`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use dif_core::textdiff::{Marker, Marks};

use crate::cellref::{Range, cell_name, col_name};
use crate::diff::{Axis, Change, Kind, Listing, Location, SheetComparison, Status};
use crate::formula;
use crate::limits::Room;
use crate::model::{Cell, Sheet, Value, Workbook};
use crate::numfmt::Formats;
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
/// objects together mark no more cells than a grid may have. The widest go
/// first, so a note keeps its mark beside many wide rules.
fn unmarked(changes: &[Change]) -> HashSet<usize> {
    let size = |c: &Change| marked_size(c.kind, c.base.as_ref()) + marked_size(c.kind, c.other.as_ref());
    let objects = changes.iter().enumerate().filter(|(_, c)| kind_class(c.kind) == "o");
    let mut objects: Vec<(usize, usize)> = objects.map(|(i, c)| (size(c), i)).collect();
    objects.sort_unstable();
    let mut total = 0;
    let past = |(size, i)| {
        total += size;
        (total > MAX_GRID_CELLS).then_some(i)
    };
    objects.into_iter().filter_map(past).collect()
}

/// The row (or column) numbers a row or column change covers on one side.
fn lines(loc: Option<&Location>) -> Vec<u32> {
    loc.and_then(Location::lines).map(|(a, b)| (a..=b).take(20_000).collect()).unwrap_or_default()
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
    let unmarked = unmarked(&s.changes);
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
                _ if unmarked.contains(&i) => {}
                _ => {
                    for p in touched(c.kind, loc) {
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
        let marked_rows: [HashSet<u32>; 2] =
            [0, 1].map(|side| on_cell[side].iter().filter(|(_, ids)| counts(ids)).map(|(k, _)| k.0).collect());
        let on_row: [HashSet<u32>; 2] =
            [0, 1].map(|side| on_row[side].iter().filter(|(_, ids)| counts(ids)).map(|(k, _)| *k).collect());
        // Content in an inserted, deleted, or moved column is a change for
        // every row that has some.
        let changed_cols: [HashSet<u32>; 2] = [0, 1].map(|side| {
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
    let total = ROW_NUMBER_WIDTH + COL_WIDTH * cols.len();
    out.push_str("<div class=\"panes\">");
    for (side, sheet) in [(0usize, base), (1usize, other)] {
        let _ = write!(
            out,
            "<div class=\"col\"><div class=\"pane-label\"><b>{}</b><span class=\"sheet\">{}</span><span class=\"file\">{}</span></div><div class=\"pane {}\"><table class=\"grid\" style=\"width:{total}px\"><colgroup><col style=\"width:{ROW_NUMBER_WIDTH}px\">",
            if side == 0 { "이전" } else { "이후" },
            esc(&sheet.name),
            esc(files[side]),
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
                        "><th class=\"rn\">⋮</th><td colspan=\"{span}\">{first} ~ {last}행 사이 {hidden}개 행은 그리지 않았습니다</td></tr>"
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
                // A changed cell's formula is for the card, not the
                // browser's tooltip, which would cover it.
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

/// The report's embedded data: every change, by sheet, for the card.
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

/// [`GroupCells`] of every folded formula change whose cells the grids mark;
/// `firsts` holds the first cells' marks ([`text_marks`]).
fn group_cells(
    changes: &[Change],
    sheets: [&Sheet; 2],
    firsts: &BTreeMap<String, Marks>,
    marker: &mut Marker,
    room: &Room,
) -> BTreeMap<usize, GroupCells> {
    let mut out = BTreeMap::new();
    for (i, change) in changes.iter().enumerate().filter(|(_, c)| c.kind == Kind::Formula) {
        let [base, other] = [&change.base, &change.other].map(|loc| touched(change.kind, loc.as_ref()));
        let cells: Vec<_> = base.into_iter().zip(other).collect();
        let Some((&(_, first), rest)) = cells.split_first() else { continue };
        let mut group = GroupCells::default();
        // Every cell's expected formula has one position-free form, so the
        // first cell's, filled down, is each cell's own.
        if let Some(expected) = &change.expected {
            let tokens = formula::tokenize(expected);
            let filled = |&(_, (row, col)): &(_, (u32, u32))| {
                let (down, right) = (i64::from(row) - i64::from(first.0), i64::from(col) - i64::from(first.1));
                room.place(formula::render(&formula::shift(&tokens, down, right)))
            };
            group.expected = rest.iter().map(filled).collect();
        }
        let mut marks = |(base, other): ((u32, u32), (u32, u32))| {
            let text = |side: usize, (row, col)| {
                cell_value(sheets[side], row, col)?.formula.as_ref().map(|f| format!("={}", f.text))
            };
            marker.marks(&text(0, base)?, &text(1, other)?)
        };
        let mut last = firsts.get(&i.to_string()).cloned();
        for (n, &cell) in cells.iter().enumerate().skip(1) {
            let own = marks(cell);
            if own != last {
                group.marks.push((n, own.clone()));
                last = own;
            }
        }
        if group != GroupCells::default() {
            out.insert(i, group);
        }
    }
    out
}

/// One side of a value or formula change as the card shows it,
/// when that is text: the formula, else a text value. The script's `val`
/// chooses the same way, and the marks index what it returns.
fn shown(loc: Option<&Location>) -> Option<String> {
    let loc = loc?;
    match (&loc.formula, &loc.value) {
        (Some(formula), _) => Some(format!("={formula}")),
        (None, Some(JsonValue::Text(text))) => Some(text.to_string()),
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

// The report's look and behaviour follow pptdif's report (DESIGN.md,
// "Numbered Changes"): a white page, a pale blue panel of switches and
// sheets, one tone per status, and a card for the current change.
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
/// the filters change). One renamed or moved, or whose other changes the
/// listing left out, cannot (`1`), nor a sheet only in one workbook; one
/// the same throughout is `0`.
fn hideable(cmp: &Listing, sheet: &SheetComparison) -> bool {
    let name = sheet.other.as_ref().or(sheet.base.as_ref());
    sheet.status == Status::Changed
        && !sheet.renamed
        && !sheet.moved
        && name.is_none_or(|n| !cmp.omitted.contains_key(n))
}

fn hidden_in(cmp: &Listing, sheet: &SheetComparison, view: u8) -> bool {
    hideable(cmp, sheet) && sheet.changes.iter().all(|c| !shows(filter_of(c), view))
}

/// The report for a comparison of `base` and `other`: every sheet and
/// change in `cmp` (the caller chooses its filters; a limit would hide
/// changes from the report).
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
        "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{} → {}</title><style>{STYLE}</style></head><body class=\"only{classes}\">",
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
    if !warnings.is_empty() {
        warning_list(&mut out, warnings);
    }

    let (fb, fo) = (Formats::new(&base.styles, base.date1904), Formats::new(&other.styles, other.date1904));
    let mut marker = Marker::default();
    let room = Room::new(EXPECTED_ROOM);
    let mut sheet_data = Vec::with_capacity(order.len());
    for (k, &i) in order.iter().enumerate() {
        let sheet = &cmp.sheets[i];
        let b = places[i].0.map(|p| &base.sheets[p]);
        let o = places[i].1.map(|p| &other.sheets[p]);
        let (class, word) = sheet_status(sheet);
        let _ = write!(
            out,
            "<section class=\"sheet {class}\" data-s=\"{k}\"{}><h2><span class=\"no\">{}</span> <span class=\"name\">{}</span> <span class=\"status{}\">{word}</span></h2>",
            sheet_event(sheet).map_or_else(String::new, |w| format!(" data-w=\"{w}\"")),
            esc(&heading_number(places[i])),
            esc(&sheet_name(sheet)),
            if sheet.status == Status::Same { String::new() } else { format!(" tone {class}") }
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
        let marks = text_marks(&sheet.changes, &mut marker);
        let cells = match (b, o) {
            (Some(b), Some(o)) => group_cells(&sheet.changes, [b, o], &marks, &mut marker, &room),
            _ => BTreeMap::new(),
        };
        sheet_data.push(SheetData {
            changes: &sheet.changes,
            marks,
            fmt: sheet.changes.iter().enumerate().filter(|(_, c)| c.is_formatting()).map(|(i, _)| i).collect(),
            dif,
            cells,
        });
    }
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<section class=\"sheet changed wb\" data-s=\"{}\"><h2><span class=\"name\">통합 문서 전체</span> <span class=\"status tone changed\">변경</span></h2><ul class=\"off\" hidden></ul></section>",
            order.len()
        );
    }
    out.push_str("</div></main><div id=\"tip\" role=\"tooltip\" hidden></div><div id=\"desc\" hidden></div>");
    let data = Data { sheets: sheet_data, objects: &cmp.objects };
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
    out.push_str("<div class=\"find\" role=\"search\"><svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" aria-hidden=\"true\"><circle cx=\"7\" cy=\"7\" r=\"4.5\"/><path d=\"m10.5 10.5 3.5 3.5\"/></svg><input type=\"search\" id=\"find\" placeholder=\"표시된 셀 검색 (/)\" aria-label=\"표시된 셀 검색\" title=\"보고서에 그린 셀에서만 찾습니다. 바뀌지 않은 시트, 큰 시트에서 바뀐 행 주변이 아닌 행, 접어 둔 행은 그리지 않아 찾지 못합니다.\" autocomplete=\"off\" spellcheck=\"false\"><output id=\"found\" aria-live=\"polite\"></output><span class=\"go\" title=\"다음 결과 (Enter), 이전 결과 (Shift+Enter)\"><kbd>Enter</kbd> 다음</span><label title=\"변경된 셀에서만 검색 (Alt+C)\"><input type=\"checkbox\" role=\"switch\" id=\"findin\" aria-keyshortcuts=\"Alt+C\"> 변경 내역만<kbd aria-hidden=\"true\">Alt+C</kbd></label></div>");
    out.push_str("<div class=\"ride\"><button type=\"button\" id=\"prev\" title=\"이전 변경 (K), Shift+K는 이전 변경 시트\">이전</button><output id=\"pos\" aria-live=\"polite\"></output><button type=\"button\" id=\"next\" title=\"다음 변경 (J), Shift+J는 다음 변경 시트\">다음</button></div></header>");
}

/// The switches over the sheet list: which rows show, and one per kind of
/// cell change (a typed value, a value a formula recalculated, a formula,
/// formatting), each naming its key.
/// The switches: 변경된 행만, then one filter per kind of cell change. A
/// filter for a kind the comparison does not have is disabled (`present`
/// lacks it), and says so; the script disables 변경된 행만 where it would
/// hide nothing.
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
        ("resck", RESULTS, "수식이 다시 계산한 값의 변경 표시 (C)", 'C'),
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
                let n = sheet.changes.iter().filter(|c| shows(filter_of(c), initial)).count();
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
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<a href=\"#\" class=\"changed wb\" data-t=\"1\" title=\"통합 문서 전체\"><span class=\"no\">전체</span><span class=\"t\">통합 문서</span><span class=\"n\"><span class=\"k\">{}</span></span></a>",
            cmp.objects.len()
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

/// The warnings over the grids, in Korean, each naming the workbook it is
/// about; one that both workbooks give is said once. The originals are the
/// tooltips.
fn warning_list(out: &mut String, warnings: &[crate::model::Warning]) {
    let notes: Vec<(Option<usize>, String, &str)> = warnings
        .iter()
        .map(|w| {
            let (side, text) = notice(w.code, &w.message);
            (side, text, w.message.as_str())
        })
        .collect();
    let mut said = vec![false; notes.len()];
    out.push_str("<div class=\"warns\">");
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
    use dif_core::textdiff::{Marker, Part};

    use super::{Slot, heading_number, notice, percent, reading_order, sheet_number, slots, text_marks, warning_list};
    use crate::diff::{Axis, Change, Kind, Property, Status};
    use crate::model::Warning;

    #[test]
    fn a_changed_property_is_marked_under_its_own_key() {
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
                Property::new("author", "Kim", "Lee"),
                Property::new("text", "Agreed to the ledger at year end", "Agreed to the ledger at period end"),
            ]),
        ];
        let marks = text_marks(&changes, &mut Marker::default());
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
    fn what_changed_of_an_object_or_a_formula_reads_in_korean() {
        for named in [
            "ranges: '적용 범위'",
            "rule: '규칙'",
            "priority: '우선순위'",
            "protection: '시트 보호'",
            "resolved: '해결됨'",
            "arrayRange: '배열 수식 범위'",
            "table: '표'",
            "name: '이름'",
            "range: '범위'",
            "headerRow: '머리글 행'",
            "columns: '열'",
            "totalsRow: '요약 행'",
            "style: '스타일'",
            "'text.runs': '일부 글자 서식'",
            "'fill.gradient': '그라데이션'",
            "'alignment.readingOrder': '텍스트 방향'",
            "'alignment.justifyLastLine': '마지막 줄 균등 분할'",
        ] {
            assert!(super::SCRIPT.contains(named), "{named}");
        }
        // The card, its marked words, and the list all say it.
        assert_eq!(super::SCRIPT.matches("propOf(p)").count(), 4);
        assert_eq!(super::SCRIPT.matches("p.name").count(), 2);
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
