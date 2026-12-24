//! Comparison of the rules of a sheet: data validations, conditional formats,
//! and links. A rule is what it says of which cells. Both are compared in a
//! form that does not depend on how they are written: the cells by number
//! ([`Common`]), and the formulas as they would read in one cell.

use std::cell::{LazyCell, OnceCell};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use dif_core::align::{fnv, longest_increasing};

use crate::carry::Carry;
use crate::cellref::Range;
use crate::common::{BASE, Common, Covers, OTHER};
use crate::diff::{Change, Kind, Location, Place, Property, Status};
use crate::diff_objects::{change, one_sided};
use crate::formula::{self, Reference, Target, Token};
use crate::limits::{MAX_SHOWN, apart, cut};
use crate::model::{RangeRule, Text};

/// The most pairs of ranges looked at to find the conditional formats that
/// share a cell.
const MAX_PAIRS: usize = 1 << 25;

/// What a rule says: the numbers of its texts, and its formulas, read for one
/// cell and hashed.
type Says = ([usize; 3], u64);

/// Rules of one side that say the same, as one rule on all their cells.
struct Group<'a> {
    /// In their order, each with its place in it.
    rules: Vec<(usize, &'a RangeRule)>,
    says: Says,
}

impl<'a> Group<'a> {
    fn first(&self) -> &'a RangeRule {
        self.rules[0].1
    }

    /// The ranges as written, in order.
    fn ranges(&self) -> Vec<Range> {
        let mut ranges: Vec<Range> = self.rules.iter().flat_map(|(_, rule)| rule.ranges.iter().copied()).collect();
        ranges.sort_unstable();
        ranges
    }
}

/// The groups of one side and what they cover, in the order of their rules.
type Side<'a> = Vec<(Group<'a>, Covered)>;

/// The cells that rules cover.
#[derive(Clone)]
struct Covered {
    /// The same for the same cells.
    number: usize,
    /// The same for the same cells but for those on a line that is listed
    /// though it is where it was, unless there are none.
    unlisted: Option<usize>,
    /// The cells both sheets have, by number, unless there are none or it is
    /// too much work to tell.
    cells: Option<Rc<[Range]>>,
}

/// It would take too much work to tell what a group covers.
struct TooMuch;

/// Finds what groups cover.
struct Cells<'a> {
    common: &'a Common,
    /// Whether what covers the same cells is the same however it is written.
    /// To tell that may be too much work.
    exact: bool,
    /// Blank rows the other sheet lacks are the same cells as no others.
    numbers: HashMap<(Option<usize>, Rc<[Range]>), usize>,
    /// What is known by the lists of ranges, which many rules may share.
    known: [HashMap<Vec<*const Range>, Option<Covered>>; 2],
}

impl<'c> Cells<'c> {
    fn new(common: &'c Common, exact: bool) -> Self {
        Self { common, exact, numbers: HashMap::new(), known: Default::default() }
    }

    fn number(&mut self, place: (Option<usize>, Rc<[Range]>)) -> usize {
        let next = self.numbers.len();
        *self.numbers.entry(place).or_insert(next)
    }

    /// `None` for a group on rows or columns that only its side has, where they
    /// are listed.
    fn of(&mut self, side: usize, group: &Group<'_>) -> Result<Option<Covered>, TooMuch> {
        let mut lists: Vec<*const Range> = group.rules.iter().map(|(_, rule)| rule.ranges.as_ptr()).collect();
        lists.dedup();
        if let Some(covered) = self.known[side].get(&lists) {
            return Ok(covered.clone());
        }
        let ranges = group.ranges();
        let common = self.common;
        let covers =
            if self.exact { common.covers(side, &ranges).ok_or(TooMuch)? } else { common.outline(side, &ranges) };
        let unlisted =
            if self.exact && common.has_typed() { common.unlisted(side, &ranges).ok_or(TooMuch)? } else { Vec::new() };
        let unlisted = (!unlisted.is_empty()).then(|| self.number((None, unlisted.into())));
        let covered = match covers {
            Covers::Cells(cells) => {
                let cells: Rc<[Range]> = cells.into();
                let number = self.number((None, Rc::clone(&cells)));
                Some(Covered { number, unlisted, cells: Some(cells).filter(|_| self.exact) })
            }
            Covers::Nothing => {
                Some(Covered { number: self.number((Some(side), ranges.into())), unlisted, cells: None })
            }
            Covers::Listed => None,
        };
        self.known[side].insert(lists, covered.clone());
        Ok(covered)
    }

