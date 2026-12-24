//! The changes of one sheet pair's cells, rows, and columns: values and
//! formulas on paired cells, and one-sided and moved rows and columns.

use std::collections::HashMap;

use dif_core::align::fnv;

use super::axis::Aligned;
use super::grid::{Grid, numeric_text, value_bytes};
use super::{Change, CompareOptions, Kind, Location, Place, Property, Status};
use crate::carry::Carry;
use crate::cellref::{MAX_COL, Range, cell_name, col_name};
use crate::formula::{self, Token};
use crate::limits::{MAX_SHOWN, cut};
use crate::model::{Formula, FormulaKind, Value, Workbook};
use crate::numfmt::Formats;
use crate::views::json_value;

pub(super) fn same_value(a: &Value, b: &Value, tolerance: f64) -> bool {
    match (a, b) {
        // Values are finite, so a zero tolerance means exact equality.
        (Value::Number(x), Value::Number(y)) => (x - y).abs() <= tolerance,
        (Value::Text(x), Value::Empty) | (Value::Empty, Value::Text(x)) => x.is_empty(),
        _ => a == b,
    }
}

/// What one paired cell's formulas amount to.
pub(super) enum FormulaDiff {
    Same,
    /// Different text, but only by Excel's adjustment for the alignment,
    /// and every reference still reads something.
    Adjusted,
    Changed {
        /// The base formula adjusted, for display when it differs from
        /// the base text; the other text when the adjustment is all there
        /// is and a reference was lost in it.
        expected: Option<String>,
        /// The adjusted base formula as it reads in the other cell,
        /// position-free; part of what folding compares.
        moved: Option<Vec<Token>>,
        base: Option<String>,
        other: Option<String>,
        /// The cells the two fill, when these are not the same: an array
        /// formula fills more than its own.
        array: Option<Property>,
    },
}

/// The cells an array formula or a data table fills. A formula of another kind
/// fills its own cell, and one entered as an array there does not work the
/// same: it reads whole ranges where the other takes one cell of each.
fn filled(f: &Formula) -> Option<Range> {
    let of_array = matches!(f.kind, FormulaKind::Array | FormulaKind::DataTable);
    f.range.as_deref().filter(|_| of_array).and_then(Range::parse)
}

fn array_tokens(range: Range) -> Vec<Token> {
    formula::tokenize(&range.name())
}

/// How the cells two formulas fill differ, once the base ones are carried to
/// the other workbook. Two that spill fill what their results need, which the
/// values say. One that was entered as an array and one that spills fill the
/// same cells when they fill as many, also where a row was inserted among them,
/// which would have stretched a range.
fn array_range(fb: &Formula, fo: &Formula, carry: Carry<'_>) -> Option<Property> {
    let ranges = [fb, fo].map(filled);
    let size = |r: Range| (r.last_row - r.first_row, r.last_col - r.first_col);
    let same = match ranges {
        [Some(from), Some(to)] => {
            fb.spills && fo.spills || (fb.spills || fo.spills) && size(from) == size(to) || {
                let to = array_tokens(to);
                formula::same(&carry.follow(&array_tokens(from), &to), &to)
            }
        }
        [from, to] => from == to,
    };
    let [base, other] = ranges.map(|r| r.map_or_else(|| "none".to_owned(), |r| r.name()));
    (!same).then(|| Property::new("arrayRange", base, other))
}

