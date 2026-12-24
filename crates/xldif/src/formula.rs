//! Excel formulas as tokens, for comparing formulas across a structural edit.
//!
//! A formula is split into references and everything else. References are
//! what move: [`shift`] offsets their relative parts (expanding a shared
//! formula to the cells after its anchor), and [`SheetMap::adjust`] carries them
//! through a row and column alignment, the way Excel adjusts a formula when
//! rows or columns are inserted or deleted. Two formulas are the same when
//! their tokens agree, ignoring spacing and the case of names.
//!
//! Whatever a sheet name qualifies (cells, a defined name, `#REF!`) is one
//! [`Reference`], so a renamed sheet or a renumbered external link is read
//! under its other name in one place, before the cells are carried over.
//!
//! The tokenizer is deliberately forgiving: anything it does not recognize
//! (structured table references, malformed text) passes through as opaque
//! text, which compares as written but is never adjusted. One odd formula
//! never fails a comparison.

// Short names (a, b for two formulas; r, c for row and column) read best here.
#![allow(clippy::many_single_char_names)]

use std::fmt::Write as _;

use crate::cellref::{MAX_COL, MAX_ROW, col_name, parse_col};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    Cell {
        row: u32,
        col: u32,
        row_abs: bool,
        col_abs: bool,
    },
    /// A whole row, as in `3:5`.
    Row {
        row: u32,
        abs: bool,
    },
    /// A whole column, as in `B:D`.
    Col {
        col: u32,
        abs: bool,
    },
}

/// The sheet of a reference whose sheet was deleted, which Excel writes as
/// `#REF!A1`. No sheet can have this name: brackets are not allowed in one.
const DELETED_SHEET: &str = "[#REF]";

impl Point {
    /// Its row, unless it is a whole column.
    pub fn row(&self) -> Option<u32> {
        match *self {
            Self::Cell { row, .. } | Self::Row { row, .. } => Some(row),
            Self::Col { .. } => None,
        }
    }

    /// Its column, unless it is a whole row.
    pub fn col(&self) -> Option<u32> {
        match *self {
            Self::Cell { col, .. } | Self::Col { col, .. } => Some(col),
            Self::Row { .. } => None,
        }
    }

    /// Whether its row, and whether its column, goes with the cell that the
    /// formula is in.
    fn relative(&self) -> [bool; 2] {
        match *self {
            Self::Cell { row_abs, col_abs, .. } => [!row_abs, !col_abs],
            Self::Row { abs, .. } => [!abs, false],
            Self::Col { abs, .. } => [false, !abs],
        }
    }

    /// The point in another row and column, where it has one.
    fn at(self, at_row: Option<u32>, at_col: Option<u32>) -> Self {
        match self {
            Self::Cell { row, col, row_abs, col_abs } => {
                Self::Cell { row: at_row.unwrap_or(row), col: at_col.unwrap_or(col), row_abs, col_abs }
            }
            Self::Row { row, abs } => Self::Row { row: at_row.unwrap_or(row), abs },
            Self::Col { col, abs } => Self::Col { col: at_col.unwrap_or(col), abs },
        }
    }
}

/// The first and last of the rows, or of the columns, that cells span.
pub type Span = (u32, u32);

/// The rows and the columns that a reference's cells span, by the points it
/// is written with; `None` for the one it leaves out (`B:C`, `3:5`).
pub fn spans(start: &Point, end: Option<&Point>) -> [Option<Span>; 2] {
    let end = end.unwrap_or(start);
    [Point::row, Point::col].map(|part| part(start).zip(part(end)).map(|(a, b)| (a.min(b), a.max(b))))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// What stands before the `!`, unquoted: a sheet, a 3-D span
    /// (`Jan:Dec`), either in another workbook (`[1]Prices`), or that
    /// workbook alone (`[1]`). `None` for this sheet.
    pub sheet: Option<String>,
    pub target: Target,
}

impl Reference {
    /// Whether what it read was deleted, the cells or their whole sheet.
    pub fn is_lost(&self) -> bool {
        self.target == Target::Gone || self.sheet.as_deref() == Some(DELETED_SHEET)
    }

    /// The forms a reference has once its sheet was deleted: `#REF!A1`, as
    /// Excel writes it, or `#REF!` alone.
    pub fn without_sheet(&self) -> [Self; 2] {
        [
            Self { sheet: Some(DELETED_SHEET.to_owned()), target: self.target.clone() },
            Self { sheet: None, target: Target::Gone },
        ]
    }

    /// Whether it goes with the cell it is in, in its rows and in its columns.
    pub fn relative(&self) -> [bool; 2] {
        let Target::Cells { start, end } = &self.target else { return [false; 2] };
        let [a, b] = [start, end.as_ref().unwrap_or(start)].map(Point::relative);
        [a[0] || b[0], a[1] || b[1]]
    }

    /// Whether it reads round the edge of the sheet, in the cell at `row`,
    /// `col`.
    pub fn goes_round(&self, row: u32, col: u32) -> bool {
        let Target::Cells { start, end } = &self.target else { return false };
        let round = |n: u32, from: u32, max: u32| distance(n, from, max) != i64::from(n) - i64::from(from);
        [Some(start), end.as_ref()].into_iter().flatten().any(|point| {
            let [by_row, by_col] = point.relative();
            point.row().is_some_and(|n| by_row && round(n, row, MAX_ROW))
                || point.col().is_some_and(|n| by_col && round(n, col, MAX_COL))
        })
    }
}

/// Whether a formula lost a reference on its way from `read` to `carried`,
/// which has the same references in the same places.
pub fn loses(read: &[Token], carried: &[Token]) -> bool {
    let references = |tokens: &'_ [Token]| -> Vec<bool> {
        tokens.iter().filter_map(|t| if let Token::Ref(r) = t { Some(r.is_lost()) } else { None }).collect()
    };
    references(read).iter().zip(references(carried)).any(|(was, is)| is && !was)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Cells {
        start: Point,
        /// The far corner of a range; both points have the same kind.
        end: Option<Point>,
    },
    /// A defined name, table, function, or link item (with its quotes) of
    /// the sheet or workbook before it (`Sheet1!Rate`). Compared without
    /// case; one with nothing before it is [`Token::Text`].
    Name(String),
    /// `#REF!`: the cells were deleted or shifted off the grid.
    Gone,
}

impl Target {
    /// A reference written with these points, over other rows and columns.
    pub fn over(start: &Point, end: Option<&Point>, [rows, cols]: [Option<Span>; 2]) -> Self {
        let first = start.at(rows.map(|s| s.0), cols.map(|s| s.0));
        Self::Cells { start: first, end: end.map(|end| end.at(rows.map(|s| s.1), cols.map(|s| s.1))) }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    Ref(Reference),
    /// A string literal's content, compared exactly.
    Str(String),
    /// Anything else: functions, names, numbers, operators. Compared without
    /// case; whitespace tokens are ignored.
    Text(String),
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '$' | '\\') || (!c.is_ascii() && !c.is_whitespace())
}

/// Splits `$A$1`, `A1`, `$A`, `3` into a point; `None` if it is not one.
fn parse_point(word: &str) -> Option<Point> {
    let (col_abs, rest) = word.strip_prefix('$').map_or((false, word), |r| (true, r));
    let letters = rest.chars().take_while(char::is_ascii_alphabetic).count();
    let (col_part, rest) = rest.split_at(letters);
    let (row_abs, digits) = rest.strip_prefix('$').map_or((false, rest), |r| (true, r));
    let row = (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && !digits.starts_with('0'))
        .then(|| digits.parse::<u32>().ok())
        .flatten()
        .filter(|r| *r <= MAX_ROW);
    match (col_part.is_empty(), digits.is_empty()) {
        (false, false) => Some(Point::Cell { row: row?, col: parse_col(col_part)?, row_abs, col_abs }),
        (false, true) if !row_abs => Some(Point::Col { col: parse_col(col_part)?, abs: col_abs }),
        (true, false) if !col_abs || !row_abs => {
            // `$3` is an absolute row; a bare `3` alone is a number, which
            // only becomes a row inside a range (the caller checks that).
            Some(Point::Row { row: row?, abs: col_abs || row_abs })
        }
        _ => None,
    }
}

fn same_kind(a: &Point, b: &Point) -> bool {
    matches!(
        (a, b),
        (Point::Cell { .. }, Point::Cell { .. })
            | (Point::Row { .. }, Point::Row { .. })
            | (Point::Col { .. }, Point::Col { .. })
    )
}

