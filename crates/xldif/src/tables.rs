//! Excel tables (`xl/tables/*.xml`): read from their parts, paired across a
//! sheet pair, and compared.
//!
//! Seen in 15 tables Excel saved: the attributes `name`, `displayName`, and
//! `ref` of the `<table>`; the `name` of each `<tableColumn>` and its
//! `<calculatedColumnFormula>`, whose relative references were written for the
//! first row under the header in every one that had some; and
//! `<tableStyleInfo>` with its name and four marks. None of them had a totals
//! row, or lacked a header row or a style: `totalsRowCount`, `headerRowCount`,
//! and `totalsRowFunction` are from ECMA-376 (Part 1, 18.5.1).
//!
//! Not compared are a totals row's labels and formulas, which its cells have
//! too, whether a column's formula is an array (its cells say so), the criteria
//! of the table's filter, the formats the table gives to new cells, and what a
//! style of the workbook's own looks like.

use std::collections::{HashMap, HashSet};

use dif_core::xml::{Event, Parser};

use crate::Error;
use crate::carry::Carry;
use crate::cellref::Range;
use crate::common::{BASE, Common, Covers, OTHER};
use crate::diff::{Axis, Change, Kind, Location, Place, Property, Status};
use crate::diff_objects::{change, covers, object_ranges, one_sided};
use crate::diff_rules::{filled, overlapping, ranges_name};
use crate::formula::{self, Token};
use crate::limits::{Budget, MAX_NAME, MAX_SHOWN, apart, cut, short};
use crate::model::{Sheet, Workbook};
use crate::xstring::decode_xstring;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// What formulas call it (`Sales[Amount]`). No two tables of a workbook
    /// have one name, whatever its case.
    pub name: String,
    /// With its header and totals row.
    pub range: Range,
    pub header_row: bool,
    pub totals_row: bool,
    pub columns: Vec<Column>,
    /// The style's name and what of the table it marks, or `none`.
    pub style: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The function of its cell in the totals row (`sum`), when it has one. A
    /// table whose totals row was turned off may keep it.
    pub total: Option<String>,
    /// The formula Excel fills into the column's new cells.
    pub formula: Option<String>,
}

fn truthy(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true"))
}

/// Reads a table's part: nothing without a name or a range, for then no formula
/// can name the table and nothing says where it is.
pub(crate) fn read(text: &str, part: &str, budget: &mut Budget) -> Result<Option<Table>, Error> {
    let mut p = Parser::new(text, part);
    let root = p.root(&["table"])?;
    let name = root.attr("displayName").or_else(|| root.attr("name")).filter(|name| !name.is_empty());
    let (Some(name), Some(range)) = (name, root.attr("ref").and_then(Range::parse)) else {
        // Whether the part is damaged is looked at all the same.
        while p.next()? != Event::Eof {}
        return Ok(None);
    };
    let rows = |attr: &str, unsaid: bool| root.attr(attr).map_or(unsaid, |count| count.trim() != "0");
    let mut table = Table {
        name: short(format_args!("a table's name in {part}"), name, MAX_NAME)?,
        range,
        header_row: rows("headerRowCount", true),
        totals_row: rows("totalsRowCount", false),
        columns: Vec::new(),
        style: "none".to_owned(),
    };
    loop {
        match p.next()? {
            Event::Start(e) => match e.name.as_str() {
                "tableColumn" => {
                    budget.take()?;
                    let name = decode_xstring(e.attr("name").unwrap_or_default());
                    let total = e.attr("totalsRowFunction").filter(|&total| total != "none").map(str::to_owned);
                    table.columns.push(Column { name, total, formula: None });
                }
                "calculatedColumnFormula" => {
                    let formula = p.text_until_end(&[])?;
                    if let Some(column) = table.columns.last_mut() {
                        column.formula = Some(formula);
                    }
                }
                // The marks say nothing without a style.
                "tableStyleInfo" => {
                    if let Some(name) = e.attr("name").filter(|name| !name.is_empty()) {
                        let marks = [
                            ("showFirstColumn", ", first column"),
                            ("showLastColumn", ", last column"),
                            ("showRowStripes", ", row stripes"),
                            ("showColumnStripes", ", column stripes"),
                        ];
                        let marked = marks.iter().filter(|(attr, _)| truthy(e.attr(attr))).map(|(_, mark)| *mark);
                        let name = short(format_args!("a table style's name in {part}"), name, MAX_NAME)?;
                        table.style = marked.fold(name, |style, mark| style + mark);
                    }
                    p.skip_element()?;
                }
                "tableColumns" => {}
                _ => p.skip_element()?,
            },
            Event::Eof => return Ok(Some(table)),
            _ => {}
        }
    }
}