pub(super) fn diff_formulas(fb: Option<&Formula>, fo: Option<&Formula>, carry: Carry<'_>) -> FormulaDiff {
    fn usable(f: Option<&Formula>) -> Option<&Formula> {
        f.filter(|f| !f.text.is_empty())
    }
    let text = |f: Option<&Formula>| f.map(|f| f.text.clone());
    match (usable(fb), usable(fo)) {
        (None, None) => FormulaDiff::Same,
        (b, o) if b.is_none() || o.is_none() => {
            FormulaDiff::Changed { expected: None, moved: None, base: text(b), other: text(o), array: None }
        }
        (Some(fb), Some(fo)) => {
            let (stored, to) = (formula::tokenize(&fb.text), formula::tokenize(&fo.text));
            // External workbooks are numbered per workbook and sheets can be
            // renamed, so the base formula is read under the other
            // workbook's names first.
            let read = carry.naming.read(&stored);
            // The adjusted base formula is what the other side should read.
            let moved = carry.follow(&read, &to);
            let adjusted = formula::same(&moved, &to);
            let array = array_range(fb, fo, carry);
            // A reference that the adjustment lost is a change nobody typed,
            // but the formula is broken by it.
            if adjusted && array.is_none() && !formula::loses(&read, &moved) {
                // Another number for a link is no change to the text a person
                // sees; another name for a sheet is one Excel made.
                if formula::same(&carry.naming.relink(&stored), &to) {
                    FormulaDiff::Same
                } else {
                    FormulaDiff::Adjusted
                }
            } else {
                let expected = || if adjusted { fo.text.clone() } else { carry.naming.written(&moved) };
                let expected = (!formula::same(&moved, &stored)).then(expected);
                let (base, other) = (text(Some(fb)), text(Some(fo)));
                FormulaDiff::Changed { expected, moved: Some(moved), base, other, array }
            }
        }
        _ => unreachable!("every combination is covered above"),
    }
}

/// A formula change before folding: where it is and its position-free forms.
pub(super) struct FormulaEdit {
    pub(super) rb: u32,
    pub(super) cb: u32,
    pub(super) ro: u32,
    pub(super) co: u32,
    /// Index of the row pair, so "neighbouring" follows the alignment.
    pub(super) k: usize,
    /// On a moved row; such edits never fold with others.
    pub(super) moved: bool,
    pub(super) status: Status,
    pub(super) base: Option<String>,
    pub(super) other: Option<String>,
    pub(super) expected: Option<String>,
    pub(super) array: Option<Property>,
    /// The base, the other, and the adjusted base formula, each hashed in the
    /// form it has relative to its cell; an absent one as the empty form. The
    /// first two are hashed with the cells they fill as an array.
    pub(super) shape: [u64; 3],
}

/// What every sheet pair's comparison reads besides its own grids and
/// [`Carry`].
pub(super) struct Shared<'a> {
    pub(super) options: CompareOptions,
    /// The base and other workbooks' number formats.
    pub(super) formats: (Formats<'a>, Formats<'a>),
    /// When the workbooks use different date systems: what to add to each
    /// side's serials to put them on one scale.
    pub(super) date_offsets: Option<(f64, f64)>,
}

/// What to add to a workbook's date serials to get 1900-system serials: the
/// 1904 system counts from 1904-01-01, which is 1,462 in the 1900 system.
pub(super) fn date_offset(book: &Workbook) -> f64 {
    if book.date1904 { 1462.0 } else { 0.0 }
}

