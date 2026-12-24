//! Content-aligned comparison of two workbooks.
//!
//! Sheets pair by name, whatever its case, then unpaired sheets by content (a
//! rename). Inside a sheet pair, columns align first (by header text and
//! value overlap), then rows align by their label and their values in the
//! aligned columns, so an inserted column cannot break row matching and an
//! inserted row is one change. Values are compared on paired rows × paired columns; cells in
//! inserted or deleted rows and columns are covered by that row or column
//! change, not listed one by one.
//!
//! Formulas on paired cells are compared after carrying the base formula
//! through the alignment, the way Excel adjusts references when rows and
//! columns are inserted or deleted (references to other sheets follow those
//! sheets' alignments). A formula that differs only by that adjustment is
//! counted as adjusted, not listed. The same formula change filled down or
//! across a block of cells is one change with a range.
//!
//! This module holds the result types and the comparison of two workbooks.
//! [`grid`] turns a sheet into what alignment reads, [`axis`] aligns one
//! sheet pair, and [`cells`] lists that pair's changes; formats and objects
//! are in `diff_objects`. [`listing`] chooses what a command prints.

mod axis;
mod cells;
mod grid;
mod listing;

pub use axis::Axis;
use axis::{Aligned, align_grids};
use cells::{Shared, date_offset, order_key, sheet_changes};
use grid::{Grid, Reading, value_bytes};
pub use grid::{label_key, numeric_text};
pub use listing::{
    AlignmentBrief, Counts, Filter, Listing, MATERIALITY, Overview, SheetOverview, count_key, fair_shares,
};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use dif_core::align::{self, Item, fnv};
use serde::Serialize;

use crate::carry::{Carry, Ways};
use crate::cellref::{MAX_COL, MAX_ROW, Range, cell_name, col_name};
use crate::diff_objects::{StylePairs, sheet_object_changes};
use crate::formula::{self, AxisMap, SheetMap};
use crate::links::Naming;
use crate::model::{DefinedName, Sheet, Warning, Workbook};
use crate::numfmt::Formats;
use crate::tables;
use crate::views::{self, JsonValue};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignMode {
    /// Match rows and columns by content (the default).
    Content,
    /// Compare A1 with A1.
    Position,
}

#[derive(Debug, Clone, Copy)]
pub struct CompareOptions {
    /// Numbers closer than this are equal.
    pub tolerance: f64,
    pub align: AlignMode,
}

impl Default for CompareOptions {
    fn default() -> Self {
        Self { tolerance: 0.0, align: AlignMode::Content }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Same,
    Changed,
    OnlyBase,
    OnlyOther,
    Moved,
}

impl Status {
    /// The JSON spelling, for text views.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Changed => "changed",
            Self::OnlyBase => "onlyBase",
            Self::OnlyOther => "onlyOther",
            Self::Moved => "moved",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Value,
    Formula,
    Format,
    Row,
    Column,
    Merge,
    Comment,
    Validation,
    ConditionalFormat,
    Hyperlink,
    Sheet,
    Name,
    Theme,
    /// A link to another workbook: the file `[1]` in a formula names.
    ExternalLink,
    Table,
}

impl Kind {
    pub const ALL: [Self; 15] = [
        Self::Value,
        Self::Formula,
        Self::Format,
        Self::Row,
        Self::Column,
        Self::Merge,
        Self::Comment,
        Self::Validation,
        Self::ConditionalFormat,
        Self::Hyperlink,
        Self::Sheet,
        Self::Name,
        Self::Theme,
        Self::ExternalLink,
        Self::Table,
    ];

    /// Kinds that are workbook objects rather than cells, rows, or columns.
    pub const fn is_object(self) -> bool {
        matches!(
            self,
            Self::Merge
                | Self::Comment
                | Self::Validation
                | Self::ConditionalFormat
                | Self::Hyperlink
                | Self::Sheet
                | Self::Name
                | Self::Theme
                | Self::ExternalLink
                | Self::Table
        )
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Format => "format",
            Self::Merge => "merge",
            Self::Comment => "comment",
            Self::Validation => "validation",
            Self::ConditionalFormat => "conditionalFormat",
            Self::Hyperlink => "hyperlink",
            Self::Sheet => "sheet",
            Self::Name => "name",
            Self::Theme => "theme",
            Self::ExternalLink => "externalLink",
            Self::Table => "table",
            Self::Value => "value",
            Self::Formula => "formula",
            Self::Row => "row",
            Self::Column => "column",
        }
    }
}

