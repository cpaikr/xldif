//! One sheet as alignment sees it: its content rows and columns, their
//! labels, and the tokens their cells contribute.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::RangeInclusive;

use dif_core::align::{Item, fnv};

use crate::formula;
use crate::links::Naming;
use crate::model::{Cell, Row, Sheet, Value};
use crate::numfmt::Formats;

/// How many tolerances wide a bucket of numbers is in alignment tokens.
pub(super) const TOLERANCE_BUCKET: f64 = 8.0;
/// A number takes a bucket only when it is at least this many buckets from
/// zero. Smaller ones would nearly all share a bucket (rates under a
/// tolerance sized for amounts), and rows told apart only by them could no
/// longer be.
pub(super) const BUCKETS_FROM_ZERO: f64 = 8.0;
/// Where a bucket's edges sit within it. Off the round decimals that
/// amounts are typed in, so a figure and the same figure with float noise
/// do not straddle an edge.
pub(super) const BUCKET_PHASE: f64 = 0.381_966;

/// A value as bytes for an alignment token; `None` for nothing to align on.
///
/// With a tolerance, a number large against it is put in a bucket
/// [`TOLERANCE_BUCKET`] tolerances wide, so numbers the comparison will call
/// equal mostly share a token and float noise does not unpair their rows.
/// Two such numbers on either side of a bucket's edge still differ here,
/// and so do small numbers that differ at all; a row is paired on the rest
/// of its content then.
pub(super) fn value_bytes(v: &Value, tolerance: f64) -> Option<Vec<u8>> {
    Some(match v {
        Value::Empty => return None,
        Value::Number(n) => {
            let width = tolerance * TOLERANCE_BUCKET;
            if width > 0.0 && n.abs() >= width * BUCKETS_FROM_ZERO {
                [b"q".as_slice(), &(n / width + BUCKET_PHASE).floor().to_bits().to_le_bytes()].concat()
            } else {
                // Adding zero turns -0.0, which equals 0.0, into it.
                [b"n".as_slice(), &(n + 0.0).to_bits().to_le_bytes()].concat()
            }
        }
        Value::Text(t) if t.is_empty() => return None,
        Value::Text(t) => [b"t".as_slice(), t.as_bytes()].concat(),
        Value::Bool(b) => vec![b'b', u8::from(*b)],
        Value::Error(e) => [b"e".as_slice(), e.as_bytes()].concat(),
    })
}

/// The most characters of a label that rows and columns align by. Each row
/// keeps its own, whichever text it shares with others.
const MAX_LABEL: usize = 400;

/// A label made comparable: whitespace removed (Korean statements space out
/// characters, as in "자 산 총 계"), case folded, and a leading outline
/// marker dropped ("Ⅰ.", "(1)", "1.", "가."), since renumbering a section
/// does not make its rows different rows.
pub fn label_key(text: &str) -> Option<String> {
    let compact = text.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).take(MAX_LABEL);
    let compact: String = compact.collect();
    let key = strip_outline_marker(&compact);
    let key = if key.is_empty() { compact.as_str() } else { key };
    (!key.is_empty()).then(|| key.to_owned())
}

pub(super) fn is_roman(c: char) -> bool {
    ('\u{2160}'..='\u{217F}').contains(&c)
}

pub(super) fn is_hangul_counter(c: char) -> bool {
    "가나다라마바사아자차카타파하".contains(c)
}