pub(super) fn sheet_changes(
    id: &str,
    gb: &Grid,
    go: &Grid,
    al: &Aligned,
    carry: Carry<'_>,
    shared: &Shared,
) -> (Vec<Change>, usize, usize) {
    let Shared { options, formats, .. } = shared;
    let (col_al, row_al) = (&al.cols, &al.rows);
    let mut changes = Vec::new();
    for &c in &col_al.lone_base {
        changes.push(axis_change(id, Kind::Column, Status::OnlyBase, Some(c), None));
    }
    for &c in &col_al.lone_other {
        changes.push(axis_change(id, Kind::Column, Status::OnlyOther, None, Some(c)));
    }
    for &(cb, co) in &col_al.moves {
        changes.push(axis_change(id, Kind::Column, Status::Moved, Some(cb), Some(co)));
    }

    for &r in &row_al.lone_base {
        changes.push(row_change(id, Status::OnlyBase, Some(r), None));
    }
    for &r in &row_al.lone_other {
        changes.push(row_change(id, Status::OnlyOther, None, Some(r)));
    }
    for &(rb, ro) in &row_al.moves {
        changes.push(row_change(id, Status::Moved, Some(rb), Some(ro)));
    }

    // Visit populated cells only: a sparse sheet's paired rows times paired
    // columns can be billions of empty combinations.
    let to_other: HashMap<u32, u32> = col_al.pairs.iter().chain(&col_al.moves).copied().collect();
    let to_base: HashMap<u32, u32> = col_al.pairs.iter().chain(&col_al.moves).map(|&(b, o)| (o, b)).collect();
    let mut edits: Vec<FormulaEdit> = Vec::new();
    let mut adjusted = 0;
    // From here on, until the formula changes: the value changes, and the cells
    // of each of them on each side.
    let first_value = changes.len();
    let mut places = [Vec::new(), Vec::new()];
    // Moved rows get indexes far past the ordered pairs, so folding never
    // treats the last paired row and the first moved row as neighbours.
    let ordered = row_al.pairs.iter().enumerate();
    let moved = row_al.moves.iter().enumerate().map(|(i, m)| (row_al.pairs.len() + 1 + 2 * i, m));
    for (k, &(rb, ro)) in ordered.chain(moved) {
        let from_base = gb.row_cells(rb).iter().filter_map(|c| to_other.get(&c.col).map(|&co| (c.col, co)));
        let from_other = go
            .row_cells(ro)
            .iter()
            .filter_map(|c| to_base.get(&c.col).map(|&cb| (cb, c.col)))
            .filter(|&(cb, _)| gb.cell(rb, cb).is_none());
        let cols: Vec<(u32, u32)> = from_base.chain(from_other).collect();
        for (cb, co) in cols {
            let (cell_b, cell_o) = (gb.cell(rb, cb), go.cell(ro, co));
            let (fb, fo) = (cell_b.and_then(|c| c.formula.as_ref()), cell_o.and_then(|c| c.formula.as_ref()));
            match diff_formulas(fb, fo, carry) {
                FormulaDiff::Same => {}
                FormulaDiff::Adjusted => adjusted += 1,
                FormulaDiff::Changed { expected, moved, base, other, array } => {
                    let form = |tokens: Option<&[Token]>, f: Option<&Formula>, r: u32, c: u32| {
                        let array = f.and_then(filled).map(array_tokens);
                        let forms = [tokens, array.as_deref()]
                            .map(|t| t.map(|t| formula::relative_form(t, r, c)).unwrap_or_default());
                        fnv(&forms.each_ref().map(String::as_bytes))
                    };
                    let [from, to] = [&base, &other].map(|f| f.as_deref().map(formula::tokenize));
                    edits.push(FormulaEdit {
                        rb,
                        cb,
                        ro,
                        co,
                        k,
                        moved: k > row_al.pairs.len(),
                        status: match (&base, &other) {
                            (None, _) => Status::OnlyOther,
                            (_, None) => Status::OnlyBase,
                            _ => Status::Changed,
                        },
                        shape: [
                            form(from.as_deref(), fb, rb, cb),
                            form(to.as_deref(), fo, ro, co),
                            form(moved.as_deref(), None, ro, co),
                        ],
                        base,
                        other,
                        expected,
                        array,
                    });
                }
            }

            let vb = cell_b.map_or(&Value::Empty, |c| &c.value);
            let vo = cell_o.map_or(&Value::Empty, |c| &c.value);
            // Under different date systems the same date has two serials,
            // so two date cells compare by the date they show, and their
            // difference is in days on one scale. A time of day alone
            // (`06:00:00`, no date part) is the same serial in both systems.
            // (Alignment still reads the serials: see `value_bytes`.)
            let days_apart = shared.date_offsets.and_then(|(ob, oo)| {
                let (Value::Number(x), Value::Number(y)) = (vb, vo) else { return None };
                let shown_b = formats.0.iso_date(cell_b?.style, vb)?;
                let shown_o = formats.1.iso_date(cell_o?.style, vo)?;
                let on_one_scale = |shown: &str, v: f64, offset: f64| if shown.contains('-') { v + offset } else { v };
                let days = on_one_scale(&shown_o, *y, oo) - on_one_scale(&shown_b, *x, ob);
                // Adding the offset rounds in the last binary place: under
                // a ten-thousandth of a second, the serials are the same.
                Some(if days.abs() < 1e-9 { 0.0 } else { days })
            });
            let same = match days_apart {
                Some(days) => days.abs() <= options.tolerance,
                None => same_value(vb, vo, options.tolerance),
            };
            if same {
                continue;
            }
            let status = match (value_bytes(vb, 0.0), value_bytes(vo, 0.0)) {
                (None, _) => Status::OnlyOther,
                (_, None) => Status::OnlyBase,
                _ => Status::Changed,
            };
            let delta = match (vb, vo) {
                _ if days_apart.is_some() => days_apart,
                (Value::Number(x), Value::Number(y)) => Some(y - x),
                (Value::Text(x), Value::Text(y)) => numeric_text(x).zip(numeric_text(y)).map(|(x, y)| y - x),
                _ => None,
            };
            places[0].push((rb, cb));
            places[1].push((ro, co));
            changes.push(Change {
                id: format!("{id}:value:{}:{}", cell_name(rb, cb), cell_name(ro, co)),
                kind: Kind::Value,
                status,
                base: Some(cell_location((rb, cb), vb, cell_b.map_or(0, |c| c.style), &formats.0)),
                other: Some(cell_location((ro, co), vo, cell_o.map_or(0, |c| c.style), &formats.1)),
                delta,
                computed: fb.is_some() || fo.is_some(),
                expected: None,
                properties: Vec::new(),
            });
        }
    }
    // Besides a cell with a formula, Excel fills those of an array formula or a
    // data table. One of them on either side is enough: where it went away, a
    // formula change says so.
    let values = &mut changes[first_value..];
    for (grid, places) in [gb, go].into_iter().zip(&places) {
        let filled = covered(&array_ranges(grid), places);
        values.iter_mut().zip(filled).for_each(|(change, filled)| change.computed |= filled);
    }
    // A pivot table fills cells too, but nothing says when one goes away. So
    // the value on each side has to be in one: otherwise somebody typed it.
    let [base, other] = [(gb, &places[0]), (go, &places[1])].map(|(g, places)| covered(&g.sheet.pivots, places));
    for (change, (base, other)) in values.iter_mut().zip(base.into_iter().zip(other)) {
        change.computed |= match change.status {
            Status::OnlyBase => base,
            Status::OnlyOther => other,
            _ => base && other,
        };
    }
    let computed = values.iter().filter(|change| change.computed).count();
    changes.extend(fold_formula_edits(id, edits));
    changes.sort_by_key(order_key);
    (changes, adjusted, computed)
}

