//! Carrying a base formula or range to the other workbook, to tell what
//! Excel did to it from what a person did.
//!
//! When rows or columns are inserted, deleted, or moved, Excel adjusts every
//! reference to them ([`SheetMap::adjust`]). The alignment says which ones
//! were, but not everything: a row typed over in place looks to it like one
//! deleted and another inserted there, and rows sorted within a total like
//! rows that moved. Excel adjusts nothing for either. So a reference has more
//! than one form that is no change ([`Ways::elsewhere`]), and the one the
//! other workbook has decides ([`Carry::follow`], [`Carry::choose`],
//! [`Carry::range`]).

use std::collections::HashMap;

use crate::cellref::Range;
use crate::formula::{self, AxisMap, Point, Reference, SheetMap, Span, Target, Token};
use crate::links::Naming;

/// Where the rows and columns of one sheet pair went, both ways.
pub struct Ways {
    /// From the base sheet to the other.
    pub to: SheetMap,
    pub back: SheetMap,
}

impl Ways {
    /// What an untouched reference to these cells is in the other workbook:
    /// what Excel's adjustment makes of it, unless only another form of it is
    /// `there`.
    fn settle(&self, start: &Point, end: Option<&Point>, there: impl Fn(&Target) -> bool) -> Target {
        let excel = self.to.adjust(start, end).unwrap_or(Target::Gone);
        if there(&excel) {
            return excel;
        }
        self.elsewhere(start, end).find(there).unwrap_or(excel)
    }

    /// Every form of an untouched reference to these cells, by where its
    /// rows and its columns may be ([`elsewhere`]).
    fn elsewhere<'a>(&self, start: &'a Point, end: Option<&'a Point>) -> impl Iterator<Item = Target> + use<'a> {
        let [rows, cols] = formula::spans(start, end);
        let places = |span: Option<Span>, to: &AxisMap, back: &AxisMap| {
            span.map_or_else(|| vec![None], |span| elsewhere(span, to, back).into_iter().map(Some).collect())
        };
        let (rows, cols) = (places(rows, &self.to.rows, &self.back.rows), places(cols, &self.to.cols, &self.back.cols));
        rows.into_iter().flat_map(move |r| cols.clone().into_iter().map(move |c| Target::over(start, end, [r, c])))
    }
}

/// Where the rows (or columns) `lo..=hi` of a reference may be on the other
/// side when nobody touched it, given the way there and back.
///
/// Each end is where Excel's adjustment puts it, or as far from the nearest
/// row that has a counterpart as it was: when it has none itself (it was
/// deleted, or is blank), it was typed over there. Either end may also be on
/// another row of the range, as far from the rows around the range as it was:
/// its rows were put in another order, which Excel does not adjust it for.
/// Whichever it is, the range takes in no row from outside it, keeps the rows
/// that were at its ends, and leaves out nothing that Excel's adjustment
/// would cover but blank rows.
fn elsewhere((lo, hi): Span, to: &AxisMap, back: &AxisMap) -> Vec<Span> {
    let excel = to.adjust((lo, hi));
    if to.is_whole((lo, hi)) {
        return excel.into_iter().collect();
    }
    // The places of the end `n`, `outside` being which of its neighbours is
    // not in the range.
    let ends = |n: u32, excel: Option<u32>, outside: usize| {
        let gone = to.exact(n).is_none();
        let mut places: Vec<u32> = excel.into_iter().collect();
        for (i, neighbour) in to.neighbours(n).into_iter().enumerate() {
            let Some((was, is)) = neighbour else { continue };
            let Some(at) = (is + n).checked_sub(was) else { continue };
            let found = match back.exact(at) {
                // Typed over: the place has the same neighbour there.
                None => gone && back.neighbours(at)[i] == Some((is, was)),
                // Put in another order: a row of the range is there instead.
                Some(_) => i == outside,
            };
            if found && !places.contains(&at) {
                places.push(at);
            }
        }
        places
    };
    let within = |span: Span, n: Option<u32>| n.is_none_or(|n| (span.0..=span.1).contains(&n));
    let fits = |&(a, b): &Span| {
        (if lo == hi { a == b } else { a <= b })
            && [a, b].iter().all(|&n| within((lo, hi), back.exact(n)))
            && back.ordered(a..b + 1).is_none_or(|ends| ends.iter().all(|p| within((lo, hi), Some(p.1))))
            && (excel.is_some_and(|e| e.0 == a) || within((a, b), to.exact(lo)))
            && (excel.is_some_and(|e| e.1 == b) || within((a, b), to.exact(hi)))
            && excel.is_none_or(|e| !back.holds_any(e.0..a) && !back.holds_any(b + 1..e.1 + 1))
    };
    let last = ends(hi, excel.map(|e| e.1), 1);
    let first = ends(lo, excel.map(|e| e.0), 0);
    first.iter().flat_map(|&a| last.iter().map(move |&b| (a, b))).filter(fits).collect()
}

