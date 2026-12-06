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
                    }
                }
            }
        }
    }
    // Which rows have a change, counting formatting or not: the report
    // shows formatting behind a toggle, and "changes only" keeps the rows
    // near a change shown either way.
    let formatting: Vec<bool> = s.changes.iter().map(Change::is_formatting).collect();
    let rows_changed = |with_formatting: bool| -> Vec<bool> {
        let counts = |ids: &Vec<usize>| ids.iter().any(|&i| with_formatting || !formatting[i]);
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
    let row_changed = rows_changed(true);
    let near = near_to(&row_changed);
    let near_plain = near_to(&rows_changed(false));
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
    if !formatting.is_empty() && formatting.iter().all(|f| *f) {
        out.push_str("<p class=\"lone nf\">This sheet's changes are all formatting; turn on formats to see them.</p>");
    }
    let col_class = |c: &Slot| match c.status {
        Status::OnlyBase => " cb",
        Status::OnlyOther => " co",
        Status::Moved => " cm",
        _ => "",
    };
    // Both grids have the same widths, so they stay aligned when scrolled
    // together.
    let total = 48 + COL_WIDTH * cols.len();
    out.push_str("<div class=\"panes\">");
    for (side, sheet) in [(0usize, base), (1usize, other)] {
        let _ = write!(
            out,
            "<div class=\"pane {}\"><table class=\"grid\" style=\"width:{total}px\"><colgroup><col style=\"width:48px\">",
            if side == 0 { "b" } else { "o" }
        );
        if !cols.is_empty() {
            let _ = write!(out, "<col span=\"{}\" style=\"width:{COL_WIDTH}px\">", cols.len());
        }
        out.push_str("</colgroup><thead><tr><th class=\"rn\"></th>");
        for c in &cols {
            let n = if side == 0 { c.base } else { c.other };
            let ids = n.and_then(|n| on_col[side].get(&n));
            let only_formatting = ids.is_some_and(|ids| ids.iter().all(|&i| formatting[i]));
            let _ = write!(out, "<th class=\"ch{}{}\"", col_class(c), if only_formatting { " fo" } else { "" });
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
                let _ = write!(out, "<tr class=\"r{status} chg ctx ctx0 fold\" data-i=\"{i}\"");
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
            let flags = format!(
                "{}{}{}",
                if row_changed[i] { " chg" } else { "" },
                if near[i] { " ctx" } else { "" },
                if near_plain[i] { " ctx0" } else { "" }
            );
            let _ = write!(out, "<tr class=\"r{status}{flags}\" data-i=\"{i}\"");
            let row_ids = n.and_then(|n| on_row[side].get(&n));
            if let Some(ids) = row_ids {
                let _ = write!(out, " data-c=\"{}\"", join_ids(ids));
            }
            let only_formatting = row_ids.is_some_and(|ids| ids.iter().all(|&i| formatting[i]));
            let _ = write!(
                out,
                "><th class=\"rn{}\">{}</th>",
                if only_formatting { " fo" } else { "" },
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
                    if ids.iter().all(|&i| formatting[i]) {
                        class.push_str(" fo");
                    }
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
    /// The parts to mark in a change's two texts, where they share enough
    /// for that to help: keyed by the change's index for its value or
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
:root{--bg:#eceef1;--paper:#fff;--ink:#1d2129;--muted:#6b7280;--line:#d3d7dd;--th:#e9ebee;
--del:#ffd5d8;--del-ink:#9b1c1c;--ins:#d3f2db;--ins-ink:#1e6b33;--mov:#fff1b8;--accent:#2f5fd0;--fx:#7c3aed}
*{box-sizing:border-box}
html,body{height:100%}
body{margin:0;display:flex;flex-direction:column;overflow:hidden;background:var(--bg);color:var(--ink);font:13px/1.5 "Malgun Gothic","맑은 고딕","Apple SD Gothic Neo",system-ui,sans-serif}
.bar{display:flex;flex-wrap:wrap;align-items:center;gap:6px 16px;padding:6px 12px;background:var(--paper);border-bottom:1px solid var(--line)}
.bar h1{font-size:15px;margin:0}
.chips span{display:inline-block;margin-right:6px;padding:1px 8px;border-radius:10px;background:var(--bg);font-size:12px}
.warn{flex:none;max-height:7.5em;overflow:auto;padding:4px 12px;background:#fff7e0;border-bottom:1px solid var(--line);font-size:12px}
.warn p{margin:0}
.warn b{margin-right:6px;color:#92400e}
.ctl{display:flex;flex-wrap:wrap;align-items:center;gap:4px}
.ctl button,.ctl label{font:inherit;font-size:12px;padding:3px 10px;border:1px solid var(--line);border-radius:6px;background:var(--paper);color:var(--ink);cursor:pointer}
.ctl button:hover,.ctl label:hover{border-color:var(--accent)}
.ctl button[aria-pressed=true]{border-color:var(--accent);color:var(--accent)}
kbd{display:inline-block;min-width:1.5em;margin:0 1px;padding:0 4px;border:1px solid #b9bfc8;border-bottom-width:2px;border-radius:4px;background:#f6f7f9;font:600 11px/1.5 ui-monospace,Consolas,monospace;text-align:center}
.ctl button kbd{margin-left:6px}.ctl button kbd:first-child{margin:0 6px 0 0}
#at{min-width:72px;text-align:center;font-variant-numeric:tabular-nums;color:var(--muted)}
.legend{display:flex;gap:10px;font-size:11px;color:var(--muted)}
.legend i{display:inline-block;width:10px;height:10px;margin-right:3px;vertical-align:-1px;border-radius:2px}
.main{flex:1;min-height:0;display:flex}
#toc{flex:none;width:220px;overflow:auto;padding:8px 6px;border-right:1px solid var(--line);font-size:12px}
body.notoc #toc{display:none}
#toc a{display:flex;justify-content:space-between;gap:6px;padding:3px 8px;border-radius:5px;color:var(--ink);text-decoration:none;cursor:pointer}
#toc a:hover{background:var(--paper)}
#toc a.on{background:var(--paper);box-shadow:inset 3px 0 var(--accent)}
#toc a b{font-weight:600;color:var(--accent)}
body.fmt #toc a.clean b,body:not(.fmt) #toc a.clean0 b{color:var(--muted);font-weight:400}
#toc b i{font-style:normal}
body.fmt .nf,body:not(.fmt) .wf{display:none!important}
body:not(.fmt) td.km{outline:none}
body:not(.fmt) .grid .fo{cursor:auto}
body:not(.fmt) .grid thead th.fo{color:var(--muted);font-weight:500}
.work{flex:1;min-width:0;display:flex;flex-direction:column}
.names{flex:none;display:flex;background:var(--paper);border-bottom:1px solid var(--line)}
.names div{flex:1 1 0;min-width:0;padding:6px 12px;font-weight:700;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.names div+div{border-left:1px solid var(--line)}
.names small{margin-right:8px;font-size:11px}
.names .b small{color:var(--del-ink)}.names .o small{color:var(--ins-ink)}
.sheet{display:none;flex:1;min-height:0}
.sheet.on{display:flex;flex-direction:column}
.panes{flex:1;min-height:0;display:flex}
.pane{flex:1 1 0;min-width:0;overflow:auto;background:var(--paper)}
.pane+.pane{border-left:1px solid var(--line)}
table.grid{border-collapse:separate;border-spacing:0;font-size:12px;table-layout:fixed}
.grid col:first-child{width:48px}
.grid th,.grid td{height:22px;padding:0 6px;border-right:1px solid #e3e6ea;border-bottom:1px solid #e3e6ea;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.grid thead th{position:sticky;top:0;z-index:2;background:var(--th);font-weight:500;color:var(--muted);text-align:center}
.grid th.rn{position:sticky;left:0;z-index:1;min-width:44px;background:var(--th);color:var(--muted);font-weight:400;text-align:right}
.grid thead th.rn{z-index:3}
.grid td.num{text-align:right;font-variant-numeric:tabular-nums}
.grid tr.rb td{background:var(--del)}.grid tr.ro td{background:var(--ins)}.grid tr.rm td{background:var(--mov)}
.grid tr.fold td{color:var(--muted);font-style:italic}
.grid tr td.void{background:repeating-linear-gradient(135deg,#f6f7f9 0 6px,#eceef1 6px 12px)}
.grid .cb{background:var(--del)}.grid .co{background:var(--ins)}.grid .cm{background:var(--mov)}
.pane.b td.kv{background:var(--del);color:var(--del-ink);font-weight:600}
.pane.o td.kv{background:var(--ins);color:var(--ins-ink);font-weight:600}
td.kf{box-shadow:inset 0 0 0 2px var(--fx)}
td.km{outline:1px dashed #b45309;outline-offset:-3px}
td.ko{box-shadow:inset 3px 0 #0e7490}
td[data-c],th[data-c],tr.fold[data-c]{cursor:pointer}
.grid thead th[data-c]{color:var(--ink);font-weight:700}
td.hot,th.hot{outline:2px solid var(--accent)!important;outline-offset:-2px}
body.only.fmt .grid tbody tr:not(.ctx),body.only:not(.fmt) .grid tbody tr:not(.ctx0){display:none}
.warn,.lone{margin:8px 12px;color:#8a5a00}
#info{display:none;flex:none;max-height:38vh;overflow:auto;padding:6px 0 10px;background:var(--paper);border-top:2px solid var(--accent)}
body.info #info{display:block}
#info>*{margin-left:14px;margin-right:14px}
#info h3{margin-top:6px;margin-bottom:4px;font-size:13px}
#info .pr{display:grid;grid-template-columns:1fr 1fr;margin:0;font-size:12px}
#info .pr>div{display:flex;gap:8px;min-width:0;padding:2px 14px;border-bottom:1px solid #e5e7eb}
#info .pr>div+div{border-left:1px solid var(--line)}
#info .pr small{flex:none;width:130px;color:var(--muted);font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
#info .pr.diff .b code{color:var(--del-ink)}#info .pr.diff .o code{color:var(--ins-ink)}
#info del,#info ins{text-decoration:none;border-radius:2px}
#info del{background:var(--del);color:var(--del-ink)}#info ins{background:var(--ins);color:var(--ins-ink)}
#info .k{display:inline-block;margin-right:6px;padding:0 6px;border-radius:8px;background:var(--bg);font-size:11px}
table.cl{border-collapse:collapse;width:calc(100% - 28px);margin-top:4px;margin-bottom:4px;font-size:12px}
table.cl th,table.cl td{border-bottom:1px solid #e5e7eb;padding:2px 6px;text-align:left;vertical-align:top}
table.cl th{width:130px;color:var(--muted);font-weight:500}
table.cl td.d{text-align:right;font-variant-numeric:tabular-nums;font-weight:600}
table.cl tr[data-n]{cursor:pointer}
table.cl tr[data-n]:hover td{background:#f3f6fd}
code{font:12px ui-monospace,Consolas,monospace;white-space:pre-wrap;word-break:break-all}
@media (max-width:900px){.chips,.legend{display:none}#toc{width:150px}}
"#;

const SCRIPT: &str = r#"
(function(){
  var body=document.body, data=JSON.parse(document.getElementById('data').textContent);
  var info=document.getElementById('info'), counter=document.getElementById('at');
  var sheets=[].slice.call(document.querySelectorAll('section.sheet')), links=[].slice.call(document.querySelectorAll('#toc a'));
  var current=0, stops=[], at=-1;
  // Formatting changes show only while the formats toggle is on.
  var fmtOn=body.classList.contains('fmt');
  var fmt=data.sheets.map(function(x){ var set={}; (x.fmt||[]).forEach(function(i){ set[i]=1; }); return set; });
  function shown(s,i){ return fmtOn||!(fmt[s]&&fmt[s][i]); }
  function near(){ return fmtOn?'ctx':'ctx0'; }
  if(window.innerWidth<900) body.classList.add('notoc');
  function esc(s){return String(s).replace(/[&<>"]/g,function(c){return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]})}
  function val(l){ if(!l) return ''; if(l.formula!==undefined) return '='+l.formula; if(l.value!==undefined) return typeof l.value==='string'?l.value:String(l.value); return l.text||''; }
  function where(l){ if(!l) return '–'; return l.range||l.cell||(l.row!==undefined?'row '+l.row:'')||(l.column?'column '+l.column:'')||''; }
  // `text` with each [start,end) of `runs` wrapped in `tag`.
  function mark(text,runs,tag){
    var h='', at=0;
    runs.forEach(function(r){ h+=esc(text.slice(at,r[0]))+'<'+tag+'>'+esc(text.slice(r[0],r[1]))+'</'+tag+'>'; at=r[1]; });
    return h+esc(text.slice(at));
  }
  // One row of the details: the base workbook's on the left, under its
  // grid, and the other's on the right. A pair that differs is coloured
  // whole, unless `marks` says which parts of the two texts differ.
  function pair(name,b,o,diff,marks){
    function half(side,text,tag){ return '<div class="'+side+'"><small title="'+esc(name)+'">'+esc(name)+'</small><code>'+(marks?mark(text,marks[side==='b'?'base':'other'],tag):esc(text===''||text==null?'–':text))+'</code></div>'; }
    return '<div class="pr'+(diff&&!marks?' diff':'')+'">'+half('b',b,'del')+half('o',o,'ins')+'</div>';
  }
  function describe(c,marks,i){
    var h='<h3><span class="k">'+esc(c.kind)+'</span>'+esc(c.status)+' · '+esc(where(c.base))+' → '+esc(where(c.other))+'</h3>', rest='';
    if(c.labels){ var lb=[c.labels.row,c.labels.column].filter(Boolean).join(' | '); if(lb) rest+='<tr><th>label</th><td>'+esc(lb)+'</td></tr>'; }
    if(c.kind==='value'||c.kind==='formula'){
      h+=pair(c.kind,val(c.base),val(c.other),true,marks[i]);
      if(c.delta!==undefined) rest+='<tr><th>delta</th><td class="d">'+esc((c.delta>0?'+':'')+c.delta)+'</td></tr>';
      if(c.expected) rest+='<tr><th>expected</th><td><code>='+esc(c.expected)+'</code></td></tr>';
    }
    (c.properties||[]).forEach(function(p,k){ h+=pair(p.name,p.base,p.other,true,marks[i+'.'+k]); });
    if(!(c.properties||[]).length && c.kind!=='value' && c.kind!=='formula'){ var t=(c.other&&c.other.text)||(c.base&&c.base.text); if(t) rest+='<tr><th>content</th><td><code>'+esc(t)+'</code></td></tr>'; }
    return h+(rest?'<table class="cl">'+rest+'</table>':'');
  }
  // The selected cell as each grid has it: its address, its formula, and
  // the text it shows.
  function cell(stop){
    if(!stop||stop.row<0||stop.col<1) return '';
    var view=sheets[current].view, sides={b:null,o:null};
    (view.rows[stop.row]||[]).forEach(function(tr){
      var td=tr.children[stop.col];
      if(!td||td.classList.contains('void')||tr.classList.contains('fold')) return;
      var head=tr.closest('table').tHead.rows[0].children[stop.col];
      sides[tr.closest('.pane').classList.contains('b')?'b':'o']={at:head.textContent+tr.firstChild.textContent,formula:td.tip?td.formula:td.title,text:td.textContent};
    });
    function get(side,key){ return sides[side]?sides[side][key]:'–'; }
    if(!sides.b&&!sides.o) return '';
    var h=pair('cell',get('b','at'),get('o','at'));
    if((sides.b&&sides.b.formula)||(sides.o&&sides.o.formula)) h+=pair('formula',get('b','formula'),get('o','formula'));
    return h+pair('shown',get('b','text'),get('o','text'));
  }
  function show(ids,s,stop){
    var sheet=data.sheets[s]; if(!sheet) return;
    var more=ids.length-50, marks=sheet.marks||{};
    info.innerHTML=cell(stop)+(ids.slice(0,50).map(function(i){return describe(sheet.changes[i],marks,i)}).join('') || '<p>No changes here.</p>')+(more>0?'<p>… and '+more+' more changes here.</p>':'');
    if(!body.classList.contains('info')) document.getElementById('infobtn').click();
  }
  function line(c,i){ return '<tr data-n="'+i+'"><td><span class="k">'+esc(c.kind)+'</span>'+esc(c.status)+'</td><td>'+esc(where(c.base))+' → '+esc(where(c.other))+'</td></tr>'; }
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
  // Only the changes shown count, so a sheet has one view with formatting
  // and one without; `sec.view` is the one in use.
  function load(sec,s){
    sec.views=sec.views||{};
    var mode=fmtOn?'fmt':'plain';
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
    links.forEach(function(a,i){a.classList.toggle('on',i===s)});
    var sec=sheets[s];
    stops=sec?load(sec,s).stops:[];
    hot(null);
    at=-1; counter.textContent=stops.length?stops.length+' changes':'no cell changes';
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
    if(stop.row>=0&&body.classList.contains('only')&&!tr.classList.contains(near())) document.getElementById('only').click();
    var r=el.getBoundingClientRect(), p=pane.getBoundingClientRect();
    if(stop.row>=0) pane.scrollTop+=r.top-p.top-pane.clientHeight/3;
    if(r.left<p.left||r.right>p.right) pane.scrollLeft+=r.left-p.left-pane.clientWidth/3;
    hot(stop);
    counter.textContent=(at+1)+' / '+stops.length;
    show(ids(el),current,stop);
  }
  document.getElementById('next').onclick=function(){select(at+1)};
  document.getElementById('prev').onclick=function(){select(at-1)};
  function toggle(button,cls,invert){
    button.onclick=function(){ var on=body.classList.toggle(cls); button.setAttribute('aria-pressed',String(invert?!on:on)); };
    button.setAttribute('aria-pressed',String(invert?!body.classList.contains(cls):body.classList.contains(cls)));
  }
  toggle(document.getElementById('tocbtn'),'notoc',true);
  toggle(document.getElementById('infobtn'),'info',false);
  document.getElementById('only').onchange=function(e){ body.classList.toggle('only',e.target.checked); };
  var fmtbtn=document.getElementById('fmtbtn');
  fmtbtn.setAttribute('aria-pressed',String(fmtOn));
  fmtbtn.onclick=function(){
    fmtOn=body.classList.toggle('fmt'); fmtbtn.setAttribute('aria-pressed',String(fmtOn));
    // Keep the selected place when the other view has a stop there too.
    var was=at>=0?stops[at]:null;
    open(current);
    var k=was?sheets[current].view.index[was.row+':'+was.col]:undefined;
    if(k!==undefined) select(k);
  };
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
  document.addEventListener('keydown',function(e){
    if(e.target.tagName==='INPUT'||e.ctrlKey||e.metaKey||e.altKey) return;
    if(e.key==='n'||e.key==='j') select(at+1);
    else if(e.key==='p'||e.key==='k') select(at-1);
    else if(e.key==='i') document.getElementById('infobtn').click();
    else if(e.key==='f') fmtbtn.click();
  });
  var first=links.findIndex(function(a){return !a.classList.contains(fmtOn?'clean':'clean0')});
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
/// Formatting changes ([`Change::is_formatting`]) sit behind a toggle;
/// `show_formats` is its first state. `cmp` should be listed with
/// formatting, or the toggle has nothing to show.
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
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>xldif — {}</title><style>{STYLE}</style></head><body class=\"only{}\">",
        esc(&title),
        if show_formats { " fmt" } else { "" }
    );
    let s = &cmp.summary;
    let _ = write!(out, "<div class=\"bar\"><h1>{}</h1><div class=\"chips\">", esc(&title));
    // A sheet whose only changes are formatting is the same without them.
    // One whose other changes the listing left out is not.
    let only_formatting = |sheet: &SheetComparison| {
        let name = sheet.other.as_ref().or(sheet.base.as_ref());
        sheet.status == Status::Changed
            && !sheet.renamed
            && !sheet.moved
            && sheet.changes.iter().all(Change::is_formatting)
            && name.is_none_or(|n| !cmp.omitted.contains_key(n))
    };
    let plain_changed = s.sheets_changed - cmp.sheets.iter().filter(|x| only_formatting(x)).count();
    let both = |n: usize, label: &str, class: &str| {
        if n > 0 { format!("<span class=\"{class}\">{n} {label}</span>") } else { String::new() }
    };
    out.push_str(&both(s.sheets_changed, "sheets changed", "wf"));
    out.push_str(&both(plain_changed, "sheets changed", "nf"));
    let chips = [
        (s.rows_only_other, "rows added"),
        (s.rows_only_base, "rows removed"),
        (s.rows_moved, "rows moved"),
        (s.columns_only_other + s.columns_only_base, "columns added or removed"),
        (s.value, "values"),
        (s.formula, "formulas"),
        (s.objects, "objects"),
    ];
    for (n, label) in chips.iter().filter(|(n, _)| *n > 0) {
        let _ = write!(out, "<span>{n} {label}</span>");
    }
    out.push_str(&both(s.format, "formats", "wf"));
    out.push_str("</div><div class=\"ctl\"><button id=\"prev\" title=\"previous change (p or k)\"><kbd>P</kbd>◀ prev</button><span id=\"at\"></span><button id=\"next\" title=\"next change (n or j)\">next ▶<kbd>N</kbd></button><label><input type=\"checkbox\" id=\"only\" checked> changes only</label><button id=\"fmtbtn\" title=\"show or hide formatting changes (f)\">formats<kbd>F</kbd></button><button id=\"tocbtn\">sheets</button><button id=\"infobtn\" title=\"show or hide details (i)\">details<kbd>I</kbd></button></div>");
    out.push_str("<div class=\"legend\"><span><i style=\"background:var(--del)\"></i>base / removed</span><span><i style=\"background:var(--ins)\"></i>other / added</span><span><i style=\"background:var(--mov)\"></i>moved</span><span><i style=\"box-shadow:inset 0 0 0 2px var(--fx)\"></i>formula</span><span class=\"wf\"><i style=\"outline:1px dashed #b45309\"></i>format</span></div></div>");

    if !warnings.is_empty() {
        out.push_str("<div class=\"warn\">");
        for w in warnings {
            let _ = write!(out, "<p><b>{}</b> {}</p>", esc(w.code), esc(&w.message));
        }
        out.push_str("</div>");
    }

    out.push_str("<div class=\"main\"><nav id=\"toc\">");
    for sheet in &cmp.sheets {
        let name = match (&sheet.base, &sheet.other) {
            (Some(b), Some(o)) if b != o => format!("{b} → {o}"),
            (Some(n), _) | (None, Some(n)) => n.clone(),
            _ => String::new(),
        };
        let count = match sheet.status {
            Status::OnlyBase => "removed".to_owned(),
            Status::OnlyOther => "added".to_owned(),
            _ => format!(
                "<i class=\"wf\">{}</i><i class=\"nf\">{}</i>",
                sheet.changes.len(),
                sheet.changes.iter().filter(|c| !c.is_formatting()).count()
            ),
        };
        // `clean`: no changes with formatting shown; `clean0`: none without.
        let clean = match (sheet.status == Status::Same, sheet.status == Status::Same || only_formatting(sheet)) {
            (true, _) => " class=\"clean clean0\"",
            (false, true) => " class=\"clean0\"",
            (false, false) => "",
        };
        let _ = write!(out, "<a href=\"#\"{clean}><span>{}</span><b>{count}</b></a>", esc(&name));
    }
    if !cmp.objects.is_empty() {
        let _ = write!(
            out,
            "<p style=\"padding:4px 8px;color:var(--muted)\">{} workbook change(s): see details</p>",
            cmp.objects.len()
        );
    }
    out.push_str("</nav><div class=\"work\">");
    let _ = write!(
        out,
        "<div class=\"names\"><div class=\"b\"><small>BASE</small>{}</div><div class=\"o\"><small>OTHER</small>{}</div></div>",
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
    out.push_str("<div id=\"info\"></div></div></div>");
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
    use crate::textdiff::Marker;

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
            expected: None,
            labels: None,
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
        assert_eq!((&marks["1.1"].base, &marks["1.1"].other), (&vec![(24, 28)], &vec![(24, 30)]));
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
