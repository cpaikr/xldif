//! Comparison of what lies beside the cell values: formats, row and column
//! layout, merged ranges, comments, data validation, conditional
//! formatting, hyperlinks, and tables. Everything tied to a cell or range is
//! carried through the sheet's alignment first, so an inserted row does
//! not flag every comment or merge below it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::carry::{Carry, Ways};
use crate::cellref::{Range, cell_name, col_name};
use crate::common::{BASE, Common, Covers, OTHER};
use crate::diff::{Axis, Change, Kind, Location, Place, Property, Status};
use crate::diff_rules::{rule_changes, sharing_ranges};
use crate::formula::AxisMap;
use crate::model::{Cell, Comment, LineProps, Sheet, Value, line_at};
use crate::rich::{self, Rich};
use crate::styles::Styles;

/// What differs between the cell formats of two workbooks, worked out once for
/// each two formats, with each text stored once: a small file can have many
/// cells use many formats that share one long name.
pub struct StylePairs<'a> {
    base: &'a Styles,
    other: &'a Styles,
    known: HashMap<(u32, u32), Vec<Property>>,
    texts: HashSet<Arc<str>>,
    /// What differs in the formatting of part of a text, by its number.
    runs: Vec<Property>,
    run_numbers: HashMap<[Arc<str>; 2], usize>,
    /// The number for each two texts: many cells can have one text of many
    /// pieces.
    known_runs: HashMap<RunsKey, Option<usize>>,
}

/// Two texts, by where they and their pieces are stored, and the styles of their
/// cells.
type RunsKey = ([usize; 4], (u32, u32));

/// A difference in formatting: the `(base, other)` pair of styles, and the
/// number of what differs in the formatting of part of the text.
type FormatKey = ((u32, u32), Option<usize>);