/// Where a change is on one side's sheet.
///
/// Changes are built with a place and name it as text only when written
/// out: `cell`, `range`, `row`, and `column` in JSON, and the references in
/// a change's id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Place {
    /// Nowhere on a sheet: a workbook object such as a defined name.
    #[default]
    Nowhere,
    Cell {
        row: u32,
        col: u32,
    },
    /// A folded block of more than one cell (a formula filled down or across,
    /// cells formatted alike): written as its first cell and its range.
    Block(Range),
    /// The ranges an object covers (a merge, a rule): written as `range`,
    /// several separated by spaces.
    Ranges(Vec<Range>),
    /// A row, or a folded run of rows.
    Rows {
        first: u32,
        last: u32,
    },
    /// A column, or a folded run of columns (1 = A).
    Columns {
        first: u32,
        last: u32,
    },
}

/// A place as JSON writes it.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlaceText {
    #[serde(skip_serializing_if = "Option::is_none")]
    cell: Option<String>,
    /// For a folded change: the cells it covers, such as `D10:D40`.
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    column: Option<String>,
}

impl Place {
    /// The cells of `range`: one cell, or a block.
    pub fn block(range: Range) -> Self {
        if range.first_row == range.last_row && range.first_col == range.last_col {
            Self::Cell { row: range.first_row, col: range.first_col }
        } else {
            Self::Block(range)
        }
    }

    pub const fn row(n: u32) -> Self {
        Self::Rows { first: n, last: n }
    }

    pub const fn column(n: u32) -> Self {
        Self::Columns { first: n, last: n }
    }

    fn text(&self) -> PlaceText {
        let run = |first: u32, last: u32, one: &dyn Fn(u32) -> String| {
            (first != last).then(|| format!("{}:{}", one(first), one(last)))
        };
        match self {
            Self::Nowhere => PlaceText::default(),
            Self::Cell { row, col } => PlaceText { cell: Some(cell_name(*row, *col)), ..PlaceText::default() },
            Self::Block(r) => PlaceText {
                cell: Some(cell_name(r.first_row, r.first_col)),
                range: Some(r.name()),
                ..PlaceText::default()
            },
            Self::Ranges(ranges) => PlaceText {
                range: Some(ranges.iter().map(Range::name).collect::<Vec<_>>().join(" ")),
                ..PlaceText::default()
            },
            Self::Rows { first, last } => {
                PlaceText { row: Some(*first), range: run(*first, *last, &|n| n.to_string()), ..PlaceText::default() }
            }
            Self::Columns { first, last } => PlaceText {
                column: Some(col_name(*first)),
                range: run(*first, *last, &col_name),
                ..PlaceText::default()
            },
        }
    }

    /// The place as ids and listings name it: a block's or an object's
    /// range, else the cell, row, or column. `None` for nowhere.
    pub fn reference(&self) -> Option<String> {
        let text = self.text();
        text.range.or(text.cell).or_else(|| text.row.map(|r| r.to_string())).or(text.column)
    }
}

impl Serialize for Place {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.text().serialize(serializer)
    }
}

/// One side of a change: where it is and what is there.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    /// Written as `cell`, `range`, `row`, and `column`, whichever apply.
    #[serde(flatten)]
    pub place: Place,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<JsonValue>,
    /// The value as the cell shows it, when its number format changes how
    /// it reads (`1,234.50`, `31-Mar-24`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// A date-formatted number as ISO 8601 (`2024-03-31`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The formula as stored (without `=`); for a folded change, the one in
    /// its first cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// An object's content: a comment's text, a rule, a link target, a
    /// defined name's reference.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Location {
    /// The cell, as `B5`: a cell's own, or a block's first.
    pub fn cell(&self) -> Option<String> {
        self.place.text().cell
    }

    /// The range, as `D10:D40`, `3:5`, or `B:D`: a block's, an object's, or
    /// a folded run of rows or columns.
    pub fn range(&self) -> Option<String> {
        self.place.text().range
    }

    /// The row, or the first of a run of rows.
    pub fn row(&self) -> Option<u32> {
        self.place.text().row
    }

    /// The column, as `B`, or the first of a run of columns.
    pub fn column(&self) -> Option<String> {
        self.place.text().column
    }

    /// The cells this location names: its cell, its block, or its ranges.
    /// Empty for rows, columns, and workbook objects.
    pub fn ranges(&self) -> Vec<Range> {
        match &self.place {
            Place::Cell { row, col } => {
                vec![Range { first_row: *row, first_col: *col, last_row: *row, last_col: *col }]
            }
            Place::Block(range) => vec![*range],
            Place::Ranges(ranges) => ranges.clone(),
            Place::Nowhere | Place::Rows { .. } | Place::Columns { .. } => Vec::new(),
        }
    }

    /// The first and last row or column this location names, for a `row` or
    /// `column` change.
    pub const fn lines(&self) -> Option<(u32, u32)> {
        match self.place {
            Place::Rows { first, last } | Place::Columns { first, last } => Some((first, last)),
            _ => None,
        }
    }
}

