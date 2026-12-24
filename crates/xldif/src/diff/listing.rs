//! What a command prints from a comparison: the [`Listing`] a filter and a
//! limit choose, and the [`Overview`] that counts changes by sheet and kind
//! without listing them.
//!
//! A limit is shared across buckets, one for each sheet's (and the
//! workbook's) changes of one kind, by [`fair_shares`] with the most material
//! kinds first ([`MATERIALITY`]), so one busy sheet cannot crowd every other
//! sheet and the workbook objects out of the listing. Inside a bucket the
//! first changes in document order are kept, and the listing keeps the
//! comparison's order.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{Change, Comparison, Kind, SheetComparison, Side, Status, Summary, summarize};

/// Changes by kind (`value`, `formula`, ...), with value changes on cells a
/// formula fills counted apart as `valueComputed`, the key `omitted` uses
/// for them.
pub type Counts = BTreeMap<&'static str, usize>;

/// Kinds of change from the most material to the least: the order a limit
/// favours them in and text views count them in. `(Kind::Value, true)` is a
/// value change on a cell a formula fills, which matters less than a typed
/// one and more than an object.
pub const MATERIALITY: [(Kind, bool); 16] = [
    (Kind::Formula, false),
    (Kind::ExternalLink, false),
    (Kind::Name, false),
    (Kind::Sheet, false),
    (Kind::Row, false),
    (Kind::Column, false),
    (Kind::Value, false),
    (Kind::Value, true),
    (Kind::Table, false),
    (Kind::Comment, false),
    (Kind::Validation, false),
    (Kind::ConditionalFormat, false),
    (Kind::Merge, false),
    (Kind::Hyperlink, false),
    (Kind::Theme, false),
    (Kind::Format, false),
];

/// The key [`Counts`] counts a change of `kind` under; `computed` marks a
/// value change on a cell a formula fills.
pub const fn count_key(kind: Kind, computed: bool) -> &'static str {
    if computed && matches!(kind, Kind::Value) { "valueComputed" } else { kind.as_str() }
}

/// A change's place in [`MATERIALITY`].
fn materiality(change: &Change) -> usize {
    let key = (change.kind, change.kind == Kind::Value && change.computed);
    MATERIALITY.iter().position(|m| *m == key).expect("every kind has a place in MATERIALITY")
}

pub(super) fn counts(changes: &[Change]) -> Counts {
    let mut out = Counts::new();
    for c in changes {
        *out.entry(count_key(c.kind, c.computed)).or_default() += 1;
    }
    out
}

/// How many items of each bucket to keep, `limit` in all.
///
/// `sizes` are the buckets' sizes in priority order. Every bucket gets an
/// equal share of the limit; what a bucket smaller than its share leaves is
/// shared again among the others (water-filling). What is left after that,
/// fewer items than there are buckets wanting more, goes one at a time to
/// the earliest of them; so when `limit` is smaller than the number of
/// buckets, the first `limit` buckets get one each.
pub fn fair_shares(sizes: &[usize], limit: usize) -> Vec<usize> {
    let mut ascending = sizes.to_vec();
    ascending.sort_unstable();
    // The level every bucket is filled to, and what the level leaves over.
    let (mut level, mut left, mut wanting) = (0, limit, sizes.len());
    for size in ascending {
        // Raising every bucket still wanting more to this one's size.
        let cost = (size - level).saturating_mul(wanting);
        if cost > left {
            level += left / wanting;
            left %= wanting;
            break;
        }
        left -= cost;
        level = size;
        wanting -= 1;
    }
    sizes
        .iter()
        .map(|&size| {
            let extra = usize::from(size > level && left > 0);
            left -= extra;
            size.min(level) + extra
        })
        .collect()
}

/// What to list from a comparison; the summary counts everything except
/// what `without_formatting` leaves out.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Leave formatting out as if it were not compared: changes that
    /// [`Change::is_formatting`] are dropped from the listing and the
    /// summary, and a sheet whose only changes they were is the same.
    pub without_formatting: bool,
    /// Leave value changes a formula produced ([`Change::computed`]) out of
    /// the listing. Unlike formatting they were compared: the summary
    /// still counts them, and `omitted` counts them as `valueComputed`.
    pub without_computed: bool,
    /// Only the sheet with this name on either side.
    pub sheet: Option<String>,
    /// Only these kinds; empty means all.
    pub kinds: Vec<Kind>,
    /// At most this many changes in total, shared across sheets and kinds
    /// by [`fair_shares`]; `None` lists all.
    pub limit: Option<usize>,
    /// Also list sheets that are the same.
    pub all: bool,
}

