//! Carrying a base formula or range to the other workbook, to tell what
//! Excel did to it from what a person did.
//!
//! When rows or columns are inserted, deleted, or moved, Excel adjusts every
//! reference to them ([`formula::remap`]). The alignment says which ones
//! were, but a row typed over in place looks to it like one deleted and
//! another inserted there. For a deleted row at its edge Excel would have
//! shortened a range; for one typed over it leaves the range alone. So each
//! reference has up to two forms that are no change, and the one the other
//! workbook has decides ([`Carry::follow`], [`Carry::choose`],
//! [`Carry::range`]).

use std::collections::HashMap;

use crate::cellref::Range;
use crate::formula::{self, AxisMap, Point, Reference, SheetMap, Target, Token};
use crate::links::Naming;

/// Where the rows and columns of one sheet pair went, both ways.
pub struct Ways {
    /// From the base sheet to the other.
    pub to: SheetMap,
    pub back: SheetMap,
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

    /// A base formula as Excel would have adjusted it, given how it reads
    /// under the other workbook's names ([`Naming::read`]).
    fn moved(&self, read: &[Token]) -> Vec<Token> {
        formula::remap(read, &self.this.to, |sheet| self.ways(Some(sheet)).map(|w| &w.to))
    }

    /// Whether a reference that Excel would have made into `moved` still
    /// reads the same as written. It does when the adjustment only took off
    /// rows or columns that are gone from its edge. It does not when Excel
    /// would have widened it over inserted ones (a total no longer covering
    /// a new line), when what it reads went elsewhere, or when its address
    /// now holds what came from elsewhere (a deleted row's place taken by
    /// the row below it).
    fn stays(&self, read: &Reference, moved: &Reference) -> bool {
        !widens(read, moved)
            && self.ways(read.sheet.as_deref()).is_some_and(|w| !leaves(read, &w.to) && !leaves(read, &w.back))
    }

    /// A base formula as the other workbook should have it, given how it
    /// reads under that workbook's names. A reference that stays as written
    /// is left so where `keep` agrees, given its place among the references,
    /// itself, and what Excel would have made it.
    fn carried(&self, read: &[Token], keep: impl Fn(usize, &Token, &Token) -> bool) -> Vec<Token> {
        let mut expected = self.moved(read);
        let references = read.iter().zip(&mut expected).filter(|(r, _)| is_reference(r));
        for (i, (r, m)) in references.enumerate() {
            if let (Token::Ref(as_written), Token::Ref(moved)) = (r, &*m)
                && as_written != moved
                && self.stays(as_written, moved)
                && keep(i, r, m)
            {
                m.clone_from(r);
            }
        }
        expected
    }

    /// What a base formula should be in the other workbook, where the
    /// formula in its place is `to`.
    pub fn follow(&self, read: &[Token], to: &[Token]) -> Vec<Token> {
        let there: Vec<&Token> = to.iter().filter(|t| is_reference(t)).collect();
        let same = |a: &Token, b: &Token| formula::same(std::slice::from_ref(a), std::slice::from_ref(b));
        self.carried(read, |i, r, _| there.get(i).is_some_and(|t| same(r, t)))
    }

    /// What a base formula should be in the other workbook when it is not
    /// known yet which formula there is its counterpart: `there` says
    /// whether any of them has a reference.
    pub fn choose(&self, read: &[Token], there: impl Fn(&Token) -> bool) -> Vec<Token> {
        self.carried(read, |_, r, m| there(r) && !there(m))
    }

    /// Where a base range of this sheet should be in the other workbook,
    /// where `there` says whether it has a range; `None` when nothing is
    /// left of it.
    pub fn range(&self, r: Range, there: impl Fn(Range) -> bool) -> Option<Range> {
        let moved = formula::map_range(r, &self.this.to);
        let target = |r: Option<Range>| Reference { sheet: None, target: r.map_or(Target::Gone, Target::from) };
        let as_written =
            moved != Some(r) && there(r) && !moved.is_some_and(&there) && self.stays(&target(Some(r)), &target(moved));
        if as_written { Some(r) } else { moved }
    }
}

fn is_reference(t: &Token) -> bool {
    matches!(t, Token::Ref(_))
}

/// Whether an end of the reference is a row or column that the map takes
/// outside it. A single cell is a range of one, so any other number is
/// outside; an end that stays inside a range does not count, since rows
/// reordered within a total leave it reading the same cells.
fn leaves(r: &Reference, map: &SheetMap) -> bool {
    let Target::Cells { start, end } = &r.target else { return false };
    let end = end.as_ref().unwrap_or(start);
    let axis = |a: Option<u32>, b: Option<u32>, axis: &AxisMap| {
        let (Some(a), Some(b)) = (a, b) else { return false };
        let span = a.min(b)..=a.max(b);
        [a, b].iter().any(|&n| axis.exact(n).is_some_and(|m| !span.contains(&m)))
    };
    axis(start.row(), end.row(), &map.rows) || axis(start.col(), end.col(), &map.cols)
}

/// Whether `moved` covers more rows or more columns than `read`.
fn widens(read: &Reference, moved: &Reference) -> bool {
    let extent = |r: &Reference, part: fn(&Point) -> Option<u32>| match &r.target {
        Target::Cells { start, end: Some(end) } => part(start).zip(part(end)).map(|(a, b)| a.abs_diff(b)),
        _ => None,
    };
    [Point::row, Point::col]
        .into_iter()
        .any(|part| extent(read, part).zip(extent(moved, part)).is_some_and(|(before, after)| after > before))
}
