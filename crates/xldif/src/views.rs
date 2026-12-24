//! Read views over a [`Workbook`]: serializable results the CLI prints.

use std::sync::Arc;

use serde::Serialize;

use crate::cellref::{Range, cell_name};
use crate::limits::{MAX_SHOWN, cut};
use crate::model::{
    BookFormat, CalcMode, Calculation, DefinedName, FormulaKind, Sheet, SheetKind, Value, Visibility, Warning,
    Workbook, line_at,
};
use crate::numfmt::Formats;
use crate::tables::Table;
use crate::{Error, ErrorCode};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetSummary {
    pub index: usize,
    pub name: String,
    pub kind: SheetKind,
    pub visibility: Visibility,
    /// The `<dimension>` the file declares, which may be stale.
    pub declared_dimension: Option<String>,
    /// The range covering every cell with a value or formula.
    pub used_range: Option<String>,
    /// Cells with a value or formula.
    pub cells: usize,
    pub formulas: usize,
    /// Formula cells with no cached result.
    pub formulas_without_value: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub file: String,
    pub format: BookFormat,
    pub date1904: bool,
    pub calculation: Calculation,
    pub sheets: Vec<SheetSummary>,
    pub defined_names: Vec<NameSummary>,
    pub tables: Vec<TableSummary>,
    /// The file each external link names, in the order formulas number
    /// them: `[1]` is the first. Empty for a link that names no workbook.
    pub external_links: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NameSummary {
    pub name: String,
    /// The sheet a local name belongs to; `None` for workbook scope.
    pub scope: Option<String>,
    pub refers_to: String,
    pub hidden: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableSummary {
    /// What formulas call it.
    pub name: String,
    pub sheet: String,
    /// With its header and totals row.
    pub range: String,
    pub header_row: bool,
    pub totals_row: bool,
    /// Their names, from the left.
    pub columns: Vec<String>,
}

fn summarize(index: usize, sheet: &Sheet) -> SheetSummary {
    let mut cells = 0;
    let mut formulas = 0;
    let mut without_value = 0;
    for (_, cell) in sheet.cells().filter(|(_, c)| c.has_content()) {
        cells += 1;
        if cell.formula.is_some() {
            formulas += 1;
            if cell.value == Value::Empty {
                without_value += 1;
            }
        }
    }
    SheetSummary {
        index,
        name: sheet.name.clone(),
        kind: sheet.kind,
        visibility: sheet.visibility,
        declared_dimension: sheet.dimension.clone(),
        used_range: sheet.used_range().map(|r| r.name()),
        cells,
        formulas,
        formulas_without_value: without_value,
    }
}

/// Workbook structure and counts, without cell contents, plus the warnings
/// a comparison of this workbook would need.
pub fn inspect(file: &str, book: &Workbook) -> (Inspection, Vec<Warning>) {
    let sheets: Vec<SheetSummary> = book.sheets.iter().enumerate().map(|(i, s)| summarize(i, s)).collect();
    let name_summary = |n: &DefinedName| NameSummary {
        name: n.name.clone(),
        scope: n.scope.map(|sheet| book.sheets[sheet].name.clone()),
        refers_to: n.refers_to.clone(),
        hidden: n.hidden,
    };
    let table_summary = |sheet: &Sheet, t: &Table| TableSummary {
        name: t.name.clone(),
        sheet: sheet.name.clone(),
        range: t.range.name(),
        header_row: t.header_row,
        totals_row: t.totals_row,
        columns: t.columns.iter().map(|column| column.name.clone()).collect(),
    };
    let tables = book.sheets.iter().flat_map(|sheet| sheet.tables.iter().map(move |t| table_summary(sheet, t)));
    let inspection = Inspection {
        file: file.to_owned(),
        format: book.format,
        date1904: book.date1904,
        calculation: book.calculation,
        sheets,
        defined_names: book.defined_names.iter().map(name_summary).collect(),
        tables: tables.collect(),
        external_links: book.external_links.iter().map(|target| cut(target, MAX_SHOWN).into_owned()).collect(),
    };
    (inspection, warnings(book))
}

/// What to know of a workbook before its values are used: what the reader
/// noted, and that they may not be current, or not what was typed or what the
/// formulas say. How formulas are calculated says nothing of a workbook
/// without one, but precision as displayed rounds typed numbers too.
pub fn warnings(book: &Workbook) -> Vec<Warning> {
    let (mut formulas, mut missing) = (0, 0);
    for (_, cell) in book.sheets.iter().flat_map(Sheet::cells).filter(|(_, c)| c.formula.is_some()) {
        formulas += 1;
        missing += usize::from(cell.value == Value::Empty);
    }
    let set = &book.calculation;
    let calculates = formulas > 0;
    let settings = [
        (
            calculates && set.mode == CalcMode::Manual,
            "manual_calculation",
            "the workbook is set to manual calculation, so cached values may be stale",
        ),
        (
            calculates && set.full_calc_on_load,
            "full_calc_on_load",
            "the workbook asks Excel to recalculate on open, so cached values may be placeholders",
        ),
        (
            calculates && set.iterative,
            "iterative_calculation",
            "the workbook is set to iterative calculation, so Excel calculates circular references and does not \
             report them",
        ),
        (
            set.precision_as_displayed,
            "precision_as_displayed",
            "the workbook is set to precision as displayed, so stored values are rounded to what their number \
             formats show",
        ),
    ];
    let said = settings.into_iter().filter(|(on, ..)| *on);
    let said = said.map(|(_, code, message)| Warning { code, message: message.to_owned() });
    let mut out: Vec<Warning> = book.warnings.iter().cloned().chain(said).collect();
    if missing > 0 {
        out.push(Warning {
            code: "formula_without_value",
            message: format!("{missing} formula cell(s) have no cached value"),
        });
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum JsonValue {
    Number(f64),
    /// Shared with the cell, as many cells may have one text.
    Text(Arc<str>),
    Bool(bool),
}

/// A stored value as JSON; error literals appear as text (the `type` field
/// says which), and an empty value is absent.
pub fn json_value(v: &Value) -> Option<JsonValue> {
    match v {
        Value::Empty => None,
        Value::Number(n) => Some(JsonValue::Number(*n)),
        Value::Text(t) => Some(JsonValue::Text(Arc::clone(t))),
        Value::Error(t) => Some(JsonValue::Text(t.as_str().into())),
        Value::Bool(b) => Some(JsonValue::Bool(*b)),
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellView {
    pub cell: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    /// Absent for an empty value; error literals appear as text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<JsonValue>,
    /// The value as the cell shows it, when its number format changes how
    /// it reads (`1,234.50`, `31-Mar-24`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    /// A date-formatted number as ISO 8601 (`2024-03-31`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula_kind: Option<FormulaKind>,
    /// The range a shared or array formula's anchor covers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula_range: Option<String>,
    /// The number format code `display` follows; absent for General.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number_format: Option<String>,
    /// The cell's row is hidden; absent when it is not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden_row: bool,
    /// The cell's column is hidden; absent when it is not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden_column: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cells {
    pub sheet: String,
    pub range: Option<String>,
    pub cells: Vec<CellView>,
    /// Cells left out by the limit.
    pub omitted: usize,
}

/// Sheet names quoted, since a name may itself contain a comma.
pub fn quoted_names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ")
}

/// Looks a sheet up by exact name, listing the names when it is absent.
pub fn find_sheet<'a>(book: &'a Workbook, name: &str) -> Result<&'a Sheet, Error> {
    book.sheet(name).ok_or_else(|| {
        Error::new(ErrorCode::InvalidArgument, format!("no sheet is named {name:?}"))
            .with_hint(format!("sheets: {}", quoted_names(book.sheets.iter().map(|s| s.name.as_str()))))
    })
}

/// Cells with content in `sheet`, row by row, optionally inside `range`,
/// at most `limit` of them (`None` lists all).
pub fn cells(book: &Workbook, sheet: &Sheet, range: Option<Range>, limit: Option<usize>) -> Cells {
    let formats = Formats::new(&book.styles, book.date1904);
    let mut room = limit;
    let (cells, omitted) = list_sheet(&formats, sheet, range, &mut room);
    Cells { sheet: sheet.name.clone(), range: range.map(|r| r.name()), cells, omitted }
}

/// One worksheet's cells in an every-sheet listing.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetCells {
    pub sheet: String,
    pub visibility: Visibility,
    pub cells: Vec<CellView>,
    /// This sheet's cells left out by the limit.
    pub omitted: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllCells {
    pub range: Option<String>,
    /// Every worksheet, hidden ones included, in workbook order.
    pub sheets: Vec<SheetCells>,
    /// Cells left out by the limit, over all sheets.
    pub omitted: usize,
}

/// Cells with content in every worksheet, in workbook order, each sheet
/// optionally limited to `range`. `limit` caps the total, filled sheet by
/// sheet. Chartsheets and other non-worksheets hold no cells and are left
/// out; hidden worksheets are listed with their visibility.
pub fn all_cells(book: &Workbook, range: Option<Range>, limit: Option<usize>) -> AllCells {
    let formats = Formats::new(&book.styles, book.date1904);
    let mut room = limit;
    let sheets: Vec<SheetCells> = book
        .sheets
        .iter()
        .filter(|s| s.kind == SheetKind::Worksheet)
        .map(|sheet| {
            let (cells, omitted) = list_sheet(&formats, sheet, range, &mut room);
            SheetCells { sheet: sheet.name.clone(), visibility: sheet.visibility, cells, omitted }
        })
        .collect();
    let omitted = sheets.iter().map(|s| s.omitted).sum();
    AllCells { range: range.map(|r| r.name()), sheets, omitted }
}

/// One sheet's cells, taking from `room` (the cells still allowed; `None`
/// for no limit), and how many it left out.
fn list_sheet(
    formats: &Formats<'_>,
    sheet: &Sheet,
    range: Option<Range>,
    room: &mut Option<usize>,
) -> (Vec<CellView>, usize) {
    let mut out = Vec::new();
    let mut omitted = 0;
    let hidden = |lines: &[crate::model::LineProps], n: u32| line_at(lines, n).is_some_and(|l| l.hidden);
    for (row, cell) in sheet.cells().filter(|(_, c)| c.has_content()) {
        if range.is_some_and(|r| !r.contains(row, cell.col)) {
            continue;
        }
        match room {
            Some(0) => {
                omitted += 1;
                continue;
            }
            Some(n) => *n -= 1,
            None => {}
        }
        let value = json_value(&cell.value);
        let formula = cell.formula.as_ref();
        out.push(CellView {
            cell: cell_name(row, cell.col),
            kind: cell.value.type_name(),
            value,
            display: formats.display(cell.style, &cell.value),
            date: formats.iso_date(cell.style, &cell.value),
            formula: formula.map(|f| f.text.clone()),
            formula_kind: formula.map(|f| f.kind),
            formula_range: formula.and_then(|f| f.range.clone()),
            number_format: formats.code(cell.style),
            hidden_row: hidden(&sheet.layout.rows, row),
            hidden_column: hidden(&sheet.layout.cols, cell.col),
        });
    }
    (out, omitted)
}