/// One property that differs, as `base` and `other` show it. The changes
/// between the same two formats share these texts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Property {
    pub name: Cow<'static, str>,
    pub base: Arc<str>,
    pub other: Arc<str>,
}

impl Property {
    pub fn new(name: &'static str, base: impl Into<Arc<str>>, other: impl Into<Arc<str>>) -> Self {
        Self { name: name.into(), base: base.into(), other: other.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// Derived from the change's location, so it is stable across filters,
    /// limits, and reruns: `s<sheet>:<kind>:<base ref>:<other ref>`, with
    /// `:layout` after it for a row's or column's size, hidden state, or
    /// style. No two changes of one comparison share an id.
    pub id: String,
    pub kind: Kind,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Location>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<Location>,
    /// `other - base`, for two numbers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
    /// For a value change: a formula fills the cell on either side (its own,
    /// or an array formula or a data table that has the cell in its range), or
    /// a pivot table on each side that has a value there. So the value is
    /// mostly recalculation after an edit elsewhere. Counted in
    /// `Summary::value_computed`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub computed: bool,
    /// For a formula change: the base formula as Excel would have adjusted
    /// it for the inserted and deleted rows and columns, when that differs
    /// from the base text. The other side's formula differs from this, or
    /// says the same when all that happened to it is that what it read was
    /// deleted (`#REF!`), or that it fills other cells (`arrayRange`).
    /// Likewise what a rule, a table's changed columns, or a defined name
    /// should say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// For a format, layout, or object change: what differs. For a formula
    /// change: the cells it fills as an array (`arrayRange`), if they do.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<Property>,
}

impl Change {
    /// Formatting only: a cell format, a table of which only the style
    /// changed, or a row or column whose size or style changed and whose
    /// hidden state did not (hiding rows hides content, so that stays a change
    /// of its own).
    pub fn is_formatting(&self) -> bool {
        match (self.kind, self.status) {
            (Kind::Format, _) => true,
            // Row and column changes with status `changed` are layout ones.
            (Kind::Row | Kind::Column, Status::Changed) => self.properties.iter().all(|p| p.name != "hidden"),
            (Kind::Table, Status::Changed) => self.properties.iter().all(|p| p.name == "style"),
            _ => false,
        }
    }
}

/// `[base start, other start, length]`.
pub type Run = [u32; 3];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentView {
    /// `content`, or `position` when asked for with `--align position`.
    pub method: &'static str,
    /// Part of the sheet was too large to compare every row with every
    /// other: it was searched only near its diagonal, or paired by
    /// position, and rows there may be paired with the wrong ones.
    pub fell_back: bool,
    /// Runs of paired rows by row number. Rows not covered are listed as
    /// `row` changes (or are blank).
    pub rows: Vec<Run>,
    pub row_moves: Vec<Run>,
    /// Runs of paired columns by column number (1 = A).
    pub cols: Vec<Run>,
    pub col_moves: Vec<Run>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetComparison {
    /// `s<n>`: base sheets in order, then sheets only in the other book.
    pub id: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    /// Paired under a different name: by content, or by a name that differs
    /// only in case.
    pub renamed: bool,
    /// Its position among the paired sheets changed.
    pub moved: bool,
    /// Every change of the sheet by kind, whatever a listing leaves out.
    pub counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<AlignmentView>,
    /// The pairing `alignment` summarizes, in full, for a renderer that
    /// draws the two sheets side by side: it must show the rows and columns
    /// the comparison paired, not work them out again from the workbooks.
    #[serde(skip)]
    pub axes: Option<SheetAxes>,
    pub changes: Vec<Change>,
}

/// One sheet pair's rows and columns as the comparison paired them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetAxes {
    pub rows: Axis,
    pub cols: Axis,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Side {
    pub file: String,
    pub sheets: usize,
    pub date1904: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub sheets_changed: usize,
    pub sheets_only_base: usize,
    pub sheets_only_other: usize,
    pub sheets_renamed: usize,
    /// Paired sheets whose position among the paired sheets changed.
    pub sheets_moved: usize,
    pub rows_only_base: usize,
    pub rows_only_other: usize,
    pub rows_moved: usize,
    pub columns_only_base: usize,
    pub columns_only_other: usize,
    pub columns_moved: usize,
    /// Rows whose height, hidden state, or row style changed (only the
    /// hidden state when formatting is not compared).
    pub rows_changed: usize,
    /// Columns whose width, hidden state, or column style changed (only the
    /// hidden state when formatting is not compared).
    pub columns_changed: usize,
    pub value: usize,
    /// Value changes between two constants: what a person typed, changed,
    /// or cleared. Part of `value`.
    pub value_input: usize,
    /// Value changes on a cell that a formula or a pivot table fills
    /// ([`Change::computed`]): mostly recalculation after an edit elsewhere.
    /// Part of `value`.
    pub value_computed: usize,
    /// Formula changes, counting a folded block once.
    pub formula: usize,
    /// Formulas whose text differs only because Excel adjusted them for
    /// inserted or deleted rows and columns; not listed.
    pub formulas_adjusted: usize,
    /// Format changes, counting a folded block once.
    pub format: usize,
    /// Merges, comments, validation, conditional formats, hyperlinks, tables,
    /// sheet visibility and protection, defined names, and the theme.
    pub objects: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub base: Side,
    pub other: Side,
    pub summary: Summary,
    pub sheets: Vec<SheetComparison>,
    /// Workbook-level changes: defined names, the theme, and the files
    /// external links name.
    pub objects: Vec<Change>,
    #[serde(skip)]
    pub warnings: Vec<Warning>,
    /// The part of `warnings` about the pair rather than either workbook
    /// alone (different date systems, an alignment that fell back): what a
    /// series of comparisons reports once per pair, having reported each
    /// workbook's own warnings once per workbook.
    #[serde(skip)]
    pub pair_warnings: Vec<Warning>,
}

pub fn compare(
    base_file: &str,
    base: &Workbook,
    other_file: &str,
    other: &Workbook,
    options: CompareOptions,
) -> Comparison {
    let mut warnings = Vec::new();
    let mut pair_warnings = Vec::new();
    for (side, book) in [("base", base), ("other", other)] {
        for w in views::warnings(book) {
            warnings.push(Warning { code: w.code, message: format!("{side}: {}", w.message) });
        }
    }
    if base.date1904 != other.date1904 {
        pair_warnings.push(Warning {
            code: "date_system_mismatch",
            message: "the workbooks use different date systems (1900 and 1904), so equal dates have different serial \
                      numbers; cells formatted as dates on both sides are compared by the date they show"
                .to_owned(),
        });
    }

    let SheetPairs { pairs, fell_back } = pair_sheets(base, other);
    if fell_back {
        pair_warnings.push(Warning {
            code: "alignment_fallback",
            message:
                "too many sheets have no counterpart of their name to compare each by content; one that was renamed \
                      and edited is listed as removed and added"
                    .to_owned(),
        });
    }
    let moved = moved_sheets(&pairs);
    let formats = (Formats::new(&base.styles, base.date1904), Formats::new(&other.styles, other.date1904));
    let date_offsets = (base.date1904 != other.date1904).then(|| (date_offset(base), date_offset(other)));
    // Where each base sheet's name went: to another, or nowhere. One that
    // kept its name, but for case, reads as it is.
    let mut names: Vec<Option<Option<String>>> = vec![Some(None); base.sheets.len()];
    for &(bi, oi, renamed) in &pairs {
        names[bi] = renamed.then(|| Some(other.sheets[oi].name.clone()));
    }
    let names = base.sheets.iter().zip(names).filter_map(|(sheet, new)| Some((sheet.name.clone(), new?)));
    let naming = Naming::new(&base.external_links, &other.external_links, names);
    // Which table was renamed to which, its cells say, once they are aligned.
    // Until then a name that only one workbook has reads like any other such.
    let lone_tables = tables::lone_names(base, other);
    let any_table = naming.with_tables(lone_tables.iter().map(|name| (name.clone(), "?".to_owned())).collect());
    // Align every sheet pair first: formulas refer across sheets, so each
    // sheet's comparison needs every other sheet's row and column maps.
    let aligned: Vec<(usize, usize, bool, Grid, Grid, Aligned)> = pairs
        .iter()
        .map(|&(bi, oi, renamed)| {
            let reading = |offset: f64, base: bool| Reading {
                tolerance: options.tolerance,
                date_offset: date_offsets.map(|_| offset),
                naming: &any_table,
                base,
            };
            let gb = Grid::new(&base.sheets[bi], &formats.0, reading(date_offset(base), true));
            let go = Grid::new(&other.sheets[oi], &formats.1, reading(date_offset(other), false));
            let al = align_grids(&gb, &go, options);
            (bi, oi, renamed, gb, go, al)
        })
        .collect();
    let table_pairs: Vec<Vec<(usize, usize)>> = aligned
        .iter()
        .map(|(bi, oi, .., al)| {
            tables::paired([&base.sheets[*bi], &other.sheets[*oi]], (&al.rows, &al.cols), &lone_tables)
        })
        .collect();
    let renamed = aligned.iter().zip(&table_pairs).flat_map(|((bi, oi, ..), pairs)| {
        let tables = [&base.sheets[*bi].tables, &other.sheets[*oi].tables];
        pairs.iter().map(move |&(i, j)| (tables[0][i].name.to_lowercase(), tables[1][j].name.clone()))
    });
    let naming = naming.with_tables(renamed.filter(|(old, _)| lone_tables.contains(old)).collect());
    // By the other workbook's sheet names, which a base formula is read
    // under before its cells are carried over.
    let ways: HashMap<String, Ways> =
        aligned.iter().map(|(_, oi, _, _, _, al)| (other.sheets[*oi].name.to_lowercase(), al.ways())).collect();

    let mut sheets = Vec::new();
    let mut adjusted = 0;
    let mut computed = 0;
    let mut paired_other = vec![false; other.sheets.len()];
    let mut in_order = aligned.iter().zip(&table_pairs).peekable();
    let shared = Shared { options, formats, date_offsets };
    let mut styles = StylePairs::new(&base.styles, &other.styles);
    for (bi, b) in base.sheets.iter().enumerate() {
        let id = format!("s{}", sheets.len());
        let Some(((_, oi, renamed, gb, go, al), tables)) = in_order.next_if(|a| a.0.0 == bi) else {
            sheets.push(lone_sheet(id, Status::OnlyBase, &b.name));
            continue;
        };
        paired_other[*oi] = true;
        let o = &other.sheets[*oi];
        let carry = Carry { this: &ways[&o.name.to_lowercase()], sheets: &ways, naming: &naming };
        let (mut changes, n_adjusted, n_computed) = sheet_changes(&id, gb, go, al, carry, &shared);
        adjusted += n_adjusted;
        computed += n_computed;
        changes.extend(sheet_object_changes(&id, b, o, (&al.rows, &al.cols), tables, carry, &mut styles));
        changes.sort_by_key(order_key);
        if al.fell_back {
            pair_warnings.push(Warning {
                code: "alignment_fallback",
                message: format!(
                    "sheet {:?}: part of the sheet was too large to align fully by content; rows or columns there \
                     may be paired with the wrong ones",
                    b.name
                ),
            });
        }
        let is_moved = moved.contains(&bi);
        let status = if changes.is_empty() && !renamed && !is_moved { Status::Same } else { Status::Changed };
        sheets.push(SheetComparison {
            id,
            status,
            base: Some(b.name.clone()),
            other: Some(o.name.clone()),
            renamed: *renamed,
            moved: is_moved,
            counts: listing::counts(&changes),
            alignment: Some(al.view()),
            axes: Some(SheetAxes { rows: al.rows.clone(), cols: al.cols.clone() }),
            changes,
        });
    }
    for (oi, o) in other.sheets.iter().enumerate() {
        if !paired_other[oi] {
            let id = format!("s{}", sheets.len());
            sheets.push(lone_sheet(id, Status::OnlyOther, &o.name));
        }
    }
    let mut objects = workbook_objects(base, other, &pairs, &ways, &naming);
    objects.extend(crate::links::changes(&base.external_links, &other.external_links));
    let mut summary = summarize(&sheets);
    summary.formulas_adjusted = adjusted;
    summary.value_computed = computed;
    summary.value_input = summary.value - computed;
    summary.objects += objects.len();
    Comparison {
        base: Side { file: base_file.to_owned(), sheets: base.sheets.len(), date1904: base.date1904 },
        other: Side { file: other_file.to_owned(), sheets: other.sheets.len(), date1904: other.date1904 },
        summary,
        sheets,
        objects,
        warnings: warnings.into_iter().chain(pair_warnings.iter().cloned()).collect(),
        pair_warnings,
    }
}

/// Defined names (compared by name and scope, their references carried
/// through the alignments like formulas) and the theme.
fn workbook_objects(
    base: &Workbook,
    other: &Workbook,
    pairs: &[(usize, usize, bool)],
    sheets: &HashMap<String, Ways>,
    naming: &Naming,
) -> Vec<Change> {
    let blank = || Change {
        id: String::new(),
        kind: Kind::Name,
        status: Status::Changed,
        base: None,
        other: None,
        delta: None,
        computed: false,
        expected: None,
        properties: Vec::new(),
    };
    let id = |book: &Workbook, n: &DefinedName| match n.scope {
        Some(scope) => format!("name:{}!{}", book.sheets[scope].name, n.name),
        None => format!("name:{}", n.name),
    };
    // Both sides' names by the scope they have in the other workbook.
    let key = |n: &DefinedName| (n.name.to_lowercase(), n.scope);
    let other_names: HashMap<(String, Option<usize>), &DefinedName> =
        other.defined_names.iter().map(|n| (key(n), n)).collect();
    let paired: HashMap<usize, usize> = pairs.iter().map(|&(bi, oi, _)| (bi, oi)).collect();
    // A name goes with the sheet it belongs to.
    let counterpart = |n: &DefinedName| {
        let scope = n.scope.and_then(|sheet| paired.get(&sheet).copied());
        other_names.get_key_value(&(n.name.to_lowercase(), scope))
    };
    // A name's references all say their sheet.
    let nowhere = || SheetMap { rows: AxisMap::identity(MAX_ROW), cols: AxisMap::identity(MAX_COL) };
    let carry = Carry { this: &Ways { to: nowhere(), back: nowhere() }, sheets, naming };
    // The change of a sheet that only one workbook has says that its names are
    // gone, or new, with it.
    let has_sheet = |n: &DefinedName, sheets: &HashSet<usize>| n.scope.is_none_or(|sheet| sheets.contains(&sheet));
    let (in_base, in_other) = pairs.iter().map(|&(bi, oi, _)| (bi, oi)).unzip();
    let mut out = Vec::new();
    let mut matched = HashSet::new();
    let loc = |d: &DefinedName| Some(Location { text: Some(d.refers_to.clone()), ..Location::default() });
    for n in base.defined_names.iter().filter(|n| has_sheet(n, &in_base)) {
        match counterpart(n) {
            Some((k, o)) => {
                matched.insert(k);
                let (stored, to) = (formula::tokenize(&n.refers_to), formula::tokenize(&o.refers_to));
                let read = naming.read(&stored);
                let moved = carry.follow(&read, &to);
                let adjusted = formula::same(&moved, &to);
                if !adjusted || formula::loses(&read, &moved) {
                    let expected = || if adjusted { o.refers_to.clone() } else { naming.written(&moved) };
                    out.push(Change {
                        id: id(base, n),
                        base: loc(n),
                        other: loc(o),
                        expected: (!formula::same(&moved, &stored)).then(expected),
                        properties: vec![Property::new("refersTo", n.refers_to.as_str(), o.refers_to.as_str())],
                        ..blank()
                    });
                }
            }
            None => out.push(Change { id: id(base, n), status: Status::OnlyBase, base: loc(n), ..blank() }),
        }
    }
    for o in other.defined_names.iter().filter(|o| has_sheet(o, &in_other)) {
        if !matched.contains(&key(o)) {
            out.push(Change { id: id(other, o), status: Status::OnlyOther, other: loc(o), ..blank() });
        }
    }
    // A theme added, removed, or with a different color scheme.
    if base.theme != other.theme {
        out.push(Change { id: "theme".into(), kind: Kind::Theme, ..blank() });
    }
    out
}

fn lone_sheet(id: String, status: Status, name: &str) -> SheetComparison {
    let (base, other) =
        if status == Status::OnlyBase { (Some(name.to_owned()), None) } else { (None, Some(name.to_owned())) };
    SheetComparison {
        id,
        status,
        base,
        other,
        renamed: false,
        moved: false,
        counts: Counts::new(),
        alignment: None,
        axes: None,
        changes: Vec::new(),
    }
}

fn summarize(sheets: &[SheetComparison]) -> Summary {
    let mut s = Summary::default();
    for sheet in sheets {
        match sheet.status {
            Status::OnlyBase => s.sheets_only_base += 1,
            Status::OnlyOther => s.sheets_only_other += 1,
            Status::Changed => s.sheets_changed += 1,
            Status::Same | Status::Moved => {}
        }
        s.sheets_renamed += usize::from(sheet.renamed);
        s.sheets_moved += usize::from(sheet.moved);
        for c in &sheet.changes {
            match (c.kind, c.status) {
                (Kind::Value, _) => s.value += 1,
                (Kind::Formula, _) => s.formula += 1,
                (Kind::Format, _) => s.format += 1,
                (k, _) if k.is_object() => s.objects += 1,
                (Kind::Row, Status::OnlyBase) => s.rows_only_base += 1,
                (Kind::Row, Status::OnlyOther) => s.rows_only_other += 1,
                (Kind::Row, Status::Moved) => s.rows_moved += 1,
                (Kind::Column, Status::OnlyBase) => s.columns_only_base += 1,
                (Kind::Column, Status::OnlyOther) => s.columns_only_other += 1,
                (Kind::Column, Status::Moved) => s.columns_moved += 1,
                (Kind::Row, Status::Changed) => s.rows_changed += 1,
                (Kind::Column, Status::Changed) => s.columns_changed += 1,
                _ => {}
            }
        }
    }
    s
}

// ---------------------------------------------------------------------------
// sheets

/// How many sheets left over on each side are always compared by content,
/// each with every other. Beyond that they are while the work stays within
/// what alignment allows one gap ([`align::MAX_GAP_WORK`],
/// [`align::MAX_GAP_TOKEN_WORK`]).
const SHEETS_ALWAYS_COMPARED: usize = 200;

/// The sheets paired, in the base's order, and whether there were too many
/// others to look for renamed ones among them.
struct SheetPairs {
    /// `(base index, other index, renamed)`.
    pairs: Vec<(usize, usize, bool)>,
    fell_back: bool,
}

/// Sheets pair by name, which no two sheets of a workbook share even in
/// another case, then by content: first those that hold the same values,
/// then the most alike.
fn pair_sheets(base: &Workbook, other: &Workbook) -> SheetPairs {
    let mut pairs = Vec::new();
    let mut lone = [vec![true; base.sheets.len()], vec![true; other.sheets.len()]];
    let mut pair = |lone: &mut [Vec<bool>; 2], bi: usize, oi: usize| {
        if lone[0][bi] && lone[1][oi] {
            (lone[0][bi], lone[1][oi]) = (false, false);
            pairs.push((bi, oi, base.sheets[bi].name != other.sheets[oi].name));
        }
    };
    let by_name: HashMap<String, usize> =
        other.sheets.iter().enumerate().map(|(i, s)| (s.name.to_lowercase(), i)).collect();
    for (bi, b) in base.sheets.iter().enumerate() {
        if let Some(&oi) = by_name.get(&b.name.to_lowercase()) {
            pair(&mut lone, bi, oi);
        }
    }

    // A sheet without values is like no other.
    let items = |sheets: &[Sheet], lone: &[bool]| -> Vec<(usize, Item)> {
        let values = |s: &Sheet| {
            let bytes = s.cells().filter_map(|(_, c)| value_bytes(&c.value, 0.0));
            let mut tokens: Vec<u64> = bytes.map(|b| fnv(&[&b])).collect();
            tokens.sort_unstable();
            Item { key: None, tokens, shape: 0 }
        };
        let left = sheets.iter().enumerate().filter(|(i, _)| lone[*i]);
        left.map(|(i, s)| (i, values(s))).filter(|(_, item)| !item.tokens.is_empty()).collect()
    };
    let mut base_items = items(&base.sheets, &lone[0]);
    let mut other_items = items(&other.sheets, &lone[1]);
    let mut by_content: HashMap<&[u64], VecDeque<usize>> = HashMap::new();
    for (oi, item) in &other_items {
        by_content.entry(&item.tokens).or_default().push_back(*oi);
    }
    for (bi, item) in &base_items {
        if let Some(oi) = by_content.get_mut(item.tokens.as_slice()).and_then(VecDeque::pop_front) {
            pair(&mut lone, *bi, oi);
        }
    }
    base_items.retain(|(i, _)| lone[0][*i]);
    other_items.retain(|(i, _)| lone[1][*i]);

    let few = base_items.len().max(other_items.len()) <= SHEETS_ALWAYS_COMPARED;
    let mut within = few || base_items.len().saturating_mul(other_items.len()) <= align::MAX_GAP_WORK;
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    if within {
        // Two sheets of which one holds more than twice the values of the
        // other are not alike enough whatever they share.
        let near = || {
            base_items.iter().flat_map(|b| other_items.iter().map(move |o| (b, o))).filter(|(b, o)| {
                let (b, o) = (b.1.tokens.len(), o.1.tokens.len());
                b.min(o) * 2 >= b.max(o)
            })
        };
        within =
            few || near().map(|(b, o)| b.1.tokens.len() + o.1.tokens.len()).sum::<usize>() <= align::MAX_GAP_TOKEN_WORK;
        if within {
            let alike = near().map(|((bi, b), (oi, o))| (align::similarity(b, o), *bi, *oi));
            candidates.extend(alike.filter(|c| c.0 >= align::MIN_SIMILARITY));
        }
    }
    candidates.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    for (_, bi, oi) in candidates {
        pair(&mut lone, bi, oi);
    }
    pairs.sort_unstable();
    SheetPairs { pairs, fell_back: !within }
}

/// Base indexes of paired sheets outside the longest run kept in order.
fn moved_sheets(pairs: &[(usize, usize, bool)]) -> HashSet<usize> {
    let order: Vec<usize> = pairs.iter().map(|p| p.1).collect();
    let keep: HashSet<usize> = align::longest_increasing(&order).into_iter().collect();
    pairs.iter().enumerate().filter(|(k, _)| !keep.contains(k)).map(|(_, p)| p.0).collect()
}

#[cfg(test)]
mod tests {
    use super::{Location, Place};
    use crate::cellref::Range;

    #[test]
    fn a_place_is_written_as_the_fields_a_reader_expects() {
        let range = |text: &str| Range::parse(text).unwrap();
        let written = |place: Place| serde_json::to_string(&Location { place, ..Location::default() }).unwrap();
        assert_eq!(written(Place::Nowhere), "{}");
        assert_eq!(written(Place::Cell { row: 5, col: 2 }), r#"{"cell":"B5"}"#);
        assert_eq!(written(Place::block(range("D10:D40"))), r#"{"cell":"D10","range":"D10:D40"}"#);
        assert_eq!(written(Place::block(range("D10"))), r#"{"cell":"D10"}"#);
        assert_eq!(written(Place::Ranges(vec![range("A1:B2"), range("D5")])), r#"{"range":"A1:B2 D5"}"#);
        assert_eq!(written(Place::row(3)), r#"{"row":3}"#);
        assert_eq!(written(Place::Rows { first: 3, last: 5 }), r#"{"range":"3:5","row":3}"#);
        assert_eq!(written(Place::column(2)), r#"{"column":"B"}"#);
        assert_eq!(written(Place::Columns { first: 2, last: 4 }), r#"{"range":"B:D","column":"B"}"#);
        // Ids and listings name a place by its range first.
        assert_eq!(Place::block(range("D10:D40")).reference().as_deref(), Some("D10:D40"));
        assert_eq!(Place::Columns { first: 2, last: 4 }.reference().as_deref(), Some("B:D"));
        assert_eq!(Place::Nowhere.reference(), None);
    }
}