impl Table {
    /// The rows between the header and the totals row.
    fn data_rows(&self) -> (u32, u32) {
        let first = self.range.first_row + u32::from(self.header_row);
        (first, (self.range.last_row - u32::from(self.totals_row)).max(first))
    }

    /// Its columns with where they are on the sheet.
    fn placed(&self) -> impl Iterator<Item = (u32, &Column)> {
        (self.range.first_col..=self.range.last_col).zip(&self.columns)
    }

    /// The function of a column's total. In a totals row that is not there it
    /// says nothing.
    fn total<'a>(&self, column: &'a Column) -> Option<&'a String> {
        column.total.as_ref().filter(|_| self.totals_row)
    }

    /// What a column says besides its cells.
    fn describe(&self, column: &Column) -> String {
        let formula = column.formula.as_ref().map(|f| format!(" = {f}")).unwrap_or_default();
        let total = self.total(column).map(|t| format!(" (total: {t})")).unwrap_or_default();
        format!("{}{formula}{total}", column.name)
    }

    fn location(&self) -> Location {
        let columns: Vec<String> = self.columns.iter().map(|column| self.describe(column)).collect();
        let text = format!("{}: {}", self.name, columns.join(", "));
        let text = Some(cut(&text, MAX_SHOWN).into_owned());
        Location { place: Place::Ranges(vec![self.range]), text, ..Location::default() }
    }
}

/// The most pairs of tables of both sides that share a cell which are looked at.
/// Excel lets no two tables of a sheet share one, so that only a damaged or
/// hostile file has as many.
const MAX_SHARED: usize = 1 << 16;

/// The names, in lower case, of the tables that only one of the two workbooks
/// has: those that were added, removed, or renamed.
pub(crate) fn lone_names(base: &Workbook, other: &Workbook) -> HashSet<String> {
    let [base, other] = [base, other].map(|book| {
        let tables = book.sheets.iter().flat_map(|sheet| &sheet.tables);
        tables.map(|table| table.name.to_lowercase()).collect::<HashSet<_>>()
    });
    base.symmetric_difference(&other).cloned().collect()
}