    /// Each side's groups but for those [`Self::of`] has none for.
    fn sides<'a>(&mut self, groups: [Vec<Group<'a>>; 2]) -> Result<[Side<'a>; 2], [Vec<Group<'a>>; 2]> {
        let mut of = |side: usize| groups[side].iter().map(|group| self.of(side, group)).collect::<Result<Vec<_>, _>>();
        let (Ok(base), Ok(other)) = (of(BASE), of(OTHER)) else { return Err(groups) };
        let [in_base, in_other] = groups;
        let with = |groups: Vec<Group<'a>>, covers: Vec<Option<Covered>>| {
            groups.into_iter().zip(covers).filter_map(|(group, covered)| Some((group, covered?))).collect()
        };
        Ok([with(in_base, base), with(in_other, other)])
    }

    /// Takes the rules out of a group that are the same on both sides, each by
    /// itself, where the group is not. What was changed of one of its rules is
    /// then said of that one. `None` when no rule is, or that is too much work
    /// to tell.
    fn divided<'a>(&mut self, sides: &[Side<'a>; 2]) -> Option<[Side<'a>; 2]> {
        let keys = |side: &Side<'_>| side.iter().map(|(group, on)| (on.number, group.says)).collect::<HashSet<_>>();
        let there = [keys(&sides[OTHER]), keys(&sides[BASE])];
        let changed = [BASE, OTHER].map(|side| {
            let changed = sides[side].iter().filter(|(group, on)| !there[side].contains(&(on.number, group.says)));
            changed.map(|(group, _)| group).collect::<Vec<_>>()
        });
        if changed.iter().flatten().all(|group| group.rules.len() == 1) {
            return None;
        }
        let mut alone: [HashMap<(usize, Says), Vec<usize>>; 2] = Default::default();
        for side in [BASE, OTHER] {
            for group in &changed[side] {
                for &rule in &group.rules {
                    let covered = self.of(side, &Group { rules: vec![rule], says: group.says }).ok()?;
                    if let Some(on) = covered {
                        alone[side].entry((on.number, group.says)).or_default().push(rule.0);
                    }
                }
            }
        }
        let mut same: [HashSet<usize>; 2] = Default::default();
        for (key, in_base) in &alone[BASE] {
            for (&b, &o) in in_base.iter().zip(alone[OTHER].get(key).into_iter().flatten()) {
                same[BASE].insert(b);
                same[OTHER].insert(o);
            }
        }
        let mut divided: [Side<'a>; 2] = Default::default();
        for side in [BASE, OTHER] {
            for (group, on) in &sides[side] {
                let (out, rest): (Vec<_>, Vec<_>) =
                    group.rules.iter().partition(|(place, _)| same[side].contains(place));
                let says = group.says;
                if out.is_empty() {
                    divided[side].push((Group { rules: rest, says }, on.clone()));
                    continue;
                }
                let rest = Some(rest).filter(|rest| !rest.is_empty());
                for rules in out.into_iter().map(|rule| vec![rule]).chain(rest) {
                    let group = Group { rules, says };
                    divided[side].extend(self.of(side, &group).ok()?.map(|on| (group, on)));
                }
            }
            divided[side].sort_by_key(|(group, _)| group.rules[0].0);
        }
        (!same[BASE].is_empty()).then_some(divided)
    }
}

/// The rules in runs that share one list of ranges: those of one
/// `<conditionalFormatting>`.
pub fn sharing_ranges(rules: &[RangeRule]) -> impl Iterator<Item = &[RangeRule]> {
    rules.chunk_by(|a, b| Arc::ptr_eq(&a.ranges, &b.ranges))
}

/// The cell a rule's relative references are written for. For one range that
/// is its top left cell. For several it is taken to be that of the box around
/// them, which is unverified against Excel. A rule whose ranges could not be
/// read has none.
fn written_for(ranges: &[Range]) -> (u32, u32) {
    let first = ranges.iter().map(|r| (r.first_row, r.first_col));
    first.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).unwrap_or((1, 1))
}

/// A formula written for one cell as it reads for another.
fn read_at(tokens: &[Token], from: (u32, u32), to: (u32, u32)) -> Vec<Token> {
    formula::shift_round(tokens, i64::from(to.0) - i64::from(from.0), i64::from(to.1) - i64::from(from.1))
}

/// The cell that formulas are read for to compare them.
const HERE: (u32, u32) = (1, 1);

/// A reference that was lost, however it is written: `#REF!A1` where its
/// sheet was deleted, `Sheet1!#REF!` where its cells were.
const LOST: Reference = Reference { sheet: None, target: Target::Gone };

fn lost_alike(token: Token) -> Token {
    match token {
        Token::Ref(r) if r.is_lost() => Token::Ref(LOST),
        token => token,
    }
}