/// Parses `A1`, `A1:B2`, `A:C`, or `1:3` from the start of `s`, returning
/// the cells and the bytes used.
fn parse_cells(s: &str) -> Option<(Target, usize)> {
    let point = |s: &str| {
        let len = s.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'$').count();
        // Cells cannot run on into a longer word (`A1B`, `A1.x`), and before
        // a bracket the word is a function or a table (`LOG10(`, `Tax1[`).
        let ends = !s[len..].chars().next().is_some_and(|c| is_word_char(c) || matches!(c, '(' | '['));
        ends.then(|| parse_point(&s[..len])).flatten().map(|p| (p, len))
    };
    let (start, len) = point(s)?;
    if let Some((end, more)) = s[len..].strip_prefix(':').and_then(point)
        && same_kind(&start, &end)
    {
        return Some((Target::Cells { start, end: Some(end) }, len + 1 + more));
    }
    // Whole rows and columns only exist as ranges.
    matches!(start, Point::Cell { .. }).then_some((Target::Cells { start, end: None }, len))
}

fn starts_with_ref_error(s: &str) -> bool {
    s.get(..5).is_some_and(|t| t.eq_ignore_ascii_case("#REF!"))
}

/// The sheet prefix `s` starts with (`Sheet!`, `'My sheet'!`, `Jan:Dec!`,
/// `[1]Prices!`, `[1]!`), as [`Reference::sheet`] holds it, and the bytes
/// used with the `!`.
fn parse_sheet(s: &str) -> Option<(String, usize)> {
    if starts_with_ref_error(s) {
        return Some((DELETED_SHEET.to_owned(), 5));
    }
    if s.starts_with('\'') {
        let (sheet, len) = quoted(s, '\'');
        return s[len..].starts_with('!').then_some((sheet, len + 1));
    }
    let book = if s.starts_with('[') { bracketed_len(s) } else { 0 };
    let first = word_len(&s[book..]);
    let mut len = book + first;
    if first > 0
        && let Some(last) = s[len..].strip_prefix(':').map(word_len).filter(|n| *n > 0)
        && s[len + 1 + last..].starts_with('!')
    {
        len += 1 + last;
    }
    (len > 0 && s[len..].starts_with('!')).then(|| (s[..len].to_owned(), len + 1))
}

/// Parses a reference from the start of `s`, returning the bytes used.
fn parse_reference(s: &str) -> Option<(Reference, usize)> {
    let gone = |s: &str| starts_with_ref_error(s).then_some((Target::Gone, 5));
    if let Some((sheet, used)) = parse_sheet(s) {
        let rest = &s[used..];
        // What a DDE or OLE link reads is quoted: `[1]!'item 1'`.
        let len = || if rest.starts_with('\'') { quoted(rest, '\'').1 } else { name_len(rest) };
        let name = || Some(len()).filter(|n| *n > 0).map(|n| (Target::Name(rest[..n].to_owned()), n));
        if let Some((target, len)) = gone(rest).or_else(|| parse_cells(rest)).or_else(name) {
            return Some((Reference { sheet: Some(sheet), target }, used + len));
        }
    }
    let (target, len) = gone(s).or_else(|| parse_cells(s))?;
    Some((Reference { sheet: None, target }, len))
}

/// The length of the word starting `s` (sheet names, names, references).
fn word_len(s: &str) -> usize {
    s.chars().take_while(|c| is_word_char(*c)).map(char::len_utf8).sum()
}

/// The length of the name starting `s`, with the columns a table's name
/// takes: `Table1[Column]`, `Table1[[#This Row],[A]]`.
fn name_len(s: &str) -> usize {
    let word = word_len(s);
    if word > 0 && s[word..].starts_with('[') { word + bracketed_len(&s[word..]) } else { word }
}

/// The longest formula read as tokens, in bytes. Excel allows 8,192
/// characters.
const MAX_FORMULA: usize = 1 << 16;

/// Tokenizes a formula as stored (without the leading `=`). One longer than
/// any of Excel's is one opaque text.
pub fn tokenize(formula: &str) -> Vec<Token> {
    if formula.len() > MAX_FORMULA {
        return vec![Token::Text(formula.to_owned())];
    }
    let mut out = Vec::new();
    let mut rest = formula;
    while let Some(c) = rest.chars().next() {
        let (token, len) = if c == '"' {
            let (literal, len) = quoted(rest, '"');
            (Token::Str(literal), len)
        } else if let Some((reference, len)) = parse_reference(rest) {
            (Token::Ref(reference), len)
        } else {
            let len = match c {
                '\'' => quoted(rest, '\'').1,
                '[' | '#' => opaque_len(rest),
                _ if c.is_whitespace() => rest.chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum(),
                _ => name_len(rest).max(c.len_utf8()),
            };
            (Token::Text(rest[..len].to_owned()), len)
        };
        out.push(token);
        rest = &rest[len..];
    }
    out
}

/// A `q`-quoted run with doubled quotes as escapes: its content and the
/// bytes used, including both quotes (or to the end when unterminated).
fn quoted(s: &str, q: char) -> (String, usize) {
    let mut content = String::new();
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == q {
            if chars.peek().is_some_and(|(_, n)| *n == q) {
                content.push(q);
                chars.next();
            } else {
                return (content, i + c.len_utf8());
            }
        } else {
            content.push(c);
        }
    }
    (content, s.len())
}

/// Writes `text` as [`quoted`] reads it.
fn write_quoted(out: &mut String, text: &str, q: char) {
    out.push(q);
    for (i, part) in text.split(q).enumerate() {
        if i > 0 {
            out.extend([q, q]);
        }
        out.push_str(part);
    }
    out.push(q);
}

/// The length of a balanced `[...]` group at the start of `s`. Inside one,
/// `'` marks the character after it as part of a column's name:
/// `[Weight'[kg']]` is the column `Weight[kg]`.
fn bracketed_len(s: &str) -> usize {
    let mut depth = 0usize;
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => {
                chars.next();
            }
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// An opaque run starting with `[` or `#`: brackets, then word characters
/// and the `!`, `?`, `/` that error literals and external references use.
fn opaque_len(s: &str) -> usize {
    let mut len = if s.starts_with('[') { bracketed_len(s) } else { 1 };
    for c in s[len..].chars() {
        if is_word_char(c) || matches!(c, '!' | '?' | '/' | ':' | '\'') {
            len += c.len_utf8();
        } else {
            break;
        }
    }
    len
}

fn render_point(out: &mut String, p: &Point) {
    let dollar = |abs: bool| if abs { "$" } else { "" };
    match *p {
        Point::Cell { row, col, row_abs, col_abs } => {
            let _ = write!(out, "{}{}{}{row}", dollar(col_abs), col_name(col), dollar(row_abs));
        }
        Point::Row { row, abs } => {
            let _ = write!(out, "{}{row}", dollar(abs));
        }
        Point::Col { col, abs } => {
            let _ = write!(out, "{}{}", dollar(abs), col_name(col));
        }
    }
}

/// Whether Excel would quote this sheet name in a reference: names that
/// are not plain words, start with a digit, or read as a cell, an R1C1
/// reference, or a boolean.
fn needs_quotes(sheet: &str) -> bool {
    let upper = sheet.to_ascii_uppercase();
    let r1c1 = {
        let rest =
            upper.strip_prefix('R').map_or(upper.as_str(), |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
        let rest = rest.strip_prefix('C').map_or(rest, |r| r.trim_start_matches(|c: char| c.is_ascii_digit()));
        rest.is_empty() && (upper.starts_with('R') || upper.starts_with('C'))
    };
    sheet.is_empty()
        || sheet.chars().next().is_some_and(|c| c.is_ascii_digit())
        || !sheet.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        || matches!(parse_point(sheet), Some(Point::Cell { .. }))
        || r1c1
        || upper == "TRUE"
        || upper == "FALSE"
}

/// `Sheet!`, `'My sheet'!`, `Jan:Dec!`, `[1]Prices!`, or `[1]!` as Excel
/// writes it.
fn write_sheet(out: &mut String, sheet: &str) {
    if sheet == DELETED_SHEET {
        out.push_str("#REF!");
        return;
    }
    // An external workbook index or a 3-D span is quoted as a whole only
    // when one of its names needs it.
    let names = sheet.strip_prefix('[').and_then(|r| r.split_once(']')).map(|(_, names)| names);
    let bare = match names {
        Some("") => true,
        names => !names.unwrap_or(sheet).split(':').any(needs_quotes),
    };
    if bare {
        out.push_str(sheet);
    } else {
        write_quoted(out, sheet, '\'');
    }
    out.push('!');
}

/// Formula text from tokens, as Excel would store it.
pub fn render(tokens: &[Token]) -> String {
    let mut out = String::new();
    for t in tokens {
        match t {
            Token::Ref(r) => {
                if let Some(sheet) = &r.sheet {
                    write_sheet(&mut out, sheet);
                }
                match &r.target {
                    Target::Cells { start, end } => {
                        render_point(&mut out, start);
                        if let Some(end) = end {
                            out.push(':');
                            render_point(&mut out, end);
                        }
                    }
                    Target::Name(name) => out.push_str(name),
                    Target::Gone => out.push_str("#REF!"),
                }
            }
            Token::Str(s) => write_quoted(&mut out, s, '"'),
            Token::Text(t) => out.push_str(t),
        }
    }
    out
}

fn is_spacing(t: &Token) -> bool {
    matches!(t, Token::Text(s) if s.trim().is_empty())
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}

/// Whether two references are the same, as [`same`] compares them.
pub fn same_reference(a: &Reference, b: &Reference) -> bool {
    let sheets = match (&a.sheet, &b.sheet) {
        (Some(s), Some(t)) => same_name(s, t),
        (s, t) => s == t,
    };
    sheets
        && match (&a.target, &b.target) {
            (Target::Name(m), Target::Name(n)) => same_name(m, n),
            (s, t) => s == t,
        }
}

/// Whether two token streams are the same formula: spacing ignored, names
/// compared without case, string literals and cells exactly.
pub fn same(a: &[Token], b: &[Token]) -> bool {
    let same_token = |p: &Token, q: &Token| match (p, q) {
        (Token::Text(p), Token::Text(q)) => same_name(p, q),
        (Token::Ref(p), Token::Ref(q)) => same_reference(p, q),
        _ => p == q,
    };
    let (mut x, mut y) = (a.iter().filter(|t| !is_spacing(t)), b.iter().filter(|t| !is_spacing(t)));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if same_token(p, q) => {}
            _ => return false,
        }
    }
}

