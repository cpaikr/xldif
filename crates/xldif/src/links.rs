//! External workbook links across two workbooks.
//!
//! A formula names another workbook by its position in its own workbook's
//! list of links: `[1]Prices!A1` reads the first link's file. The position
//! says nothing by itself: adding or removing a link renumbers the others.
//! So links pair by the file they name, and a base formula is read in the
//! other workbook's numbering before it is compared: `[2]` on one side and
//! `[1]` on the other are the same reference when both name `Prices.xlsx`.
//!
//! A link pointed at another file (last year's trial balance replaced by
//! this year's) is one change to the link. The formulas through it are not
//! listed one by one: their text did not change, and the link's change says
//! what they all read now.
//!
//! A renamed sheet or table is read under its new name the same way
//! ([`Naming`]): what a formula calls a thing is settled first, and only then
//! are its cells carried through that sheet's alignment.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

use crate::diff::{Change, Kind, Location, Property, Status};
use crate::formula::{Reference, Target, Token, render};
use crate::limits::{MAX_NAME, MAX_SHOWN, Room, apart, cut};

/// The most bytes of adjusted formulas one comparison writes.
const ADJUSTED_ROOM: usize = 1 << 28;

/// For each base link, the other workbook's link that names the same file
/// (0-based indexes). Names compare without case, as Windows paths do. A
/// link without a target pairs only with one at the same position.
pub fn pair(base: &[String], other: &[String]) -> Vec<Option<usize>> {
    let mut by_target: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (j, target) in other.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
        by_target.entry(target.to_lowercase()).or_default().push_back(j);
    }
    base.iter()
        .enumerate()
        .map(|(i, target)| {
            if target.is_empty() {
                other.get(i).is_some_and(String::is_empty).then_some(i)
            } else {
                by_target.get_mut(&target.to_lowercase()).and_then(VecDeque::pop_front)
            }
        })
        .collect()
}

/// For each base link that names a file the other workbook does not link
/// to: the other workbook's link at the same position, when that one names
/// a file the base does not link to either. The link was pointed at
/// another file.
fn repointed(base: &[String], other: &[String], paired: &[Option<usize>]) -> Vec<Option<usize>> {
    let mut other_paired = vec![false; other.len()];
    for &j in paired.iter().flatten() {
        other_paired[j] = true;
    }
    (0..base.len()).map(|i| (paired[i].is_none() && i < other.len() && !other_paired[i]).then_some(i)).collect()
}

/// A link's file as a change names it.
fn named(target: &str) -> &str {
    if target.is_empty() { "(no workbook file)" } else { target }
}

/// Changes to the links themselves, for the workbook-level list. A file
/// linked on one side only is `onlyBase` or `onlyOther`; where both sides
/// have such a link at the same position, the link was pointed at another
/// file and is one `changed`. The same file at another position is not a
/// change. Ids carry the positions formulas use
/// (`externalLink:<base>:<other>`), so `[1]` in a formula can be looked up
/// here.
pub fn changes(base: &[String], other: &[String]) -> Vec<Change> {
    let paired = pair(base, other);
    let repointed = repointed(base, other, &paired);
    let mut other_done = vec![false; other.len()];
    for &j in paired.iter().chain(&repointed).flatten() {
        other_done[j] = true;
    }
    let loc =
        |target: &str| Some(Location { text: Some(cut(named(target), MAX_SHOWN).into_owned()), ..Location::default() });
    let position = |i: Option<usize>| i.map_or_else(|| "-".to_owned(), |i| (i + 1).to_string());
    let change = |b: Option<usize>, o: Option<usize>| Change {
        id: format!("externalLink:{}:{}", position(b), position(o)),
        kind: Kind::ExternalLink,
        status: match (b, o) {
            (Some(_), Some(_)) => Status::Changed,
            (Some(_), None) => Status::OnlyBase,
            _ => Status::OnlyOther,
        },
        base: b.and_then(|i| loc(&base[i])),
        other: o.and_then(|j| loc(&other[j])),
        delta: None,
        computed: false,
        expected: None,
        properties: match (b, o) {
            (Some(i), Some(j)) => {
                let (base, other) = apart(named(&base[i]), named(&other[j]), MAX_SHOWN);
                vec![Property::new("target", base, other)]
            }
            _ => Vec::new(),
        },
    };
    let mut out = Vec::new();
    for i in (0..base.len()).filter(|&i| paired[i].is_none()) {
        out.push(change(Some(i), repointed[i]));
    }
    out.extend((0..other.len()).filter(|&j| !other_done[j]).map(|j| change(None, Some(j))));
    out
}

