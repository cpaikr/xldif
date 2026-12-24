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
//! Last come the lines that are where they were though a change lists them: a
//! blank one that was typed into, one that was cleared, and one that was typed
//! over. The alignment has the first as inserted, the second as deleted, and
//! the third as both. What differs on them is compared like anywhere else, but
//! what only the side has whose line is listed came or went with that line.
//!
//! Any other line without a counterpart has no number: it was inserted or
//! deleted, or is a blank one that the other side lacks. Whether a line was
//! typed into a blank one or inserted beside it the lines alone don't say. The
//! objects do: where they start and end moves with an inserted line and stays
//! with a typed one.

use std::cell::Cell;
use std::collections::BTreeMap;

use dif_core::align::fnv;

use crate::cellref::{MAX_COL, MAX_ROW, Range};
use crate::diff::Axis;
use crate::formula::{AxisMap, Span};

/// The most intervals looked at for the objects of one sheet pair, which take
/// about 100 bytes each while they are. A rule in 5,000 pieces takes 5,000.
const MAX_WORK: usize = 1 << 20;
/// How many more once that was too few.
const MORE_WORK: usize = 1 << 16;

/// The base's side of a pair, and the other one.
pub const BASE: usize = 0;
pub const OTHER: usize = 1;

/// The lines that are where they were though a change lists them, by the side
/// it lists them on: [`BASE`] those that were cleared, [`OTHER`] those that were
/// typed into, and here those that were typed over.
const ON_BOTH: usize = 2;
/// Which of these three kinds of line to look at.
type Kinds = [bool; 3];
const ALL: Kinds = [true; 3];
const NONE: Kinds = [false; 3];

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
    /// None, and listed rows or columns account for that.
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
        let cells = self.form(self.pieces(side, ranges, ALL)?)?;
        Some(self.told(side, ranges, cells))
    }

    /// What they cover where telling that is too much work: each range by
    /// itself. Two rules on the same cells then differ where one was split, but
    /// two on other cells never read as the same.
    pub fn outline(&self, side: usize, ranges: &[Range]) -> Covers {
        let mut cells: Vec<Range> = Vec::with_capacity(ranges.len());
        for r in ranges {
            let rows = self.rows.outline(side, (r.first_row, r.last_row));
            for (first_col, last_col) in self.cols.outline(side, (r.first_col, r.last_col)) {
                cells.extend(rows.iter().map(|&(first_row, last_row)| Range {
                    first_row,
                    first_col,
                    last_row,
                    last_col,
                }));
            }
        }
        self.told(side, ranges, sorted(cells.into_iter()))
    }

    fn told(&self, side: usize, ranges: &[Range], cells: Vec<Range>) -> Covers {
        match () {
            () if !cells.is_empty() || ranges.is_empty() => Covers::Cells(cells),
            () if self.accounted_for(side, ranges) => Covers::Listed,
            () => Covers::Nothing,
        }
    }

    /// Whether lines are listed that are where they were.
    pub fn has_typed(&self) -> bool {
        [&self.rows, &self.cols].into_iter().any(|lines| lines.typed.iter().any(|typed| !typed.is_empty()))
    }

    /// The cells these ranges cover on lines that no change lists, by number.
    pub fn unlisted(&self, side: usize, ranges: &[Range]) -> Option<Vec<Range>> {
        self.form(self.pieces(side, ranges, NONE)?)
    }

    /// Whether ranges of both sides cover the same cells but for some that came
    /// or went with a listed line. A cell on a line that was typed into, which
    /// a rule had and has no longer, did not.
    pub fn agree(&self, ranges: [&[Range]; 2]) -> Option<bool> {
        for side in [BASE, OTHER] {
            let mut kinds = ALL;
            (kinds[side], kinds[ON_BOTH]) = (false, false);
            let mut both = self.pieces(side, ranges[side], kinds)?;
            let there = self.pieces(1 - side, ranges[1 - side], ALL)?;
            both.extend(there.iter().copied());
            if self.form(both)? != self.form(there)? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Ranges of one side as spans of columns and of rows, both by number, with
    /// these kinds of listed line.
    fn pieces(&self, side: usize, ranges: &[Range], kinds: Kinds) -> Option<Vec<(Span, Span)>> {
        let mut pieces = Vec::with_capacity(ranges.len());
        for r in ranges {
            let rows = self.numbers(&self.rows, side, (r.first_row, r.last_row), kinds)?;
            for cols in self.numbers(&self.cols, side, (r.first_col, r.last_col), kinds)? {
                self.spend(rows.len())?;
                pieces.extend(rows.iter().map(|&rows| (cols, rows)));
            }
        }
        Some(pieces)
    }

    /// The one way these cells are written: in bands of columns, as few as
    /// there can be, with the rows of each.
    fn form(&self, pieces: Vec<(Span, Span)>) -> Option<Vec<Range>> {
        // Between two of these, every column is in the same pieces.
        let cuts = sorted(pieces.iter().flat_map(|(cols, _)| [cols.0, cols.1 + 1]));
        let cut = |n: u32| cuts.partition_point(|&c| c < n);
        let mut rows: Vec<(usize, Span)> = Vec::with_capacity(pieces.len());
        for (cols, span) in pieces {
            let bands = cut(cols.0)..cut(cols.1 + 1);
            self.spend(bands.len())?;
            rows.extend(bands.map(|band| (band, span)));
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
        Some(cells)
    }

    /// Whether each of these ranges is wholly on rows, or on columns, that are
    /// listed on this side: what is there came or went with them. A blank row
    /// of an inserted block is not listed, so nothing says what came with it.
    pub fn accounted_for(&self, side: usize, ranges: &[Range]) -> bool {
        let listed =
            |lines: &Lines, span: Span| within(&lines.sides[side].listed, span).len() == (span.1 - span.0 + 1) as usize;
        let mut each = ranges.iter();
        !ranges.is_empty()
            && each
                .all(|r| listed(&self.rows, (r.first_row, r.last_row)) || listed(&self.cols, (r.first_col, r.last_col)))
    }

    /// Whether one cell is left of a base range because its other rows or
    /// columns were deleted. Excel keeps no merge on one cell. (It makes none
    /// of a cell and a new one beside it: whoever inserted that merged them.)
    pub fn is_left_one_cell(&self, r: Range) -> bool {
        let one = |lines: &Lines, span: Span| {
            let deleted = !within(&lines.sides[BASE].listed, span).is_empty();
            lines.count(BASE, span) == 1 && (span.0 == span.1 || deleted)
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
            let here = (line, line);
            let apart = lines.apart(BASE, here).next().map(|(_, number)| number);
            Some(lines.line(OTHER, apart.or_else(|| Some(lines.ordered(BASE, here)?.0))?))
        };
        line(&self.rows, row).zip(line(&self.cols, col))
    }

    /// Cells by number, as ranges of the other sheet: with the rows inserted
    /// among them, and without those that moved there from elsewhere or were
    /// among them all along.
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

    /// The numbers of the lines `span` of one side, with these kinds of listed
    /// line.
    fn numbers(&self, lines: &Lines, side: usize, span: Span, kinds: Kinds) -> Option<Vec<Span>> {
        let moved = lines.moved(side, span);
        let typed = lines.typed(side, span).into_iter().zip(kinds).filter_map(|(typed, look)| typed.filter(|_| look));
        let mut numbers: Vec<Span> = lines.ordered(side, span).into_iter().chain(typed).collect();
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
                let mut others: Vec<u32> = Vec::new();
                for (line, number) in lines.apart(OTHER, (from, to)) {
                    self.spend(1)?;
                    others.extend((!covered(number)).then_some(line));
                }
                others.sort_unstable();
                for line in others {
                    out.extend((from < line).then(|| (from, line - 1)));
                    from = line + 1;
                }
                out.push((from, to));
            }
            let apart = first.max(first_moved)..last + 1;
            self.spend(apart.len())?;
            out.extend(apart.map(|number| lines.line(OTHER, number)).map(|line| (line, line)));
        }
        Some(joined(out))
    }

    /// Allows some more work where there is none left, to say where a few
    /// ranges are and to compare what comes next.
    pub fn renew(&self) {
        self.work.set(self.work.get().max(MORE_WORK));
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
    /// The listed lines that are where they were, of each kind, where they are
    /// on both sides, in order.
    typed: [Vec<[u32; 2]>; 3],
}

struct Side {
    /// The lines paired in order.
    paired: Vec<u32>,
    /// Those a change lists: inserted or deleted.
    listed: Vec<u32>,
    /// Those that moved, with their numbers.
    moved: Vec<(u32, u32)>,
    /// A sum over the first of them, for each number of them, by which two sets
    /// of them are told apart.
    sums: Vec<u64>,
    /// Those that have no number in their gap: the listed, the moved, and the
    /// blank ones that were typed into.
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
            Side { paired, listed: listed.to_vec(), moved, sums: Vec::new(), skipped: Vec::new(), max }
        };
        let mut sides = [
            side(axis.pairs.iter().map(|p| p.0).collect(), &axis.lone_base, BASE),
            side(axis.pairs.iter().map(|p| p.1).collect(), &axis.lone_other, OTHER),
        ];
        let typed = typed_lines(&sides, ends);
        for (n, side) in sides.iter_mut().enumerate() {
            let apart = side.moved.iter().map(|m| m.0).chain(typed.iter().flatten().map(|line| line[n]));
            side.skipped = sorted(side.listed.iter().copied().chain(apart));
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
        let mut lines = Self { sides, starts, moves, typed };
        let first = lines.first_moved();
        for side in &mut lines.sides {
            side.moved.iter_mut().for_each(|m| m.1 += first);
            let hashes = side.moved.iter().map(|m| fnv(&[&m.1.to_le_bytes()]));
            side.sums = std::iter::once(0)
                .chain(hashes.scan(0, |sum: &mut u64, hash| {
                    *sum = sum.wrapping_add(hash);
                    Some(*sum)
                }))
                .collect();
        }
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
    fn moved(&self, side: usize, span: Span) -> &[(u32, u32)] {
        &self.sides[side].moved[self.moved_among(side, span)]
    }

    fn moved_among(&self, side: usize, (first, last): Span) -> std::ops::Range<usize> {
        let moved = &self.sides[side].moved;
        moved.partition_point(|m| m.0 < first)..moved.partition_point(|m| m.0 <= last)
    }

    /// The numbers of the listed ones of the lines `span` that are where they
    /// were, by their kind.
    fn typed(&self, side: usize, (first, last): Span) -> [Option<Span>; 3] {
        let mut start = self.first_moved() + self.moves.len() as u32;
        [BASE, OTHER, ON_BOTH].map(|kind| {
            let typed = &self.typed[kind];
            let at = |line: u32| start + typed.partition_point(|lines| lines[side] < line) as u32;
            let (from, until) = (at(first), at(last + 1));
            start += typed.len() as u32;
            (from < until).then(|| (from, until - 1))
        })
    }

    /// Those of the lines `span` whose numbers are not in their order, with
    /// their numbers.
    fn apart(&self, side: usize, span: Span) -> impl Iterator<Item = (u32, u32)> {
        let typed = self.typed(side, span).into_iter().flatten().flat_map(|(first, last)| first..=last);
        self.moved(side, span).iter().copied().chain(typed.map(move |number| (self.line(side, number), number)))
    }

    /// The lines `span` in a few numbers, the same on both sides for the same
    /// lines: those that moved in one of their own, however many they are.
    fn outline(&self, side: usize, span: Span) -> Vec<Span> {
        let moved = self.moved_among(side, span);
        let sums = &self.sides[side].sums;
        let sum = sums[moved.end].wrapping_sub(sums[moved.start]);
        // Above every number a line has.
        let of_moved = (!moved.is_empty()).then_some((1 << 31) | (sum ^ (sum >> 32)) as u32);
        let typed = self.typed(side, span).into_iter().flatten();
        self.ordered(side, span).into_iter().chain(typed).chain(of_moved.map(|n| (n, n))).collect()
    }

    /// How many of the lines `span` both sides have.
    fn count(&self, side: usize, span: Span) -> u32 {
        let numbers = self.ordered(side, span).into_iter().chain(self.typed(side, span).into_iter().flatten());
        numbers.map(|(first, last)| last - first + 1).sum::<u32>() + self.moved(side, span).len() as u32
    }

    /// The line with this number.
    fn line(&self, side: usize, number: u32) -> u32 {
        if let Some(k) = number.checked_sub(self.first_moved()) {
            let apart = self.typed.iter().fold((k as usize, &self.moves), |(k, lines), typed| {
                if k < lines.len() { (k, lines) } else { (k - lines.len(), typed) }
            });
            return apart.1[apart.0][side];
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
        let apart = spans.iter().flat_map(|&span| self.apart(BASE, span).take(8).map(|m| m.1)).take(8);
        ordered.chain(apart).map(|number| (self.line(BASE, number), self.line(OTHER, number))).collect()
    }
}

/// The listed lines that are where they were, by the side they are listed on.
///
/// A line in the place of a deleted one was typed over it. Where one side has a
/// blank line instead, either someone typed into that or a line was inserted
/// beside it, and which it was is said of a whole gap. Where it is as long as
/// it was, before a pair, and has not as many blank lines, someone typed. After
/// the last pair, and where it is not as long, that reading is taken under
/// which more of the objects' ends in the gap agree; with as many, someone
/// typed where it is as long and has not as many blank lines.
fn typed_lines(sides: &[Side; 2], ends: &[Vec<u32>; 2]) -> [Vec<[u32; 2]>; 3] {
    let mut typed: [Vec<[u32; 2]>; 3] = Default::default();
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
        let [base, other] = [BASE, OTHER].map(|n| {
            let there = &listed[1 - n];
            listed[n].iter().copied().partition::<Vec<_>, _>(|place| there.binary_search(place).is_ok())
        });
        let (over, only) = (base.0, [base.1, other.1]);
        let size = [BASE, OTHER].map(|n| place(n, around[n].1));
        let least = size[BASE].min(size[OTHER]);
        let before = |places: &[u32], place: u32| places.partition_point(|&p| p < place) as u32;
        let blank = |n: usize, place: u32| place - before(&listed[n], place);
        let blanks = [BASE, OTHER].map(|n| blank(n, size[n]));
        let ends = [BASE, OTHER].map(|n| {
            let here = within(&ends[n], (around[n].0 + 1, around[n].1));
            ends[n][here].iter().map(|&line| place(n, line)).collect::<Vec<_>>()
        });
        let agree = |number: &dyn Fn(usize, u32) -> u32| {
            let [base, other] = [BASE, OTHER].map(|n| ends[n].iter().map(move |&place| number(n, place)));
            alike(base, other)
        };
        let inserted = agree(&|n, place| blank(n, place).min(blanks[BASE].min(blanks[OTHER])) + before(&over, place));
        let typed_into = agree(&|_, place| place.min(least));
        let as_long = size[BASE] == size[OTHER] && blanks[BASE] != blanks[OTHER];
        let before_a_pair = gap < sides[BASE].paired.len();
        let into = typed_into > inserted || as_long && (before_a_pair || typed_into == inserted);
        let line = |n: usize, place: u32| AxisMap::nth_free(&moved[n], around[n].0, place);
        let mut add = |kind: usize, places: &[u32]| {
            let there = places.iter().filter(|&&place| place < least);
            typed[kind].extend(there.filter_map(|&place| Some([line(BASE, place)?, line(OTHER, place)?])));
        };
        add(ON_BOTH, &over);
        for kind in [BASE, OTHER].into_iter().filter(|_| into) {
            add(kind, &only[kind]);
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
    use crate::cellref::{MAX_COL, Range};
    use crate::diff::Axis;

    impl Common {
        /// For two sheets that are the same, with this much work left.
        pub fn with_work(work: usize) -> Self {
            let common = common(&axis(&[], &[], [&[], &[]]), [&[], &[]]);
            common.work.set(work);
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
    }

    #[test]
    fn a_line_that_was_typed_into_is_the_blank_one_in_its_place() {
        let on_both = |rows: &Axis, base: &str, other: &str| {
            let common = common(rows, [&[base], &[other]]);
            let covers = [(BASE, base), (OTHER, other)].map(|(side, r)| common.covers(side, &ranges(r)).unwrap());
            matches!(covers[0], Covers::Cells(_)) && covers[0] == covers[1]
        };
        // The one blank row between two, which is none then.
        let filled = axis(&[(1, 1), (2, 2), (4, 4)], &[], [&[], &[3]]);
        assert!(on_both(&filled, "A3:C3", "A3:C3"));
        let cleared = axis(&[(1, 1), (2, 2), (4, 4)], &[], [&[3], &[]]);
        assert!(on_both(&cleared, "A3:C3", "A3:C3"));
        // A row that moved in before it is not counted.
        let moved_in = axis(&[(1, 1), (2, 2), (4, 5)], &[(9, 3)], [&[], &[4]]);
        assert!(on_both(&moved_in, "A3:C3", "A4:C4"));
        // Whatever ends where, there are as many rows as there were.
        assert!(on_both(&filled, "A2:C4 A3", "A2:C4 A3") && !on_both(&filled, "A2:C3", "A2:C2"));
        // One that is on neither side, and one inserted beside it.
        assert!(!on_both(&filled, "A3:C3", "A9:C9"));
        assert!(!on_both(&axis(&[(1, 1), (2, 2), (3, 4)], &[], [&[], &[3]]), "A2:C2", "A3:C3"));
        // One of the gaps is longer, and both rules go on to its end.
        let longer = axis(&[(1, 1), (2, 2), (6, 7)], &[], [&[3], &[3, 4]]);
        let common = common(&longer, [&["B3:B5", "C5"], &["B3:B6", "C5"]]);
        let covers = |side, r| common.covers(side, &ranges(r)).unwrap();
        assert_eq!(covers(BASE, "C5"), covers(OTHER, "C5"));
        assert_ne!(covers(BASE, "C5"), covers(OTHER, "C6"));
    }

    #[test]
    fn a_line_in_the_place_of_a_deleted_one_was_typed_over_it() {
        // Row 3 was, and row 4 was deleted.
        let common = common(&axis(&[(1, 1), (2, 2), (5, 4)], &[], [&[3, 4], &[3]]), [&[], &[]]);
        let covers = |side, r| common.covers(side, &ranges(r)).unwrap();
        assert_eq!(covers(BASE, "B3"), covers(OTHER, "B3"));
        assert_eq!(covers(BASE, "B4"), Covers::Listed);
        assert_eq!(covers(BASE, "B2:B5"), covers(OTHER, "B2:B4"));
        assert_eq!((common.cell(3, 2), common.cell(4, 2)), (Some((3, 2)), None));
        assert_eq!(common.few(&ranges("B3:B4"))[0], [(3, 3)]);
    }

    #[test]
    fn a_rule_that_only_went_on_to_a_listed_line_covers_the_same() {
        // Row 3 was blank, row 5 was typed over, and row 7 was cleared.
        let rows = axis(&[(1, 1), (2, 2), (4, 4), (6, 6), (8, 8)], &[], [&[5, 7], &[3, 5]]);
        let common = common(&rows, [&["D3", "D7"], &["D3", "D7"]]);
        for (base, other, agree) in [
            ("B2", "B2:B3", true),
            // It covered row 3, which was there, and does no longer.
            ("B2:B3", "B2", false),
            ("B4", "B4:B5", true),
            ("B4:B5", "B4", true),
            ("B6:B7", "B6", true),
            ("B6", "B6:B7", false),
            ("B4:B5", "B5:B6", false),
            ("B2", "B2 B4", false),
            ("B2:B8", "B2:B8", true),
            ("B2:B8", "B2:C8", false),
        ] {
            assert_eq!(common.agree([&ranges(base), &ranges(other)]), Some(agree), "{base} {other}");
        }
        let unlisted = |side, r| common.unlisted(side, &ranges(r)).unwrap();
        assert_eq!(unlisted(BASE, "B2:B3"), unlisted(OTHER, "B2"));
        assert_eq!(unlisted(BASE, "B3 B5"), []);
        // Where no line is listed that is where it was, they agree on all.
        let without = self::common(&axis(&[(1, 1), (2, 2), (3, 4)], &[], [&[], &[3]]), [&[], &[]]);
        assert!(!without.has_typed() && common.has_typed());
        assert_eq!(without.agree([&ranges("B1:B2"), &ranges("B1:B3")]), Some(true));
        assert_eq!(without.agree([&ranges("B1:B2"), &ranges("B1")]), Some(false));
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
        // Ranges that could not be read say nothing of any line.
        assert_eq!(covers(""), Covers::Cells(Vec::new()));
        assert!(!common.accounted_for(BASE, &[]));
        // One of its columns was deleted too, which leaves the others.
        let cols = axis(&[(1, 1), (3, 2)], &[], [&[2], &[]]);
        let narrower = Common::new(&rows, &cols, [&[], &[]]);
        assert_eq!(narrower.covers(BASE, &ranges("A5:C5")), Some(Covers::Nothing));
        // Of these one cell is left, because of the deleted row or not.
        let left = |r: &str| common.is_left_one_cell(ranges(r)[0]);
        assert_eq!(["A2:A3", "A4:A5", "A2:B3", "A1:A3"].map(left), [true, false, false, false]);
        // A row that was typed over is left.
        let typed_over = self::common(&axis(&[(1, 1), (2, 2), (4, 4)], &[], [&[3], &[3]]), [&[], &[]]);
        assert!(!typed_over.is_left_one_cell(ranges("A2:A3")[0]));
        // A new row, and a blank one with it, which nothing lists.
        let two_more = self::common(&axis(&[(1, 1), (2, 2), (3, 5)], &[], [&[], &[3]]), [&[], &[]]);
        let covers = ["B3", "B4", "B3:B4"].map(|r| two_more.covers(OTHER, &ranges(r)).unwrap());
        assert_eq!(covers, [Covers::Listed, Covers::Nothing, Covers::Nothing]);
    }

    /// Each side's lines by number, worked out one by one, against what comes
    /// of the ends of ranges.
    #[test]
    fn ranges_cover_what_their_cells_do() {
        // Two rows moved down past a third, one was deleted, one inserted, one
        // typed over, and there are blank ones in between.
        let rows = axis(&[(1, 1), (6, 4), (9, 9), (12, 13)], &[(2, 6), (3, 7)], [&[8, 11], &[5, 11]]);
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
        for (b, o) in rows.pairs.iter().chain(&rows.moves).chain(&[(11, 11)]) {
            assert_eq!(numbers[BASE][b], numbers[OTHER][o]);
        }
        assert!(!numbers[BASE].contains_key(&8) && !numbers[OTHER].contains_key(&5));
        assert_eq!(common.cell(2, 3), Some((6, 3)));
        assert_eq!(common.cell(8, 3), None);
        assert_eq!(common.cell(11, 3), Some((11, 3)));
        // What each side's ranges cover, told exactly and in outline.
        let mut told: [Vec<(Covers, Covers)>; 2] = Default::default();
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
                    let range = [range];
                    told[side].push((common.covers(side, &range).unwrap(), common.outline(side, &range)));
                }
            }
        }
        for (base, in_base) in &told[BASE] {
            for (other, in_other) in &told[OTHER] {
                assert_eq!(base == other, in_base == in_other, "{base:?} {other:?}");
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
        common.renew();
        assert!(common.covers(BASE, &ranges("A1:A5")).is_some());
        // It is enough for many rules in thousands of pieces each, and not for
        // thousands of ranges each within the next one's columns.
        let common = Common::with_work(super::MAX_WORK);
        let pieces: Vec<Range> = (1..=5_000).map(|n| Range::cell(n * 2, 2)).collect();
        assert!((0..50).all(|_| common.covers(BASE, &pieces).is_some()));
        let nested = |n| Range { first_row: n, first_col: n, last_row: n, last_col: MAX_COL - n };
        assert_eq!(common.covers(BASE, &(1..=2_000).map(nested).collect::<Vec<_>>()), None);
        // A whole table that was sorted is as little work as one that wasn't.
        let moves: Vec<(u32, u32)> = (2..=99).map(|n| (n, 101 - n)).collect();
        let sorted = Common::new(&axis(&[(1, 1)], &moves, [&[], &[]]), &axis(&[(1, 1)], &[], [&[], &[]]), [&[], &[]]);
        sorted.work.set(20);
        assert_eq!(sorted.covers(BASE, &ranges("A1:A99")), sorted.covers(OTHER, &ranges("A1:A99")));
        assert!(sorted.covers(BASE, &ranges("A1:A99")).is_some());
    }
}
