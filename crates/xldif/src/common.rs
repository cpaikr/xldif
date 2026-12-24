//! The rows, columns, and cells that both workbooks have, numbered alike.
//!
//! What a rule or a merge covers can be written in many ways: as one range or
//! in pieces, by rows or by columns, with an inserted row or around it. Excel
//! writes such pieces whenever rows are copied, pasted, or moved. So each line
//! (a row or a column) that both sheets have gets one number, the same on both
//! sides, and two objects cover the same when they cover the same numbers.
//!
//! The lines in order come first: the paired ones and, in each gap between
//! two pairs, as many blank ones as both sides have. Then those that moved. A
//! range is a few intervals of numbers, worked out from its ends, since it may
//! cover a million blank rows.
//!
//! A line without a number is one that a listed change accounts for, inserted
//! or deleted, or a blank one that the other side lacks. A blank line someone
//! typed into is listed as inserted, and the blank line it was is accounted
//! for by that. Whether a line was typed into a blank one or inserted beside
//! it the lines alone don't say. The objects do: where they start and end
//! moves with an inserted line and stays with a typed one.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::cellref::{MAX_COL, MAX_ROW, Range};
use crate::diff::Axis;
use crate::formula::{AxisMap, Span};

/// The most intervals looked at for the objects of one sheet pair. A rule in
/// 5,000 pieces takes 5,000.
const MAX_WORK: usize = 1 << 24;

/// The base's side of a pair, and the other one.
pub const BASE: usize = 0;
pub const OTHER: usize = 1;

pub struct Common {
    rows: Lines,
    cols: Lines,
    work: Cell<usize>,
}

/// What an object covers of the cells both sheets have.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Covers {
    /// These, by their numbers, in the one way these cells are written.
    Cells(Vec<Range>),
    /// None, and a listed row or column accounts for that.
    Listed,
    /// None, and nothing that is listed says so: blank lines the other sheet
    /// lacks.
    Nothing,
}

impl Common {
    /// `objects` has the ranges of each side's objects.
    pub fn new(rows: &Axis, cols: &Axis, objects: [&[Range]; 2]) -> Self {
        let ends = |first: fn(&Range) -> u32, last: fn(&Range) -> u32| {
            objects.map(|ranges| {
                let mut ends: Vec<u32> = ranges.iter().flat_map(|r| [first(r), last(r) + 1]).collect();
                ends.sort_unstable();
                ends
            })
        };
        Self {
            rows: Lines::new(rows, &ends(|r| r.first_row, |r| r.last_row), MAX_ROW),
            cols: Lines::new(cols, &ends(|r| r.first_col, |r| r.last_col), MAX_COL),
            work: Cell::new(MAX_WORK),
        }
    }

    /// What ranges of one side cover; `None` once that has become too much
    /// work.
    pub fn covers(&self, side: usize, ranges: &[Range]) -> Option<Covers> {
        // The columns by number, and the rows as they are.
        let mut pieces: Vec<(Span, Span)> = Vec::with_capacity(ranges.len());
        for r in ranges {
            let cols = self.numbers(&self.cols, side, (r.first_col, r.last_col))?;
            pieces.extend(cols.into_iter().map(|cols| (cols, (r.first_row, r.last_row))));
        }
        // Between two of these, every column is in the same pieces.
        let cuts = sorted(pieces.iter().flat_map(|(cols, _)| [cols.0, cols.1 + 1]));
        let cut = |n: u32| cuts.partition_point(|&c| c < n);
        let mut rows: Vec<(usize, Span)> = Vec::with_capacity(pieces.len());
        for (cols, span) in pieces {
            let bands = cut(cols.0)..cut(cols.1 + 1);
            let numbers = self.numbers(&self.rows, side, span)?;
            self.spend(bands.len() * numbers.len())?;
            rows.extend(bands.flat_map(|band| numbers.iter().map(move |&rows| (band, rows))));
        }
        rows.sort_unstable();
        let mut cells: Vec<Range> = Vec::new();
        // Where the last band starts in `cells`.
        let mut last = 0;
        for band in rows.chunk_by(|a, b| a.0 == b.0) {
            let (first_col, last_col) = (cuts[band[0].0], cuts[band[0].0 + 1] - 1);
            let rows = joined(band.iter().map(|&(_, rows)| rows).collect());
            let before = &mut cells[last..];
            let goes_on = before.first().is_some_and(|r| r.last_col + 1 == first_col)
                && before.iter().map(|r| (r.first_row, r.last_row)).eq(rows.iter().copied());
            if goes_on {
                for r in before {
                    r.last_col = last_col;
                }
            } else {
                last = cells.len();
                let range = |(first_row, last_row)| Range { first_row, first_col, last_row, last_col };
                cells.extend(rows.into_iter().map(range));
            }
        }
        Some(match () {
            () if !cells.is_empty() => Covers::Cells(cells),
            () if self.accounted_for(side, ranges) => Covers::Listed,
            () => Covers::Nothing,
        })
    }