/// Drops one leading outline marker: `(1)`, `(가)`, `1.`, `1)`, `가.`, `Ⅰ.`, or
/// a bare Roman numeral directly before the label.
pub(super) fn strip_outline_marker(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix('(') {
        if let Some(end) = rest.find(')') {
            let inner = &rest[..end];
            let counter =
                inner.chars().all(|c| c.is_ascii_digit()) || inner.chars().all(|c| is_roman(c) || is_hangul_counter(c));
            if !inner.is_empty() && inner.chars().count() <= 3 && counter {
                return &rest[end + 1..];
            }
        }
        return s;
    }
    let digits: usize = s.chars().take_while(char::is_ascii_digit).map(char::len_utf8).sum();
    let romans: usize = s.chars().take_while(|c| is_roman(*c)).map(char::len_utf8).sum();
    let hangul = s.chars().next().filter(|c| is_hangul_counter(*c)).map_or(0, char::len_utf8);
    // Outline numbers stay short; "2025.12.31" is a date, not section 2025.
    for (lead, max) in [(digits, 2), (romans, 9), (hangul, 3)] {
        if lead == 0 || lead > max {
            continue;
        }
        let rest = &s[lead..];
        if let Some(stripped) = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
            return stripped;
        }
        if lead == romans && !rest.is_empty() {
            return rest;
        }
    }
    s
}

/// A number written as text, as exported statements do: "1,234", "(1,234)",
/// "-12.5", "12%". `None` for anything else, such as the numbers of notes and
/// headings: "4,5" is notes 4 and 5, and "1." the first heading.
pub fn numeric_text(text: &str) -> Option<f64> {
    let t = text.trim();
    let (negative, t) = match t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        Some(inner) => (true, inner.trim()),
        None => (false, t),
    };
    let (scale, t) = match t.strip_suffix('%') {
        Some(x) => (0.01, x),
        None => (1.0, t),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (whole, fraction) = t.split_once('.').map_or((t, None), |(whole, fraction)| (whole, Some(fraction)));
    let whole = whole.strip_prefix(['-', '+']).unwrap_or(whole);
    // Commas stand between groups of three digits, or there are none.
    let grouped = |(first, rest): (&str, &str)| {
        digits(first) && first.len() <= 3 && rest.split(',').all(|group| digits(group) && group.len() == 3)
    };
    let well_formed = whole.split_once(',').map_or_else(|| digits(whole), grouped);
    // ".5" has no whole part.
    if !(well_formed || whole.is_empty() && fraction.is_some()) || !fraction.is_none_or(digits) {
        return None;
    }
    let n: f64 = t.replace(',', "").parse().ok()?;
    Some(if negative { -n } else { n } * scale)
}

/// Whether a text is nothing but figures: an amount, or the number of a note
/// or a heading ("4,5", "1."), which names a column no more than an amount does.
fn only_figures(text: &str) -> bool {
    numeric_text(text.replace(',', "").trim_end_matches('.')).is_some()
}

/// What tokens are read with besides the cells, so that two cells the
/// comparison will call equal are equal to the alignment too.
#[derive(Clone, Copy)]
pub(super) struct Reading<'a> {
    /// The comparison's tolerance, for number tokens.
    pub(super) tolerance: f64,
    /// When the two workbooks use different date systems: what to add to
    /// this workbook's date serials to put them on the 1900 scale.
    pub(super) date_offset: Option<f64>,
    /// What the base workbook's links and sheets are called in the other.
    pub(super) naming: &'a Naming,
    /// Whether this is the base workbook.
    pub(super) base: bool,
}

pub(super) fn display_label(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 60 { collapsed.chars().take(60).collect::<String>() + "…" } else { collapsed }
}

/// A cell's text as a column header: anything but figures. Numbers are
/// headers by what is beside them ([`head_columns`]), and dates by what is
/// below ([`Grid::new`]).
fn header_text(cell: &Cell) -> Option<String> {
    text_of(cell).filter(|t| !only_figures(t.trim())).map(display_label)
}

/// What is above a number in its column.
#[derive(Clone, Copy, PartialEq)]
enum Above {
    Nothing,
    /// Cells, none of which is a header.
    Figures,
    Header,
}