impl Filter {
    fn names(&self, sheet: &SheetComparison) -> bool {
        self.sheet.as_ref().is_none_or(|n| Some(n) == sheet.base.as_ref() || Some(n) == sheet.other.as_ref())
    }

    /// The change is of a kind asked for, on a sheet asked for (`named`).
    fn asks(&self, named: bool, change: &Change) -> bool {
        named && (self.kinds.is_empty() || self.kinds.contains(&change.kind))
    }

    /// Asked for, and not a computed value left out.
    fn wants(&self, named: bool, change: &Change) -> bool {
        self.asks(named, change) && !(self.without_computed && change.computed)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub base: Side,
    pub other: Side,
    pub summary: Summary,
    /// Whether formatting was compared; when false, `summary.format` is 0
    /// and no row or column changes only by its size or style.
    pub formats_compared: bool,
    /// Whether value changes a formula produced are listed; when false,
    /// `summary.valueComputed` still counts them.
    pub computed_listed: bool,
    /// Changes listed below.
    pub listed: usize,
    /// Changes left out by the filter or limit, by sheet name and the key
    /// [`Counts`] uses (computed values as `valueComputed`, whatever left
    /// them out), so for each key a sheet's listed changes plus its omitted
    /// ones are its count.
    pub omitted: BTreeMap<String, BTreeMap<&'static str, usize>>,
    /// Of the omitted computed values, those only `without_computed` left
    /// out: what `--computed` would add, the limit permitting. Text views
    /// name them apart; JSON readers have `computedListed`.
    #[serde(skip)]
    pub computed_unlisted: usize,
    /// Of the omitted changes, those that only the limit left out, by sheet id
    /// (the workbook's under an empty one) and kind, a row's or column's layout
    /// as `format`: what a report has no room for, and says.
    #[serde(skip)]
    pub over_limit: BTreeMap<String, Counts>,
    /// Every workbook-level change by kind, listed or not.
    pub object_counts: Counts,
    pub sheets: Vec<SheetComparison>,
    /// Workbook-level changes (defined names, theme); left out when
    /// `--sheet` is given.
    pub objects: Vec<Change>,
}

/// A comparison without its changes: where they are, by sheet and kind. It
/// grows with the number of sheets, not the number of changes.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub base: Side,
    pub other: Side,
    pub summary: Summary,
    pub formats_compared: bool,
    pub computed_listed: bool,
    /// Every workbook-level change by kind.
    pub object_counts: Counts,
    /// Every sheet that is not the same (every sheet with `all`), including
    /// one whose changes are all computed values.
    pub sheets: Vec<SheetOverview>,
}

/// A sheet pair as [`SheetComparison`] gives it, without its changes or its
/// alignment runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SheetOverview {
    pub id: String,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    pub renamed: bool,
    pub moved: bool,
    pub counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<AlignmentBrief>,
}

/// How a sheet pair was aligned, without its runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlignmentBrief {
    pub method: &'static str,
    pub fell_back: bool,
}

impl SheetOverview {
    fn of(sheet: &SheetComparison) -> Self {
        Self {
            id: sheet.id.clone(),
            status: sheet.status,
            base: sheet.base.clone(),
            other: sheet.other.clone(),
            renamed: sheet.renamed,
            moved: sheet.moved,
            counts: sheet.counts.clone(),
            alignment: sheet.alignment.as_ref().map(|a| AlignmentBrief { method: a.method, fell_back: a.fell_back }),
        }
    }
}

impl Comparison {
    /// The comparison as if formatting had not been compared.
    fn without_formatting(mut self) -> Self {
        for sheet in &mut self.sheets {
            sheet.changes.retain(|c| !c.is_formatting());
            sheet.counts = counts(&sheet.changes);
            if sheet.status == Status::Changed && sheet.changes.is_empty() && !sheet.renamed && !sheet.moved {
                sheet.status = Status::Same;
            }
        }
        // Formatting never touches values or formulas, nor the workbook's
        // objects, which the sheets don't count.
        let (old, new) = (&self.summary, summarize(&self.sheets));
        self.summary = Summary {
            formulas_adjusted: old.formulas_adjusted,
            value_input: old.value_input,
            value_computed: old.value_computed,
            objects: new.objects + self.objects.len(),
            ..new
        };
        self
    }