/// The formula as written in the cell at `row`, `col`, in a position-free
/// form: relative parts become offsets (`R[-1]C[0]`) and `$` parts stay
/// absolute. Equal forms in neighbouring cells mean "the same formula
/// filled down or across", which is how a block of changes folds into one.
/// In one cell, forms are equal exactly when the formulas are the [`same`].
///
/// An offset is the shorter way round the sheet's edges: a rule that reads
/// the row above is `B1<>B1048576` where it is written for the first row.
pub fn relative_form(tokens: &[Token], row: u32, col: u32) -> String {
    let point = |out: &mut String, p: &Point| match *p {
        Point::Cell { row: r, col: c, row_abs, col_abs } => {
            let rr = if row_abs { format!("R{r}") } else { format!("R[{}]", distance(r, row, MAX_ROW)) };
            let cc = if col_abs { format!("C{c}") } else { format!("C[{}]", distance(c, col, MAX_COL)) };
            out.push_str(&rr);
            out.push_str(&cc);
        }
        Point::Row { row: r, abs } => {
            let _ = if abs { write!(out, "R{r}") } else { write!(out, "R[{}]", distance(r, row, MAX_ROW)) };
        }
        Point::Col { col: c, abs } => {
            let _ = if abs { write!(out, "C{c}") } else { write!(out, "C[{}]", distance(c, col, MAX_COL)) };
        }
    };
    let mut out = String::new();
    for t in tokens {
        if is_spacing(t) {
            continue;
        }
        // Between tokens, or two names (`Red Tax`, what both cover) would
        // read as one.
        out.push(' ');
        match t {
            Token::Ref(r) => {
                if let Some(sheet) = &r.sheet {
                    write_quoted(&mut out, &sheet.to_lowercase(), '\'');
                    out.push('!');
                }
                match &r.target {
                    Target::Cells { start, end } => {
                        point(&mut out, start);
                        if let Some(end) = end {
                            out.push(':');
                            point(&mut out, end);
                        }
                    }
                    Target::Name(name) => out.push_str(&name.to_lowercase()),
                    Target::Gone => out.push_str("#ref!"),
                }
            }
            Token::Str(s) => write_quoted(&mut out, s, '"'),
            Token::Text(s) => out.push_str(&s.to_lowercase()),
        }
    }
    out
}

/// How far `n` is after `from`, the shorter way round the sheet's edges.
fn distance(n: u32, from: u32, max: u32) -> i64 {
    let (far, max) = (i64::from(n) - i64::from(from), i64::from(max));
    if far > max / 2 {
        far - max
    } else if far <= -max / 2 {
        far + max
    } else {
        far
    }
}

/// Where a line is after a shift, given the last one of the sheet.
type Offset = fn(u32, i64, u32) -> Option<u32>;

fn offset(n: u32, by: i64, max: u32) -> Option<u32> {
    u32::try_from(i64::from(n) + by).ok().filter(|v| (1..=max).contains(v))
}

fn offset_round(n: u32, by: i64, max: u32) -> Option<u32> {
    u32::try_from((i64::from(n) - 1 + by).rem_euclid(i64::from(max)) + 1).ok()
}

fn shift_point(p: &Point, rows: i64, cols: i64, offset: Offset) -> Option<Point> {
    Some(match *p {
        Point::Cell { row, col, row_abs, col_abs } => Point::Cell {
            row: if row_abs { row } else { offset(row, rows, MAX_ROW)? },
            col: if col_abs { col } else { offset(col, cols, MAX_COL)? },
            row_abs,
            col_abs,
        },
        Point::Row { row, abs } => Point::Row { row: if abs { row } else { offset(row, rows, MAX_ROW)? }, abs },
        Point::Col { col, abs } => Point::Col { col: if abs { col } else { offset(col, cols, MAX_COL)? }, abs },
    })
}

/// The formula as it reads `rows` down and `cols` right of where it was
/// written: relative parts move, `$` parts stay. This is how a shared
/// formula reads in each cell after its anchor.
pub fn shift(tokens: &[Token], rows: i64, cols: i64) -> Vec<Token> {
    shift_by(tokens, rows, cols, offset)
}

/// The formula of a rule as it reads `rows` down and `cols` right of the cell
/// it was written for. Off one edge of the sheet it goes on from the other.
pub fn shift_round(tokens: &[Token], rows: i64, cols: i64) -> Vec<Token> {
    shift_by(tokens, rows, cols, offset_round)
}

fn shift_by(tokens: &[Token], rows: i64, cols: i64, offset: Offset) -> Vec<Token> {
    map_cells(tokens, |_, start, end| {
        let start = shift_point(start, rows, cols, offset)?;
        let end = end.map(|e| shift_point(e, rows, cols, offset));
        Some(match end {
            None => Target::Cells { start, end: None },
            Some(end) => Target::Cells { start, end: Some(end?) },
        })
    })
}

/// The tokens with the cells of every reference replaced by what `f` makes
/// of its sheet, start, and end: `None` where nothing is left of them.
fn map_cells(tokens: &[Token], f: impl Fn(Option<&str>, &Point, Option<&Point>) -> Option<Target>) -> Vec<Token> {
    tokens
        .iter()
        .map(|t| match t {
            Token::Ref(Reference { sheet, target: Target::Cells { start, end } }) => {
                let target = f(sheet.as_deref(), start, end.as_ref()).unwrap_or(Target::Gone);
                Token::Ref(Reference { sheet: sheet.clone(), target })
            }
            other => other.clone(),
        })
        .collect()
}

/// Maps base row (or column) numbers to the other side's numbers, from an
/// alignment of content rows.
///
/// Numbers between two paired rows (blank rows, cells no row item covered)
/// are matched in order with the other side's blank rows in the same gap,
/// skipping rows that were deleted, inserted, or moved there. When the two
/// gaps hold different numbers of blank rows, a number keeps its offset from
/// the pair before it, less the deletions in between: a blank row someone
/// typed into is still that row. A number carried past the end of the other
/// side's gap has no row to go to and counts as deleted: the blank row was
/// removed.
#[derive(Debug, Clone, Default)]
pub struct AxisMap {
    /// Ordered `(base, other)` pairs.
    pairs: Vec<(u32, u32)>,
    /// Moved items: their own destination, outside the ordered pairs.
    moves: Vec<(u32, u32)>,
    /// Finds moves by where they went.
    destinations: Index,
    /// Base numbers whose item was deleted, sorted.
    deleted: Vec<u32>,
    /// Base numbers that are not blank but unpaired: deleted or moved away.
    base_taken: Vec<u32>,
    /// Other numbers that are not blank but unpaired: inserted or moved here.
    other_taken: Vec<u32>,
    max: u32,
}

impl AxisMap {
    pub fn new(
        mut pairs: Vec<(u32, u32)>,
        mut moves: Vec<(u32, u32)>,
        mut deleted: Vec<u32>,
        inserted: Vec<u32>,
        max: u32,
    ) -> Self {
        pairs.sort_unstable();
        moves.sort_unstable();
        deleted.sort_unstable();
        let mut base_taken: Vec<u32> = deleted.iter().copied().chain(moves.iter().map(|m| m.0)).collect();
        let mut other_taken: Vec<u32> = inserted.into_iter().chain(moves.iter().map(|m| m.1)).collect();
        base_taken.sort_unstable();
        other_taken.sort_unstable();
        let destinations = Index::new(moves.iter().map(|m| m.1).collect());
        Self { pairs, moves, destinations, deleted, base_taken, other_taken, max }
    }

    /// The identity: every number maps to itself.
    pub fn identity(max: u32) -> Self {
        Self { max, ..Self::default() }
    }

