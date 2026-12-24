//! Comparison of what lies beside the cell values: formats, row and column
//! layout, merged ranges, comments, data validation, conditional
//! formatting, and hyperlinks. Everything tied to a cell or range is
//! carried through the sheet's alignment first, so an inserted row does
//! not flag every comment or merge below it.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use dif_core::align::fnv;

use crate::carry::{Carry, Ways};
use crate::cellref::{Range, cell_name, col_name};
use crate::diff::{Change, Kind, Location, Place, Property, Status};
use crate::formula::{self, AxisMap, Token};
use crate::limits::{MAX_SHOWN, apart, cut};
use crate::links::Naming;
use crate::model::{LineProps, RangeRule, Sheet, Text, Visibility, line_at};
use crate::styles::Styles;

/// What differs between the cell formats of two workbooks, worked out once for
/// each two formats, with each text stored once: a small file can have many
/// cells use many formats that share one long name.
pub struct StylePairs<'a> {
    base: &'a Styles,
    other: &'a Styles,
    known: HashMap<(u32, u32), Vec<Property>>,
    texts: HashSet<Arc<str>>,
}

impl<'a> StylePairs<'a> {
    pub fn new(base: &'a Styles, other: &'a Styles) -> Self {
        Self { base, other, known: HashMap::new(), texts: HashSet::new() }
    }

    fn differences(&mut self, pair: (u32, u32)) -> &[Property] {
        let mut stored = |text: String| {
            if let Some(known) = self.texts.get(text.as_str()) {
                return Arc::clone(known);
            }
            let text: Arc<str> = text.into();
            self.texts.insert(Arc::clone(&text));
            text
        };
        self.known.entry(pair).or_insert_with(|| {
            let differences = self.base.format(pair.0).differences(&self.other.format(pair.1));
            differences.into_iter().map(|(name, b, o)| Property::new(name, stored(b), stored(o))).collect()
        })
    }
}

fn change(id: String, kind: Kind, status: Status, base: Option<Location>, other: Option<Location>) -> Change {
    Change { id, kind, status, base, other, delta: None, computed: false, expected: None, properties: Vec::new() }
}

fn range_location(r: Range) -> Location {
    Location { place: Place::Ranges(vec![r]), ..Location::default() }
}

/// The style a cell shows: its own when written, else its row's (when the
/// row sets one), else its column's, else the default (ECMA-376 Part 1,
/// 18.3.1.73 and 18.3.1.13).
fn effective_style(sheet: &Sheet, row: u32, col: u32) -> u32 {
    if let Ok(r) = sheet.rows.binary_search_by_key(&row, |r| r.index)
        && let Ok(c) = sheet.rows[r].cells.binary_search_by_key(&col, |c| c.col)
    {
        return sheet.rows[r].cells[c].style;
    }
    if let Some(style) = line_at(&sheet.layout.rows, row).and_then(|l| l.style) {
        return style;
    }
    line_at(&sheet.layout.cols, col).and_then(|l| l.style).unwrap_or(0)
}

/// A changed cell: other row, other column, base row, base column, and the
/// `(base, other)` style pair.
type FormatCell = (u32, u32, u32, u32, (u32, u32));
/// A horizontal run: other first and last column, base first and last
/// column, and the style pair.
type FormatRun = (u32, u32, u32, u32, (u32, u32));