    fn compared_as(self, filter: &Filter) -> Self {
        if filter.without_formatting { self.without_formatting() } else { self }
    }

    pub fn list(self, filter: &Filter) -> Listing {
        self.compared_as(filter).list_all(filter)
    }

    /// The overview of what `filter` compares. Of its listing options only
    /// `sheet` and `all` apply: the counts cover every kind, listed or not.
    pub fn overview(self, filter: &Filter) -> Overview {
        self.compared_as(filter).overview_of(filter)
    }

    /// The listing and the overview of one filter, for a listing written to
    /// a file with its overview beside it.
    pub fn list_with_overview(self, filter: &Filter) -> (Listing, Overview) {
        let this = self.compared_as(filter);
        let overview = this.overview_of(filter);
        (this.list_all(filter), overview)
    }

    fn overview_of(&self, filter: &Filter) -> Overview {
        Overview {
            base: self.base.clone(),
            other: self.other.clone(),
            summary: self.summary.clone(),
            formats_compared: !filter.without_formatting,
            computed_listed: !filter.without_computed,
            object_counts: counts(&self.objects),
            sheets: self
                .sheets
                .iter()
                .filter(|s| filter.names(s) && (filter.all || s.status != Status::Same))
                .map(SheetOverview::of)
                .collect(),
        }
    }