    /// Where a range's rows or columns are after the alignment: a deleted
    /// end moves inward to the nearest surviving one, as Excel shrinks a
    /// range when rows at its edge are deleted, a range whose rows moved
    /// together goes with them, and every row is still every row. `None` when
    /// nothing is left. A single row is a range of one.
    pub fn adjust(&self, (lo, hi): Span) -> Option<Span> {
        if self.is_whole((lo, hi)) {
            return Some((lo, hi));
        }
        let (first, last) = self.left(lo, hi)?;
        Some((self.map(first)?, self.map(last)?))
    }

    /// Whether a sheet has a row or column with this number.
    pub fn has(&self, n: u32) -> bool {
        (1..=self.max).contains(&n)
    }

    /// Whether these are all the rows or columns of the sheet.
    pub fn is_whole(&self, span: Span) -> bool {
        span == (1, self.max)
    }

    /// Where these rows or columns are when nothing happened around the first
    /// and the last of them, as for most references: none of them moved, and
    /// both are ordered pairs, as far from the pair before and after them as
    /// they were.
    pub fn undisturbed(&self, (lo, hi): Span) -> Option<Span> {
        if self.is_whole((lo, hi)) {
            return Some((lo, hi));
        }
        let pair = |n: u32| self.pairs.binary_search_by_key(&n, |p| p.0).ok();
        let (first, last) = (pair(lo)?, pair(hi)?);
        if !within(&self.moves, (lo, hi)).is_empty() {
            return None;
        }
        let [before, after] = self.around((lo, hi));
        let (first, last) = (self.pairs[first], self.pairs[last]);
        let same = |a: (u32, u32), b: (u32, u32)| b.0 - a.0 == b.1 - a.1;
        (same(before, first) && same(last, after)).then_some((first.1, last.1))
    }

    /// Where `n` went when its own row or column was paired or moved; `None`
    /// for numbers the alignment only interpolates or deleted.
    pub fn exact(&self, n: u32) -> Option<u32> {
        if let Ok(i) = self.pairs.binary_search_by_key(&n, |p| p.0) {
            return Some(self.pairs[i].1);
        }
        self.moves.binary_search_by_key(&n, |m| m.0).ok().map(|i| self.moves[i].1)
    }

    /// How many of `sorted` lie strictly between `lo` and `hi`.
    pub fn between(sorted: &[u32], lo: u32, hi: u32) -> u32 {
        let a = sorted.partition_point(|&x| x <= lo);
        let b = sorted.partition_point(|&x| x < hi);
        u32::try_from(b.saturating_sub(a)).unwrap_or(u32::MAX)
    }

    /// Where base number `n` is on the other side, or `None` if it was deleted.
    pub fn map(&self, n: u32) -> Option<u32> {
        if self.deleted.binary_search(&n).is_ok() {
            return None;
        }
        if let Ok(i) = self.moves.binary_search_by_key(&n, |m| m.0) {
            return Some(self.moves[i].1);
        }
        if let Ok(i) = self.pairs.binary_search_by_key(&n, |p| p.0) {
            return Some(self.pairs[i].1);
        }
        if self.pairs.is_empty() && self.base_taken.is_empty() && self.other_taken.is_empty() {
            return Some(n);
        }
        let (b1, o1, end) = self.gap(n);
        // n's place among the base gap's blank numbers, 0-based.
        let index = n - b1 - 1 - Self::between(&self.base_taken, b1, n);
        let k = self.pairs.partition_point(|p| p.0 < n);
        let same_blanks = self.pairs.get(k).is_some_and(|&(b2, o2)| {
            let base_blanks = (b2 - b1 - 1) - Self::between(&self.base_taken, b1, b2);
            base_blanks == (o2.saturating_sub(o1 + 1)).saturating_sub(Self::between(&self.other_taken, o1, o2))
        });
        let x = if same_blanks { Self::nth_free(&self.other_taken, o1, index) } else { o1.checked_add(1 + index) };
        x.filter(|&x| x < end)
    }

    /// The nearest line with a counterpart before `n` and the nearest after it,
    /// each with where it is on the other side. The sheet's edges count as such
    /// lines.
    pub fn neighbours(&self, n: u32) -> [(u32, u32); 2] {
        let [before, after] = self.around((n, n));
        let moved = within(&self.moves, (n, n));
        let moved_before = moved.start.checked_sub(1).map(|k| self.moves[k]).filter(|m| m.0 > before.0);
        let moved_after = self.moves.get(moved.end).copied().filter(|m| m.0 < after.0);
        [moved_before.unwrap_or(before), moved_after.unwrap_or(after)]
    }

    /// The ordered pairs before and after these lines, where the sheet's edges
    /// count as such.
    pub fn around(&self, span: Span) -> [(u32, u32); 2] {
        let edge = self.max.saturating_add(1);
        let pairs = within(&self.pairs, span);
        let before = pairs.start.checked_sub(1).map_or((0, 0), |k| self.pairs[k]);
        [before, self.pairs.get(pairs.end).copied().unwrap_or((edge, edge))]
    }

    /// The first and last of these lines that moved to one of `there`.
    pub fn moved(&self, span: Span, there: Span) -> Option<Span> {
        let [first, last] = self.destinations.ends(within(&self.moves, span), there)?;
        Some((self.moves[first].0, self.moves[last].0))
    }

    /// When none of these lines stayed, the two that moved to the first and the
    /// last place, if nothing that stayed lies between those.
    pub fn together(&self, span: Span) -> Option<[(u32, u32); 2]> {
        let moved = within(&self.moves, span);
        let there = self.destinations.extent(moved.clone())?;
        let from = self.pairs.partition_point(|p| p.1 < there.0);
        let apart = self.pairs.get(from).is_some_and(|p| p.1 < there.1);
        if apart || !within(&self.pairs, span).is_empty() {
            return None;
        }
        let [first, last] = [there.0, there.1].map(|n| self.destinations.ends(moved.clone(), (n, n)));
        Some([self.moves[first?[0]], self.moves[last?[0]]])
    }

    /// How many of `lines` have no counterpart.
    pub fn unmatched(&self, lines: std::ops::Range<u32>) -> u32 {
        let Some(last) = lines.end.checked_sub(1).filter(|&last| last >= lines.start) else { return 0 };
        let span = (lines.start, last);
        let matched = within(&self.pairs, span).len() + within(&self.moves, span).len();
        lines.end - lines.start - u32::try_from(matched).unwrap_or(u32::MAX)
    }

    /// The first and last of `lines` that are more than blank.
    pub fn filled(&self, lines: std::ops::Range<u32>) -> Option<Span> {
        let taken = &self.base_taken[..self.base_taken.partition_point(|&n| n < lines.end)];
        let taken = &taken[taken.partition_point(|&n| n < lines.start)..];
        let ordered = self.ordered(lines);
        let first = taken.first().copied().into_iter().chain(ordered.map(|o| o[0].0)).min()?;
        Some((first, taken.last().copied().into_iter().chain(ordered.map(|o| o[1].0)).max()?))
    }

    /// The first and last ordered pair among `lines`.
    pub fn ordered(&self, lines: std::ops::Range<u32>) -> Option<[(u32, u32); 2]> {
        let [from, to] = [lines.start, lines.end].map(|n| self.pairs.partition_point(|p| p.0 < n));
        (from < to).then(|| [self.pairs[from], self.pairs[to - 1]])
    }

    /// The gap an unpaired base number lies in: the pair before it
    /// (`(0, 0)` before the first) and where the other side's gap ends, at
    /// the next pair or past the sheet's edge.
    fn gap(&self, n: u32) -> (u32, u32, u32) {
        let k = self.pairs.partition_point(|p| p.0 < n);
        let (b1, o1) = if k == 0 { (0, 0) } else { self.pairs[k - 1] };
        (b1, o1, self.pairs.get(k).map_or(self.max.saturating_add(1), |p| p.1))
    }

    /// The `index`-th number (0-based) after `after` that is not in `taken`.
    pub fn nth_free(taken: &[u32], after: u32, index: u32) -> Option<u32> {
        let taken = &taken[taken.partition_point(|&x| x <= after)..];
        // The free numbers before each taken one never get fewer down the
        // list, so a binary search finds how many taken ones the answer is
        // past: those with at most `index` free numbers before them.
        let (mut past, mut end) = (0, taken.len());
        while past < end {
            let mid = past + (end - past) / 2;
            if taken[mid] - after - 1 - mid as u32 <= index {
                past = mid + 1;
            } else {
                end = mid;
            }
        }
        after.checked_add(1)?.checked_add(index)?.checked_add(past as u32)
    }

    /// A range corner: like [`map`](Self::map), but a row that moved
    /// elsewhere leaves the range as a deleted one does, rather than
    /// dragging the corner to where it went.
    fn corner(&self, n: u32) -> Option<u32> {
        if self.moves.binary_search_by_key(&n, |m| m.0).is_ok() { None } else { self.map(n) }
    }