/// Format changes on every written cell of either side, folded into
/// rectangles that share the same property changes.
fn format_changes(
    id: &str,
    b: &Sheet,
    o: &Sheet,
    Ways { to: fwd, back: inv }: &Ways,
    styles: &mut StylePairs,
) -> Vec<Change> {
    let mut cells: Vec<FormatCell> = Vec::new();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
    for (rb, cell) in b.cells() {
        let (Some(ro), Some(co)) = (fwd.rows.map(rb), fwd.cols.map(cell.col)) else { continue };
        seen.insert((ro, co));
        let key = (cell.style, effective_style(o, ro, co));
        if !styles.differences(key).is_empty() {
            cells.push((ro, co, rb, cell.col, key));
        }
    }
    for (ro, cell) in o.cells() {
        if seen.contains(&(ro, cell.col)) {
            continue;
        }
        let (Some(rb), Some(cb)) = (inv.rows.map(ro), inv.cols.map(cell.col)) else { continue };
        let key = (effective_style(b, rb, cb), cell.style);
        if !styles.differences(key).is_empty() {
            cells.push((ro, cell.col, rb, cb, key));
        }
    }
    cells.sort_unstable();

    // Horizontal runs, then stacked into rectangles.
    let mut runs: Vec<(u32, u32, FormatRun)> = Vec::new(); // (ro, rb, run)
    for &(ro, co, rb, cb, key) in &cells {
        if let Some((r, rbb, run)) = runs.last_mut()
            && *r == ro
            && *rbb == rb
            && run.4 == key
            && run.1 + 1 == co
            && run.3 + 1 == cb
        {
            run.1 = co;
            run.3 = cb;
            continue;
        }
        runs.push((ro, rb, (co, co, cb, cb, key)));
    }
    // Open rectangles by run shape: (ro_start, ro_end, rb_start, rb_end).
    let mut open: BTreeMap<FormatRun, (u32, u32, u32, u32)> = BTreeMap::new();
    let mut done: Vec<(FormatRun, (u32, u32, u32, u32))> = Vec::new();
    for (ro, rb, run) in runs {
        match open.get_mut(&run) {
            Some(rect) if rect.1 + 1 == ro && rect.3 + 1 == rb => {
                rect.1 = ro;
                rect.3 = rb;
            }
            _ => {
                if let Some(rect) = open.insert(run, (ro, ro, rb, rb)) {
                    done.push((run, rect));
                }
            }
        }
    }
    done.extend(open);
    done.sort_by_key(|(run, rect)| (rect.0, run.0));
    done.into_iter()
        .map(|((co1, co2, cb1, cb2, key), (ro1, ro2, rb1, rb2))| {
            let other = Range { first_row: ro1, first_col: co1, last_row: ro2, last_col: co2 };
            let base = Range { first_row: rb1, first_col: cb1, last_row: rb2, last_col: cb2 };
            let loc = |r: Range| Location { place: Place::block(r), ..Location::default() };
            let mut c = change(
                format!("{id}:format:{}:{}", base.name(), other.name()),
                Kind::Format,
                Status::Changed,
                Some(loc(base)),
                Some(loc(other)),
            );
            c.properties = styles.differences(key).to_vec();
            c
        })
        .collect()
}