    fn list_all(self, filter: &Filter) -> Listing {
        // Buckets are keyed by (materiality, place): place is the sheet's
        // index, and the workbook's objects come after every sheet within
        // their kind. Key order is the order spare items go in.
        let workbook = self.sheets.len();
        let objects_named = filter.sheet.is_none();
        let mut room: Option<BTreeMap<(usize, usize), usize>> = filter.limit.map(|limit| {
            let mut sizes: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            for (place, sheet) in self.sheets.iter().enumerate() {
                let named = filter.names(sheet);
                for c in sheet.changes.iter().filter(|c| filter.wants(named, c)) {
                    *sizes.entry((materiality(c), place)).or_default() += 1;
                }
            }
            for c in self.objects.iter().filter(|c| filter.wants(objects_named, c)) {
                *sizes.entry((materiality(c), workbook)).or_default() += 1;
            }
            let shares = fair_shares(&sizes.values().copied().collect::<Vec<_>>(), limit);
            sizes.into_keys().zip(shares).collect()
        });
        // Whether a wanted change still fits in its bucket's share.
        let mut fits = |change: &Change, place: usize| {
            let Some(room) = room.as_mut() else { return true };
            let left = room.get_mut(&(materiality(change), place)).expect("every wanted change has a bucket");
            let fits = *left > 0;
            *left -= usize::from(fits);
            fits
        };

        let (mut listed, mut computed_unlisted) = (0, 0);
        let mut over_limit: BTreeMap<String, Counts> = BTreeMap::new();
        let mut cut = |sheet: &str, change: &Change| {
            let kind = if change.is_formatting() { Kind::Format } else { change.kind };
            let counts = over_limit.entry(sheet.to_owned()).or_default();
            *counts.entry(count_key(kind, change.computed)).or_default() += 1;
        };
        let mut omitted: BTreeMap<String, BTreeMap<&'static str, usize>> = BTreeMap::new();
        let object_counts = counts(&self.objects);
        let mut sheets = Vec::new();
        for (place, mut sheet) in self.sheets.into_iter().enumerate() {
            let name = sheet.other.clone().or_else(|| sheet.base.clone()).unwrap_or_default();
            let named = filter.names(&sheet);
            let mut kept = Vec::new();
            // A sheet whose changes are all computed values left out reads
            // as the edits do: unchanged, though `omitted` counts them. Only
            // in the overview: a sheet asked for by name stays, and --kind
            // already lists changed sheets whose changes it leaves out.
            let only_computed = filter.without_computed
                && filter.sheet.is_none()
                && filter.kinds.is_empty()
                && !sheet.changes.is_empty()
                && sheet.changes.iter().all(|c| c.computed)
                && sheet.status == Status::Changed
                && !sheet.renamed
                && !sheet.moved;
            for change in std::mem::take(&mut sheet.changes) {
                // `omitted` uses the keys `counts` does, so for every sheet
                // and key what is listed plus what is omitted is the count,
                // whichever filter or the limit left a change out.
                let wanted = filter.wants(named, &change);
                if wanted && fits(&change, place) {
                    listed += 1;
                    kept.push(change);
                } else {
                    if wanted {
                        cut(&sheet.id, &change);
                    } else if filter.asks(named, &change) && filter.without_computed && change.computed {
                        computed_unlisted += 1;
                    }
                    let key = count_key(change.kind, change.computed);
                    *omitted.entry(name.clone()).or_default().entry(key).or_default() += 1;
                }
            }
            sheet.changes = kept;
            if named && (filter.all || (sheet.status != Status::Same && !only_computed)) {
                sheets.push(sheet);
            }
        }
        let mut objects = Vec::new();
        for change in self.objects {
            let wanted = filter.wants(objects_named, &change);
            if wanted && fits(&change, workbook) {
                listed += 1;
                objects.push(change);
            } else {
                if wanted {
                    cut("", &change);
                }
                let key = count_key(change.kind, change.computed);
                *omitted.entry("(workbook)".to_owned()).or_default().entry(key).or_default() += 1;
            }
        }
        Listing {
            base: self.base,
            other: self.other,
            summary: self.summary,
            formats_compared: !filter.without_formatting,
            computed_listed: !filter.without_computed,
            listed,
            omitted,
            computed_unlisted,
            over_limit,
            object_counts,
            sheets,
            objects,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, MATERIALITY, count_key, fair_shares};

    #[test]
    fn a_limit_covering_everything_keeps_everything() {
        assert_eq!(fair_shares(&[3, 0, 5], 8), [3, 0, 5]);
        assert_eq!(fair_shares(&[3, 0, 5], 100), [3, 0, 5]);
        assert_eq!(fair_shares(&[], 10), Vec::<usize>::new());
    }

    #[test]
    fn every_bucket_gets_an_equal_share() {
        assert_eq!(fair_shares(&[50, 50, 50, 50], 20), [5, 5, 5, 5]);
        // A busy first bucket no longer takes the whole limit.
        assert_eq!(fair_shares(&[1000, 40, 40], 30), [10, 10, 10]);
    }

    #[test]
    fn what_a_small_bucket_leaves_goes_to_the_others() {
        // 2 and 3 are below a share of 10; the other two split the rest.
        assert_eq!(fair_shares(&[2, 100, 3, 100], 40), [2, 18, 3, 17]);
        assert_eq!(fair_shares(&[1, 1, 1000], 10), [1, 1, 8]);
    }

    #[test]
    fn spare_items_go_to_the_earliest_buckets_still_wanting() {
        // A level of 3 uses 9; the one left goes to the first bucket.
        assert_eq!(fair_shares(&[5, 5, 5], 10), [4, 3, 3]);
        // The first bucket is full at 2, so the spare goes to the second.
        assert_eq!(fair_shares(&[2, 9, 9, 9], 9), [2, 3, 2, 2]);
    }

    #[test]
    fn a_limit_below_the_bucket_count_goes_to_the_first_buckets() {
        assert_eq!(fair_shares(&[7, 1, 9, 4], 2), [1, 1, 0, 0]);
        assert_eq!(fair_shares(&[7, 1, 9, 4], 0), [0, 0, 0, 0]);
    }

    #[test]
    fn shares_never_exceed_a_bucket_or_the_limit() {
        let sizes = [0, 1, 2, 3, 5, 8, 13, 21, 34];
        let total: usize = sizes.iter().sum();
        for limit in 0..=total + 2 {
            let shares = fair_shares(&sizes, limit);
            assert!(shares.iter().zip(&sizes).all(|(s, n)| s <= n), "{limit}: {shares:?}");
            assert_eq!(shares.iter().sum::<usize>(), limit.min(total), "{limit}: {shares:?}");
        }
    }

    #[test]
    fn materiality_names_every_kind_once() {
        for kind in Kind::ALL {
            assert_eq!(MATERIALITY.iter().filter(|m| m.0 == kind && !m.1).count(), 1, "{kind:?}");
        }
        assert_eq!(MATERIALITY[7], (Kind::Value, true));
        assert_eq!(count_key(Kind::Value, true), "valueComputed");
        assert_eq!(count_key(Kind::Formula, true), "formula");
    }
}