    /// Whether a listed row or column accounts for these ranges of cells that
    /// the other side has not: each has none of the rows left, or none of the
    /// columns, and one that is listed.
    fn accounted_for(&self, side: usize, ranges: &[Range]) -> bool {
        let gone = |lines: &Lines, span| lines.count(side, span) == 0 && lines.has_listed(side, span);
        ranges
            .iter()
            .all(|r| gone(&self.rows, (r.first_row, r.last_row)) || gone(&self.cols, (r.first_col, r.last_col)))
    }

    /// Whether one cell is left of a range because its other rows or columns
    /// were deleted. Excel keeps no merge on one cell.
    pub fn is_left_one_cell(&self, side: usize, r: Range) -> bool {
        let one = |lines: &Lines, span: Span| {
            lines.count(side, span) == 1 && (span.0 == span.1 || lines.has_listed(side, span))
        };
        one(&self.rows, (r.first_row, r.last_row)) && one(&self.cols, (r.first_col, r.last_col))
    }

    /// A few rows of these base ranges that both sheets have, the first one
    /// first, and a few columns, each with where it is on the other side. They
    /// lie further and further apart, so that some are beyond whatever was
    /// deleted beside the first ones.
    pub fn few(&self, ranges: &[Range]) -> [Vec<(u32, u32)>; 2] {
        [
            self.rows.few(&ranges.iter().map(|r| (r.first_row, r.last_row)).collect::<Vec<_>>()),
            self.cols.few(&ranges.iter().map(|r| (r.first_col, r.last_col)).collect::<Vec<_>>()),
        ]
    }

    /// Where a base cell is on the other side, when both sheets have it.
    pub fn cell(&self, row: u32, col: u32) -> Option<(u32, u32)> {
        let line = |lines: &Lines, line: u32| {
            let moved = lines.moved(BASE, (line, line)).first().map(|m| m.1);
            Some(lines.line(OTHER, moved.or_else(|| Some(lines.ordered(BASE, (line, line))?.0))?))
        };
        line(&self.rows, row).zip(line(&self.cols, col))
    }

    /// Cells by number, as ranges of the other sheet: with the rows inserted
    /// among them, and without those that moved there from elsewhere.
    pub fn written(&self, cells: &[Range]) -> Option<Vec<Range>> {
        let mut columns: BTreeMap<Vec<Span>, Vec<Span>> = BTreeMap::new();
        for band in cells.chunk_by(|a, b| a.first_col == b.first_col) {
            let rows = band.iter().map(|r| (r.first_row, r.last_row)).collect();
            columns.entry(rows).or_default().push((band[0].first_col, band[0].last_col));
        }
        let mut out = Vec::new();
        for (rows, cols) in columns {
            let rows = self.lines(&self.rows, &rows)?;
            for (first_col, last_col) in self.lines(&self.cols, &cols)? {
                self.spend(rows.len())?;
                out.extend(rows.iter().map(|&(first_row, last_row)| Range {
                    first_row,
                    first_col,
                    last_row,
                    last_col,
                }));
            }
        }
        out.sort_unstable();
        Some(out)
    }