/// Row or column records compared through the alignment: hand-set size,
/// hidden state, and the style the line gives its unwritten cells.
/// Neighbouring lines with the same change fold together.
fn layout_changes(
    id: &str,
    kind: Kind,
    base: &[LineProps],
    other: &[LineProps],
    fwd: &AxisMap,
    inv: &AxisMap,
    styles: &mut StylePairs,
) -> Vec<Change> {
    // Lines named by any record, in order; the records are disjoint, so
    // these are at most the grid's extent.
    let lines = |records: &[LineProps]| -> Vec<u32> { records.iter().flat_map(|l| l.index..=l.last).collect() };
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    let mut seen = HashSet::new();
    for nb in lines(base) {
        if let Some(no) = fwd.map(nb) {
            seen.insert(no);
            pairs.push((no, nb));
        }
    }
    for no in lines(other) {
        if !seen.contains(&no)
            && let Some(nb) = inv.map(no)
        {
            pairs.push((no, nb));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    let size_name = if kind == Kind::Row { "height" } else { "width" };
    let mut out: Vec<(u32, u32, u32, u32, Vec<Property>)> = Vec::new();
    for (no, nb) in pairs {
        let (lb, lo) = (line_at(base, nb), line_at(other, no));
        let size = |l: Option<&LineProps>| l.and_then(|l| l.size.clone());
        let hidden = |l: Option<&LineProps>| l.is_some_and(|l| l.hidden);
        let style = |l: Option<&LineProps>| l.and_then(|l| l.style).unwrap_or(0);
        let show = |s: &Option<String>| s.clone().unwrap_or_else(|| "default".to_owned());
        let mut properties = Vec::new();
        if size(lb) != size(lo) {
            properties.push(Property::new(size_name, show(&size(lb)), show(&size(lo))));
        }
        if hidden(lb) != hidden(lo) {
            properties.push(Property::new(
                "hidden",
                if hidden(lb) { "yes" } else { "no" },
                if hidden(lo) { "yes" } else { "no" },
            ));
        }
        let of_style = |p: &Property| Property { name: format!("style.{}", p.name).into(), ..p.clone() };
        properties.extend(styles.differences((style(lb), style(lo))).iter().map(of_style));
        if properties.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.1 + 1 == no
            && last.3 + 1 == nb
            && last.4 == properties
        {
            last.1 = no;
            last.3 = nb;
            continue;
        }
        out.push((no, no, nb, nb, properties));
    }
    out.into_iter()
        .map(|(o1, o2, b1, b2, properties)| {
            let name = |a: u32, b: u32| {
                let one = |n: u32| if kind == Kind::Row { n.to_string() } else { col_name(n) };
                if a == b { one(a) } else { format!("{}:{}", one(a), one(b)) }
            };
            let loc = |first: u32, last: u32| {
                let place =
                    if kind == Kind::Row { Place::Rows { first, last } } else { Place::Columns { first, last } };
                Location { place, ..Location::default() }
            };
            // `:layout` keeps the id apart from the move of the same row or
            // column, which names the same two numbers.
            let mut c = change(
                format!("{id}:{}:{}:{}:layout", kind.as_str(), name(b1, b2), name(o1, o2)),
                kind,
                Status::Changed,
                Some(loc(b1, b2)),
                Some(loc(o1, o2)),
            );
            c.properties = properties;
            c
        })
        .collect()
}

fn merge_changes(id: &str, b: &Sheet, o: &Sheet, carry: Carry<'_>) -> Vec<Change> {
    let other: HashSet<Range> = o.merges.iter().copied().collect();
    let mapped: Vec<(Range, Range)> =
        b.merges.iter().filter_map(|&r| Some((r, carry.range(r, |r| other.contains(&r))?))).collect();
    let moved: HashSet<Range> = mapped.iter().map(|p| p.1).collect();
    let mut out = Vec::new();
    for (r, m) in &mapped {
        if !other.contains(m) {
            out.push(change(
                format!("{id}:merge:{}:-", r.name()),
                Kind::Merge,
                Status::OnlyBase,
                Some(range_location(*r)),
                None,
            ));
        }
    }
    for r in &o.merges {
        if !moved.contains(r) {
            out.push(change(
                format!("{id}:merge:-:{}", r.name()),
                Kind::Merge,
                Status::OnlyOther,
                None,
                Some(range_location(*r)),
            ));
        }
    }
    out
}

fn comment_changes(id: &str, b: &Sheet, o: &Sheet, carry: Carry<'_>) -> Vec<Change> {
    let at = |row: u32, col: u32| Location { place: Place::Cell { row, col }, ..Location::default() };
    let other: HashMap<(u32, u32), &crate::model::Comment> = o.comments.iter().map(|c| ((c.row, c.col), c)).collect();
    let mut matched = HashSet::new();
    let mut out = Vec::new();
    for cb in &b.comments {
        let target = carry
            .range(Range::cell(cb.row, cb.col), |r| other.contains_key(&(r.first_row, r.first_col)))
            .map(|r| (r.first_row, r.first_col));
        let base_loc = Location { text: Some(cb.text.clone()), ..at(cb.row, cb.col) };
        match target.and_then(|t| other.get(&t).map(|c| (t, c))) {
            Some((t, co)) => {
                matched.insert(t);
                let mut properties = Vec::new();
                if cb.text != co.text {
                    properties.push(Property::new("text", cb.text.as_str(), co.text.as_str()));
                }
                if cb.author != co.author {
                    properties.push(Property::new("author", Arc::clone(&cb.author), Arc::clone(&co.author)));
                }
                if !properties.is_empty() {
                    let mut c = change(
                        format!("{id}:comment:{}:{}", cell_name(cb.row, cb.col), cell_name(t.0, t.1)),
                        Kind::Comment,
                        Status::Changed,
                        Some(base_loc),
                        Some(Location { text: Some(co.text.clone()), ..at(t.0, t.1) }),
                    );
                    c.properties = properties;
                    out.push(c);
                }
            }
            None if target.is_some() => out.push(change(
                format!("{id}:comment:{}:-", cell_name(cb.row, cb.col)),
                Kind::Comment,
                Status::OnlyBase,
                Some(base_loc),
                None,
            )),
            // The comment's row or column was deleted; that change covers it.
            None => {}
        }
    }
    for co in &o.comments {
        if !matched.contains(&(co.row, co.col)) {
            out.push(change(
                format!("{id}:comment:-:{}", cell_name(co.row, co.col)),
                Kind::Comment,
                Status::OnlyOther,
                None,
                Some(Location { text: Some(co.text.clone()), ..at(co.row, co.col) }),
            ));
        }
    }
    out
}

fn ranges_name(ranges: &[Range]) -> String {
    ranges.iter().map(Range::name).collect::<Vec<_>>().join(" ")
}

/// A rule as matched.
struct Placed<'a> {
    rule: &'a RangeRule,
    /// Its ranges, sorted; for a base rule, where they are in the other
    /// workbook.
    ranges: Rc<[Range]>,
    /// The cell its formulas are written for there.
    at: (u32, u32),
    /// Its formulas as the other workbook should have them, where that is not
    /// as they are written.
    adjusted: Option<Vec<String>>,
    /// Its formulas (for a base rule, as the other workbook should have them)
    /// hashed in position-free form: the same for two rules that ask the same
    /// of each of their cells.
    form: u64,
    /// The numbers its ranges and its other texts have ([`Numbers`]).
    list: usize,
    texts: [usize; 3],
}

/// What one matching pass compares: numbers and the rule's own formulas, so
/// that a rule costs no more for ranges, a style, or an address it shares.
type RuleKey = (Option<usize>, Option<([usize; 3], u64)>);

impl Placed<'_> {
    fn key(&self, ranges: bool, rule: bool) -> RuleKey {
        (ranges.then_some(self.list), rule.then_some((self.texts, self.form)))
    }
}

