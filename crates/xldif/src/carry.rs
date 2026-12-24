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
//! [`Carry::cell`]). A form that leaves out a row the range had and could
//! still cover is not one of them, even where it is what Excel's adjustment
//! makes of it.

use std::cmp::Reverse;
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
    /// the form of it that is `there`, or else the likeliest one.
    fn settle(&self, start: &Point, end: Option<&Point>, there: impl Fn(&Target) -> bool) -> Target {
        let forms: Vec<Target> = self.elsewhere(start, end).collect();
        if let Some(form) = forms.iter().find(|form| there(form)) {
            return form.clone();
        }
        // Excel leaves nothing of a reference whose cells were all deleted,
        // even if others were inserted where they were.
        let lost = there(&Target::Gone) && self.to.adjust(start, end).is_none();
        forms.into_iter().next().filter(|_| !lost).unwrap_or(Target::Gone)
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
/// side when nobody touched it, given the way there and back: where Excel's
/// adjustment puts them, if that is one of the places, and then the widest
/// first.
fn elsewhere((lo, hi): Span, to: &AxisMap, back: &AxisMap) -> Vec<Span> {
    if let Some(place) = to.undisturbed((lo, hi)) {
        return vec![place];
    }
    let excel = to.adjust((lo, hi));
    let mut places: Vec<Span> = if lo == hi {
        excel.into_iter().chain(replaced(lo, to, back).into_iter().map(|n| (n, n))).collect()
    } else {
        let (mut first, mut last) = match Kept::of((lo, hi), to, back) {
            Some(kept) => kept.ends((lo, hi), to, back),
            None => (replaced(lo, to, back), replaced(hi, to, back)),
        };
        if let Some((a, b)) = excel {
            // What Excel's adjustment covers is covered, and what it leaves
            // out may be left out, where that is only blank rows.
            let from = first.iter().max().copied().unwrap_or(a);
            let from = back.filled(a..from).map_or(from, |filled| filled.0);
            let until = last.iter().min().copied().unwrap_or(b);
            let until = back.filled(until + 1..b + 1).map_or(until, |filled| filled.1);
            first.retain(|&n| n <= from);
            last.retain(|&n| n >= until);
            first.extend([Some(from), Some(a).filter(|&a| back.filled(from..a).is_none())].into_iter().flatten());
            last.extend(
                [Some(until), Some(b).filter(|&b| back.filled(b + 1..until + 1).is_none())].into_iter().flatten(),
            );
        }
        let from_outside = |p: &(u32, u32)| !(lo..=hi).contains(&p.1);
        let spans = first.iter().flat_map(|&a| last.iter().map(move |&b| (a, b)));
        spans
            .filter(|&(a, b)| a <= b && !back.ordered(a..b + 1).is_some_and(|ends| ends.iter().any(from_outside)))
            .collect()
    };
    places.sort_unstable_by_key(|&(a, b)| (Some((a, b)) != excel, Reverse(b - a), a));
    places.dedup();
    places
}

/// Whether one of two spans, of the base and of the other side, leaves out a line
/// at one end that the other one has in every form of it.
fn leaves_out([base, other]: [Span; 2], to: &AxisMap, back: &AxisMap) -> bool {
    let [forms, forms_back] = [elsewhere(base, to, back), elsewhere(other, back, to)];
    let short = |forms: &[Span], (lo, hi): Span| {
        !forms.is_empty() && (forms.iter().all(|form| form.0 < lo) || forms.iter().all(|form| hi < form.1))
    };
    !forms.contains(&other) && !forms_back.contains(&base) && (short(&forms, other) || short(&forms_back, base))
}

/// Where a row that has no counterpart was typed over: as far from the nearest
/// row before or after it that has one as it was.
fn replaced(n: u32, to: &AxisMap, back: &AxisMap) -> Vec<u32> {
    if to.exact(n).is_some() {
        return Vec::new();
    }
    let place = |(side, (was, is)): (usize, (u32, u32))| {
        let at = (is + n).checked_sub(was)?;
        (back.has(at) && back.exact(at).is_none() && back.neighbours(at)[side] == (is, was)).then_some(at)
    };
    to.neighbours(n).into_iter().enumerate().filter_map(place).collect()
}

/// The rows of a range that are still there: between the rows around it, or
/// where they moved to together when none of them stayed.
struct Kept {
    /// The first and last of them.
    from: Span,
    /// The first and last row they are on now.
    at: Span,
    /// Whether they are in another order there.
    sorted: bool,
    /// The rows around the range, when these are still between them.
    around: Option<[(u32, u32); 2]>,
}

impl Kept {
    fn of(span: Span, to: &AxisMap, back: &AxisMap) -> Option<Self> {
        let Some([first, last]) = to.ordered(span.0..span.1 + 1) else {
            let [first, last] = to.together(span)?;
            let from = to.moved(span, (first.1, last.1))?;
            let sorted = from != (first.0, last.0);
            return Some(Self { from, at: (first.1, last.1), sorted, around: None });
        };
        let around = to.around(span);
        let over = |a: Span, b: Option<Span>| b.map_or(a, |b| (a.0.min(b.0), a.1.max(b.1)));
        let moved = back.moved((around[0].1 + 1, around[1].1 - 1), span);
        let at = over((first.1, last.1), moved);
        let from = over((first.0, last.0), to.moved(span, at));
        Some(Self { from, at, sorted: moved.is_some(), around: Some(around) })
    }

    /// Where the range may start and end: on these rows, or on new or blank
    /// ones next to them.
    ///
    /// Those may have been typed over as many rows as the range lost at that
    /// end, or, when its rows were put in another order, anywhere. Or the end
    /// is as far from the row after the range as it was. But when no row was
    /// lost there, and none is in another place, they were inserted beside the
    /// range, which Excel doesn't extend it for: a range that covers them was
    /// extended by hand. Unless the rows around it are as far apart as they
    /// were: a range that is where it was has not been touched.
    fn ends(&self, (lo, hi): Span, to: &AxisMap, back: &AxisMap) -> (Vec<u32>, Vec<u32>) {
        let as_large = self.around.is_some_and(|[before, after]| after.0 - before.0 == after.1 - before.1);
        let short = to.unmatched(lo..hi + 1).saturating_sub(back.unmatched(self.at.0..self.at.1 + 1));
        // How many rows next to them it may cover, given how many rows without
        // a counterpart it had at that end, how many there are now up to the
        // next row with one, and how many more up to the row around the range
        // than there were outside it.
        let more = |intact: bool, lost: u32, room: u32, spare: u32| {
            if intact && !self.sorted && !as_large {
                return [0, 0];
            }
            [if self.sorted { short } else { lost }, spare].map(|n| n.min(room))
        };
        let [(above, _), _] = back.neighbours(self.at.0);
        let [_, (below, _)] = back.neighbours(self.at.1);
        let room = [self.at.0 - above - 1, below - self.at.1 - 1];
        let spare = self.around.map_or(room, |[before, after]| {
            let above = back.unmatched(before.1 + 1..self.at.0).saturating_sub(to.unmatched(before.0 + 1..lo));
            let below = back.unmatched(self.at.1 + 1..after.1).saturating_sub(to.unmatched(hi + 1..after.0));
            [above, below]
        });
        let up = more(self.from.0 == lo, to.unmatched(lo..self.from.0), room[0], spare[0]);
        let down = more(self.from.1 == hi, to.unmatched(self.from.1 + 1..hi + 1), room[1], spare[1]);
        (up.map(|n| self.at.0 - n).to_vec(), down.map(|n| self.at.1 + n).to_vec())
    }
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

    /// A base reference as the other workbook should have it, given how it
    /// reads under that workbook's names ([`Naming::read`]), and whether a
    /// form of it is `there`. One to a sheet that is not in both workbooks
    /// stays as it is.
    pub fn choose(&self, r: &Reference, there: impl Fn(&Reference) -> bool) -> Reference {
        let (Target::Cells { start, end }, Some(ways)) = (&r.target, self.ways(r.sheet.as_deref())) else {
            return r.clone();
        };
        let reference = |target: &Target| Reference { sheet: r.sheet.clone(), target: target.clone() };
        reference(&ways.settle(start, end.as_ref(), |target| there(&reference(target))))
    }

    /// What a base formula should be in the other workbook, where the
    /// formula in its place is `to`. A reference to a sheet that was removed
    /// is lost there, or as it was written.
    pub fn follow(&self, read: &[Token], to: &[Token]) -> Vec<Token> {
        let mut there = to.iter().filter_map(|t| if let Token::Ref(r) = t { Some(r) } else { None });
        let carry = |t: &Token| {
            let Token::Ref(r) = t else { return t.clone() };
            let there = there.next();
            let is_there = |form: &Reference| there.is_some_and(|r| formula::same_reference(form, r));
            let carried = self.choose(r, is_there);
            let removed = carried.sheet.as_deref().is_some_and(|sheet| self.naming.removed(sheet));
            let lost = removed.then(|| carried.without_sheet().into_iter().find(is_there)).flatten();
            Token::Ref(lost.unwrap_or(carried))
        };
        read.iter().map(carry).collect()
    }

    /// Where something on a base cell of this sheet is in the other workbook,
    /// where `there` says whether a cell has such a thing.
    pub fn cell(&self, row: u32, col: u32, there: impl Fn((u32, u32)) -> bool) -> Option<(u32, u32)> {
        let cell = Point::Cell { row, col, row_abs: false, col_abs: false };
        let place = |form: Target| match form {
            Target::Cells { start, .. } => start.row().zip(start.col()),
            _ => None,
        };
        self.this.elsewhere(&cell, None).filter_map(place).find(|&cell| there(cell))
    }

    /// What an untouched range of this sheet would be in the other workbook,
    /// when the one that is there leaves out a row or a column that it would
    /// have at that end, or the other way round.
    pub fn cut_short(&self, base: Range, other: Range) -> Option<Range> {
        let Ways { to, back } = self.this;
        let rows = [base, other].map(|r| (r.first_row, r.last_row));
        let cols = [base, other].map(|r| (r.first_col, r.last_col));
        if !leaves_out(rows, &to.rows, &back.rows) && !leaves_out(cols, &to.cols, &back.cols) {
            return None;
        }
        let first = |span: Span, to: &AxisMap, back: &AxisMap| elsewhere(span, to, back).first().copied();
        let (first_row, last_row) = first(rows[0], &to.rows, &back.rows)?;
        let (first_col, last_col) = first(cols[0], &to.cols, &back.cols)?;
        Some(Range { first_row, first_col, last_row, last_col })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use dif_core::align::longest_increasing;

    use super::{AxisMap, Span, elsewhere, leaves_out};

    /// The way from `base` to `other` and back. A character is a line: the same
    /// letter is the same line, a capital one moved, a dot is blank, and any
    /// other letter was deleted or inserted.
    fn ways(base: &str, other: &str) -> [AxisMap; 2] {
        let at = |lines: &str, c: char| lines.chars().position(|x| x == c).map(|n| n as u32 + 1);
        let alone = |lines: &str, there: &str| -> Vec<u32> {
            (1..).zip(lines.chars()).filter(|&(_, c)| c != '.' && at(there, c).is_none()).map(|(n, _)| n).collect()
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
        [axis(base, other), axis(other, base)]
    }

    /// Where the lines `span` of `base` may be in `other` ([`ways`]). The
    /// likeliest comes first.
    fn places(base: &str, other: &str, span: Span) -> Vec<Span> {
        let [to, back] = ways(base, other);
        elsewhere(span, &to, &back)
    }

    #[test]
    fn a_range_that_leaves_out_a_line_typed_over_is_cut_short() {
        let cut = |base: &str, was: Span, other: &str, is: Span| {
            let [to, back] = ways(base, other);
            let there = leaves_out([was, is], &to, &back);
            assert_eq!(leaves_out([is, was], &back, &to), there, "{base} {was:?} {other} {is:?}");
            there
        };
        assert!(cut("habxt", (2, 4), "habyt", (2, 3)));
        assert!(cut("hxabt", (2, 4), "hyabt", (3, 4)));
        assert!(!cut("habxt", (2, 4), "habyt", (2, 4)));
        // The line was deleted, or one was typed below the range.
        assert!(!cut("habxt", (2, 4), "habt", (2, 3)));
        assert!(!cut("hab.t", (2, 3), "habyt", (2, 4)));
        // One of the two is where the other would be, though not the reverse.
        assert!(!cut("a..", (2, 2), ".m", (1, 1)));
        // Nothing is left of the range.
        assert!(!cut("habOtu", (2, 3), "hxtuwO", (5, 5)));
    }

    #[test]
    fn a_range_whose_end_was_typed_over_ends_there_still() {
        // Below an inserted line, and with one inserted inside it. Without
        // the line typed over its end it would no longer cover all it did.
        assert_eq!(places("habcxt", "hnabcyt", (2, 5)), [(3, 6)]);
        assert_eq!(places("habcxt", "hanbcyt", (2, 5)), [(2, 6)]);
        // Two lines are there now, and either may be the one typed over it.
        assert_eq!(places("habcxt", "habcyzt", (2, 5)), [(2, 6), (2, 5)]);
        assert_eq!(places("hxabct", "hnyabct", (2, 5)), [(2, 6), (3, 6)]);
        assert_eq!(places("xabct", "nyabct", (1, 4)), [(1, 5), (2, 5)]);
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
        // A sheet has no line above its first one, and none below its last.
        assert_eq!(places("xab", "ab", (1, 1)), []);
        assert_eq!(places("xyab", "zab", (1, 2)), [(1, 1)]);
        let axis = |pair| AxisMap::new(vec![pair], Vec::new(), Vec::new(), Vec::new(), 100);
        let (to, back) = (axis((1, 3)), axis((3, 1)));
        assert_eq!(elsewhere((98, 98), &to, &back), [(100, 100), (98, 98)]);
        assert_eq!(elsewhere((99, 99), &to, &back), [(99, 99)]);
        // One that has a counterpart is only there.
        assert_eq!(places("habt", "hnabt", (2, 2)), [(3, 3)]);
        assert_eq!(places("haBct", "hacBt", (3, 3)), [(4, 4)]);
        // Beside a line that moved.
        assert_eq!(places("hAxbct", "hbcAyt", (3, 3)), [(5, 5)]);
        assert_eq!(places("hxAbct", "hbcyAt", (2, 2)), [(4, 4)]);
        assert_eq!(places("hAxBcdet", "hcdeAyBt", (2, 4)), [(5, 7)]);
        assert_eq!(places("hAxcdet", "hcdeAyt", (2, 3)), [(5, 6)]);
        // One inserted below a section that moved is in its total only when
        // the lines were put in another order, and may have been among them.
        assert_eq!(places("hABcdet", "hcdeABnt", (2, 3)), [(5, 6)]);
        assert_eq!(places("hABcdet", "hcdeBAnt", (2, 3)), [(5, 6), (5, 7)]);
    }

    #[test]
    fn a_range_whose_lines_were_put_in_another_order_covers_them_still() {
        // The line put first or last was in the range.
        assert_eq!(places("habCt", "hCabt", (2, 4)), [(2, 4)]);
        assert_eq!(places("hAbct", "hbcAt", (2, 4)), [(2, 4)]);
        assert_eq!(places("haBct", "hacBt", (2, 4)), [(2, 4)]);
        // With a line inserted beside it, which may be in it or not, as
        // nobody can say whether it came before the others were reordered.
        assert_eq!(places("hAbct", "hnbcAt", (2, 4)), [(2, 5), (3, 5)]);
        assert_eq!(places("hAbct", "hbcAnt", (2, 4)), [(2, 5), (2, 4)]);
        // The one after it was deleted, or typed over.
        assert_eq!(places("haBcxt", "hacBt", (2, 5)), [(2, 4)]);
        assert_eq!(places("hAbcxt", "hbcAyt", (2, 5)), [(2, 5)]);
        // It was not in the range, or it left.
        assert_eq!(places("habtC", "hCabt", (2, 3)), [(3, 4)]);
        assert_eq!(places("hAbct", "hbctA", (2, 4)), [(2, 3)]);
        assert_eq!(places("ghabCt", "gChabt", (3, 5)), [(4, 5)]);
    }

    #[test]
    fn a_range_may_lose_a_blank_line_but_no_other() {
        // One was typed into the blank line above the total, and a blank one
        // inserted, or the other way round.
        assert_eq!(places("hab.t", "habc.t", (2, 4)), [(2, 5), (2, 4)]);
        assert_eq!(places("hab.t", "habcd.t", (2, 4)), [(2, 6), (2, 5)]);
        assert_eq!(places("hab.t", "hacb.t", (2, 4)), [(2, 5)]);
        // The same above it.
        assert_eq!(places("h.abt", "hc.abt", (2, 4)), [(3, 5), (2, 5)]);
        // A blank line beside a deleted one was not typed over it.
        assert_eq!(places("h.xabt", "h.abt", (3, 5)), [(3, 4), (2, 4)]);
        assert_eq!(places("habx.t", "hab.t", (2, 4)), [(2, 3), (2, 4)]);
        // One that was cleared looks like one deleted, with a blank inserted.
        assert_eq!(places("habxt", "hab.t", (2, 4)), [(2, 3), (2, 4)]);
        // Excel leaves out a blank line inserted beside the range, whatever
        // the order of the lines in it is now.
        assert_eq!(places("hAb.t", "h.bA.t", (2, 4)), [(3, 5), (2, 5)]);
        assert_eq!(places("h.aBt", "h.Ba.t", (2, 4)), [(2, 4), (2, 5)]);
        // One typed into the blank line and one inserted below it are covered.
        assert_eq!(places("h.abt", "hnmabt", (2, 4)), [(2, 5)]);
        // Only a blank line is left, or not even that.
        assert_eq!(places("hx.t", "h.t", (2, 3)), [(2, 2)]);
        assert_eq!(places("hx.t", "ht", (2, 3)), []);
    }

    #[test]
    fn a_range_takes_in_no_line_that_was_outside_it() {
        // Both its lines were typed over, and the line after them moved to
        // the end with one of them beside it: the lines between were never in
        // the range.
        assert_eq!(places("habOtu", "hxtuwO", (2, 3)), []);
        assert_eq!(places("habOt", "hxytO", (2, 3)), [(2, 3)]);
        // The end was typed over, and a line from below the range was put
        // among what is there now.
        assert_eq!(places("habxwtO", "habyOzt", (2, 5)), [(2, 4)]);
        assert_eq!(places("hxwabtO", "hyOzabt", (2, 5)), [(4, 6)]);
    }

    /// Every table one edit away from this one, with what Excel makes of the
    /// range: a line inserted, typed over, or deleted, or two lines of the
    /// range swapped.
    fn edits(lines: &str, (lo, hi): Span) -> Vec<(String, Span)> {
        let last = lines.len() as u32;
        let mut tables = Vec::new();
        let mut edit = |span: Span, change: &dyn Fn(&mut Vec<char>)| {
            let mut table = lines.chars().collect();
            change(&mut table);
            tables.push((table.into_iter().collect(), span));
        };
        for n in 2..=last {
            let at = n as usize - 1;
            edit((lo + u32::from(n <= lo), hi + u32::from(n <= hi)), &|table| table.insert(at, 'n'));
            if n < last {
                edit((lo, hi), &|table| table[at] = 'n');
                edit((lo - u32::from(n < lo), hi - u32::from(n <= hi)), &|table| {
                    table.remove(at);
                });
            }
            for with in (n + 1..=hi).filter(|_| n >= lo) {
                edit((lo, hi), &|table| table.swap(at, with as usize - 1));
            }
        }
        tables
    }

    /// Both tables with the lines that moved in capitals.
    fn marked(base: &str, other: &str) -> [String; 2] {
        let common: Vec<char> = other.chars().filter(|&c| c != '.' && base.contains(c)).collect();
        let order: Vec<usize> = common.iter().filter_map(|&c| base.find(c)).collect();
        let stayed: HashSet<char> = longest_increasing(&order).into_iter().map(|i| common[i]).collect();
        let moved = |c: char| common.contains(&c) && !stayed.contains(&c);
        [base, other].map(|lines| lines.chars().map(|c| if moved(c) { c.to_ascii_uppercase() } else { c }).collect())
    }

    #[test]
    fn a_range_nobody_touched_is_told_from_one_that_lost_a_line() {
        let tables = [("habct", (2, 4), 2), ("habcot", (2, 4), 2), ("hoabct", (3, 5), 2)];
        // Which of two blank lines is new, nobody can say.
        let with_blanks = [("hab.t", (2, 4), 1), ("h.abt", (2, 4), 1), ("ha.bt", (2, 4), 1), ("ha.t", (2, 3), 1)];
        for (base, span, most) in tables.into_iter().chain(with_blanks) {
            // Every table up to so many edits away, with what the range is
            // there after the fewest.
            let mut found = HashMap::from([(base.to_owned(), (0, HashSet::from([span])))]);
            let mut latest = vec![(base.to_owned(), span)];
            for count in 1..=most {
                latest = latest.iter().flat_map(|(lines, span)| edits(lines, *span)).collect();
                for (lines, span) in &latest {
                    let (fewest, spans) = found.entry(lines.clone()).or_insert_with(|| (count, HashSet::new()));
                    if *fewest == count {
                        spans.insert(*span);
                    }
                }
            }
            for (other, (_, untouched)) in found {
                let [from, to] = marked(base, &other);
                let places = places(&from, &to, span);
                let missing: Vec<Span> = untouched.into_iter().filter(|span| !places.contains(span)).collect();
                assert!(missing.is_empty(), "{from} {span:?} as {to} is {places:?}, without {missing:?}");
                for (lo, hi) in places {
                    for (n, c) in (1..).zip(base.chars()).filter(|l| l.1 != '.') {
                        let Some(at) = other.find(c).map(|at| at as u32 + 1) else { continue };
                        let (was, is) = ((span.0..=span.1).contains(&n), (lo..=hi).contains(&at));
                        assert_eq!(was, is, "{c}: {from} {span:?} as {to} {:?}", (lo, hi));
                    }
                }
            }
        }
    }
}