    /// The numbers of the lines `span` of one side.
    fn numbers(&self, lines: &Lines, side: usize, span: Span) -> Option<Vec<Span>> {
        let moved = lines.moved(side, span);
        let mut numbers: Vec<Span> = lines.ordered(side, span).into_iter().collect();
        if moved.len() == lines.moves.len() && !moved.is_empty() {
            // All that moved, as for a rule on a whole table that was sorted.
            let first = lines.first_moved();
            numbers.push((first, first + moved.len() as u32 - 1));
        } else {
            self.spend(moved.len())?;
            numbers.extend(moved.iter().map(|&(_, number)| (number, number)));
        }
        Some(joined(numbers))
    }

    /// The other side's lines with these numbers, and those inserted among
    /// them.
    fn lines(&self, lines: &Lines, numbers: &[Span]) -> Option<Vec<Span>> {
        let first_moved = lines.first_moved();
        let covered = |number: u32| {
            let next = numbers.partition_point(|run| run.1 < number);
            numbers.get(next).is_some_and(|run| run.0 <= number)
        };
        let mut out = Vec::new();
        for &(first, last) in numbers {
            if first < first_moved {
                let mut from = lines.line(OTHER, first);
                let to = lines.line(OTHER, last.min(first_moved - 1));
                let moved = lines.moved(OTHER, (from, to));
                self.spend(moved.len())?;
                for &(line, _) in moved.iter().filter(|m| !covered(m.1)) {
                    out.extend((from < line).then(|| (from, line - 1)));
                    from = line + 1;
                }
                out.push((from, to));
            }
            let moved = first.max(first_moved)..last + 1;
            self.spend(moved.len())?;
            out.extend(moved.map(|number| lines.line(OTHER, number)).map(|line| (line, line)));
        }
        Some(joined(out))
    }

    fn spend(&self, steps: usize) -> Option<()> {
        let left = self.work.get().checked_sub(steps);
        self.work.set(left.unwrap_or(0));
        left.map(|_| ())
    }
}

/// The rows, or the columns, of a sheet pair.
struct Lines {
    sides: [Side; 2],
    /// The number of the first line in each gap: before the first pair,
    /// between each two, and after the last. A pair has the last number before
    /// the next gap. One more says where the numbers of these lines end.
    starts: Vec<u32>,
    /// The lines that moved, where they are on both sides, in the base's
    /// order: lines that moved together have numbers in a row.
    moves: Vec<[u32; 2]>,
}

struct Side {
    /// The lines paired in order.
    paired: Vec<u32>,
    /// Those a listed change accounts for: inserted or deleted, or blank where
    /// the other side has such a line in the same place.
    listed: Vec<u32>,
    /// Those that moved, with their numbers.
    moved: Vec<(u32, u32)>,
    /// The listed and the moved ones, which have no number in their gap.
    skipped: Vec<u32>,
    max: u32,
}

impl Side {
    /// The lines around a gap.
    fn around(&self, gap: usize) -> Span {
        (gap.checked_sub(1).map_or(0, |k| self.paired[k]), self.paired.get(gap).copied().unwrap_or(self.max + 1))
    }

    /// The gap a line is in; for a paired one, the gap before it.
    fn gap(&self, line: u32) -> usize {
        self.paired.partition_point(|&p| p < line)
    }
}