    /// The first and last of the numbers `lo..=hi` that a range over them
    /// still has. When none of its rows stayed and those left moved as one
    /// block, the range went with them, and otherwise a row that moved has
    /// left it. A blank row that stays keeps no range: which one it is, only
    /// the rows around it say.
    fn left(&self, lo: u32, hi: u32) -> Option<(u32, u32)> {
        if let Some([first, last]) = self.together((lo, hi)) {
            return Some((first.0, last.0));
        }
        Some((self.first_kept(lo, hi)?, self.last_kept(hi, lo)?))
    }

    /// The first number from `n` up to `limit` that survives as a corner.
    fn first_kept(&self, n: u32, limit: u32) -> Option<u32> {
        let mut k = n;
        while k <= limit {
            if self.corner(k).is_some() {
                return Some(k);
            }
            k = if self.base_taken.binary_search(&k).is_ok() {
                // Past the whole run of deleted and moved rows at once.
                Self::nth_free(&self.base_taken, k - 1, 0)?
            } else {
                // A blank number past the end of the other side's gap, like
                // every blank after it: the next pair is the next survivor.
                self.pairs.get(self.pairs.partition_point(|p| p.0 < k))?.0
            };
        }
        None
    }

    /// The last number from `n` down to `limit` that survives as a corner.
    fn last_kept(&self, n: u32, limit: u32) -> Option<u32> {
        let mut k = n;
        while k >= limit && k > 0 {
            if self.corner(k).is_some() {
                return Some(k);
            }
            k = if self.base_taken.binary_search(&k).is_ok() {
                // Back over the whole run, to the last of the free numbers
                // before `k`.
                match (k - Self::between(&self.base_taken, 0, k + 1)).checked_sub(1) {
                    Some(index) => Self::nth_free(&self.base_taken, 0, index)?,
                    None => 0,
                }
            } else {
                // A blank number past the end of the other side's gap: the
                // last blank that still falls inside it, or the pair before.
                let (b1, o1, end) = self.gap(k);
                match (end - o1 - 1).checked_sub(1) {
                    Some(index) => Self::nth_free(&self.base_taken, b1, index)?,
                    None => b1,
                }
            };
        }
        None
    }
}

/// Which of `sorted` start with one of the numbers `lo..=hi`.
fn within(sorted: &[(u32, u32)], (lo, hi): Span) -> std::ops::Range<usize> {
    sorted.partition_point(|p| p.0 < lo)..sorted.partition_point(|p| p.0 <= hi)
}

/// Finds the first and last places in a list that hold a number from a range,
/// without looking at each place in between.
#[derive(Debug, Clone, Default)]
struct Index {
    /// The list, then the list with each two places in order, each four, and
    /// so on.
    levels: Vec<Vec<u32>>,
}

impl Index {
    fn new(list: Vec<u32>) -> Self {
        let (n, mut size) = (list.len(), 1);
        let mut levels = vec![list];
        while size < n {
            size *= 2;
            let mut next = levels[levels.len() - 1].clone();
            // Merges two halves that are in order already.
            next.chunks_mut(size).for_each(<[u32]>::sort);
            levels.push(next);
        }
        Self { levels }
    }

    /// The largest block that starts at `at`, or ends there, with at most
    /// `left` places: a power of two.
    fn block(at: usize, left: usize) -> usize {
        at.trailing_zeros().min(left.ilog2()) as usize
    }

    /// The least and the greatest number at `places`.
    fn extent(&self, places: std::ops::Range<usize>) -> Option<Span> {
        let (mut at, mut found) = (places.start, None::<Span>);
        while at < places.end {
            let level = Self::block(at, places.end - at);
            let ends = (self.levels[level][at], self.levels[level][at + (1 << level) - 1]);
            found = Some(found.map_or(ends, |f| (f.0.min(ends.0), f.1.max(ends.1))));
            at += 1 << level;
        }
        found
    }

    /// The first and the last of `places` that hold one of the numbers
    /// `lo..=hi`.
    fn ends(&self, places: std::ops::Range<usize>, (lo, hi): Span) -> Option<[usize; 2]> {
        let holds = |level: usize, at: usize| {
            let numbers = &self.levels[level][at..(at + (1 << level)).min(self.levels[level].len())];
            numbers.get(numbers.partition_point(|&x| x < lo)).is_some_and(|&x| x <= hi)
        };
        // Block by block, and in the one that holds such a number the half that
        // does, down to one place.
        let (mut first, mut last) = (places.start, places.end);
        loop {
            if first >= places.end {
                return None;
            }
            let block = Self::block(first, places.end - first);
            if holds(block, first) {
                for half in (0..block).rev() {
                    first += if holds(half, first) { 0 } else { 1 << half };
                }
                break;
            }
            first += 1 << block;
        }
        loop {
            let block = Self::block(last, last - first);
            if holds(block, last - (1 << block)) {
                for half in (0..block).rev() {
                    last -= if holds(half, last - (1 << half)) { 0 } else { 1 << half };
                }
                return Some([first, last - 1]);
            }
            last -= 1 << block;
        }
    }
}

/// How references to one base sheet's cells carry over to the other
/// workbook.
#[derive(Debug, Clone)]
pub struct SheetMap {
    pub rows: AxisMap,
    pub cols: AxisMap,
}

impl SheetMap {
    /// What Excel makes of a reference to these cells for the inserted,
    /// deleted, and moved rows and columns the alignment describes; `None`
    /// when nothing is left of them.
    pub fn adjust(&self, start: &Point, end: Option<&Point>) -> Option<Target> {
        let [rows, cols] = spans(start, end);
        let rows = rows.map(|s| self.rows.adjust(s).ok_or(())).transpose().ok()?;
        let cols = cols.map(|s| self.cols.adjust(s).ok_or(())).transpose().ok()?;
        Some(Target::over(start, end, [rows, cols]))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AxisMap, Index, Point, Reference, SheetMap, Target, Token, map_cells, relative_form, render, same, shift,
        shift_round, tokenize,
    };
    use crate::carry::{Carry, Ways};
    use crate::links::Naming;