/// How the base workbook's formulas name the same things in the other
/// workbook: an external link by its number there, and a renamed sheet or
/// table by its new name.
#[derive(Debug, Clone)]
pub struct Naming {
    /// By base position: the text between the brackets on the other side.
    links: Vec<String>,
    /// Each renamed sheet's new name, and `None` for a removed one, by its
    /// old name in lower case.
    sheets: HashMap<String, Option<String>>,
    /// Each renamed table's new name, by its old one in lower case.
    tables: HashMap<String, String>,
    room: Room,
}

impl Naming {
    /// `sheets` holds each renamed sheet's old and new name, and each removed
    /// one's with `None`.
    pub fn new(base: &[String], other: &[String], sheets: impl IntoIterator<Item = (String, Option<String>)>) -> Self {
        let paired = pair(base, other);
        let repointed = repointed(base, other, &paired);
        let links = paired
            .iter()
            .zip(&repointed)
            .zip(base)
            .enumerate()
            // A link pointed at another file keeps its number: the change
            // is the link's, reported once, not each formula's through it.
            .map(|(i, ((paired, repointed), target))| match (paired.or(*repointed), cut(target, MAX_NAME)) {
                (Some(j), _) => (j + 1).to_string(),
                // The other workbook has no link to this file, so no index
                // there can mean it: the file's name stands in, as Excel
                // shows a link (`[Prices.xlsx]Sheet1!A1`). A name that reads
                // as an index is marked so it cannot be taken for one. Every
                // formula through the link says it, so it is cut as short as
                // a name may be.
                (None, _) if target.is_empty() => format!("?{}", i + 1),
                (None, name) if target.bytes().all(|b| b.is_ascii_digit()) => format!("./{name}"),
                (None, name) => name.into_owned(),
            })
            .collect();
        let sheets = sheets.into_iter().map(|(old, new)| (old.to_lowercase(), new)).collect();
        Self { links, sheets, tables: HashMap::new(), room: Room::new(ADJUSTED_ROOM) }
    }

    /// The same, with the new names of tables by their old ones in lower case.
    #[must_use]
    pub fn with_tables(&self, tables: HashMap<String, String>) -> Self {
        Self { tables, ..self.clone() }
    }

    /// A base formula's tokens in the other workbook's link numbering, with
    /// its sheets as the base names them.
    pub fn relink<'a>(&self, tokens: &'a [Token]) -> Cow<'a, [Token]> {
        replace_names(tokens, |sheet| self.renumbered(sheet), |_| None)
    }

    /// A formula of either workbook with a renamed sheet's or table's old name
    /// read as its new one, so that both read alike whichever of the two they
    /// use.
    pub fn rename<'a>(&self, tokens: &'a [Token]) -> Cow<'a, [Token]> {
        replace_names(tokens, |sheet| self.renamed(sheet), |table| self.renamed_table(table))
    }

    /// A base formula's tokens under the names the other workbook uses, for
    /// links, sheets, and tables.
    pub fn read<'a>(&self, tokens: &'a [Token]) -> Cow<'a, [Token]> {
        let sheet = |sheet: &str| self.renumbered(sheet).or_else(|| self.renamed(sheet));
        replace_names(tokens, sheet, |table| self.renamed_table(table))
    }

    /// A base formula as the other workbook should have it, for a change to
    /// show.
    pub fn written(&self, adjusted: &[Token]) -> String {
        self.room.place(render(adjusted))
    }

    /// `[1]Prices` as `[2]Prices`; `None` when `sheet` has no link index or
    /// the index names no link (`[0]` is the workbook itself).
    fn renumbered(&self, sheet: &str) -> Option<String> {
        let (index, rest) = sheet.strip_prefix('[')?.split_once(']')?;
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let name = self.links.get(index.parse::<usize>().ok()?.checked_sub(1)?)?;
        Some(format!("[{name}]{rest}"))
    }

    /// Whether a base sheet of this name has no counterpart. No sheet of the
    /// other workbook is called that, or the two would be one pair.
    pub fn removed(&self, sheet: &str) -> bool {
        self.sheets.get(&sheet.to_lowercase()).is_some_and(Option::is_none)
    }

    /// `Calc` under its new name, or a span with either end renamed
    /// (`Calc:End`); `None` when neither was, or for a sheet of another
    /// workbook, which only shares the name.
    fn renamed(&self, sheet: &str) -> Option<String> {
        if self.sheets.is_empty() || sheet.starts_with('[') {
            return None;
        }
        let new = |name: &str| self.sheets.get(&name.to_lowercase())?.as_ref();
        match sheet.split_once(':') {
            None => new(sheet).cloned(),
            Some((first, last)) => {
                let (a, b) = (new(first), new(last));
                a.or(b)?;
                Some(format!("{}:{}", a.map_or(first, String::as_str), b.map_or(last, String::as_str)))
            }
        }
    }

    fn renamed_table(&self, table: &str) -> Option<String> {
        if self.tables.is_empty() { None } else { self.tables.get(&table.to_lowercase()).cloned() }
    }
}