impl Lines {
    /// `ends` has where each side's objects start, and the first line after
    /// each of them, in order.
    fn new(axis: &Axis, ends: &[Vec<u32>; 2], max: u32) -> Self {
        let mut moves: Vec<[u32; 2]> = axis.moves.iter().map(|&(b, o)| [b, o]).collect();
        moves.sort_unstable();
        let side = |paired: Vec<u32>, listed: &[u32], side: usize| {
            let mut moved: Vec<(u32, u32)> = moves.iter().zip(0..).map(|(m, k)| (m[side], k)).collect();
            moved.sort_unstable();
            Side { paired, listed: listed.to_vec(), moved, skipped: Vec::new(), max }
        };
        let mut sides = [
            side(axis.pairs.iter().map(|p| p.0).collect(), &axis.lone_base, BASE),
            side(axis.pairs.iter().map(|p| p.1).collect(), &axis.lone_other, OTHER),
        ];
        let typed = typed_into(&sides, ends);
        for (side, typed) in sides.iter_mut().zip(typed) {
            side.listed = sorted(side.listed.iter().copied().chain(typed));
            side.skipped = sorted(side.listed.iter().copied().chain(side.moved.iter().map(|m| m.0)));
        }
        let mut starts = vec![1];
        let mut passed = [0, 0];
        for gap in 0..=axis.pairs.len() {
            let blank = |n: usize| {
                let (before, after) = sides[n].around(gap);
                let skipped = &sides[n].skipped[passed[n]..];
                let here = skipped.iter().take_while(|&&line| line < after).count();
                (after - before - 1 - here as u32, passed[n] + here)
            };
            let [base, other] = [blank(BASE), blank(OTHER)];
            passed = [base.1, other.1];
            starts.push(starts[gap] + base.0.min(other.0) + 1);
        }
        let mut lines = Self { sides, starts, moves };
        let first = lines.first_moved();
        lines.sides.iter_mut().flat_map(|side| &mut side.moved).for_each(|m| m.1 += first);
        lines
    }

    /// The number of the first line that moved, after all those in order.
    fn first_moved(&self) -> u32 {
        self.starts[self.starts.len() - 1] - 1
    }

    /// The first number at or after a line, of the lines in order.
    fn at(&self, side: usize, line: u32) -> u32 {
        let side = &self.sides[side];
        let gap = side.gap(line);
        let (before, _) = side.around(gap);
        let place = line - before - 1 - AxisMap::between(&side.skipped, before, line);
        self.starts[gap] + place.min(self.starts[gap + 1] - self.starts[gap] - 1)
    }

    /// The numbers of the lines `first..=last` that did not move.
    fn ordered(&self, side: usize, (first, last): Span) -> Option<Span> {
        let (from, until) = (self.at(side, first), self.at(side, last + 1));
        (from < until).then(|| (from, until - 1))
    }

    /// Those of the lines `span` that moved, with their numbers.
    fn moved(&self, side: usize, (first, last): Span) -> &[(u32, u32)] {
        let moved = &self.sides[side].moved;
        &moved[moved.partition_point(|m| m.0 < first)..moved.partition_point(|m| m.0 <= last)]
    }

    /// How many of the lines `span` both sides have.
    fn count(&self, side: usize, span: Span) -> u32 {
        self.ordered(side, span).map_or(0, |(first, last)| last - first + 1) + self.moved(side, span).len() as u32
    }

    /// Whether a listed change accounts for one of the lines `span`.
    fn has_listed(&self, side: usize, span: Span) -> bool {
        !within(&self.sides[side].listed, span).is_empty()
    }

    /// The line with this number.
    fn line(&self, side: usize, number: u32) -> u32 {
        if let Some(k) = number.checked_sub(self.first_moved()) {
            return self.moves[k as usize][side];
        }
        let gap = self.starts.partition_point(|&start| start <= number) - 1;
        let side = &self.sides[side];
        if number + 1 == self.starts[gap + 1] {
            return side.paired[gap];
        }
        let (before, _) = side.around(gap);
        AxisMap::nth_free(&side.skipped, before, number - self.starts[gap]).unwrap_or(side.max)
    }

    /// See [`Common::few`].
    fn few(&self, spans: &[Span]) -> Vec<(u32, u32)> {
        let runs = joined(spans.iter().filter_map(|&span| self.ordered(BASE, span)).collect());
        let count: u32 = runs.iter().map(|run| run.1 - run.0 + 1).sum();
        let steps = std::iter::successors(Some(1), |n: &u32| n.checked_mul(2)).take_while(|&n| n < count);
        let places = [0].into_iter().filter(|_| count > 0).chain(steps);
        let ordered = places.map(|mut place| {
            let mut runs = runs.iter();
            loop {
                let run = runs.next().expect("a place among these lines");
                let len = run.1 - run.0 + 1;
                if place < len {
                    break run.0 + place;
                }
                place -= len;
            }
        });
        let moved = spans.iter().flat_map(|&span| self.moved(BASE, span).iter().take(8).map(|m| m.1)).take(8);
        ordered.chain(moved).map(|number| (self.line(BASE, number), self.line(OTHER, number))).collect()
    }
}