/// Numbers for what the rules of both sides have in common: equal lists of
/// ranges and equal texts have one number. What rules share is looked at
/// once.
#[derive(Default)]
struct Numbers<'a> {
    lists: HashMap<Rc<[Range]>, usize>,
    texts: HashMap<&'a str, usize>,
    /// The numbers of texts already met, by where they are stored.
    stored: HashMap<*const str, usize>,
}

impl<'a> Numbers<'a> {
    fn text(&mut self, text: &'a Arc<str>) -> usize {
        let next = self.texts.len();
        *self.stored.entry(Arc::as_ptr(text)).or_insert_with(|| *self.texts.entry(text).or_insert(next))
    }

    /// Rules that share one list of ranges, with the list at `ranges` and
    /// their formulas, as `read` has them, written for the cell `at`.
    fn place(
        &mut self,
        rules: &'a [RangeRule],
        mut ranges: Vec<Range>,
        at: (u32, u32),
        naming: &Naming,
        read: impl Fn(&[Token]) -> Vec<Token>,
    ) -> Vec<Placed<'a>> {
        ranges.sort_unstable();
        let ranges: Rc<[Range]> = ranges.into();
        let next = self.lists.len();
        let list = *self.lists.entry(Rc::clone(&ranges)).or_insert(next);
        let place = |rule: &'a RangeRule| {
            let stored: Vec<Vec<Token>> = rule.formulas.iter().map(|f| formula::tokenize(f)).collect();
            let should: Vec<Vec<Token>> = stored.iter().map(|f| read(f)).collect();
            let forms = should.iter().map(|f| formula::relative_form(f, at.0, at.1));
            let form = fnv(&[with_formulas(String::new(), forms).as_bytes()]);
            let as_written = stored.iter().zip(&should).all(|(a, b)| formula::same(a, b));
            let adjusted = (!as_written).then(|| should.iter().map(|f| naming.written(f)).collect());
            let texts = [0, 1, 2].map(|i| self.text(&rule.rule.0[i]));
            Placed { rule, ranges: Rc::clone(&ranges), at, adjusted, form, list, texts }
        };
        rules.iter().map(place).collect()
    }
}

/// The rules in runs that share one list of ranges: those of one
/// `<conditionalFormatting>`.
fn sharing_ranges(rules: &[RangeRule]) -> impl Iterator<Item = &[RangeRule]> {
    rules.chunk_by(|a, b| Arc::ptr_eq(&a.ranges, &b.ranges))
}

/// The first row and the first column of several cells: the cell a rule's
/// relative references are written for, given the top left cell of each of
/// its ranges. For one range that is its own top left cell. For several it
/// is taken to be that of the box around them, which is unverified against
/// Excel.
fn anchor(cells: impl Iterator<Item = (u32, u32)>) -> Option<(u32, u32)> {
    cells.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
}

/// The cell formulas are written for; `None` when no range could be read.
fn written_for(ranges: &[Range]) -> Option<(u32, u32)> {
    anchor(ranges.iter().map(|r| (r.first_row, r.first_col)))
}