/// The tables of a sheet pair that are one table, by their places on each side:
/// those of one name, and then of those whose name is `lone` the ones on the
/// same cells. A table that was made larger or smaller as it was renamed has at
/// least half the cells of the smaller of the two still. When there are too many
/// to look at, none was renamed.
pub(crate) fn paired(sheets: [&Sheet; 2], (rows, cols): (&Axis, &Axis), lone: &HashSet<String>) -> Vec<(usize, usize)> {
    let [base, other] = sheets.map(|sheet| &sheet.tables[..]);
    let by_name: HashMap<String, usize> = other.iter().zip(0..).map(|(t, j)| (t.name.to_lowercase(), j)).collect();
    let mut pairs: Vec<(usize, usize)> =
        base.iter().zip(0..).filter_map(|(t, i)| Some((i, *by_name.get(&t.name.to_lowercase())?))).collect();
    let renamed = |tables: &[Table]| -> Vec<usize> {
        (0..tables.len()).filter(|&i| lone.contains(&tables[i].name.to_lowercase())).collect()
    };
    let renamed = [renamed(base), renamed(other)];
    if renamed.iter().any(Vec::is_empty) {
        return pairs;
    }
    let ranges = sheets.map(object_ranges);
    let common = Common::new(rows, cols, [&ranges[BASE], &ranges[OTHER]]);
    let size = |r: &Range| u64::from(r.last_row - r.first_row + 1) * u64::from(r.last_col - r.first_col + 1);
    // The cells of each, in pieces: whose they are, and which.
    let mut pieces: Vec<(usize, usize, Range)> = Vec::new();
    let mut sizes: [HashMap<usize, u64>; 2] = Default::default();
    for side in [BASE, OTHER] {
        for &table in &renamed[side] {
            if let Some(Covers::Cells(cells)) = common.covers(side, &[sheets[side].tables[table].range]) {
                sizes[side].insert(table, cells.iter().map(size).sum());
                pieces.extend(cells.into_iter().map(|r| (side, table, r)));
            }
        }
    }
    // How many cells two tables share, and the first of them.
    let mut shared: HashMap<(usize, usize), (u64, (u32, u32))> = HashMap::new();
    let looked_at_all = overlapping(pieces.iter().map(|piece| piece.2).enumerate().collect(), |a, b| {
        if shared.len() > MAX_SHARED {
            return;
        }
        let ((BASE, i, r), (OTHER, j, s)) = (pieces[a], pieces[b]) else { return };
        let first = (r.first_row.max(s.first_row), r.first_col.max(s.first_col));
        let last = (r.last_row.min(s.last_row), r.last_col.min(s.last_col));
        let both = Range { first_row: first.0, first_col: first.1, last_row: last.0, last_col: last.1 };
        let found = shared.entry((i, j)).or_insert((0, first));
        *found = (found.0 + size(&both), found.1.min(first));
    });
    if !looked_at_all || shared.len() > MAX_SHARED {
        return pairs;
    }
    shared.retain(|(i, j), (cells, _)| *cells * 2 >= sizes[BASE][i].min(sizes[OTHER][j]));
    // Those with the most in common first. Tables don't overlap, so no two
    // pairs share the same first cell.
    let mut shared: Vec<_> = shared.into_iter().collect();
    shared.sort_unstable_by_key(|&(pair, (cells, first))| (std::cmp::Reverse(cells), first, pair));
    let mut done: [HashSet<usize>; 2] = Default::default();
    for ((i, j), _) in shared {
        if !done[BASE].contains(&i) && !done[OTHER].contains(&j) {
            done[BASE].insert(i);
            done[OTHER].insert(j);
            pairs.push((i, j));
        }
    }
    pairs
}