/// What a base formula should be in the other workbook, given as compared, as
/// written for the cell `at`. A lost reference is written as the base has it,
/// if that had lost it, or else as the other workbook does.
fn expected(should: &[Token], at: (u32, u32), [was, now]: [&str; 2]) -> Vec<Token> {
    let [was, now] = [was, now].map(formula::tokenize);
    let lost = |token: &&Token| matches!(token, Token::Ref(r) if r.is_lost());
    let written = |(i, token): (usize, Token)| {
        let there = [&was, &now].map(|tokens| tokens.get(i).filter(lost));
        Some(&token).filter(lost).and(there[BASE].or(there[OTHER])).cloned().unwrap_or(token)
    };
    read_at(should, HERE, at).into_iter().enumerate().map(written).collect()
}

/// A reference written for one cell as it reads for another.
fn moved(token: &Token, from: (u32, u32), to: (u32, u32)) -> Token {
    read_at(std::slice::from_ref(token), from, to).remove(0)
}

fn here(token: &Token, at: (u32, u32)) -> Token {
    moved(token, at, HERE)
}

/// A formula of the other workbook as compared.
fn read_other(formula: &str, at: (u32, u32)) -> Vec<Token> {
    read_at(&formula::tokenize(formula), at, HERE).into_iter().map(lost_alike).collect()
}

/// Reads the formulas of base rules as the other workbook should have them.
struct Reader<'a> {
    carry: Carry<'a>,
    /// The cell they are written for.
    at: (u32, u32),
    /// A few rows and columns the rules cover in both workbooks.
    rows: Vec<(u32, u32)>,
    cols: Vec<(u32, u32)>,
}

impl Reader<'_> {
    /// A formula as compared. `known` says whether a rule of the other
    /// workbook has a reference, by its form.
    fn read(&self, formula: &str, known: &impl Fn(&str) -> bool) -> Vec<Token> {
        let tokens = formula::tokenize(formula);
        let read = self.carry.naming.read(&tokens).into_owned();
        let reference = |token| match token {
            Token::Ref(r) => lost_alike(self.reference(r, known)),
            token => token,
        };
        read.into_iter().map(reference).collect()
    }

    /// A rule asks the same of each of its cells, but the cells around them
    /// are not the same for all: where a row was deleted, the rule on the next
    /// one reads another row than before, and only there. So a reference is
    /// read at the first cell that is left whose reference is too, or at a
    /// later one where the other workbook has it unchanged.
    fn reference(&self, r: Reference, known: &impl Fn(&str) -> bool) -> Token {
        let lost = known(&form(&Token::Ref(LOST))) && r.sheet.as_deref().is_some_and(|s| self.carry.naming.removed(s));
        let [by_row, by_col] = r.relative();
        let token = Token::Ref(r);
        let as_written = here(&token, self.at);
        let unchanged = Some(form(&as_written)).filter(|form| known(form));
        // An absolute reference is the same in every cell.
        let count = |all: bool| if all { usize::MAX } else { 1 };
        let (rows, cols) = (self.rows.iter().take(count(by_row)), self.cols.iter().take(count(by_col)));
        let cells = rows.flat_map(|&row| cols.clone().map(move |&col| (row, col)));
        let mut deleted = false;
        let mut likeliest = None;
        for ((row, to_row), (col, to_col)) in cells {
            let Token::Ref(filled) = moved(&token, self.at, (row, col)) else { continue };
            if filled.goes_round(row, col) {
                continue;
            }
            let read = |r: &Reference| here(&Token::Ref(r.clone()), (to_row, to_col));
            let carried = self.carry.choose(&filled, |r| known(&form(&read(r))));
            if carried.is_lost() {
                deleted = true;
                continue;
            }
            let carried = read(&carried);
            let form = form(&carried);
            if likeliest.is_none() && known(&form) || unchanged.as_ref() == Some(&form) {
                return carried;
            }
            likeliest.get_or_insert(carried);
            // No later cell can say more.
            if unchanged.is_none() {
                break;
            }
        }
        match likeliest {
            None if deleted => Token::Ref(LOST),
            _ if lost => Token::Ref(LOST),
            likeliest => likeliest.unwrap_or(as_written),
        }
    }
}

/// Whether a formula of the base says the same in the other workbook, and what
/// it should be there. Each is written for the first of the cells it is filled
/// into.
pub fn filled(
    [base, other]: [&str; 2],
    [on, on_now]: [Range; 2],
    carry: Carry<'_>,
    common: &Common,
) -> (bool, Vec<Token>) {
    let now = read_other(other, written_for(&[on_now]));
    let references: HashSet<String> = now.iter().filter(|t| matches!(t, Token::Ref(_))).map(form).collect();
    let [rows, cols] = common.few(&[on]);
    let reader = Reader { carry, at: written_for(&[on]), rows, cols };
    let should = reader.read(base, &|form| references.contains(form));
    let same = formula::same(&should, &now) && !formula::loses(&formula::tokenize(base), &now);
    (same, expected(&should, written_for(&[on_now]), [base, other]))
}