/// Base rules that share one list of ranges, as the other workbook should
/// have them, given whether any of that workbook's rules has a range, or a
/// reference in position-free form; none when every row or column of their
/// ranges was deleted.
fn carried<'a>(
    rules: &'a [RangeRule],
    carry: Carry<'_>,
    has_range: impl Fn(Range) -> bool,
    has_reference: impl Fn(&str) -> bool,
    numbers: &mut Numbers<'a>,
) -> Vec<Placed<'a>> {
    let as_written = &rules[0].ranges;
    let Some(written) = written_for(as_written) else {
        // Rules whose ranges could not be read have nowhere to go from.
        return numbers.place(rules, Vec::new(), (1, 1), carry.naming, <[Token]>::to_vec);
    };
    let ranges: Vec<Range> = as_written.iter().filter_map(|&r| carry.range(r, &has_range)).collect();
    if ranges.is_empty() {
        return Vec::new();
    }
    // When the anchor's row or column was deleted, Excel writes the formula
    // for the first cell that is left. So the formula is filled there first,
    // and then carried over with that cell. With no cell left (every row of
    // its ranges was typed over), it goes where the ranges are.
    let to = &carry.this.to;
    let kept = anchor(as_written.iter().filter_map(|&r| to.first_kept(r)));
    let (kept, at) = kept
        .and_then(|cell| Some((cell, (to.rows.map(cell.0)?, to.cols.map(cell.1)?))))
        .unwrap_or_else(|| (written, written_for(&ranges).unwrap_or(written)));
    let fill = (i64::from(kept.0) - i64::from(written.0), i64::from(kept.1) - i64::from(written.1));
    numbers.place(rules, ranges, at, carry.naming, |tokens| {
        let filled = formula::shift(&carry.naming.read(tokens), fill.0, fill.1);
        carry.choose(&filled, |r| has_reference(&formula::relative_form(std::slice::from_ref(r), at.0, at.1)))
    })
}

fn with_formulas(rule: String, formulas: impl Iterator<Item = String>) -> String {
    formulas.fold(rule, |text, f| text + "; formula=" + &f)
}

/// A rule as a change shows it: what it says, cut where that is too long, and
/// then its formulas, which are its own and stay whole.
fn rule_text(rule: &Text, formulas: impl Iterator<Item = String>) -> String {
    with_formulas(rule.0.iter().map(|piece| cut(piece, MAX_SHOWN)).collect(), formulas)
}