/// The ranges of a sheet's array formulas and data tables, whose cells hold
/// what Excel calculated and not a formula of their own. A single-cell array is
/// left out: its one cell carries the formula itself.
fn array_ranges(g: &Grid) -> Vec<Range> {
    g.sheet
        .cells()
        .filter_map(|(_, c)| c.formula.as_ref())
        .filter(|f| matches!(f.kind, FormulaKind::Array | FormulaKind::DataTable))
        .filter_map(|f| f.range.as_deref().and_then(Range::parse))
        .filter(|r| (r.first_row, r.first_col) != (r.last_row, r.last_col))
        .collect()
}

/// Which of the cells, each a row and a column, are in one of the ranges. Goes
/// down the sheet once, so that many cells and many ranges cost no more than
/// sorting them.
fn covered(ranges: &[Range], cells: &[(u32, u32)]) -> Vec<bool> {
    let mut out = vec![false; cells.len()];
    if ranges.is_empty() {
        return out;
    }
    // On each row the ranges that end above it go before those that start.
    let ends = ranges.iter().map(|r| (r.last_row + 1, -1, r));
    let mut edges: Vec<(u32, i32, &Range)> = ranges.iter().map(|r| (r.first_row, 1, r)).chain(ends).collect();
    edges.sort_unstable_by_key(|&(row, step, _)| (row, step));
    let mut edges = edges.into_iter().peekable();
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_unstable_by_key(|&i| cells[i]);
    // How many more ranges start than end at each column, on the row looked at,
    // as a Fenwick tree: its sum up to a column is how many ranges cover it.
    let mut open = vec![0i32; MAX_COL as usize + 2];
    for i in order {
        let (row, col) = cells[i];
        while let Some((_, step, r)) = edges.next_if(|edge| edge.0 <= row) {
            for (col, step) in [(r.first_col, step), (r.last_col + 1, -step)] {
                let mut at = col as usize;
                while at < open.len() {
                    open[at] += step;
                    at += at & at.wrapping_neg();
                }
            }
        }
        let mut at = col as usize;
        let mut covering = 0;
        while at > 0 {
            covering += open[at];
            at &= at - 1;
        }
        out[i] = covering > 0;
    }
    out
}