/// Whether the numbers of a top row head their columns, each given with what
/// is above it. They do when all of them are years, or all months or days, and
/// at least half of the numbers from the least to the greatest are there, in
/// any order: a workbook where a year was moved, or a month deleted, must not
/// lose the headings the other has. Any other row holds amounts, and one that
/// happens to look like a year (1,950) names nothing: a heading that changes
/// with the figures would keep its column from pairing.
///
/// None of them has figures above it, as amounts do. Quantities run like months
/// too (3 and 4), but each under a heading, where of the months at most the
/// first stands under one (their year). A year alone in its row has no
/// neighbours to tell by, so it must have nothing above it.
fn head_columns(numbers: &[(f64, Above)]) -> bool {
    let all_in = |range: RangeInclusive<u16>| -> Option<BTreeSet<u16>> {
        numbers.iter().map(|(n, _)| range.clone().find(|k| f64::from(*k).total_cmp(n).is_eq())).collect()
    };
    if numbers.iter().any(|(_, above)| *above == Above::Figures) {
        return false;
    }
    let years = all_in(1900..=2100);
    if let [(_, above)] = numbers {
        return years.is_some() && *above == Above::Nothing;
    }
    let bare = numbers.iter().any(|(_, above)| *above == Above::Nothing);
    let run = years.or_else(|| all_in(1..=31).filter(|_| bare)).unwrap_or_default();
    let span = run.last().zip(run.first()).map_or(0, |(last, first)| last - first);
    run.len() > 1 && usize::from(span) < 2 * run.len()
}

pub(super) fn text_of(cell: &Cell) -> Option<&str> {
    match &cell.value {
        Value::Text(t) if !t.trim().is_empty() => Some(t),
        _ => None,
    }
}

/// How many content rows at the top of a sheet may hold column headers.
pub(super) const HEADER_ROWS: usize = 10;