/// Rules over ranges (validation, conditional formatting, hyperlinks),
/// matched in three passes: the same (mapped) ranges and rule is no change;
/// then the same ranges with a different rule is a rule change; then the
/// same rule on different ranges is a ranges change. What is left is
/// one-sided.
fn rule_changes(id: &str, kind: Kind, base: &[RangeRule], other: &[RangeRule], carry: Carry<'_>) -> Vec<Change> {
    // Every other-side rule, and base rules whose ranges survive, by index.
    let mut numbers = Numbers::default();
    let mut ranges: HashSet<Range> = HashSet::new();
    let mut right: Vec<Placed<'_>> = Vec::with_capacity(other.len());
    for rules in sharing_ranges(other) {
        let list = &rules[0].ranges;
        ranges.extend(list.iter());
        let at = written_for(list).unwrap_or((1, 1));
        right.extend(numbers.place(rules, list.to_vec(), at, carry.naming, <[Token]>::to_vec));
    }
    let references = LazyCell::new(|| -> HashSet<String> {
        let formulas = right.iter().flat_map(|r| r.rule.formulas.iter().map(|f| (formula::tokenize(f), r.at)));
        let mut out = HashSet::new();
        for (tokens, at) in formulas {
            let references = tokens.iter().filter(|t| matches!(t, Token::Ref(_)));
            out.extend(references.map(|t| formula::relative_form(std::slice::from_ref(t), at.0, at.1)));
        }
        out
    });
    let left: Vec<Placed<'_>> = sharing_ranges(base)
        .flat_map(|rules| {
            carried(rules, carry, |r| ranges.contains(&r), |form| references.contains(form), &mut numbers)
        })
        .collect();
    let mut left_done = vec![false; left.len()];
    let mut right_done = vec![false; right.len()];
    let as_written = |rule: &RangeRule| rule_text(&rule.rule, rule.formulas.iter().cloned());
    let loc = |ranges: &[Range], rule: &RangeRule| Location {
        place: Place::Ranges(ranges.to_vec()),
        text: Some(as_written(rule)),
        ..Location::default()
    };
    let mut out = Vec::new();
    for (same_ranges, same_rule) in [(true, true), (true, false), (false, true)] {
        // The other side's unmatched rules by this pass's key, taken in order.
        let mut available: HashMap<_, VecDeque<usize>> = HashMap::new();
        for (j, r) in right.iter().enumerate().filter(|(j, _)| !right_done[*j]) {
            available.entry(r.key(same_ranges, same_rule)).or_default().push_back(j);
        }
        for (i, l) in left.iter().enumerate() {
            if left_done[i] {
                continue;
            }
            let key = l.key(same_ranges, same_rule);
            let Some(j) = available.get_mut(&key).and_then(VecDeque::pop_front) else { continue };
            left_done[i] = true;
            right_done[j] = true;
            let r = &right[j];
            let mut expected = None;
            let property = match (same_ranges, same_rule) {
                (true, true) => continue,
                (true, false) => {
                    let (mut text, mut now) = (String::new(), String::new());
                    for (a, b) in l.rule.rule.0.iter().zip(&r.rule.rule.0) {
                        let (a, b) = apart(a, b, MAX_SHOWN);
                        text += &a;
                        now += &b;
                    }
                    let text = with_formulas(text, l.rule.formulas.iter().cloned());
                    let now = with_formulas(now, r.rule.formulas.iter().cloned());
                    expected = l.adjusted.as_ref().map(|should| rule_text(&l.rule.rule, should.iter().cloned()));
                    Property::new("rule", text, now)
                }
                _ => Property::new("ranges", ranges_name(&l.ranges), ranges_name(&r.ranges)),
            };
            let mut c = change(
                format!("{id}:{}:{}:{}", kind.as_str(), ranges_name(&l.rule.ranges), ranges_name(&r.ranges)),
                kind,
                Status::Changed,
                Some(loc(&l.rule.ranges, l.rule)),
                Some(loc(&r.ranges, r.rule)),
            );
            c.properties = vec![property];
            c.expected = expected;
            out.push(c);
        }
    }
    for (_, l) in left.iter().enumerate().filter(|(i, _)| !left_done[*i]) {
        out.push(change(
            format!("{id}:{}:{}:-", kind.as_str(), ranges_name(&l.rule.ranges)),
            kind,
            Status::OnlyBase,
            Some(loc(&l.rule.ranges, l.rule)),
            None,
        ));
    }
    for (_, r) in right.iter().enumerate().filter(|(j, _)| !right_done[*j]) {
        out.push(change(
            format!("{id}:{}:-:{}", kind.as_str(), ranges_name(&r.ranges)),
            kind,
            Status::OnlyOther,
            None,
            Some(loc(&r.ranges, r.rule)),
        ));
    }
    out
}

/// Every non-cell change of one sheet pair.
pub fn sheet_object_changes(id: &str, b: &Sheet, o: &Sheet, carry: Carry<'_>, styles: &mut StylePairs) -> Vec<Change> {
    let Ways { to, back } = carry.this;
    let mut out = format_changes(id, b, o, carry.this, styles);
    let (base, other) = (&b.layout, &o.layout);
    out.extend(layout_changes(id, Kind::Row, &base.rows, &other.rows, &to.rows, &back.rows, styles));
    out.extend(layout_changes(id, Kind::Column, &base.cols, &other.cols, &to.cols, &back.cols, styles));
    out.extend(merge_changes(id, b, o, carry));
    out.extend(comment_changes(id, b, o, carry));
    for (kind, base, other) in [
        (Kind::Validation, &b.validations, &o.validations),
        (Kind::ConditionalFormat, &b.conditional_formats, &o.conditional_formats),
        (Kind::Hyperlink, &b.hyperlinks, &o.hyperlinks),
    ] {
        out.extend(rule_changes(id, kind, base, other, carry));
    }
    if b.visibility != o.visibility {
        let mut c = change(format!("{id}:sheet:visibility"), Kind::Sheet, Status::Changed, None, None);
        let named = |v: Visibility| format!("{v:?}").to_lowercase();
        c.properties = vec![Property::new("visibility", named(b.visibility), named(o.visibility))];
        out.push(c);
    }
    // Several objects can share a location (two rules on one range); their
    // ids stay unique, and stable as long as the rules keep their order.
    let mut seen: HashMap<String, usize> = HashMap::new();
    for c in &mut out {
        let n = seen.entry(c.id.clone()).or_default();
        *n += 1;
        if *n > 1 {
            c.id = format!("{}#{n}", c.id);
        }
    }
    out
}