/// One formula change filled over a block of cells: the edit in its first
/// cell, and how many rows and columns the block has.
struct Filled {
    first: FormulaEdit,
    rows: u32,
    cols: u32,
}

impl Filled {
    /// Whether `next` starts with the same change this many rows and columns
    /// after this one's first cell, on both sides: only then does a block
    /// over the two cover exactly the changed cells.
    fn goes_on_in(&self, next: &Self, rows: u32, cols: u32) -> bool {
        let (a, b) = (&self.first, &next.first);
        !a.moved
            && !b.moved
            && b.k == a.k + rows as usize
            && (b.rb, b.ro) == (a.rb + rows, a.ro + rows)
            && (b.cb, b.co) == (a.cb + cols, a.co + cols)
            && b.status == a.status
            && b.shape == a.shape
    }
}

/// Folds formula edits that are the same change filled down or across:
/// neighbouring cells whose base, other, and adjusted formulas have the same
/// position-free form. Down columns first, then columns whose edits are on
/// the same rows join, so a fold is always a block.
fn fold_formula_edits(id: &str, edits: Vec<FormulaEdit>) -> Vec<Change> {
    let mut blocks: Vec<Filled> = edits.into_iter().map(|first| Filled { first, rows: 1, cols: 1 }).collect();
    blocks.sort_by_key(|x| (x.first.cb, x.first.k));
    blocks.dedup_by(|next, last| {
        let joins = last.goes_on_in(next, last.rows, 0);
        if joins {
            last.rows += next.rows;
        }
        joins
    });
    blocks.sort_by_key(|x| (x.first.k, x.rows, x.first.cb));
    blocks.dedup_by(|next, last| {
        let joins = last.rows == next.rows && last.goes_on_in(next, 0, last.cols);
        if joins {
            last.cols += next.cols;
        }
        joins
    });
    let change = |Filled { first, rows, cols }: Filled| {
        // The first cell, or all of them as a block.
        let place = |row: u32, col: u32| {
            Place::block(Range { first_row: row, first_col: col, last_row: row + rows - 1, last_col: col + cols - 1 })
        };
        let (base, other) = (place(first.rb, first.cb), place(first.ro, first.co));
        let reference = |place: &Place| place.reference().unwrap_or_default();
        Change {
            id: format!("{id}:formula:{}:{}", reference(&base), reference(&other)),
            kind: Kind::Formula,
            status: first.status,
            base: Some(Location { place: base, formula: first.base, ..Location::default() }),
            other: Some(Location { place: other, formula: first.other, ..Location::default() }),
            delta: None,
            computed: false,
            expected: first.expected,
            properties: first.array.into_iter().collect(),
        }
    };
    blocks.into_iter().map(change).collect()
}