    /// The formula as Excel would have adjusted it, given the maps of its own
    /// sheet and of others.
    fn remap<'a>(tokens: &[Token], this: &'a SheetMap, sheet: impl Fn(&str) -> Option<&'a SheetMap>) -> Vec<Token> {
        map_cells(tokens, |name, start, end| match name.map_or(Some(this), &sheet) {
            Some(map) => map.adjust(start, end),
            None => Some(Target::Cells { start: *start, end: end.copied() }),
        })
    }

    /// The characters the tokenizer branches on.
    const ALPHABET: [char; 13] = ['[', ']', '\'', '"', '!', '#', ':', '$', 'A', '1', '(', ' ', 'é'];

    fn round_trip(f: &str) {
        assert_eq!(render(&tokenize(f)), f, "{f}");
    }

    #[test]
    fn blank_rows_between_pairs_keep_their_place_or_are_deleted() {
        // Rows 1 and 5 pair with 1 and 4; base rows 2..=4 are blank, and so
        // are other rows 2..=3: one blank row was removed.
        let removed = AxisMap::new(vec![(1, 1), (5, 4)], Vec::new(), Vec::new(), Vec::new(), 100);
        assert_eq!([2, 3, 4, 5, 6].map(|n| removed.map(n)), [Some(2), Some(3), None, Some(4), Some(5)]);
        // The other way round a blank row was added: every base one survives.
        let added = AxisMap::new(vec![(1, 1), (4, 5)], Vec::new(), Vec::new(), Vec::new(), 100);
        assert_eq!([2, 3, 4, 5].map(|n| added.map(n)), [Some(2), Some(3), Some(5), Some(6)]);
        // With as many blank rows on each side, a blank row steps over a row
        // inserted beside it.
        let beside = AxisMap::new(vec![(1, 1), (3, 4)], Vec::new(), Vec::new(), vec![2], 100);
        assert_eq!(beside.map(2), Some(3));
        // A row someone typed into is still that row: here the one blank row
        // between the pairs, and the first after the last pair.
        let typed = AxisMap::new(vec![(1, 1), (3, 3)], Vec::new(), Vec::new(), vec![2], 100);
        assert_eq!(typed.map(2), Some(2));
        let appended = AxisMap::new(vec![(1, 1)], Vec::new(), Vec::new(), vec![2], 100);
        assert_eq!([2, 3, 100].map(|n| appended.map(n)), [Some(2), Some(3), Some(100)]);
    }

    #[test]
    fn a_range_corner_on_a_removed_blank_row_moves_inward() {
        // Base rows 2..=9 are blank between the pairs (1, 1) and (10, 4):
        // the other side kept two of them.
        let map = AxisMap::new(vec![(1, 1), (10, 4)], Vec::new(), Vec::new(), Vec::new(), 100);
        assert_eq!(map.last_kept(7, 1).and_then(|n| map.map(n)), Some(3));
        assert_eq!(map.last_kept(7, 4), None);
        assert_eq!(map.first_kept(7, 20).and_then(|n| map.map(n)), Some(4));
        assert_eq!(map.first_kept(7, 9), None);
        // With no blank row kept, the corner falls back to the pair before.
        let none = AxisMap::new(vec![(1, 1), (10, 2)], Vec::new(), Vec::new(), Vec::new(), 100);
        assert_eq!((none.last_kept(7, 1), none.last_kept(7, 2)), (Some(1), None));
    }

    /// Every string of up to four of the characters the tokenizer branches
    /// on: none may panic, in the tokenizer or in what reads its tokens.
    #[test]
    fn no_formula_text_panics() {
        let mut texts = vec![String::new()];
        for _ in 0..4 {
            let longer: Vec<String> =
                texts.iter().flat_map(|t| ALPHABET.iter().map(move |c| format!("{t}{c}"))).collect();
            texts.extend(longer);
            texts.sort_unstable();
            texts.dedup();
        }
        let rows = |pair, inserted| AxisMap::new(vec![pair], Vec::new(), Vec::new(), inserted, 100);
        let map = |rows| SheetMap { rows, cols: AxisMap::identity(100) };
        let ways = Ways { to: map(rows((1, 2), vec![1])), back: map(rows((2, 1), Vec::new())) };
        let sheets = std::collections::HashMap::from([("a".to_owned(), ways)]);
        let naming = Naming::new(&["x".into()], &["y".into(), "x".into()], [("A".into(), Some("1".into()))]);
        for text in &texts {
            let tokens = tokenize(text);
            let _ = super::relative_form(&tokens, 1, 1);
            let _ = render(&shift(&tokens, -1, -1));
            let read = naming.read(&tokens);
            let carry = Carry { this: &sheets["a"], sheets: &sheets, naming: &naming };
            let moved = carry.follow(&read, &tokens);
            // Every formula written back reads as the same one.
            for tokens in [&tokens[..], &read, &moved] {
                let written = render(tokens);
                assert!(same(&tokenize(&written), tokens), "{text:?} written as {written:?}");
            }
        }
    }

    /// Every formula of up to three of those characters against every one of
    /// up to two: enough for `A A` beside `AA`.
    #[test]
    fn forms_are_equal_exactly_when_formulas_are_the_same() {
        let longer = |texts: &[String]| -> Vec<String> {
            let one_more = texts.iter().flat_map(|t| ALPHABET.iter().map(move |c| format!("{t}{c}")));
            std::iter::once(String::new()).chain(one_more).collect()
        };
        let read = |texts: &[String]| -> Vec<(Vec<Token>, String)> {
            let tokens = texts.iter().flat_map(|t| [tokenize(t), tokenize(&t.to_lowercase())]);
            tokens.map(|t| (t.clone(), super::relative_form(&t, 1, 1))).collect()
        };
        let two = longer(&longer(&[String::new()]));
        let short = read(&two);
        for (a, form) in read(&longer(&two)) {
            for (b, other) in &short {
                assert_eq!(form == *other, same(&a, b), "{:?} and {:?}", render(&a), render(b));
            }
        }
    }

    /// Every pair of the characters the tokenizer branches on, repeated: one
    /// that made it read the rest of the formula again each time would take
    /// minutes.
    #[test]
    fn a_long_formula_is_read_once() {
        let start = std::time::Instant::now();
        for a in ALPHABET {
            for b in ALPHABET {
                let text: String = [a, b].iter().cycle().take(30_000).collect();
                assert!(!tokenize(&text).is_empty());
                assert!(start.elapsed().as_secs() < 30, "{a:?} and {b:?}: took {:?}", start.elapsed());
            }
        }
    }

    #[test]
    fn a_formula_longer_than_any_of_excels_is_one_text() {
        let sum = |n: usize| format!("A1{}", "+A1".repeat(n));
        assert!(tokenize(&sum(21_000)).len() > 40_000);
        let long = sum(22_000);
        assert_eq!(tokenize(&long), [Token::Text(long.clone())]);
        round_trip(&long);
    }

    #[test]
    fn formulas_round_trip() {
        for f in [
            "SUM(D10:D19)",
            "$A$1+B$2*$C3",
            "'Sheet 1'!A1+재무상태표!$B$5",
            "VLOOKUP(A2,Rates!$A:$C,3,FALSE)",
            "SUM(3:5)",
            "IF(A1=\"a \"\"quoted\"\" text\",#N/A,1.5E+3)",
            "Table1[[#This Row],[Amount]]*2",
            "[1]Prices!A1",
            "LOG10(A1)+ATAN2(B1,C1)",
            "_xlfn.XLOOKUP(A1,B:B,C:C)",
            "SUM(A1:A5 B2:B6)",
            "Calc!Rate*'Old name'!Rate+Calc!#REF!",
            "SUM(Calc:End!B9,'Old name:End'!B9,[1]Calc:End!B9,'[1]Old name:End'!B9)",
            "[1]!Rate+[1]Sheet1!Rate+'[1]Price list'!Rate+'[1]Price list'!A1",
            "SUM([1]!Rates[Amount],Calc!Rates[[#This Row],[Weight '[kg']]])",
            "[1]!Convert(A1,Calc!$B:$B)+[0]!Rate",
            "#REF!A1+SUM(#REF!$A$1:B2)+#REF!Rate+#REF!#REF!+#REF!",
            "[FY2024.xlsx]Sheet1!A1+'[FY 2024.xlsx]Year end'!A1",
            "Table1[Weight'[kg']]+B2",
            "Table1[Weight'[kg]+B2",
            "'It''s here'!Rate",
            "[1]!'item 1'*2",
        ] {
            round_trip(f);
        }
    }

    #[test]
    fn references_are_recognized() {
        let t = tokenize("SUM('My Sheet'!B2:C3)+Rate+A1");
        let refs: Vec<&Reference> =
            t.iter().filter_map(|t| if let Token::Ref(r) = t { Some(r) } else { None }).collect();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].sheet.as_deref(), Some("My Sheet"));
        assert!(matches!(refs[0].target, Target::Cells { end: Some(Point::Cell { row: 3, col: 3, .. }), .. }));
        assert!(t.contains(&Token::Text("Rate".into())));
        // What a sheet name qualifies is a reference too, and so is what is
        // left of one whose sheet or cells were deleted.
        for (f, sheet, target) in [
            ("Calc!Rate", Some("Calc"), Target::Name("Rate".into())),
            ("'[1]Price list'!Rate", Some("[1]Price list"), Target::Name("Rate".into())),
            ("[1]!Rates[Amount]", Some("[1]"), Target::Name("Rates[Amount]".into())),
            ("[1]!'item 1'", Some("[1]"), Target::Name("'item 1'".into())),
            ("Calc:End!#REF!", Some("Calc:End"), Target::Gone),
            ("#REF!A1", Some("[#REF]"), super::parse_cells("A1").unwrap().0),
            ("#REF!", None, Target::Gone),
        ] {
            assert_eq!(tokenize(f), [Token::Ref(Reference { sheet: sheet.map(str::to_owned), target })], "{f}");
        }
        // A function's name is not a cell, though it may read as one.
        assert_eq!(tokenize("[1]!LOG10(1)").len(), 4);
        assert!(!tokenize("LOG10(1)+Tax1[Rate]").iter().any(|t| matches!(t, Token::Ref(_))));
        // Bare numbers and names that only look like references are not.
        assert!(!tokenize("2+3").iter().any(|t| matches!(t, Token::Ref(_))));
        assert!(!tokenize("A+B").iter().any(|t| matches!(t, Token::Ref(_))));
    }

    #[test]
    fn shift_moves_relative_parts_only() {
        let t = tokenize("A1*$B$1+C$2+$D3+SUM(E1:E3)");
        assert_eq!(render(&shift(&t, 2, 1)), "B3*$B$1+D$2+$D5+SUM(F3:F5)");
        assert_eq!(render(&shift(&tokenize("A1"), -1, 0)), "#REF!");
    }

    #[test]
    fn a_rules_formula_reads_on_round_the_sheets_edge() {
        let read = |f: &str, rows, cols| render(&shift_round(&tokenize(f), rows, cols));
        assert_eq!(read("B1<>B1048576", 1, 0), "B2<>B1");
        assert_eq!(read("A2>XFD2+$A$1", -1, 1), "B1>A1+$A$1");
        assert_eq!(read("B2>#REF!", 5, 5), "G7>#REF!");
        // Whatever cell it is read for, it is the same formula.
        let form = |f: &str, row, col| relative_form(&tokenize(f), row, col);
        assert_eq!(form("B1<>B1048576", 1, 2), form("B2<>B1", 2, 2));
        assert_eq!(form("XFD5+$A:XFD", 5, 1), form("A5+$A:A", 5, 2));
        assert_eq!(form("B1", 1_048_576, 2), form("B2", 1, 2));
        assert_ne!(form("B1048575", 1, 2), form("B1048576", 1, 2));
        // Half the sheet away is as far one way as the other.
        assert_eq!(form("B524289", 1, 2), form("B1", 524_289, 2));
        let round = |f: &str, row, col| match &tokenize(f)[0] {
            Token::Ref(r) => r.goes_round(row, col),
            _ => false,
        };
        assert!(round("B1048576", 1, 2) && round("XFD1", 1, 1) && round("1:1048576", 1, 1));
        assert!(!round("B2", 1, 2) && !round("$B$1048576", 1, 2) && !round("Rate!Name", 1, 2));
    }

    #[test]
    fn three_d_and_external_references_shift_but_never_remap() {
        for f in ["SUM(Jan:Dec!B5)", "[1]Data!B1*2", "SUM('Sheet 1:Sheet 3'!A1)", "Notes!#REF!+#REF!"] {
            round_trip(f);
        }
        assert_eq!(render(&shift(&tokenize("SUM(Jan:Dec!B5)+[1]Data!B1"), 1, 0)), "SUM(Jan:Dec!B6)+[1]Data!B2");
        // The name of a file the other workbook does not link to, as shown.
        assert_eq!(render(&shift(&tokenize("[FY2024.xlsx]Sheet1!A1"), 1, 0)), "[FY2024.xlsx]Sheet1!A2");
        assert_eq!(render(&shift(&tokenize("Calc!Rate1+#REF!B5+#REF!"), 1, 0)), "Calc!Rate1+#REF!B6+#REF!");
        let map = rows_inserted_at(1, 1);
        assert_eq!(
            render(&remap(&tokenize("SUM(Jan:Dec!B5)+[1]Data!B1+#REF!B1+B1"), &map, |_| None)),
            "SUM(Jan:Dec!B5)+[1]Data!B1+#REF!B1+B2"
        );
    }

    #[test]
    fn sheet_names_that_read_as_references_are_quoted() {
        let r = |sheet: &str| {
            let start = Point::Cell { row: 1, col: 1, row_abs: false, col_abs: false };
            render(&[Token::Ref(Reference { sheet: Some(sheet.into()), target: Target::Cells { start, end: None } })])
        };
        assert_eq!(r("R2C3"), "'R2C3'!A1");
        assert_eq!(r("TRUE"), "'TRUE'!A1");
        assert_eq!(r("Notes"), "Notes!A1");
    }

    #[test]
    fn a_moved_row_at_a_range_edge_leaves_the_range() {
        // Base rows 2..=6 summed; row 2 moved below the total (to 9); rows 3..=6 move up one.
        let pairs = vec![(1, 1), (3, 2), (4, 3), (5, 4), (6, 5), (7, 6)];
        let map = SheetMap {
            rows: AxisMap::new(pairs, vec![(2, 9)], vec![], vec![], 1_048_576),
            cols: AxisMap::identity(16_384),
        };
        // The corner skips the moved row instead of following it to row 9.
        assert_eq!(render(&remap(&tokenize("SUM(B2:B6)"), &map, |_| None)), "SUM(B2:B5)");
        // A single reference to the moved row follows it.
        assert_eq!(render(&remap(&tokenize("B2"), &map, |_| None)), "B9");
    }

    #[test]
    fn a_range_on_rows_that_moved_together_follows_them() {
        // Base rows 2..=5 moved below row 9 but for row 4, which was deleted;
        // a row was inserted among them there, and row 6 moved to the top.
        let pairs = vec![(1, 2), (7, 3), (8, 4), (9, 5), (10, 10)];
        let map = |inserted| SheetMap {
            rows: AxisMap::new(pairs.clone(), vec![(2, 6), (3, 7), (5, 9), (6, 1)], vec![4], inserted, 1_048_576),
            cols: AxisMap::identity(16_384),
        };
        let adjust = |f: &str| render(&remap(&tokenize(f), &map(vec![8]), |_| None));
        assert_eq!(adjust("SUM($B2:C2)"), "SUM($B6:C6)");
        assert_eq!(adjust("SUM(B2:B5)"), "SUM(B6:B9)");
        assert_eq!(adjust("SUM(4:5)"), "SUM(9:9)");
        assert_eq!(adjust("SUM(B4:B4)"), "SUM(#REF!)");
        // Not all of it went to one place, or not all of it left.
        assert_eq!(adjust("SUM(B5:B6)"), "SUM(#REF!)");
        assert_eq!(adjust("SUM(B1:B5)"), "SUM(B2:B2)");
        assert_eq!(adjust("SUM(B5:B7)"), "SUM(B3:B3)");
        // A row that was there already now lies between them.
        let mut split = map(vec![]);
        split.rows = AxisMap::new(vec![(1, 1), (6, 2), (7, 4)], vec![(2, 3), (3, 5)], vec![4, 5], vec![], 1_048_576);
        assert_eq!(render(&remap(&tokenize("SUM(B2:B3)+SUM(B2:C2)"), &split, |_| None)), "SUM(#REF!)+SUM(B3:C3)");
    }

    #[test]
    fn blank_rows_follow_the_gap_they_sit_in() {
        // Base rows 1..=4 content, 5 blank, 6 content; other inserts a row at 5.
        let map = AxisMap::new(vec![(1, 1), (2, 2), (3, 3), (4, 4), (6, 7)], vec![], vec![], vec![5], 100);
        assert_eq!(map.map(5), Some(6));
        // Base row 4 deleted; blank row 5 closes up.
        let map = AxisMap::new(vec![(1, 1), (2, 2), (3, 3), (6, 5)], vec![], vec![4], vec![], 100);
        assert_eq!(map.map(5), Some(4));
        assert_eq!(map.map(4), None);
    }

    #[test]
    fn sameness_ignores_spacing_and_case() {
        assert!(same(&tokenize("sum( a1 , B2 )"), &tokenize("SUM(A1,B2)")));
        assert!(!same(&tokenize("SUM(A1,B2)"), &tokenize("SUM(A1,B3)")));
        assert!(!same(&tokenize("\"a\""), &tokenize("\"A\"")));
        assert!(same(&tokenize("calc!rate + [1]!Fee"), &tokenize("Calc!Rate+[1]!FEE")));
        for (a, b) in [("Calc!Rate", "Calc!Fee"), ("Calc!Rate", "Model!Rate"), ("Calc!Rate", "Rate"), ("#REF!A1", "A1")]
        {
            assert!(!same(&tokenize(a), &tokenize(b)), "{a} and {b}");
        }
    }

    fn rows_inserted_at(at: u32, count: u32) -> SheetMap {
        // Content rows 1..=50 on the base side; `count` rows inserted before `at`.
        let pairs = (1..=50).map(|r| (r, if r >= at { r + count } else { r })).collect();
        SheetMap { rows: AxisMap::new(pairs, vec![], vec![], vec![], 1_048_576), cols: AxisMap::identity(16_384) }
    }

    #[test]
    fn remap_follows_inserted_rows() {
        let map = rows_inserted_at(10, 1);
        let adjust = |f: &str| render(&remap(&tokenize(f), &map, |_| None));
        assert_eq!(adjust("$D$5+D30"), "$D$5+D31");
        // A range spanning the insertion grows, as in Excel.
        assert_eq!(adjust("SUM(D5:D19)"), "SUM(D5:D20)");
        assert_eq!(adjust("SUM(2:20)"), "SUM(2:21)");
    }

    #[test]
    fn remap_shrinks_or_breaks_on_deleted_rows() {
        let pairs = (1..=20).filter(|r| *r != 10).map(|r| (r, if r > 10 { r - 1 } else { r })).collect();
        let map = SheetMap {
            rows: AxisMap::new(pairs, vec![], vec![10], vec![], 1_048_576),
            cols: AxisMap::identity(16_384),
        };
        let adjust = |f: &str| render(&remap(&tokenize(f), &map, |_| None));
        assert_eq!(adjust("A10"), "#REF!");
        assert_eq!(adjust("SUM(A10:A15)"), "SUM(A10:A14)");
        assert_eq!(adjust("SUM(A5:A10)"), "SUM(A5:A9)");
        assert_eq!(adjust("A15"), "A14");
    }

    #[test]
    fn remap_follows_other_sheets() {
        let notes = rows_inserted_at(1, 2);
        let here = SheetMap { rows: AxisMap::identity(1_048_576), cols: AxisMap::identity(16_384) };
        let lookup = |s: &str| (s.eq_ignore_ascii_case("notes")).then_some(&notes);
        // A sheet's name keeps its place: names are read before cells are
        // carried over. What names no cells of that sheet stays as it is.
        for (base, moved) in [
            ("Notes!B2+A1+Other!A1", "Notes!B4+A1+Other!A1"),
            ("Notes!Rate+Notes!#REF!", "Notes!Rate+Notes!#REF!"),
            ("SUM(Notes:End!B2)+[1]Notes!B2", "SUM(Notes:End!B2)+[1]Notes!B2"),
        ] {
            assert_eq!(render(&remap(&tokenize(base), &here, lookup)), moved);
        }
    }

    /// Rows deleted and inserted in blocks of a million: looked up one row at
    /// a time, each part of this takes minutes.
    #[test]
    fn a_large_block_is_passed_over_at_once() {
        use std::time::Instant;
        const BLOCK: u32 = 1_000_000;
        let in_time = |start: Instant| assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
        let start = Instant::now();
        // The top of a ledger deleted, under totals that start in row 2.
        let kept = (1..=40_000).map(|n| (BLOCK + 1 + n, 1 + n));
        let deleted =
            AxisMap::new(kept.chain([(1, 1)]).collect(), vec![], (2..=BLOCK + 1).collect(), vec![], 1_048_576);
        for n in BLOCK + 2..=BLOCK + 40_001 {
            assert_eq!(deleted.first_kept(2, n), Some(BLOCK + 2));
            assert_eq!(deleted.last_kept(BLOCK + 1, 1), Some(1));
            in_time(start);
        }
        let start = Instant::now();
        // The block inserted above the blank row that totals start on.
        let inserted = AxisMap::new(vec![(1, 1), (3, BLOCK + 3)], vec![], vec![], (2..=BLOCK + 1).collect(), 1_048_576);
        for _ in 0..40_000 {
            assert_eq!(inserted.map(2), Some(BLOCK + 2));
            in_time(start);
        }
        let start = Instant::now();
        // A ledger in another order, with a running total in each row.
        let moves: Vec<(u32, u32)> = (0..40_000).map(|n| (n + 2, n * 7_919 % 40_000 + 2)).collect();
        let last_above = moves.iter().rev().find(|m| m.1 <= 20_001).map(|m| m.0);
        let sorted = AxisMap::new(vec![(1, 1)], moves, vec![], vec![], 1_048_576);
        for n in 2..=40_001 {
            assert_eq!(sorted.moved((2, n), (2, 40_001)), Some((2, n)));
            assert_eq!(sorted.moved((2, 40_001), (2, 20_001)).map(|m| m.1), last_above);
            assert!(sorted.together((2, n)).is_some());
            in_time(start);
        }
    }

    #[test]
    fn an_index_finds_what_looking_at_each_place_does() {
        for len in 0..=17 {
            // Numbers in no order, none of them twice.
            let list: Vec<u32> = (0..len).map(|n| n * 7 % 17).collect();
            let index = Index::new(list.clone());
            for (start, end) in (0..=list.len()).flat_map(|end| (0..=end).map(move |start| (start, end))) {
                let there = &list[start..end];
                let extent = there.iter().min().copied().zip(there.iter().max().copied());
                assert_eq!(index.extent(start..end), extent, "{start}..{end} of {list:?}");
                for (lo, hi) in (0..17).flat_map(|hi| (0..=hi).map(move |lo| (lo, hi))) {
                    let holds = |n: &u32| (lo..=hi).contains(n);
                    let ends = there.iter().position(holds).zip(there.iter().rposition(holds));
                    let ends = ends.map(|(first, last)| [start + first, start + last]);
                    assert_eq!(index.ends(start..end, (lo, hi)), ends, "{lo}..={hi} in {start}..{end} of {list:?}");
                }
            }
        }
    }

    mod properties {
        use proptest::prelude::*;
        use proptest::test_runner::RngSeed;

        use super::AxisMap;

        /// A map built down both sides at once, each step one row of a kind:
        /// a pair, a blank row, a deleted or inserted one, or one that moved.
        fn axis() -> impl Strategy<Value = AxisMap> {
            (prop::collection::vec(0..7u8, 0..20), 1..4u32).prop_map(|(steps, spare)| {
                let (mut b, mut o) = (0, 0);
                let (mut pairs, mut deleted, mut inserted) = (Vec::new(), Vec::new(), Vec::new());
                let (mut from, mut to) = (Vec::new(), Vec::new());
                for step in steps {
                    b += u32::from(matches!(step, 0 | 1 | 3 | 5));
                    o += u32::from(matches!(step, 0 | 2 | 4 | 6));
                    match step {
                        0 => pairs.push((b, o)),
                        3 => deleted.push(b),
                        4 => inserted.push(o),
                        5 => from.push(b),
                        6 => to.push(o),
                        _ => {}
                    }
                }
                // A row that moved needs both ends.
                let moved = from.len().min(to.len());
                deleted.extend(from.drain(moved..));
                inserted.extend(to.drain(moved..));
                to.reverse();
                AxisMap::new(pairs, from.into_iter().zip(to).collect(), deleted, inserted, b.max(o) + spare)
            })
        }

        proptest! {
            // The same maps on every run; a failing one is printed, not saved.
            #![proptest_config(ProptestConfig {
                cases: 400,
                failure_persistence: None,
                rng_seed: RngSeed::Fixed(14),
                ..ProptestConfig::default()
            })]

            #[test]
            fn runs_are_passed_over_as_if_one_row_at_a_time(map in axis()) {
                for a in 1..=map.max {
                    for b in 1..=map.max {
                        let kept = |k: &u32| map.corner(*k).is_some();
                        prop_assert_eq!(map.first_kept(a, b), (a..=b).find(kept), "from {} to {}", a, b);
                        prop_assert_eq!(map.last_kept(a, b), (b..=a).rev().find(kept), "from {} back to {}", a, b);
                    }
                }
                for taken in [&map.base_taken, &map.other_taken] {
                    for after in 0..=map.max {
                        let mut free = (after + 1..).filter(|x| !taken.contains(x));
                        for index in 0..=map.max {
                            prop_assert_eq!(AxisMap::nth_free(taken, after, index), free.next(), "{} after {}", index, after);
                        }
                    }
                }
            }

            #[test]
            fn what_is_said_of_a_range_holds_for_its_rows(map in axis()) {
                let edge = map.max + 1;
                let among = |rows: &[(u32, u32)]| (0..=edge).map(|n| rows.iter().any(|r| r.0 == n)).collect::<Vec<_>>();
                let (stayed, moved) = (among(&map.pairs), among(&map.moves));
                let stayed = |n: &u32| stayed[*n as usize];
                let moved = |n: &u32| moved[*n as usize];
                let there: Vec<u32> = (0..=edge).map(|n| map.exact(n).unwrap_or(n)).collect();
                let there = |n: u32| (n, there[n as usize]);
                for (lo, hi) in (1..edge).flat_map(|hi| (1..=hi).map(move |lo| (lo, hi))) {
                    let rows = || lo..=hi;
                    let ends = |kept: &dyn Fn(&u32) -> bool| rows().find(kept).zip(rows().rev().find(kept));
                    // The sheet's edges are where they were.
                    let beside = |kept: &dyn Fn(&u32) -> bool| {
                        [(1..lo).rev().find(kept).unwrap_or(0), (hi + 1..edge).find(kept).unwrap_or(edge)].map(there)
                    };
                    let has_other = |n: &u32| stayed(n) || moved(n);
                    let around = beside(&stayed);
                    prop_assert_eq!(map.around((lo, hi)), around, "around {}..={}", lo, hi);
                    if lo == hi {
                        prop_assert_eq!(map.neighbours(lo), beside(&has_other), "beside {}", lo);
                    }
                    let unmatched = rows().filter(|n| !has_other(n)).count();
                    prop_assert_eq!(map.unmatched(lo..hi + 1) as usize, unmatched, "in {}..={}", lo, hi);
                    let filled = |n: &u32| stayed(n) || map.base_taken.contains(n);
                    prop_assert_eq!(map.filled(lo..hi + 1), ends(&filled), "in {}..={}", lo, hi);
                    let ordered = ends(&stayed).map(|(first, last)| [first, last].map(there));
                    prop_assert_eq!(map.ordered(lo..hi + 1), ordered, "in {}..={}", lo, hi);
                    // Those that moved to the rows of the same numbers.
                    let within = |n: &u32| moved(n) && rows().contains(&there(*n).1);
                    prop_assert_eq!(map.moved((lo, hi), (lo, hi)), ends(&within), "in {}..={}", lo, hi);
                    let mut now: Vec<(u32, u32)> = rows().filter(&moved).map(there).collect();
                    now.sort_unstable_by_key(|m| m.1);
                    let apart = |m: &[(u32, u32)]| map.pairs.iter().any(|p| (m[0].1..m[m.len() - 1].1).contains(&p.1));
                    let together = (ordered.is_none() && !now.is_empty() && !apart(&now)).then(|| [now[0], now[now.len() - 1]]);
                    prop_assert_eq!(map.together((lo, hi)), together, "{}..={}", lo, hi);
                    let far = |a: (u32, u32), b: (u32, u32)| b.0 - a.0 == b.1.wrapping_sub(a.1);
                    let same = now.is_empty() && stayed(&lo) && stayed(&hi) && far(around[0], there(lo)) && far(there(hi), around[1]);
                    let place = same.then(|| (there(lo).1, there(hi).1)).or(Some((lo, hi)).filter(|&all| map.is_whole(all)));
                    prop_assert_eq!(map.undisturbed((lo, hi)), place, "{}..={}", lo, hi);
                }
            }
        }
    }
}