/// The changes of a sheet pair's tables, paired by [`paired`]. One that only
/// one side has is listed even on inserted or deleted rows, as a comment is:
/// formulas can name it, which the rows don't say.
pub(crate) fn changes(
    id: &str,
    sheets: [&Sheet; 2],
    pairs: &[(usize, usize)],
    carry: Carry<'_>,
    common: &Common,
) -> Vec<Change> {
    let tables = sheets.map(|sheet| &sheet.tables[..]);
    let ranges = tables.map(|tables| tables.iter().map(|t| t.range).collect::<Vec<_>>());
    let covers = covers(common, [&ranges[BASE], &ranges[OTHER]]);
    let mut out = Vec::new();
    for &(i, j) in pairs {
        let (was, now) = (&tables[BASE][i], &tables[OTHER][j]);
        let (on, on_now) = (&covers[BASE][i], &covers[OTHER][j]);
        let same_cells = match (on, on_now) {
            // It may have taken in a row that somebody typed under it.
            (Covers::Cells(_), Covers::Cells(_)) => {
                on == on_now || common.has_typed() && common.agree([&[was.range], &[now.range]]) == Some(true)
            }
            (Covers::Nothing, Covers::Nothing) => was.range == now.range,
            _ => on == on_now,
        };
        // Where the cells it had are now, if they are there.
        let had = || match on {
            Covers::Cells(cells) => {
                common.written(cells).map_or_else(|| was.range.name(), |ranges| ranges_name(&ranges))
            }
            _ => format!("{} (gone)", was.range.name()),
        };
        // A row at its end that was typed over is a listed one, which says
        // nothing of whether the table still has it.
        let should = carry.cut_short(was.range, now.range).map(|r| r.name()).or_else(|| (!same_cells).then(had));
        let range = should.map(|should| Property::new("range", should, now.range.name()));
        let columns = changed_columns(was, now, carry, common);
        let said = columns.as_ref().map(|[columns, columns_now, _]| {
            let (columns, columns_now) = apart(columns, columns_now, MAX_SHOWN);
            Property::new("columns", columns, columns_now)
        });
        let differs = |name, was: &str, now: &str| (was != now).then(|| Property::new(name, was, now));
        let yes = |is: bool| if is { "yes" } else { "no" };
        let properties: Vec<Property> = [
            differs("name", &was.name, &now.name),
            range,
            differs("headerRow", yes(was.header_row), yes(now.header_row)),
            said,
            differs("totalsRow", yes(was.totals_row), yes(now.totals_row)),
            differs("style", &was.style, &now.style),
        ]
        .into_iter()
        .flatten()
        .collect();
        if properties.is_empty() {
            continue;
        }
        let id = format!("{id}:table:{}:{}", was.range.name(), now.range.name());
        let mut c = change(id, Kind::Table, Status::Changed, Some(was.location()), Some(now.location()));
        c.properties = properties;
        c.expected = columns
            .filter(|[columns, _, should]| should != columns)
            .map(|[columns, _, should]| apart(&columns, &should, MAX_SHOWN).1.into_owned());
        out.push(c);
    }
    let [in_base, in_other]: [HashSet<usize>; 2] =
        [pairs.iter().map(|p| p.0).collect(), pairs.iter().map(|p| p.1).collect()];
    for (side, paired) in [(BASE, in_base), (OTHER, in_other)] {
        for (_, table) in tables[side].iter().enumerate().filter(|(i, _)| !paired.contains(i)) {
            out.push(one_sided(id, Kind::Table, side, &table.range.name(), table.location()));
        }
    }
    out
}

/// What the columns that both tables have, and that say something else now, say
/// on each side, and what those of the base should say. A column that was
/// inserted or deleted is a change of the sheet, and one that the table no
/// longer covers a change of its range.
fn changed_columns(was: &Table, now: &Table, carry: Carry<'_>, common: &Common) -> Option<[String; 3]> {
    let there: HashMap<u32, &Column> = now.placed().collect();
    let mut said: [Vec<String>; 3] = Default::default();
    for (col, column) in was.placed() {
        let Some(col_now) = carry.this.to.cols.map(col) else { continue };
        let Some(&column_now) = there.get(&col_now) else { continue };
        let cells = |table: &Table, col| {
            let (first_row, last_row) = table.data_rows();
            Range { first_row, first_col: col, last_row, last_col: col }
        };
        // Excel adjusts the formulas, so their texts say nothing by themselves.
        let (same, should) = match (&column.formula, &column_now.formula) {
            (Some(from), Some(to)) => {
                let (same, should) = filled([from, to], [cells(was, col), cells(now, col_now)], carry, common);
                (same, Some(should).filter(|should| !formula::same(should, &formula::tokenize(from))))
            }
            (from, to) => (from == to, None),
        };
        if !same || (&column.name, was.total(column)) != (&column_now.name, now.total(column_now)) {
            let adjusted = |f: Vec<Token>| Column { formula: Some(carry.naming.written(&f)), ..column.clone() };
            let should = should.map_or_else(|| was.describe(column), |f| was.describe(&adjusted(f)));
            let texts = [was.describe(column), now.describe(column_now), should];
            said.iter_mut().zip(texts).for_each(|(said, text)| said.push(text));
        }
    }
    (!said[BASE].is_empty()).then(|| said.map(|columns| columns.join("; ")))
}