pub(super) fn cell_location((row, col): (u32, u32), v: &Value, style: u32, formats: &Formats) -> Location {
    let kind = (!matches!(v, Value::Empty)).then(|| v.type_name());
    Location {
        place: Place::Cell { row, col },
        kind,
        value: json_value(v),
        display: formats.display(style, v).map(|shown| cut(&shown, MAX_SHOWN).into_owned()),
        date: formats.iso_date(style, v),
        ..Location::default()
    }
}

pub(super) fn axis_change(id: &str, kind: Kind, status: Status, base: Option<u32>, other: Option<u32>) -> Change {
    let reference = |x: Option<u32>| x.map_or_else(|| "-".to_owned(), col_name);
    let loc = |c: Option<u32>| c.map(|c| Location { place: Place::column(c), ..Location::default() });
    Change {
        id: format!("{id}:{}:{}:{}", kind.as_str(), reference(base), reference(other)),
        kind,
        status,
        base: loc(base),
        other: loc(other),
        delta: None,
        computed: false,
        expected: None,
        properties: Vec::new(),
    }
}

pub(super) fn row_change(id: &str, status: Status, base: Option<u32>, other: Option<u32>) -> Change {
    let reference = |x: Option<u32>| x.map_or_else(|| "-".to_owned(), |r| r.to_string());
    let loc = |r: Option<u32>| r.map(|r| Location { place: Place::row(r), ..Location::default() });
    Change {
        id: format!("{id}:row:{}:{}", reference(base), reference(other)),
        kind: Kind::Row,
        status,
        base: loc(base),
        other: loc(other),
        delta: None,
        computed: false,
        expected: None,
        properties: Vec::new(),
    }
}

/// Columns first, then rows and values by position on the other side (the
/// base side for removals).
pub(super) fn order_key(c: &Change) -> (u8, u32, u32, u8) {
    let parse = |l: &Option<Location>| -> (u32, u32) {
        let Some(l) = l else { return (u32::MAX, u32::MAX) };
        match &l.place {
            Place::Cell { row, col } => (*row, *col),
            Place::Block(range) => (range.first_row, range.first_col),
            Place::Rows { first, .. } => (*first, 0),
            Place::Columns { first, .. } => (0, *first),
            Place::Ranges(_) | Place::Nowhere => (0, 0),
        }
    };
    let (r, col) = if c.other.is_some() { parse(&c.other) } else { parse(&c.base) };
    (
        u8::from(c.kind != Kind::Column),
        r,
        col,
        u8::from(matches!(c.kind, Kind::Value | Kind::Formula)) + u8::from(c.kind == Kind::Value),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_in_a_range_are_those_that_looking_at_each_range_finds() {
        let mut seed = 7u32;
        let mut below = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            1 + (seed >> 16) % n
        };
        for count in [0, 1, 2, 5, 12] {
            for _ in 0..200 {
                let range = |(row, col, rows, cols)| Range {
                    first_row: row,
                    first_col: col,
                    last_row: row + rows - 1,
                    last_col: col + cols - 1,
                };
                let ranges: Vec<Range> =
                    (0..count).map(|_| range((below(12), below(12), below(4), below(4)))).collect();
                let cells: Vec<(u32, u32)> = (0..20).map(|_| (below(16), below(16))).collect();
                let each = |&(row, col): &(u32, u32)| ranges.iter().any(|r| r.contains(row, col));
                assert_eq!(
                    covered(&ranges, &cells),
                    cells.iter().map(each).collect::<Vec<_>>(),
                    "{ranges:?} {cells:?}"
                );
            }
        }
        // The last cell of a sheet, and a range that covers all of it.
        let corner = (crate::cellref::MAX_ROW, MAX_COL);
        let all = Range { first_row: 1, first_col: 1, last_row: corner.0, last_col: corner.1 };
        assert_eq!(covered(&[all, Range::cell(1, 1)], &[corner, (1, 1), (1, 2)]), [true; 3]);
    }
}