/// On each side, the blank lines that someone typed into, where the other side
/// has a line without a counterpart. The other lines without one were inserted
/// beside the blank ones.
///
/// Which it was, is said of a whole gap: that reading is taken under which
/// more of the objects' ends in it agree. With as many, the lines were
/// inserted, unless the gaps have not as many blank lines and an object ends
/// as far from the line before the gap as another one did.
fn typed_into(sides: &[Side; 2], ends: &[Vec<u32>; 2]) -> [Vec<u32>; 2] {
    let mut typed = [Vec::new(), Vec::new()];
    let gaps = sorted(sides.iter().flat_map(|side| side.listed.iter().map(|&line| side.gap(line))));
    let moved = [BASE, OTHER].map(|n| sides[n].moved.iter().map(|m| m.0).collect::<Vec<_>>());
    for gap in gaps {
        let around = [BASE, OTHER].map(|n| sides[n].around(gap));
        // How many lines of the gap are before this one, but for those that
        // moved.
        let place = |n: usize, line: u32| {
            let before = around[n].0;
            line - before - 1 - AxisMap::between(&moved[n], before, line)
        };
        let listed = [BASE, OTHER].map(|n| {
            let lines = &sides[n].listed[within(&sides[n].listed, (around[n].0 + 1, around[n].1 - 1))];
            lines.iter().map(|&line| place(n, line)).collect::<Vec<_>>()
        });
        let either = sorted(listed.iter().flatten().copied());
        let size = [BASE, OTHER].map(|n| place(n, around[n].1));
        let least = size[BASE].min(size[OTHER]);
        let blank = |listed: &[u32], place: u32| place - listed.partition_point(|&l| l < place) as u32;
        let blanks = [BASE, OTHER].map(|n| blank(&listed[n], size[n]));
        let ends = [BASE, OTHER].map(|n| {
            let here = within(&ends[n], (around[n].0 + 1, around[n].1));
            ends[n][here].iter().map(|&line| place(n, line)).collect::<Vec<_>>()
        });
        let agree = |number: &dyn Fn(usize, u32) -> u32| {
            let [base, other] = [BASE, OTHER].map(|n| ends[n].iter().map(move |&place| number(n, place)));
            alike(base, other)
        };
        let inserted = agree(&|n, place| blank(&listed[n], place).min(blanks[BASE].min(blanks[OTHER])));
        let typed_over = agree(&|_, place| blank(&either, place.min(least)));
        let as_far = || {
            let [base, other] = [BASE, OTHER].map(|n| ends[n].iter().copied().filter(|&place| place > 0));
            alike(base, other)
        };
        if typed_over > inserted || typed_over == inserted && blanks[BASE] != blanks[OTHER] && as_far() > 0 {
            for n in [BASE, OTHER] {
                let there = listed[1 - n].iter().filter(|&&place| place < size[n]);
                typed[n].extend(there.filter_map(|&place| AxisMap::nth_free(&moved[n], around[n].0, place)));
            }
        }
    }
    typed
}

/// How many numbers two lists have in common, both in order.
fn alike(a: impl Iterator<Item = u32>, b: impl Iterator<Item = u32>) -> usize {
    let (mut a, mut b) = (a.peekable(), b.peekable());
    let mut found = 0;
    while let (Some(x), Some(y)) = (a.peek().copied(), b.peek().copied()) {
        found += usize::from(x == y);
        a.next_if(|_| x <= y);
        b.next_if(|_| y <= x);
    }
    found
}

fn sorted<T: Ord>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.collect();
    items.sort_unstable();
    items.dedup();
    items
}

/// Which of `sorted` are among the lines `first..=last`.
fn within(sorted: &[u32], (first, last): Span) -> std::ops::Range<usize> {
    sorted.partition_point(|&n| n < first)..sorted.partition_point(|&n| n <= last)
}

