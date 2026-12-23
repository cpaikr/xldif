//! Comparison of what lies beside the cell values: formats, row and column
//! layout, merged ranges, comments, data validation, conditional
//! formatting, and hyperlinks. Everything tied to a cell or range is
//! carried through the sheet's alignment first, so an inserted row does
//! not flag every comment or merge below it.

use std::cell::LazyCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use crate::carry::{Carry, Ways};
use crate::cellref::{Range, cell_name, col_name};
use crate::diff::{Change, Kind, Location, Place, Property, Status};
use crate::formula::{self, Token};
use crate::limits::{MAX_SHOWN, apart, cut};
use crate::model::{LineProps, RangeRule, Sheet, Text, line_at};
use crate::styles::Styles;

/// One side of a sheet pair.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub sheet: &'a Sheet,
    pub styles: &'a Styles,
}

fn change(id: String, kind: Kind, status: Status, base: Option<Location>, other: Option<Location>) -> Change {
    Change { id, kind, status, base, other, delta: None, computed: false, expected: None, properties: Vec::new() }
}

fn range_location(r: Range) -> Location {
    Location { place: Place::Ranges(vec![r]), ..Location::default() }
}

fn prop(name: &str, base: impl Into<String>, other: impl Into<String>) -> Property {
    Property { name: name.to_owned(), base: base.into(), other: other.into() }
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

/// Property changes between two styles: `(property, base, other)`.
type StyleDiff = Vec<(&'static str, String, String)>;
/// A changed cell: other row, other column, base row, base column, and the
/// `(base, other)` style pair.
type FormatCell = (u32, u32, u32, u32, (u32, u32));
/// A horizontal run: other first and last column, base first and last
/// column, and the style pair.
type FormatRun = (u32, u32, u32, u32, (u32, u32));

/// Format changes on every written cell of either side, folded into
/// rectangles that share the same property changes.
fn format_changes(id: &str, b: Side, o: Side, Ways { to: fwd, back: inv }: &Ways) -> Vec<Change> {
    let mut cache: HashMap<(u32, u32), StyleDiff> = HashMap::new();
    let mut diffs = |sb: u32, so: u32| -> bool {
        !cache.entry((sb, so)).or_insert_with(|| b.styles.format(sb).differences(&o.styles.format(so))).is_empty()
    };
    let mut cells: Vec<FormatCell> = Vec::new();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
    for (rb, cell) in b.sheet.cells() {
        let (Some(ro), Some(co)) = (fwd.rows.map(rb), fwd.cols.map(cell.col)) else { continue };
        seen.insert((ro, co));
        let key = (cell.style, effective_style(o.sheet, ro, co));
        if diffs(key.0, key.1) {
            cells.push((ro, co, rb, cell.col, key));
        }
    }
    for (ro, cell) in o.sheet.cells() {
        if seen.contains(&(ro, cell.col)) {
            continue;
        }
        let (Some(rb), Some(cb)) = (inv.rows.map(ro), inv.cols.map(cell.col)) else { continue };
        let key = (effective_style(b.sheet, rb, cb), cell.style);
        if diffs(key.0, key.1) {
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
            c.properties = cache[&key].iter().map(|(n, x, y)| prop(n, x.clone(), y.clone())).collect();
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
    b: Side,
    o: Side,
    fwd: &crate::formula::AxisMap,
    inv: &crate::formula::AxisMap,
) -> Vec<Change> {
    let (base, other) = if kind == Kind::Row {
        (&b.sheet.layout.rows, &o.sheet.layout.rows)
    } else {
        (&b.sheet.layout.cols, &o.sheet.layout.cols)
    };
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
    let mut style_cache: HashMap<(u32, u32), Vec<Property>> = HashMap::new();
    let mut out: Vec<(u32, u32, u32, u32, Vec<Property>)> = Vec::new();
    for (no, nb) in pairs {
        let (lb, lo) = (line_at(base, nb), line_at(other, no));
        let size = |l: Option<&LineProps>| l.and_then(|l| l.size.clone());
        let hidden = |l: Option<&LineProps>| l.is_some_and(|l| l.hidden);
        let style = |l: Option<&LineProps>| l.and_then(|l| l.style).unwrap_or(0);
        let show = |s: &Option<String>| s.clone().unwrap_or_else(|| "default".to_owned());
        let mut properties = Vec::new();
        if size(lb) != size(lo) {
            properties.push(prop(size_name, show(&size(lb)), show(&size(lo))));
        }
        if hidden(lb) != hidden(lo) {
            properties.push(prop(
                "hidden",
                if hidden(lb) { "yes" } else { "no" },
                if hidden(lo) { "yes" } else { "no" },
            ));
        }
        let (sb, so) = (style(lb), style(lo));
        properties.extend(
            style_cache
                .entry((sb, so))
                .or_insert_with(|| {
                    b.styles
                        .format(sb)
                        .differences(&o.styles.format(so))
                        .into_iter()
                        .map(|(n, x, y)| prop(&format!("style.{n}"), x, y))
                        .collect()
                })
                .iter()
                .cloned(),
        );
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

fn merge_changes(id: &str, b: Side, o: Side, carry: Carry<'_>) -> Vec<Change> {
    let other: HashSet<Range> = o.sheet.merges.iter().copied().collect();
    let mapped: Vec<(Range, Range)> =
        b.sheet.merges.iter().filter_map(|&r| Some((r, carry.range(r, |r| other.contains(&r))?))).collect();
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
    for r in &o.sheet.merges {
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

fn comment_changes(id: &str, b: Side, o: Side, carry: Carry<'_>) -> Vec<Change> {
    let at = |row: u32, col: u32| Location { place: Place::Cell { row, col }, ..Location::default() };
    let other: HashMap<(u32, u32), &crate::model::Comment> =
        o.sheet.comments.iter().map(|c| ((c.row, c.col), c)).collect();
    let mut matched = HashSet::new();
    let mut out = Vec::new();
    for cb in &b.sheet.comments {
        let target = carry
            .range(Range::cell(cb.row, cb.col), |r| other.contains_key(&(r.first_row, r.first_col)))
            .map(|r| (r.first_row, r.first_col));
        let base_loc = Location { text: Some(cb.text.clone()), ..at(cb.row, cb.col) };
        match target.and_then(|t| other.get(&t).map(|c| (t, c))) {
            Some((t, co)) => {
                matched.insert(t);
                let mut properties = Vec::new();
                if cb.text != co.text {
                    properties.push(prop("text", cb.text.clone(), co.text.clone()));
                }
                if cb.author != co.author {
                    properties.push(prop("author", &*cb.author, &*co.author));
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
    for co in &o.sheet.comments {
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
    /// Its formulas; for a base rule, as the other workbook should have them.
    formulas: Vec<Vec<Token>>,
    /// The formulas in position-free form: the same for two rules that ask the
    /// same of each of their cells.
    form: String,
    /// The numbers its ranges and its other texts have ([`Numbers`]).
    list: usize,
    texts: [usize; 3],
}

/// What one matching pass compares: numbers and the rule's own formulas, so
/// that a rule costs no more for ranges, a style, or an address it shares.
type RuleKey<'a> = (Option<usize>, Option<([usize; 3], &'a str)>);

impl Placed<'_> {
    fn key(&self, ranges: bool, rule: bool) -> RuleKey<'_> {
        (ranges.then_some(self.list), rule.then_some((self.texts, self.form.as_str())))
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
        read: impl Fn(Vec<Token>) -> Vec<Token>,
    ) -> Vec<Placed<'a>> {
        ranges.sort_unstable();
        let ranges: Rc<[Range]> = ranges.into();
        let next = self.lists.len();
        let list = *self.lists.entry(Rc::clone(&ranges)).or_insert(next);
        let place = |rule: &'a RangeRule| {
            let formulas: Vec<Vec<Token>> = rule.formulas.iter().map(|f| read(formula::tokenize(f))).collect();
            let form = with_formulas(String::new(), formulas.iter().map(|f| formula::relative_form(f, at.0, at.1)));
            let texts = [0, 1, 2].map(|i| self.text(&rule.rule.0[i]));
            Placed { rule, ranges: Rc::clone(&ranges), at, formulas, form, list, texts }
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
        return numbers.place(rules, Vec::new(), (1, 1), |tokens| tokens);
    };
    let ranges: Vec<Range> = as_written.iter().filter_map(|&r| carry.range(r, &has_range)).collect();
    if ranges.is_empty() {
        return Vec::new();
    }
    // When the anchor's row or column was deleted, Excel writes the formula
    // for the first cell that is left. So the formula is filled there first,
    // and then carried over with that cell. With no cell left (every row of
    // its ranges was typed over), it stays where it was written.
    let to = &carry.this.to;
    let kept = anchor(as_written.iter().filter_map(|&r| to.first_kept(r))).unwrap_or(written);
    let at = to.rows.map(kept.0).zip(to.cols.map(kept.1)).unwrap_or(kept);
    let fill = (i64::from(kept.0) - i64::from(written.0), i64::from(kept.1) - i64::from(written.1));
    numbers.place(rules, ranges, at, |tokens| {
        let filled = formula::shift(&carry.naming.read(&tokens), fill.0, fill.1);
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
        right.extend(numbers.place(rules, list.to_vec(), written_for(list).unwrap_or((1, 1)), |tokens| tokens));
    }
    let references = LazyCell::new(|| -> HashSet<String> {
        let each = right.iter().flat_map(|r| r.formulas.iter().flatten().map(|t| (t, r.at)));
        each.filter(|(t, _)| matches!(t, Token::Ref(_)))
            .map(|(t, at)| formula::relative_form(std::slice::from_ref(t), at.0, at.1))
            .collect()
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
                    let should = rule_text(&l.rule.rule, l.formulas.iter().map(|f| formula::render(f)));
                    let (text, now) = apart(as_written(l.rule), as_written(r.rule));
                    expected = (should != text).then_some(should);
                    prop("rule", text, now)
                }
                _ => prop("ranges", ranges_name(&l.ranges), ranges_name(&r.ranges)),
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
pub fn sheet_object_changes(id: &str, b: Side, o: Side, carry: Carry<'_>) -> Vec<Change> {
    let Ways { to, back } = carry.this;
    let mut out = format_changes(id, b, o, carry.this);
    out.extend(layout_changes(id, Kind::Row, b, o, &to.rows, &back.rows));
    out.extend(layout_changes(id, Kind::Column, b, o, &to.cols, &back.cols));
    out.extend(merge_changes(id, b, o, carry));
    out.extend(comment_changes(id, b, o, carry));
    for (kind, base, other) in [
        (Kind::Validation, &b.sheet.validations, &o.sheet.validations),
        (Kind::ConditionalFormat, &b.sheet.conditional_formats, &o.sheet.conditional_formats),
        (Kind::Hyperlink, &b.sheet.hyperlinks, &o.sheet.hyperlinks),
    ] {
        out.extend(rule_changes(id, kind, base, other, carry));
    }
    if b.sheet.visibility != o.sheet.visibility {
        let mut c = change(format!("{id}:sheet:visibility"), Kind::Sheet, Status::Changed, None, None);
        c.properties = vec![prop(
            "visibility",
            format!("{:?}", b.sheet.visibility).to_lowercase(),
            format!("{:?}", o.sheet.visibility).to_lowercase(),
        )];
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