/// How a reference reads wherever it is, given as for the cell [`HERE`].
fn form(token: &Token) -> String {
    formula::relative_form(std::slice::from_ref(token), HERE.0, HERE.1)
}

/// The texts of both sides' rules, by number: one that many rules share is
/// looked at once.
#[derive(Default)]
struct Texts<'a> {
    numbers: HashMap<&'a str, usize>,
    /// Those of texts already met, by where they are stored.
    stored: HashMap<*const str, usize>,
}

impl<'a> Texts<'a> {
    fn number(&mut self, text: &'a Arc<str>) -> usize {
        let next = self.numbers.len();
        *self.stored.entry(Arc::as_ptr(text)).or_insert_with(|| *self.numbers.entry(text).or_insert(next))
    }

    fn says(&mut self, rule: &'a RangeRule, formulas: impl Iterator<Item = Vec<Token>>) -> Says {
        let forms = formulas.map(|f| formula::relative_form(&f, HERE.0, HERE.1));
        let form = fnv(&[with_formulas(String::new(), forms).as_bytes()]);
        ([0, 1, 2].map(|i| self.number(&rule.rule.0[i])), form)
    }
}

/// Calls `found` with each two items that share a cell, the earlier one first,
/// perhaps more than once. `false` when there are too many to look at.
pub fn overlapping(mut ranges: Vec<(usize, Range)>, mut found: impl FnMut(usize, usize)) -> bool {
    ranges.sort_unstable_by_key(|&(item, r)| (r.first_row, item));
    let mut left = MAX_PAIRS;
    // The ranges that go on to the row looked at.
    let mut open: Vec<(usize, Range)> = Vec::new();
    for (item, r) in ranges {
        let Some(less) = left.checked_sub(open.len()) else { return false };
        left = less;
        open.retain(|&(before, o)| {
            let goes_on = o.last_row >= r.first_row;
            if goes_on && before != item && o.first_col <= r.last_col && r.first_col <= o.last_col {
                found(before.min(item), before.max(item));
            }
            goes_on
        });
        open.push((item, r));
    }
    true
}

/// The rules of one side, given with what they say, in groups that say the
/// same.
///
/// Which of two conditional formats on a cell wins is their order. So one goes
/// to an earlier one only past those it shares no cell with.
fn grouped<'a>(kind: Kind, mut rules: Vec<(&'a RangeRule, Says)>) -> Vec<Group<'a>> {
    rules.sort_by_key(|(rule, _)| rule.priority.unwrap_or(i32::MAX));
    let mut distinct = HashSet::new();
    let repeated = rules.iter().any(|(rule, says)| rule.joins && !distinct.insert(says));
    // Where each rule may go to at the earliest.
    let mut earliest = vec![0; rules.len()];
    if repeated && kind == Kind::ConditionalFormat {
        let ranges = rules.iter().enumerate().flat_map(|(i, (rule, _))| rule.ranges.iter().map(move |&r| (i, r)));
        let looked_at_all = overlapping(ranges.collect(), |i, j| {
            if rules[i].1 != rules[j].1 {
                earliest[j] = earliest[j].max(i + 1);
            }
        });
        if !looked_at_all {
            earliest = (0..rules.len()).collect();
        }
    }
    let mut groups: Vec<Group<'a>> = Vec::new();
    // The groups that say the same, each with the place of its first rule.
    let mut known: HashMap<Says, Vec<(usize, usize)>> = HashMap::new();
    for (i, (rule, says)) in rules.into_iter().enumerate() {
        if rule.joins {
            let known = known.entry(says).or_default();
            if let Some(&(_, group)) = known.get(known.partition_point(|&(first, _)| first < earliest[i])) {
                groups[group].rules.push((i, rule));
                continue;
            }
            known.push((i, groups.len()));
        }
        groups.push(Group { rules: vec![(i, rule)], says });
    }
    groups
}