/// Runs in order, with those that overlap or follow each other made one.
fn joined(mut runs: Vec<Span>) -> Vec<Span> {
    runs.sort_unstable();
    runs.dedup_by(|next, run| {
        let goes_on = next.0 <= run.1 + 1;
        if goes_on {
            run.1 = run.1.max(next.1);
        }
        goes_on
    });
    runs
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::{BASE, Common, Covers, OTHER};
    use crate::cellref::Range;
    use crate::diff::Axis;

    impl Common {
        /// With no work left.
        pub fn worn_out() -> Self {
            let common = common(&axis(&[], &[], [&[], &[]]), [&[], &[]]);
            common.work.set(0);
            common
        }
    }

    fn axis(pairs: &[(u32, u32)], moves: &[(u32, u32)], [lone_base, lone_other]: [&[u32]; 2]) -> Axis {
        Axis {
            pairs: pairs.to_vec(),
            moves: moves.to_vec(),
            lone_base: lone_base.to_vec(),
            lone_other: lone_other.to_vec(),
        }
    }

    fn ranges(text: &str) -> Vec<Range> {
        text.split_whitespace().map(|r| Range::parse(r).unwrap()).collect()
    }

    fn common(rows: &Axis, objects: [&[&str]; 2]) -> Common {
        let [base, other] = objects.map(|side| side.iter().flat_map(|r| ranges(r)).collect::<Vec<_>>());
        let cols: Vec<(u32, u32)> = (1..=5).map(|n| (n, n)).collect();
        Common::new(rows, &axis(&cols, &[], [&[], &[]]), [&base, &other])
    }

    /// Whether two objects, alone on their sheets, cover the same.
    fn same(rows: &Axis, base: &str, other: &str) -> bool {
        let common = common(rows, [&[base], &[other]]);
        let covers = [(BASE, base), (OTHER, other)].map(|(side, r)| common.covers(side, &ranges(r)).unwrap());
        covers[0] == covers[1]
    }

    #[test]
    fn blank_rows_are_the_same_beside_an_inserted_one_or_under_a_typed_one() {
        // Rows 1 and 2, and row 3 that only the other side has.
        let one_more = axis(&[(1, 1), (2, 2)], &[], [&[], &[3]]);
        for (base, other, equal) in [
            // Typed into: the rule goes on to where it did.
            ("B2:B9", "B2:B9", true),
            // Inserted: it goes on one row further.
            ("B2:B9", "B2:B10", true),
            ("B2:B9", "B2:B11", false),
            ("B2:B9", "B2:B8", false),
            ("B4:B9", "B5:B10", true),
            ("B4:B9", "B4:B9", true),
        ] {
            assert_eq!(same(&one_more, base, other), equal, "{base} {other}");
        }
        // A rule on a whole column says neither.
        let column = common(&one_more, [&["B2:B9", "C1:C1048576"], &["B2:B10", "C1:C1048576"]]);
        let covers = |side, r| column.covers(side, &ranges(r)).unwrap();
        assert_eq!(covers(BASE, "B2:B9"), covers(OTHER, "B2:B10"));
        // The two readings are not mixed: what most of the objects say holds
        // for all.
        let several = common(&one_more, [&["B2:B9", "C2:C9", "D2:D9"], &["B2:B10", "C2:C9", "D2:D9"]]);
        let covers = |side, r| several.covers(side, &ranges(r)).unwrap();
        assert_eq!(covers(BASE, "C2:C9"), covers(OTHER, "C2:C9"));
        assert_ne!(covers(BASE, "B2:B9"), covers(OTHER, "B2:B10"));
        // A line that was typed into is accounted for by the line there now.
        assert_eq!(covers(BASE, "B3"), Covers::Listed);
        assert_eq!(covers(OTHER, "B3"), Covers::Listed);
    }

    #[test]
    fn a_line_is_typed_into_the_blank_one_in_its_place() {
        let listed = |rows: &Axis, base: &str, other: &str| {
            let common = common(rows, [&[base], &[other]]);
            [(BASE, base), (OTHER, other)].map(|(side, r)| common.covers(side, &ranges(r)).unwrap() == Covers::Listed)
        };
        // Into the one blank row between two, which is none then.
        let filled = axis(&[(1, 1), (2, 2), (4, 4)], &[], [&[], &[3]]);
        assert_eq!(listed(&filled, "A3:C3", "A3:C3"), [true, true]);
        // A row that moved in before it is not counted.
        let moved_in = axis(&[(1, 1), (2, 2), (4, 5)], &[(9, 3)], [&[], &[4]]);
        assert_eq!(listed(&moved_in, "A3:C3", "A4:C4"), [true, true]);
        // One of the gaps is longer, and both rules go on to its end.
        let longer = axis(&[(1, 1), (2, 2), (6, 7)], &[], [&[3], &[3, 4]]);
        let common = common(&longer, [&["B3:B5", "C5"], &["B3:B6", "C5"]]);
        let covers = |side, r| common.covers(side, &ranges(r)).unwrap();
        assert_eq!(covers(BASE, "C5"), covers(OTHER, "C5"));
    }

    #[test]
    fn what_is_not_on_both_sides_is_listed_or_not() {
        // Row 2 was deleted, and one of the two blank rows after row 3.
        let rows = axis(&[(1, 1), (3, 2), (6, 4)], &[], [&[2], &[]]);
        let common = common(&rows, [&[], &[]]);
        let covers = |r| common.covers(BASE, &ranges(r)).unwrap();
        assert_eq!(covers("A2:C2"), Covers::Listed);
        assert_eq!(covers("A5:C5"), Covers::Nothing);
        assert_eq!(covers("A2:C2 A5:C5"), Covers::Nothing);
        assert!(matches!(covers("A2:C3"), Covers::Cells(_)));
        // One of its columns was deleted too, which leaves the others.
        let cols = axis(&[(1, 1), (3, 2)], &[], [&[2], &[]]);
        let narrower = Common::new(&rows, &cols, [&[], &[]]);
        assert_eq!(narrower.covers(BASE, &ranges("A5:C5")), Some(Covers::Nothing));
        // Of these one cell is left, because of the deleted row or not.
        let left = |r: &str| common.is_left_one_cell(BASE, ranges(r)[0]);
        assert_eq!(["A2:A3", "A4:A5", "A2:B3", "A1:A3"].map(left), [true, false, false, false]);
    }

    /// Each side's lines by number, worked out one by one, against what comes
    /// of the ends of ranges.
    #[test]
    fn ranges_cover_what_their_cells_do() {
        // Two rows moved down past a third, one was deleted, two inserted,
        // and there are blank ones in between.
        let rows = axis(&[(1, 1), (6, 4), (9, 9), (12, 13)], &[(2, 6), (3, 7)], [&[8], &[5, 11]]);
        let common = common(&rows, [&[], &[]]);
        let numbers = |side: usize| -> HashMap<u32, u32> {
            let of = |row: u32| {
                let range = Range { first_row: row, first_col: 1, last_row: row, last_col: 1 };
                let Covers::Cells(cells) = common.covers(side, &[range]).unwrap() else { return None };
                assert_eq!((cells.len(), cells[0].first_row), (1, cells[0].last_row));
                Some((row, cells[0].first_row))
            };
            (1..=20).filter_map(of).collect()
        };
        let numbers = [numbers(BASE), numbers(OTHER)];
        for (b, o) in rows.pairs.iter().chain(&rows.moves) {
            assert_eq!(numbers[BASE][b], numbers[OTHER][o]);
        }
        for lone in &rows.lone_base {
            assert!(!numbers[BASE].contains_key(lone));
        }
        assert_eq!(common.cell(2, 3), Some((6, 3)));
        assert_eq!(common.cell(8, 3), None);
        for side in [BASE, OTHER] {
            let distinct: HashSet<&u32> = numbers[side].values().collect();
            assert_eq!(distinct.len(), numbers[side].len());
            for first in 1..=16 {
                for last in first..=16 {
                    let range = Range { first_row: first, first_col: 2, last_row: last, last_col: 3 };
                    let mut expected: Vec<u32> =
                        (first..=last).filter_map(|n| numbers[side].get(&n).copied()).collect();
                    expected.sort_unstable();
                    let found: Vec<u32> = match common.covers(side, &[range]).unwrap() {
                        Covers::Cells(cells) => cells.iter().flat_map(|r| r.first_row..=r.last_row).collect(),
                        _ => Vec::new(),
                    };
                    assert_eq!(found, expected, "side {side}, rows {first} to {last}");
                }
            }
        }
    }

    #[test]
    fn cells_have_one_form_however_they_are_written() {
        let rows = axis(&[(1, 1), (2, 2), (3, 4)], &[], [&[], &[3]]);
        let common = common(&rows, [&[], &[]]);
        let covers = |r| common.covers(BASE, &ranges(r)).unwrap();
        let block = covers("A1:C4");
        assert_eq!(block, Covers::Cells(ranges("A1:C4")));
        for pieces in ["A1:C1 A2:C4", "C1:C4 A1:B4", "A1:B3 B2:C4 C1 A4", "A1:A4 B1:B2 B3:B4 C1:C4 B2:B3"] {
            assert_eq!(covers(pieces), block, "{pieces}");
        }
        assert_ne!(covers("A1:C3 A4:B4"), block);
        // Two bands of columns that cover other rows stay two.
        assert_eq!(covers("A1:A2 B2:B3 D1:D2"), Covers::Cells(ranges("A1:A2 B2:B3 D1:D2")));
        // On the other side the inserted row is among them, and at an end not.
        let written = |r: &str| common.written(&ranges(r)).unwrap();
        assert_eq!((written("A1:C3"), written("A1:B2")), (ranges("A1:C4"), ranges("A1:B2")));
        let all = covers("A1:XFD1048576");
        assert_eq!(all, common.covers(OTHER, &ranges("A1:XFD1048576")).unwrap());
    }

    #[test]
    fn a_row_that_moved_in_from_elsewhere_is_not_among_a_rules_rows() {
        let rows = axis(&[(1, 1), (2, 2), (3, 4), (4, 5)], &[(6, 3)], [&[], &[]]);
        let common = common(&rows, [&[], &[]]);
        let Covers::Cells(cells) = common.covers(BASE, &ranges("B2:B4")).unwrap() else { panic!() };
        assert_eq!(common.written(&cells).unwrap(), ranges("B2 B4:B5"));
        let Covers::Cells(cells) = common.covers(BASE, &ranges("B2:B6")).unwrap() else { panic!() };
        assert_eq!(common.written(&cells).unwrap(), ranges("B2:B6"));
    }

    #[test]
    fn the_work_for_one_sheet_is_bounded() {
        let rows = axis(&[(1, 1)], &[], [&[], &[]]);
        let common = common(&rows, [&[], &[]]);
        common.work.set(10);
        assert!(common.covers(BASE, &ranges("A1:A5")).is_some());
        // Every column but one of these is in one range of rows and not in
        // the next.
        let steps: Vec<Range> =
            (1..=9).map(|n| Range { first_row: n * 2, first_col: n, last_row: n * 2, last_col: 20 - n }).collect();
        assert_eq!(common.covers(BASE, &steps), None);
        assert_eq!(common.covers(BASE, &ranges("A1:A5")), None);
        assert_eq!(common.written(&ranges("A1:A5")), None);
        // A whole table that was sorted is as little work as one that wasn't.
        let moves: Vec<(u32, u32)> = (2..=99).map(|n| (n, 101 - n)).collect();
        let sorted = Common::new(&axis(&[(1, 1)], &moves, [&[], &[]]), &axis(&[(1, 1)], &[], [&[], &[]]), [&[], &[]]);
        sorted.work.set(10);
        assert_eq!(sorted.covers(BASE, &ranges("A1:A99")), sorted.covers(OTHER, &ranges("A1:A99")));
        assert!(sorted.covers(BASE, &ranges("A1:A99")).is_some());
    }
}