/// The tokens with every sheet and every table that has another name under that
/// name; borrowed when there is none.
fn replace_names(
    tokens: &[Token],
    new_sheet: impl Fn(&str) -> Option<String>,
    new_table: impl Fn(&str) -> Option<String>,
) -> Cow<'_, [Token]> {
    let mut out = Cow::Borrowed(tokens);
    // A table's name with its columns (`Sales[Amount]`) or alone. Before a
    // bracket it would be a function's.
    let table = |i: usize, text: &str| {
        let (name, columns) = text.split_at(text.find('[').unwrap_or(text.len()));
        let called = matches!(tokens.get(i + 1), Some(Token::Text(next)) if next == "(");
        new_table(name).filter(|_| !called).map(|new| format!("{new}{columns}"))
    };
    for (i, token) in tokens.iter().enumerate() {
        let new = match token {
            // `[0]` is the workbook itself.
            Token::Ref(Reference { sheet: Some(own), target: Target::Name(text) }) if own == "[0]" => {
                let named = |name| Reference { sheet: Some(own.clone()), target: Target::Name(name) };
                table(i, text).map(|name| Token::Ref(named(name)))
            }
            Token::Ref(Reference { sheet: Some(old), target }) => new_sheet(old)
                .filter(|new| new != old)
                .map(|sheet| Token::Ref(Reference { sheet: Some(sheet), target: target.clone() })),
            Token::Text(text) => table(i, text).map(Token::Text),
            _ => None,
        };
        if let Some(new) = new {
            out.to_mut()[i] = new;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula::{render, tokenize};

    fn links(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| (*n).to_owned()).collect()
    }

    fn naming(base: &[&str], other: &[&str], renamed: &[(&str, &str)]) -> Naming {
        let renamed = renamed.iter().map(|(old, new)| ((*old).to_owned(), Some((*new).to_owned())));
        Naming::new(&links(base), &links(other), renamed)
    }

    fn read(naming: &Naming, formula: &str) -> String {
        render(&naming.read(&tokenize(formula)))
    }

    #[test]
    fn links_pair_by_the_file_they_name() {
        let base = links(&["Prices.xlsx", "Rates.xlsx", "Old.xlsx", ""]);
        let other = links(&["rates.xlsx", "New.xlsx", "Prices.xlsx", ""]);
        assert_eq!(pair(&base, &other), [Some(2), Some(0), None, Some(3)]);
        assert_eq!(pair(&other, &base), [Some(1), None, Some(0), Some(3)]);
        // A link that names no file is the same link only in the same place.
        assert_eq!(pair(&links(&["", "A.xlsx"]), &links(&["A.xlsx", ""])), [None, Some(0)]);
    }

    #[test]
    fn a_formula_is_read_in_the_other_workbooks_numbering() {
        let map = naming(&["Prices.xlsx", "Rates.xlsx", "Old.xlsx"], &["Rates.xlsx", "Prices.xlsx"], &[]);
        // A link pointed at another file keeps its number.
        let moved = naming(&["FY2024.xlsx"], &["FY2025.xlsx"], &[]);
        assert_eq!(read(&moved, "[1]Sheet1!A1"), "[1]Sheet1!A1");
        assert_eq!(read(&map, "[1]Prices!A1*[2]Rates!$B$2"), "[2]Prices!A1*[1]Rates!$B$2");
        assert_eq!(read(&map, "'[1]Price list'!A1"), "'[2]Price list'!A1");
        assert_eq!(read(&map, "[2]!Rate+[1]Jan:Dec!B5"), "[1]!Rate+[2]Jan:Dec!B5");
        assert_eq!(read(&map, "[1]Sheet1!Rate*'[1]Price list'!Rate"), "[2]Sheet1!Rate*'[2]Price list'!Rate");
        assert_eq!(read(&map, "[1]Prices!#REF!"), "[2]Prices!#REF!");
        // A file the other workbook does not link to keeps its name.
        assert_eq!(read(&map, "SUM([3]Data!A1:A9)"), "SUM([Old.xlsx]Data!A1:A9)");
        // Not links: the workbook itself, an index past the list, a table
        // column, and this workbook's own sheets.
        for same in ["[0]!Rate", "[9]Prices!A1", "Table1[1]", "SUM([1])", "Prices!A1+B2"] {
            assert!(matches!(map.read(&tokenize(same)), Cow::Borrowed(_)), "{same}");
        }
    }

    #[test]
    fn link_changes_name_both_files() {
        // Prices moved from [1] to [2]: no change. Old was removed, New
        // added. [3] names another file on each side.
        let base = links(&["Prices.xlsx", "Old.xlsx", "FY2024.xlsx"]);
        let other = links(&["New.xlsx", "Prices.xlsx", "FY2025.xlsx"]);
        let found: Vec<(String, Status, Option<String>, Option<String>)> = changes(&base, &other)
            .into_iter()
            .map(|c| (c.id, c.status, c.base.and_then(|l| l.text), c.other.and_then(|l| l.text)))
            .collect();
        let text = |t: &str| Some(t.to_owned());
        assert_eq!(
            found,
            [
                ("externalLink:2:-".to_owned(), Status::OnlyBase, text("Old.xlsx"), None),
                ("externalLink:3:3".to_owned(), Status::Changed, text("FY2024.xlsx"), text("FY2025.xlsx")),
                ("externalLink:-:1".to_owned(), Status::OnlyOther, None, text("New.xlsx")),
            ]
        );
        assert!(changes(&base, &base).is_empty());
    }

    #[test]
    fn the_same_links_in_the_same_order_change_nothing() {
        let both = ["Prices.xlsx", "Rates.xlsx"];
        let tokens = tokenize("[1]Prices!A1+[2]Rates!A1");
        assert!(matches!(naming(&both, &both, &[]).read(&tokens), Cow::Borrowed(_)));
    }

    #[test]
    fn a_file_named_like_an_index_cannot_pass_for_one() {
        let map = naming(&["A.xlsx", "2", ""], &["A.xlsx"], &[]);
        assert_eq!(read(&map, "[2]S!A1+[3]S!A1"), "[./2]S!A1+[?3]S!A1");
    }

    #[test]
    fn a_renamed_sheet_is_read_under_its_new_name() {
        let map = naming(&["A.xlsx"], &["B.xlsx", "A.xlsx"], &[("Calc", "Model"), ("End", "Last page")]);
        for (base, other) in [
            ("Calc!B2+calc!Rate+Calc!#REF!", "Model!B2+Model!Rate+Model!#REF!"),
            ("SUM(Calc:Mid!B9)", "SUM(Model:Mid!B9)"),
            ("SUM(Calc:End!B9)", "SUM('Model:Last page'!B9)"),
            // Another workbook's sheets keep their names, whatever its number.
            ("[1]Calc!B2+SUM([1]Calc:End!B9)", "[2]Calc!B2+SUM([2]Calc:End!B9)"),
            // A sheet that was not renamed, a deleted one, and plain names.
            ("Mid!B2+#REF!B2+Calc+\"Calc!B2\"", "Mid!B2+#REF!B2+Calc+\"Calc!B2\""),
        ] {
            assert_eq!(read(&map, base), other);
        }
        // Each says the new name again, so what they may write is limited.
        let small = Naming { room: super::Room::new(250), ..map.clone() };
        let adjusted = small.read(&tokenize(&["Calc!B2"; 20].join("+"))).into_owned();
        let whole = ["Model!B2"; 20].join("+");
        assert_eq!(small.written(&adjusted), whole);
        assert_eq!(small.written(&adjusted), format!("{}… (cut here, 179 bytes in all)", &whole[..100]));
        // Link numbers alone leave the sheets as the base names them.
        assert_eq!(render(&map.relink(&tokenize("[1]Calc!B2+Calc!B2"))), "[2]Calc!B2+Calc!B2");
    }
}