/// Which of the matched rules, given by their places on both sides, are after
/// another one than they were that they share a cell with. Of two that passed
/// each other it is the one with fewer rules in their old order, and the same
/// one whichever workbook is the base. Two that say the same are the same in
/// either order.
fn reordered(pairs: &[(usize, usize)], [left, right]: [&Side<'_>; 2], exact: bool) -> Vec<usize> {
    let mut by_base: Vec<usize> = (0..pairs.len()).collect();
    by_base.sort_unstable_by_key(|&k| pairs[k].0);
    if by_base.is_sorted_by_key(|&k| pairs[k].1) {
        return Vec::new();
    }
    let mut by_other = by_base.clone();
    by_other.sort_unstable_by_key(|&k| pairs[k].1);
    let name = |(group, _): &(Group<'_>, Covered)| {
        let texts = group.first().rule.0.iter().map(|text| text.as_bytes());
        fnv(&texts.chain(group.first().formulas.iter().map(String::as_bytes)).collect::<Vec<_>>())
    };
    let names = |order: &[usize]| {
        order.iter().map(|&k| name(&left[pairs[k].0]).wrapping_add(name(&right[pairs[k].1]))).collect::<Vec<_>>()
    };
    let kept: HashSet<usize> = if names(&by_base) <= names(&by_other) {
        longest_increasing(&by_base.iter().map(|&k| pairs[k].1).collect::<Vec<_>>())
            .into_iter()
            .map(|i| by_base[i])
            .collect()
    } else {
        longest_increasing(&by_other.iter().map(|&k| pairs[k].0).collect::<Vec<_>>())
            .into_iter()
            .map(|i| by_other[i])
            .collect()
    };
    let mut passed = vec![false; pairs.len()];
    let cells = |(i, j): (usize, usize)| {
        let (on, on_now) = (&left[i].1, &right[j].1);
        let again = on_now.cells.iter().filter(|_| on.number != on_now.number);
        on.cells.iter().chain(again).flat_map(|cells| cells.iter().copied())
    };
    let ranges = pairs.iter().enumerate().flat_map(|(k, &pair)| cells(pair).map(move |r| (k, r)));
    let says = |k: usize| (left[pairs[k].0].0.says, right[pairs[k].1].0.says);
    let looked_at_all = exact
        && overlapping(ranges.collect(), |a, b| {
            if (pairs[a].0 < pairs[b].0) != (pairs[a].1 < pairs[b].1) && says(a) != says(b) {
                passed[a] = true;
                passed[b] = true;
            }
        });
    by_base.into_iter().filter(|k| !kept.contains(k) && (passed[*k] || !looked_at_all)).collect()
}

pub fn ranges_name(ranges: &[Range]) -> String {
    ranges.iter().map(Range::name).collect::<Vec<_>>().join(" ")
}

fn with_formulas(rule: String, formulas: impl Iterator<Item = String>) -> String {
    formulas.fold(rule, |text, f| text + "; formula=" + &f)
}

/// A rule as a change shows it: what it says, cut where that is too long, and
/// then its formulas, which are its own and stay whole.
fn rule_text(rule: &Text, formulas: impl Iterator<Item = String>) -> String {
    with_formulas(rule.0.iter().map(|piece| cut(piece, MAX_SHOWN)).collect(), formulas)
}

/// A rule's formulas as written for the cell `at`.
fn formulas_at(rule: &RangeRule, at: (u32, u32)) -> Vec<String> {
    let own = written_for(&rule.ranges);
    if own == at {
        return rule.formulas.clone();
    }
    rule.formulas.iter().map(|f| formula::render(&read_at(&formula::tokenize(f), own, at))).collect()
}

/// Whether a formula of the base rule lost a reference that it still had.
fn loses(base: &RangeRule, other: &RangeRule) -> bool {
    let mut formulas = base.formulas.iter().zip(&other.formulas).filter(|(_, o)| o.contains("#REF!"));
    formulas.any(|(b, o)| formula::loses(&formula::tokenize(b), &formula::tokenize(o)))
}

/// Which cells of a rule are looked at, if any, by number; `None` where it has
/// none of these.
type CellsOf = fn(&Covered) -> Option<Option<usize>>;

/// The rules of both sides that are one rule, by their places. First those that
/// say the same of the same cells. Then those that say the same of other
/// cells, and those that say something else of the same cells. A link is known
/// by its cells before its address. The same cells are first all of them, and
/// then those that did not come or go with a listed line.
fn matched(kind: Kind, [left, right]: [&Side<'_>; 2]) -> Vec<(usize, usize)> {
    let mut done = [vec![false; left.len()], vec![false; right.len()]];
    let mut pairs = Vec::new();
    let (all, unlisted, any): (CellsOf, CellsOf, CellsOf) =
        (|on| Some(Some(on.number)), |on| on.unlisted.map(Some), |_| Some(None));
    let passes = if kind == Kind::Hyperlink {
        [(all, true), (unlisted, true), (all, false), (unlisted, false), (any, true)]
    } else {
        [(all, true), (unlisted, true), (any, true), (all, false), (unlisted, false)]
    };
    for (cells, text) in passes {
        let key = |(group, on): &(Group<'_>, Covered)| Some((cells(on)?, text.then_some(group.says)));
        let mut there: HashMap<_, VecDeque<usize>> = HashMap::new();
        for (j, r) in right.iter().enumerate().filter(|(j, _)| !done[OTHER][*j]) {
            there.entry(key(r)).or_default().push_back(j);
        }
        there.remove(&None);
        for (i, l) in left.iter().enumerate() {
            if done[BASE][i] {
                continue;
            }
            let Some(j) = there.get_mut(&key(l)).and_then(VecDeque::pop_front) else { continue };
            (done[BASE][i], done[OTHER][j]) = (true, true);
            pairs.push((i, j));
        }
    }
    pairs
}

/// The rules of one kind on one sheet pair.
struct Rules<'a> {
    id: &'a str,
    kind: Kind,
    base: &'a [RangeRule],
    other: &'a [RangeRule],
    carry: Carry<'a>,
    common: &'a Common,
    /// The references of the other side's formulas, by their form.
    references: OnceCell<HashSet<String>>,
}

impl<'a> Rules<'a> {
    fn known(&self, form: &str) -> bool {
        let references = || {
            let read = |rule: &'a RangeRule| rule.formulas.iter().map(|f| read_other(f, written_for(&rule.ranges)));
            let tokens = self.other.iter().flat_map(read).flatten();
            tokens.filter(|token| matches!(token, Token::Ref(_))).map(|token| self::form(&token)).collect()
        };
        self.references.get_or_init(references).contains(form)
    }

    fn reader(&self, ranges: &[Range]) -> Reader<'a> {
        let [rows, cols] = self.common.few(ranges);
        Reader { carry: self.carry, at: written_for(ranges), rows, cols }
    }

    /// The groups of both sides with what they cover, but for those on rows or
    /// columns that only their side has, and whether that is exact.
    fn sides(&self) -> ([Side<'a>; 2], bool) {
        let mut texts = Texts::default();
        let mut read = [Vec::with_capacity(self.base.len()), Vec::with_capacity(self.other.len())];
        for rules in sharing_ranges(self.base) {
            let reader = LazyCell::new(|| self.reader(&rules[0].ranges));
            let formulas = |rule: &'a RangeRule| rule.formulas.iter().map(|f| reader.read(f, &|form| self.known(form)));
            read[BASE].extend(rules.iter().map(|rule| (rule, texts.says(rule, formulas(rule)))));
        }
        for rule in self.other {
            let formulas = rule.formulas.iter().map(|f| read_other(f, written_for(&rule.ranges)));
            read[OTHER].push((rule, texts.says(rule, formulas)));
        }
        let mut cells = Cells::new(self.common, true);
        let sides = cells.sides(read.map(|rules| grouped(self.kind, rules))).unwrap_or_else(|groups| {
            self.common.renew();
            cells = Cells::new(self.common, false);
            cells.sides(groups).unwrap_or_default()
        });
        (cells.divided(&sides).unwrap_or(sides), cells.exact)
    }

    fn change(&self, base: &Shown<'_>, other: &Shown<'_>, properties: Vec<Property>) -> Change {
        let id = format!("{}:{}:{}:{}", self.id, self.kind.as_str(), base.name(), other.name());
        let mut c = change(id, self.kind, Status::Changed, Some(base.location()), Some(other.location()));
        c.properties = properties;
        c
    }

    /// The change of what a rule says. It should say what the base rule does
    /// on the cells that are left, where the formulas are not as they were.
    fn says_now(&self, was: &Shown<'_>, now: &Shown<'_>) -> Change {
        let (mut text, mut text_now) = (String::new(), String::new());
        for (piece, piece_now) in was.rule.rule.0.iter().zip(&now.rule.rule.0) {
            let (piece, piece_now) = apart(piece, piece_now, MAX_SHOWN);
            text += &piece;
            text_now += &piece_now;
        }
        let text = with_formulas(text, was.formulas.iter().cloned());
        let text_now = with_formulas(text_now, now.formulas.iter().cloned());
        let mut c = self.change(was, now, vec![Property::new("rule", text, text_now)]);
        let reader = self.reader(&was.rule.ranges);
        let should = was.rule.formulas.iter().zip(0..).map(|(f, i)| {
            let there = now.formulas.get(i).map_or("", String::as_str);
            expected(&reader.read(f, &|form| self.known(form)), written_for(&now.ranges), [f, there])
        });
        let should: Vec<Vec<Token>> = should.collect();
        let as_it_was = |(should, was): (&Vec<Token>, &String)| formula::same(should, &formula::tokenize(was));
        if !should.iter().zip(&was.formulas).all(as_it_was) {
            c.expected = Some(rule_text(&was.rule.rule, should.iter().map(|f| self.carry.naming.written(f))));
        }
        c
    }

    fn changes(&self) -> Vec<Change> {
        let ([left, right], exact) = self.sides();
        let pairs = matched(self.kind, [&left, &right]);
        let mut passed = vec![false; pairs.len()];
        if self.kind == Kind::ConditionalFormat {
            for k in reordered(&pairs, [&left, &right], exact) {
                passed[k] = true;
            }
        }
        // Where base ranges are now.
        let now_at = |ranges: &[Range]| match self.common.covers(BASE, ranges)? {
            Covers::Cells(cells) => self.common.written(&cells),
            _ => None,
        };
        let mut out = Vec::new();
        for (&(i, j), passed) in pairs.iter().zip(passed) {
            let ((l, on), (r, on_now)) = (&left[i], &right[j]);
            let same_text = l.says == r.says;
            let same_cells = on.number == on_now.number
                || self.common.has_typed()
                    && on.cells.is_some()
                    && on_now.cells.is_some()
                    && self.common.agree([&l.ranges(), &r.ranges()]) == Some(true);
            // Rules that lost different references say the same now, but did
            // not before.
            let mut lost: BTreeMap<Vec<String>, Vec<(usize, &RangeRule)>> = BTreeMap::new();
            for &(place, rule) in l.rules.iter().filter(|(_, rule)| same_text && loses(rule, r.first())) {
                lost.entry(formulas_at(rule, HERE)).or_default().push((place, rule));
            }
            if same_text && same_cells && !passed && lost.is_empty() {
                continue;
            }
            let (was, now) = (Shown::new(l.first(), l.ranges()), Shown::new(r.first(), r.ranges()));
            let mut properties = Vec::new();
            if !same_cells {
                let should = now_at(&was.ranges).map_or_else(|| was.name(), |ranges| ranges_name(&ranges));
                let is = now.name();
                let (should, is) = apart(&should, &is, MAX_SHOWN);
                properties.push(Property::new("ranges", should.into_owned(), is.into_owned()));
            }
            if passed {
                let number = |rule: &RangeRule| rule.priority.map_or_else(|| "none".to_owned(), |n| n.to_string());
                properties.push(Property::new("priority", number(was.rule), number(now.rule)));
            }
            let lost_by_all = lost.len() == 1 && lost.values().all(|rules| rules.len() == l.rules.len());
            if !same_text || lost_by_all {
                let mut c = self.says_now(&was, &now);
                c.properties.splice(0..0, properties);
                out.push(c);
                continue;
            }
            if !properties.is_empty() {
                out.push(self.change(&was, &now, properties));
            }
            for rules in lost.into_values() {
                let part = Group { rules, says: l.says };
                let was = Shown::new(part.first(), part.ranges());
                let now = Shown::new(now.rule, now_at(&was.ranges).unwrap_or_else(|| now.ranges.clone()));
                out.push(self.says_now(&was, &now));
            }
        }
        let [mut in_base, mut in_other] = [vec![false; left.len()], vec![false; right.len()]];
        for (i, j) in pairs {
            (in_base[i], in_other[j]) = (true, true);
        }
        for (side, groups, done) in [(BASE, left, in_base), (OTHER, right, in_other)] {
            for ((group, _), _) in groups.iter().zip(done).filter(|(_, done)| !done) {
                let here = Shown::new(group.first(), group.ranges());
                if !self.common.accounted_for(side, &here.ranges) {
                    out.push(one_sided(self.id, self.kind, side, &here.name(), here.location()));
                }
            }
        }
        out
    }
}

/// A rule as one side of a change shows it, with its formulas as written for
/// these ranges.
struct Shown<'a> {
    rule: &'a RangeRule,
    ranges: Vec<Range>,
    formulas: Vec<String>,
}

impl<'a> Shown<'a> {
    fn new(rule: &'a RangeRule, ranges: Vec<Range>) -> Self {
        Self { rule, formulas: formulas_at(rule, written_for(&ranges)), ranges }
    }

    fn name(&self) -> String {
        ranges_name(&self.ranges)
    }

    fn location(&self) -> Location {
        let text = Some(rule_text(&self.rule.rule, self.formulas.iter().cloned()));
        Location { place: Place::Ranges(self.ranges.clone()), text, ..Location::default() }
    }
}

/// Every change of the rules of one kind on one sheet pair.
pub fn rule_changes(
    id: &str,
    kind: Kind,
    [base, other]: [&[RangeRule]; 2],
    carry: Carry<'_>,
    common: &Common,
) -> Vec<Change> {
    Rules { id, kind, base, other, carry, common, references: OnceCell::new() }.changes()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use super::{MAX_PAIRS, grouped, rule_changes};
    use crate::carry::{Carry, Ways};
    use crate::cellref::{MAX_COL, MAX_ROW, Range};
    use crate::common::Common;
    use crate::diff::Kind;
    use crate::formula::{AxisMap, SheetMap};
    use crate::links::Naming;
    use crate::model::{RangeRule, Text};

    fn rule(ranges: &str, text: &str) -> RangeRule {
        let ranges = ranges.split(' ').map(|r| Range::parse(r).unwrap()).collect();
        let rule = Text([text.into(), Arc::default(), Arc::default()]);
        RangeRule { ranges, rule, formulas: Vec::new(), priority: None, joins: true }
    }

    /// The changes of rules on two sheets that are the same, by their ids and
    /// how many properties they have.
    fn changes(kind: Kind, base: &[RangeRule], other: &[RangeRule], common: &Common) -> Vec<String> {
        let whole = || SheetMap { rows: AxisMap::identity(MAX_ROW), cols: AxisMap::identity(MAX_COL) };
        let ways = Ways { to: whole(), back: whole() };
        let (sheets, naming) = (HashMap::new(), Naming::new(&[], &[], []));
        let carry = Carry { this: &ways, sheets: &sheets, naming: &naming };
        let found = rule_changes("s", kind, [base, other], carry, common);
        found.iter().map(|c| format!("{} {}", c.id, c.properties.len())).collect()
    }

    #[test]
    fn ranges_compare_one_by_one_when_their_cells_are_too_much_work() {
        let changes = |kind, base: &[RangeRule], other: &[RangeRule]| changes(kind, base, other, &Common::with_work(0));
        let base = [rule("B2:B9 C2:C9", "a"), rule("D2:D9", "b")];
        for kind in [Kind::Validation, Kind::ConditionalFormat] {
            assert!(changes(kind, &base, &base).is_empty());
            let found = changes(kind, &base, &[rule("B2:C9", "a"), rule("D2:D9", "b")]);
            assert_eq!(found, [format!("s:{}:B2:B9 C2:C9:B2:C9 1", kind.as_str())]);
        }
        let swapped = [rule("D2:D9", "b"), rule("C2:C9 B2:B9", "a")];
        assert!(changes(Kind::Validation, &base, &swapped).is_empty());
        // Whether two conditional formats share a cell is not known then.
        assert_eq!(changes(Kind::ConditionalFormat, &base, &swapped).len(), 1);
    }

    #[test]
    fn two_rules_that_say_the_same_are_the_same_in_either_order() {
        let common = Common::with_work(100);
        // Rules of one kind that are never joined, such as those that find
        // duplicates, on ranges that share cells.
        let alone = |ranges: &str, text: &str| RangeRule { joins: false, ..rule(ranges, text) };
        let base = [alone("A1:A9", "a"), alone("A1:B9", "a"), alone("A1:C9", "b")];
        let mut other = base.clone();
        other.swap(0, 1);
        assert!(changes(Kind::ConditionalFormat, &base, &other, &common).is_empty());
        other.swap(0, 2);
        assert_eq!(changes(Kind::ConditionalFormat, &base, &other, &common).len(), 1);
    }

    #[test]
    fn a_rule_that_passed_others_is_listed_when_too_many_share_a_cell_to_tell_which() {
        let ranges: Arc<[Range]> = [Range::parse("A1:A9").unwrap()].into();
        let passed = |count: usize| {
            let same_cells = |i: usize| RangeRule { ranges: Arc::clone(&ranges), ..rule("A1", &i.to_string()) };
            let mut base: Vec<RangeRule> = (0..count).map(same_cells).collect();
            base.extend([rule("A20:A29", "a"), rule("C20:C29", "c")]);
            let mut other = base.clone();
            other.swap(count, count + 1);
            changes(Kind::ConditionalFormat, &base, &other, &Common::with_work(1 << 20)).len()
        };
        assert_eq!(passed(100), 0);
        assert_eq!(passed((2 * MAX_PAIRS).isqrt() + 8), 1);
    }

    #[test]
    fn rules_are_not_joined_when_too_many_share_a_cell_to_tell_their_order() {
        let ranges: Arc<[Range]> = [Range::parse("A1:A9").unwrap()].into();
        let rule = RangeRule { ranges, ..rule("A1", "") };
        let says = |i: usize| ([i % 2, 0, 0], 0);
        let groups = |count: usize| {
            let rules = (0..count).map(|i| (&rule, says(i / 2 / (count / 4)))).collect();
            grouped(Kind::ConditionalFormat, rules).len()
        };
        assert_eq!(groups(100), 2);
        let many = (2 * MAX_PAIRS).isqrt() / 4 * 4 + 8;
        assert_eq!(groups(many), many);
    }
}