/// What carries a base formula or range to the other workbook.
#[derive(Clone, Copy)]
pub struct Carry<'a> {
    /// Those of the sheet it is on.
    pub this: &'a Ways,
    /// Those of every sheet pair, by the other workbook's name for the sheet
    /// in lower case.
    pub sheets: &'a HashMap<String, Ways>,
    /// What the base workbook's links and sheets are called in the other.
    pub naming: &'a Naming,
}

impl<'a> Carry<'a> {
    /// `None` for a sheet that is not in both workbooks: one of another
    /// workbook, a deleted one, or a 3-D span.
    fn ways(&self, sheet: Option<&str>) -> Option<&'a Ways> {
        sheet.map_or(Some(self.this), |name| self.sheets.get(&name.to_lowercase()))
    }

    /// A base formula as the other workbook should have it, given how it
    /// reads under that workbook's names ([`Naming::read`]), and whether a
    /// form of a reference is `there`, by its place among the references.
    /// A reference to a sheet that is not in both workbooks stays as it is.
    fn carried(&self, read: &[Token], there: impl Fn(usize, &Token) -> bool) -> Vec<Token> {
        let mut references = 0;
        let mut carry = |t: &Token| {
            let Token::Ref(r) = t else { return t.clone() };
            let place = references;
            references += 1;
            let (Target::Cells { start, end }, Some(ways)) = (&r.target, self.ways(r.sheet.as_deref())) else {
                return t.clone();
            };
            let token = |target: &Target| Token::Ref(Reference { sheet: r.sheet.clone(), target: target.clone() });
            token(&ways.settle(start, end.as_ref(), |target| there(place, &token(target))))
        };
        read.iter().map(&mut carry).collect()
    }

    /// What a base formula should be in the other workbook, where the
    /// formula in its place is `to`. A reference to a sheet that was removed
    /// is lost there, or as it was written.
    pub fn follow(&self, read: &[Token], to: &[Token]) -> Vec<Token> {
        let there: Vec<&Token> = to.iter().filter(|t| matches!(t, Token::Ref(_))).collect();
        let is_there = |place: usize, form: &Token| {
            there.get(place).is_some_and(|t| formula::same(std::slice::from_ref(form), std::slice::from_ref(*t)))
        };
        let mut carried = self.carried(read, is_there);
        let references = carried.iter_mut().filter(|t| matches!(t, Token::Ref(_)));
        for (place, token) in references.enumerate() {
            if let Token::Ref(r) = token
                && r.sheet.as_deref().is_some_and(|sheet| self.naming.removed(sheet))
                && let Some(lost) = r.without_sheet().map(Token::Ref).into_iter().find(|form| is_there(place, form))
            {
                *token = lost;
            }
        }
        carried
    }

    /// What a base formula should be in the other workbook when it is not
    /// known yet which formula there is its counterpart: `there` says
    /// whether any of them has a reference.
    pub fn choose(&self, read: &[Token], there: impl Fn(&Token) -> bool) -> Vec<Token> {
        self.carried(read, |_, form| there(form))
    }

    /// Where a base range of this sheet should be in the other workbook,
    /// where `there` says whether it has a range; `None` when nothing is
    /// left of it.
    pub fn range(&self, r: Range, there: impl Fn(Range) -> bool) -> Option<Range> {
        let range = |target: &Target| match target {
            Target::Cells { start, end: Some(end) } => Some(Range {
                first_row: start.row()?,
                first_col: start.col()?,
                last_row: end.row()?,
                last_col: end.col()?,
            }),
            _ => None,
        };
        let Target::Cells { start, end } = Target::from(r) else { return None };
        range(&self.this.settle(&start, end.as_ref(), |target| range(target).is_some_and(&there)))
    }
}

#[cfg(test)]
mod tests {
    use super::{AxisMap, Span, elsewhere};