/// Rows and columns of one sheet with content, for alignment.
pub(super) struct Grid<'a> {
    pub(super) sheet: &'a Sheet,
    /// Content rows, in order.
    pub(super) rows: Vec<&'a Row>,
    /// Columns with content, in order, each with its content cells by row.
    pub(super) cols: Vec<(u32, Vec<(u32, &'a Cell)>)>,
    /// Each column's header texts in the top content rows, in row order;
    /// the first is the column's label.
    pub(super) headers: HashMap<u32, Vec<String>>,
    reading: Reading<'a>,
    /// With a date offset: the cells, by row and column, that show a date.
    dates: HashSet<(u32, u32)>,
}

impl<'a> Grid<'a> {
    pub(super) fn new(sheet: &'a Sheet, formats: &Formats, reading: Reading<'a>) -> Self {
        let has_tokens =
            |c: &Cell| value_bytes(&c.value, 0.0).is_some() || c.formula.as_ref().is_some_and(|f| !f.text.is_empty());
        let rows: Vec<&Row> = sheet.rows.iter().filter(|r| r.cells.iter().any(has_tokens)).collect();
        let mut by_col: std::collections::BTreeMap<u32, Vec<(u32, &Cell)>> = std::collections::BTreeMap::new();
        for row in &rows {
            for cell in row.cells.iter().filter(|c| has_tokens(c)) {
                by_col.entry(cell.col).or_default().push((row.index, cell));
            }
        }
        let cols: Vec<(u32, Vec<(u32, &Cell)>)> = by_col.into_iter().collect();
        let date = |c: &Cell| formats.iso_date(c.style, &c.value);
        let number = |c: &Cell| match &c.value {
            Value::Number(n) => date(c).is_none().then_some(*n),
            // "2025" typed as text is a year too; "2,025" is an amount.
            Value::Text(t) => numeric_text(t).map(|n| if t.contains(',') { f64::NAN } else { n }),
            _ => None,
        };
        let mut headers: HashMap<u32, Vec<String>> = cols.iter().map(|(col, _)| (*col, Vec::new())).collect();
        for row in rows.iter().take(HEADER_ROWS) {
            // Each cell, the cells of its column, and where among them it is.
            let columns = || {
                row.cells.iter().filter_map(|c| {
                    let cells = &cols[cols.binary_search_by_key(&c.col, |(col, _)| *col).ok()?].1;
                    Some((c, cells, cells.binary_search_by_key(&row.index, |(r, _)| *r).ok()?))
                })
            };
            let above = |c: &Cell, at: usize| match at {
                0 => Above::Nothing,
                _ if headers[&c.col].is_empty() => Above::Figures,
                _ => Above::Header,
            };
            let numbers: Vec<_> = columns().filter_map(|(c, _, at)| Some((number(c)?, above(c, at)))).collect();
            let numbers_head = head_columns(&numbers);
            for (c, cells, at) in columns() {
                let header = if let Some(d) = date(c) {
                    // A date heads a period column: the column's only date, over
                    // figures. Where dates are the records (due dates, or dates
                    // among other entries) they must not key the column.
                    let one_date = cells.iter().filter(|(_, c)| date(c).is_some()).take(2).count() == 1;
                    let figure = |c: &Cell| matches!(c.value, Value::Number(_)) && date(c).is_none();
                    (one_date && cells.get(at + 1).is_some_and(|(_, next)| figure(next))).then_some(d)
                } else if let Some(n) = number(c) {
                    numbers_head.then(|| n.to_string())
                } else {
                    header_text(c)
                };
                headers.entry(c.col).or_default().extend(header);
            }
        }
        // A cell shows a date when the section of its format that applies
        // to its value does (`[>=1000]yyyy-mm-dd;0` dates only large
        // numbers), and the date has a day: a time of day alone is the same
        // number in both date systems. This is how the comparison decides.
        let dates = if reading.date_offset.is_some() {
            let shows_a_date = |c: &Cell| formats.iso_date(c.style, &c.value).is_some_and(|d| d.contains('-'));
            rows.iter().flat_map(|r| r.cells.iter().filter(|c| shows_a_date(c)).map(|c| (r.index, c.col))).collect()
        } else {
            HashSet::new()
        };
        Self { sheet, rows, cols, headers, reading, dates }
    }

    /// A cell's value as an alignment token. Under different date systems a
    /// date is read on one scale, as the comparison reads it.
    fn value_token(&self, cell: &Cell, row: u32) -> Option<Vec<u8>> {
        match (&cell.value, self.reading.date_offset) {
            (Value::Number(n), Some(offset)) if self.dates.contains(&(row, cell.col)) => {
                value_bytes(&Value::Number(n + offset), self.reading.tolerance)
            }
            _ => value_bytes(&cell.value, self.reading.tolerance),
        }
    }

    /// What a cell at `row` contributes to alignment: its value and, when it
    /// has one, its formula in position-free form (so `=B5*2` in row 5 and
    /// `=B6*2` in row 6 are the same token, as they are after an insertion),
    /// with links and sheets under the other workbook's names. Formulas there
    /// that still have a renamed sheet's old name are read under its new one
    /// too, or rows of them would pair only with the files the other way
    /// round. A cell with neither (formatting only, or an empty string)
    /// contributes nothing, so its row or column is not an item at all.
    fn cell_tokens(&self, cell: &Cell, row: u32) -> impl Iterator<Item = Vec<u8>> {
        let formula = cell.formula.as_ref().filter(|f| !f.text.is_empty()).map(|f| {
            let tokens = formula::tokenize(&f.text);
            let Reading { naming, base, .. } = self.reading;
            let read = if base { naming.read(&tokens) } else { naming.rename(&tokens) };
            let form = formula::relative_form(&read, row, cell.col);
            [b"f".as_slice(), form.as_bytes()].concat()
        });
        self.value_token(cell, row).into_iter().chain(formula)
    }

    /// A hash of everything alignment reads, to put two grids in a fixed
    /// order whichever is the base.
    pub(super) fn digest(&self) -> u64 {
        let mut h = 0u64;
        let mut mix = |parts: &[&[u8]]| h = fnv(&[&h.to_le_bytes(), &fnv(parts).to_le_bytes()]);
        for (col, _) in &self.cols {
            let header = self.headers.get(col).map(|h| h.join("/")).unwrap_or_default();
            mix(&[&col.to_le_bytes(), header.as_bytes()]);
        }
        for row in &self.rows {
            for c in &row.cells {
                let value = value_bytes(&c.value, self.reading.tolerance).unwrap_or_default();
                let formula = c.formula.as_ref().map_or("", |f| f.text.as_str());
                mix(&[&row.index.to_le_bytes(), &c.col.to_le_bytes(), &value, formula.as_bytes()]);
            }
        }
        h
    }

    /// The written cells of one row, in column order.
    pub(super) fn row_cells(&self, row: u32) -> &'a [Cell] {
        self.sheet.rows.binary_search_by_key(&row, |r| r.index).map_or(&[][..], |i| &self.sheet.rows[i].cells[..])
    }

    pub(super) fn cell(&self, row: u32, col: u32) -> Option<&'a Cell> {
        let r = self.sheet.rows.binary_search_by_key(&row, |r| r.index).ok()?;
        let cells = &self.sheet.rows[r].cells;
        cells.binary_search_by_key(&col, |c| c.col).ok().map(|i| &cells[i])
    }

    /// The leftmost text cell of a row: the key rows align by, never
    /// reported.
    pub(super) fn row_label(row: &Row) -> Option<&str> {
        row.cells.iter().find_map(text_of)
    }

    pub(super) fn column_items(&self) -> Vec<Item> {
        self.cols
            .iter()
            .map(|(col, cells)| {
                let header = self.headers.get(col).map(Vec::as_slice).unwrap_or_default();
                let mut tokens: Vec<u64> = cells
                    .iter()
                    .flat_map(|(r, c)| {
                        // A column's formulas change form whenever a column they
                        // refer to moves, so they only stand in for a missing value.
                        let value = self.value_token(c, *r);
                        let formula = if value.is_none() { self.cell_tokens(c, *r).collect() } else { Vec::new() };
                        value.into_iter().chain(formula)
                    })
                    .map(|b| fnv(&[&b]))
                    .collect();
                tokens.sort_unstable();
                Item { key: label_key(&header.join("/")), tokens, shape: 0 }
            })
            .collect()
    }

    /// Row items whose tokens tie each value to its aligned column, so a
    /// value only counts as shared when it sits in the matching column.
    pub(super) fn row_items(&self, col_ids: &HashMap<u32, u32>) -> Vec<Item> {
        self.rows
            .iter()
            .map(|row| {
                let mut tokens = Vec::new();
                let mut shape = Vec::new();
                for c in &row.cells {
                    let Some(id) = col_ids.get(&c.col) else { continue };
                    let before = tokens.len();
                    tokens.extend(self.cell_tokens(c, row.index).map(|bytes| fnv(&[&id.to_le_bytes(), &bytes])));
                    if tokens.len() > before {
                        shape.extend_from_slice(&id.to_le_bytes());
                    }
                }
                tokens.sort_unstable();
                // Cells arrive in column order, so the shape needs no sorting.
                let shape = if shape.is_empty() { 0 } else { fnv(&[&shape]) };
                Item { key: Self::row_label(row).and_then(label_key), tokens, shape }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Above, head_columns, label_key, numeric_text, only_figures};

    #[test]
    fn labels_drop_spacing_case_and_outline_markers() {
        for (text, key) in [
            ("자 산 총 계", "자산총계"),
            ("    Ⅰ. 유동자산", "유동자산"),
            ("Ⅱ비유동자산", "비유동자산"),
            ("(1)  당좌자산", "당좌자산"),
            ("1. Cash", "cash"),
            ("가. 현금", "현금"),
            ("2025", "2025"),
            ("2025.12.31", "2025.12.31"),
            ("가지급금", "가지급금"),
            ("(주)우성", "(주)우성"),
            ("(1)", "(1)"),
        ] {
            assert_eq!(label_key(text).as_deref(), Some(key), "{text}");
        }
        assert_eq!(label_key("   "), None);
        // The rest of a long text is told apart by the row's values.
        assert_eq!(label_key(&"가 나".repeat(10_000)), Some("가나".repeat(200)));
    }

    #[test]
    fn number_tokens_follow_the_tolerance_only_for_large_numbers() {
        use super::{Value, value_bytes};
        let token = |n: f64, tolerance: f64| value_bytes(&Value::Number(n), tolerance);
        // Zero has one token, whatever its sign.
        assert_eq!(token(0.0, 0.0), token(-0.0, 0.0));
        assert_ne!(token(1.0, 0.0), token(1.0 + f64::EPSILON, 0.0));
        // Under a tolerance, an amount and the same amount with noise share
        // a token, also when it is typed to the cent.
        for amount in [1234.56, 99_999.99, -4321.04, 1_000_000.0] {
            assert_eq!(token(amount, 0.01), token(amount + 1e-9, 0.01), "{amount}");
        }
        assert_ne!(token(1234.56, 0.01), token(1235.56, 0.01));
        // Numbers small against the tolerance keep their own tokens: rates
        // under a tolerance sized for amounts still tell rows apart.
        assert_ne!(token(0.035, 0.5), token(0.0425, 0.5));
        assert_eq!(token(0.035, 0.5), token(0.035, 0.0));
    }

    #[test]
    fn numbers_written_as_text_parse() {
        assert_eq!(numeric_text("19,555,301,961"), Some(19_555_301_961.0));
        assert_eq!(numeric_text("(1,000)"), Some(-1000.0));
        assert_eq!(numeric_text("-12.5"), Some(-12.5));
        assert_eq!(numeric_text("50%"), Some(0.5));
        assert_eq!(numeric_text("+1,234.50"), Some(1234.5));
        assert_eq!(numeric_text("-.5"), Some(-0.5));
        for not in
            ["", "-", ".", "1-2", "abc", "12원", "1.2.3", "4,5", "4,5,6", "1,2345", "1234,567", ",123", "1.", "0.1,234"]
        {
            assert_eq!(numeric_text(not), None, "{not}");
        }
        // A note's number is no amount, and no heading either.
        for figures in ["1,000", "4,5", "1.", "(3)", "12%"] {
            assert!(only_figures(figures), "{figures}");
        }
        for heading in ["1월", "2025.12.31", "1-2", "가."] {
            assert!(!only_figures(heading), "{heading}");
        }
    }

    #[test]
    fn numbers_head_columns_when_they_run_like_years_or_months() {
        let heads = |numbers: &[f64], above: Above| {
            head_columns(&numbers.iter().map(|n| (*n, above)).collect::<Vec<(f64, Above)>>())
        };
        let months: Vec<f64> = (1..=12).map(f64::from).collect();
        let without_june = [&months[..5], &months[6..]].concat();
        for row in [
            &*months,
            &without_june,
            &[2025.0, 2024.0],
            &[2025.0, 2023.0],
            &[2023.0, 2025.0, 2024.0],
            &[2025.0, 2025.0, 2024.0, 2024.0],
            &[31.0, 30.0, 29.0],
        ] {
            assert!(heads(row, Above::Nothing) && !heads(row, Above::Figures), "{row:?}");
        }
        for row in [
            &[1950.0, 1963.0][..],
            &[2025.0, 2025.0],
            &[2025.0, 2024.5],
            &[1.0, 2024.0, 2025.0],
            &[2025.0, 2024.0, f64::NAN],
            &[0.0, 1.0],
            &[31.0, 32.0],
            &[501.0, 502.0],
            &[7.0],
            &[],
        ] {
            assert!(!heads(row, Above::Nothing), "{row:?}");
        }
        // Years stand under a heading of their own (this year, last year), and
        // months under a year at most, over the first. Quantities have one each.
        assert!(heads(&[2025.0, 2024.0], Above::Header) && !heads(&[3.0, 4.0], Above::Header));
        assert!(head_columns(&[(1.0, Above::Header), (2.0, Above::Nothing), (3.0, Above::Nothing)]));
        assert!(heads(&[2025.0], Above::Nothing));
        assert!(!heads(&[2025.0], Above::Header));
    }
}