impl<'a> StylePairs<'a> {
    pub fn new(base: &'a Styles, other: &'a Styles) -> Self {
        Self {
            base,
            other,
            known: HashMap::new(),
            texts: HashSet::new(),
            runs: Vec::new(),
            run_numbers: HashMap::new(),
            known_runs: HashMap::new(),
        }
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

    /// The number of what differs between two cells in the formatting of part
    /// of the text, where both hold one. Cells that differ alike share it.
    fn text_runs(&mut self, sheets: [&Sheet; 2], at: [(u32, u32); 2], styles: (u32, u32)) -> Option<usize> {
        let [base_runs, other_runs] =
            [0, 1].map(|side| sheets[side].text_runs.get(&at[side]).map_or(&[][..], |runs| &**runs));
        if base_runs.is_empty() && other_runs.is_empty() {
            return None;
        }
        let text = |side: usize| match &cell_at(sheets[side], at[side].0, at[side].1)?.value {
            Value::Text(text) => Some(&**text),
            _ => None,
        };
        let (base_text, other_text) = (text(BASE)?, text(OTHER)?);
        let stored = [
            base_text.as_ptr().addr(),
            other_text.as_ptr().addr(),
            base_runs.as_ptr().addr(),
            other_runs.as_ptr().addr(),
        ];
        *self.known_runs.entry((stored, styles)).or_insert_with(|| {
            let base = Rich { text: base_text, runs: base_runs, font: self.base.format(styles.0).font };
            let other = Rich { text: other_text, runs: other_runs, font: self.other.format(styles.1).font };
            let property = rich::difference(&base, &other)?;
            let texts = [Arc::clone(&property.base), Arc::clone(&property.other)];
            Some(*self.run_numbers.entry(texts).or_insert_with(|| {
                self.runs.push(property);
                self.runs.len() - 1
            }))
        })
    }

    fn properties(&mut self, (styles, runs): FormatKey) -> Vec<Property> {
        let mut all = self.differences(styles).to_vec();
        all.extend(runs.map(|number| self.runs[number].clone()));
        all
    }
}

pub fn change(id: String, kind: Kind, status: Status, base: Option<Location>, other: Option<Location>) -> Change {
    Change { id, kind, status, base, other, delta: None, computed: false, expected: None, properties: Vec::new() }
}

/// The change of something only one side has, called `name` there.
pub fn one_sided(id: &str, kind: Kind, side: usize, name: &str, here: Location) -> Change {
    let (places, status) =
        if side == BASE { (format!("{name}:-"), Status::OnlyBase) } else { (format!("-:{name}"), Status::OnlyOther) };
    let (base, other) = if side == BASE { (Some(here), None) } else { (None, Some(here)) };
    change(format!("{id}:{}:{places}", kind.as_str()), kind, status, base, other)
}

fn range_location(r: Range) -> Location {
    Location { place: Place::Ranges(vec![r]), ..Location::default() }
}

fn cell_at(sheet: &Sheet, row: u32, col: u32) -> Option<&Cell> {
    let row = &sheet.rows[sheet.rows.binary_search_by_key(&row, |r| r.index).ok()?];
    row.cells.binary_search_by_key(&col, |c| c.col).ok().map(|c| &row.cells[c])
}

/// The style a cell shows: its own when written, else its row's (when the
/// row sets one), else its column's, else the default (ECMA-376 Part 1,
/// 18.3.1.73 and 18.3.1.13).
fn effective_style(sheet: &Sheet, row: u32, col: u32) -> u32 {
    if let Some(cell) = cell_at(sheet, row, col) {
        return cell.style;
    }
    if let Some(style) = line_at(&sheet.layout.rows, row).and_then(|l| l.style) {
        return style;
    }
    line_at(&sheet.layout.cols, col).and_then(|l| l.style).unwrap_or(0)
}

/// A changed cell: other row, other column, base row, base column, and what
/// differs.
type FormatCell = (u32, u32, u32, u32, FormatKey);
/// A horizontal run: other first and last column, base first and last
/// column, and what differs.
type FormatRun = (u32, u32, u32, u32, FormatKey);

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
        let runs = styles.text_runs([b, o], [(rb, cell.col), (ro, co)], key);
        if runs.is_some() || !styles.differences(key).is_empty() {
            cells.push((ro, co, rb, cell.col, (key, runs)));
        }
    }
    for (ro, cell) in o.cells() {
        if seen.contains(&(ro, cell.col)) {
            continue;
        }
        let (Some(rb), Some(cb)) = (inv.rows.map(ro), inv.cols.map(cell.col)) else { continue };
        let key = (effective_style(b, rb, cb), cell.style);
        if !styles.differences(key).is_empty() {
            cells.push((ro, cell.col, rb, cb, (key, None)));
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
            c.properties = styles.properties(key);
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

/// What each of the ranges of either side covers by itself, or the outline of
/// all of them where that is too much work to tell.
pub fn covers(common: &Common, ranges: [&[Range]; 2]) -> [Vec<Covers>; 2] {
    let covers = |side: usize| ranges[side].iter().map(|&r| common.covers(side, &[r])).collect::<Option<Vec<_>>>();
    covers(BASE).zip(covers(OTHER)).map_or_else(
        || {
            common.renew();
            [BASE, OTHER].map(|side| ranges[side].iter().map(|&r| common.outline(side, &[r])).collect())
        },
        |(base, other)| [base, other],
    )
}

fn merge_changes(id: &str, b: &Sheet, o: &Sheet, common: &Common) -> Vec<Change> {
    let merges = [&b.merges[..], &o.merges];
    let covers = covers(common, merges);
    let there = covers.each_ref().map(|covers| covers.iter().collect::<HashSet<_>>());
    let left = [BASE, OTHER].map(|side| {
        let left = merges[side]
            .iter()
            .zip(&covers[side])
            .filter(|(_, covers)| !matches!(covers, Covers::Cells(_)) || !there[1 - side].contains(covers));
        left.map(|(&r, _)| r).collect::<Vec<Range>>()
    });
    // One that only goes on to a listed line, or no longer does, is the same.
    let unlisted = |side: usize, r: Range| common.unlisted(side, &[r]).filter(|cells| !cells.is_empty());
    let by_cells: HashMap<Vec<Range>, Range> = if common.has_typed() {
        left[OTHER].iter().filter_map(|&r| Some((unlisted(OTHER, r)?, r))).collect()
    } else {
        HashMap::new()
    };
    let same = left[BASE].iter().filter_map(|&r| {
        let &there = by_cells.get(&unlisted(BASE, r)?)?;
        (common.agree([&[r], &[there]])?).then_some([r, there])
    });
    let same: Vec<[Range; 2]> = if by_cells.is_empty() { Vec::new() } else { same.collect() };
    let mut out = Vec::new();
    for side in [BASE, OTHER] {
        for &r in &left[side] {
            let accounted_for = common.accounted_for(side, &[r]) || side == BASE && common.is_left_one_cell(r);
            if !accounted_for && !same.iter().any(|same| same[side] == r) {
                out.push(one_sided(id, Kind::Merge, side, &r.name(), range_location(r)));
            }
        }
    }
    out
}

/// Comments, each matched with the one on the same cell. One that has none is
/// listed even on an inserted or a deleted row: what someone wrote is not said
/// by the row.
fn comment_changes(id: &str, b: &Sheet, o: &Sheet, carry: Carry<'_>, common: &Common) -> Vec<Change> {
    let at = |c: &Comment| Location {
        place: Place::Cell { row: c.row, col: c.col },
        text: Some(c.text.clone()),
        ..Location::default()
    };
    let mut other: BTreeMap<(u32, u32), &Comment> = o.comments.iter().map(|c| ((c.row, c.col), c)).collect();
    let mut matched: Vec<Option<&Comment>> = vec![None; b.comments.len()];
    // A comment on a row that was typed over may be on one of two rows now, so
    // those that say the same come first.
    for same in [true, false] {
        for (cb, found) in b.comments.iter().zip(&mut matched).filter(|(_, found)| found.is_none()) {
            let there = |cell: (u32, u32)| other.get(&cell).is_some_and(|co| !same || co.text == cb.text);
            let cell = common.cell(cb.row, cb.col).filter(|&cell| there(cell));
            let cell = cell.or_else(|| carry.cell(cb.row, cb.col, there));
            *found = cell.and_then(|cell| other.remove(&cell));
        }
    }
    let mut out = Vec::new();
    for (cb, co) in b.comments.iter().zip(matched) {
        let Some(co) = co else {
            out.push(one_sided(id, Kind::Comment, BASE, &cell_name(cb.row, cb.col), at(cb)));
            continue;
        };
        let mut properties = Vec::new();
        if cb.text != co.text {
            properties.push(Property::new("text", cb.text.as_str(), co.text.as_str()));
        }
        if cb.author != co.author {
            properties.push(Property::new("author", Arc::clone(&cb.author), Arc::clone(&co.author)));
        }
        if cb.resolved != co.resolved {
            let [base, other] = [cb, co].map(|c| if c.resolved { "yes" } else { "no" });
            properties.push(Property::new("resolved", base, other));
        }
        if !properties.is_empty() {
            let id = format!("{id}:comment:{}:{}", cell_name(cb.row, cb.col), cell_name(co.row, co.col));
            let mut c = change(id, Kind::Comment, Status::Changed, Some(at(cb)), Some(at(co)));
            c.properties = properties;
            out.push(c);
        }
    }
    out.extend(other.values().map(|co| one_sided(id, Kind::Comment, OTHER, &cell_name(co.row, co.col), at(co))));
    out
}

/// The ranges of a sheet's objects, each list of ranges once.
pub fn object_ranges(sheet: &Sheet) -> Vec<Range> {
    let rules = [&sheet.validations, &sheet.conditional_formats, &sheet.hyperlinks];
    let rules = rules.into_iter().flat_map(|rules| sharing_ranges(rules).flat_map(|rules| rules[0].ranges.iter()));
    let comments = sheet.comments.iter().map(|c| Range::cell(c.row, c.col));
    let tables = sheet.tables.iter().map(|table| table.range);
    sheet.merges.iter().chain(rules).copied().chain(comments).chain(tables).collect()
}

/// Every non-cell change of one sheet pair, given how its rows and columns
/// were paired, and its tables.
pub fn sheet_object_changes(
    id: &str,
    b: &Sheet,
    o: &Sheet,
    (rows, cols): (&Axis, &Axis),
    tables: &[(usize, usize)],
    carry: Carry<'_>,
    styles: &mut StylePairs,
) -> Vec<Change> {
    let Ways { to, back } = carry.this;
    let mut out = format_changes(id, b, o, carry.this, styles);
    let (base, other) = (&b.layout, &o.layout);
    out.extend(layout_changes(id, Kind::Row, &base.rows, &other.rows, &to.rows, &back.rows, styles));
    out.extend(layout_changes(id, Kind::Column, &base.cols, &other.cols, &to.cols, &back.cols, styles));
    let ranges = [b, o].map(object_ranges);
    if ranges.iter().any(|ranges| !ranges.is_empty()) {
        let common = Common::new(rows, cols, [&ranges[BASE], &ranges[OTHER]]);
        out.extend(merge_changes(id, b, o, &common));
        out.extend(comment_changes(id, b, o, carry, &common));
        for (kind, base, other) in [
            (Kind::Validation, &b.validations, &o.validations),
            (Kind::ConditionalFormat, &b.conditional_formats, &o.conditional_formats),
            (Kind::Hyperlink, &b.hyperlinks, &o.hyperlinks),
        ] {
            out.extend(rule_changes(id, kind, [base, other], carry, &common));
        }
        out.extend(crate::tables::changes(id, [b, o], tables, carry, &common));
    }
    let visibility = |s: &Sheet| format!("{:?}", s.visibility).to_lowercase();
    let protection = |s: &Sheet| match s.protection.as_deref() {
        None => "none".to_owned(),
        Some([]) => "on".to_owned(),
        Some(allowed) => format!("on, allowing {}", allowed.join(", ")),
    };
    for (name, was, now) in [("visibility", visibility(b), visibility(o)), ("protection", protection(b), protection(o))]
    {
        if was != now {
            let mut c = change(format!("{id}:sheet:{name}"), Kind::Sheet, Status::Changed, None, None);
            c.properties = vec![Property::new(name, was, now)];
            out.push(c);
        }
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