    /// Where the lines `span` of `base` may be in `other`. A character is a
    /// line: the same letter is the same line, a capital one moved, a dot is
    /// blank, and any other letter was deleted or inserted.
    fn places(base: &str, other: &str, span: Span) -> Vec<Span> {
        let at = |lines: &str, c: char| lines.chars().position(|x| x == c).map(|n| n as u32 + 1);
        let alone = |lines: &str, there: &str| -> Vec<u32> {
            lines.chars().filter(|&c| c != '.' && at(there, c).is_none()).filter_map(|c| at(lines, c)).collect()
        };
        let axis = |from: &str, to: &str| {
            let (moves, pairs) = from
                .chars()
                .filter(|&c| c != '.')
                .filter_map(|c| Some((c, (at(from, c)?, at(to, c)?))))
                .partition::<Vec<_>, _>(|(c, _)| c.is_uppercase());
            let numbers = |lines: Vec<(char, (u32, u32))>| lines.into_iter().map(|l| l.1).collect();
            AxisMap::new(numbers(pairs), numbers(moves), alone(from, to), alone(to, from), 100)
        };
        let mut found = elsewhere(span, &axis(base, other), &axis(other, base));
        found.sort_unstable();
        found.dedup();
        found
    }

    #[test]
    fn a_range_whose_end_was_typed_over_ends_there_still() {
        // Below an inserted line, and with one inserted inside it.
        assert_eq!(places("habcxt", "hnabcyt", (2, 5)), [(3, 5), (3, 6)]);
        assert_eq!(places("habcxt", "hanbcyt", (2, 5)), [(2, 5), (2, 6)]);
        assert_eq!(places("hxabct", "hnyabct", (2, 5)), [(2, 6), (3, 6), (4, 6)]);
        // The line after the last one, and the one before the first, are not
        // in the total.
        assert_eq!(places("habct", "habcyt", (2, 4)), [(2, 4)]);
        assert_eq!(places("habct", "hyabct", (2, 4)), [(3, 5)]);
        // Every line was typed over, and there is one less.
        assert_eq!(places("hxyzt", "hpqt", (2, 4)), [(2, 3)]);
        assert_eq!(places("hxyzt", "ht", (2, 4)), []);
    }

    #[test]
    fn a_line_typed_over_is_as_far_from_its_neighbours() {
        assert_eq!(places("haxbt", "hnaybt", (3, 3)), [(4, 4)]);
        assert_eq!(places("haxbt", "haybt", (3, 3)), [(3, 3)]);
        // It was the first or the last of these.
        assert_eq!(places("haxbt", "hayzwbt", (3, 3)), [(3, 3), (5, 5)]);
        // What took its place came from elsewhere, or nothing did.
        assert_eq!(places("haxbCt", "haCbt", (3, 3)), []);
        assert_eq!(places("haxbt", "habt", (3, 3)), []);
        // One that has a counterpart is only there.
        assert_eq!(places("habt", "hnabt", (2, 2)), [(3, 3)]);
        assert_eq!(places("haBct", "hacBt", (3, 3)), [(4, 4)]);
        // Beside a line that moved.
        assert_eq!(places("hAxbct", "hbcAyt", (3, 3)), [(5, 5)]);
        assert_eq!(places("hAxBcdet", "hcdeAyBt", (2, 4)), [(5, 7)]);
        assert_eq!(places("hAxcdet", "hcdeAyt", (2, 3)), [(5, 5), (5, 6)]);
    }

    #[test]
    fn a_range_whose_lines_were_put_in_another_order_covers_them_still() {
        // The line put first or last was in the range.
        assert_eq!(places("habCt", "hCabt", (2, 4)), [(2, 4), (3, 4)]);
        assert_eq!(places("hAbct", "hbcAt", (2, 4)), [(2, 3), (2, 4)]);
        assert_eq!(places("hAbct", "hnbcAt", (2, 4)), [(3, 4), (3, 5)]);
        // The one after it was deleted.
        assert_eq!(places("haBcxt", "hacBt", (2, 5)), [(2, 3), (2, 4)]);
        // It was not in the range, or it left.
        assert_eq!(places("habtC", "hCabt", (2, 3)), [(3, 4)]);
        assert_eq!(places("hAbct", "hbctA", (2, 4)), [(2, 3)]);
    }

    #[test]
    fn a_range_may_lose_a_blank_line_but_no_other() {
        // One was typed into the blank line above the total, and a blank one
        // inserted, or the other way round.
        assert_eq!(places("hab.t", "habc.t", (2, 4)), [(2, 4), (2, 5)]);
        assert_eq!(places("hab.t", "habcd.t", (2, 4)), [(2, 6)]);
        assert_eq!(places("hab.t", "hacb.t", (2, 4)), [(2, 5)]);
    }
}
