//! Sequence alignment for rows and columns.
//!
//! An [`Item`] is one row or column: an optional label key and a sorted
//! multiset of content tokens. Two items are the same row or column to the
//! degree [`similarity`] says. Within each gap between anchors, the pairs
//! chosen never cross and have the greatest total similarity; the whole
//! alignment is that optimum given the anchors, not over every possible
//! pairing. A pair below [`MIN_SIMILARITY`] is made only by position (an
//! equal-sized gap under [`Options::positional_equal_gaps`], or items of one
//! `shape` with some shared evidence). Two steps find it without comparing
//! every item with every other:
//!
//! 1. **Anchors.** Items whose whole content (label and tokens) occurs
//!    exactly once on each side of a region are candidates to pair, and so
//!    are items whose label does; the longest run of candidates in order
//!    anchors, so one line that moved cannot split the rest. Of several as
//!    long, one that most often keeps its distance does: the item between
//!    two that swapped places stayed. Equal items at a region's two ends
//!    pair as well. Each anchor splits its region and the parts are searched
//!    again.
//! 2. **Gaps.** Between anchors a weighted longest-common-subsequence picks
//!    the pairs.
//!
//! What is still unpaired may have **moved** ([`Alignment::moves`]): it is the
//! same item on both sides, out of order, whether or not its content changed.
//! In turn:
//!
//! - items whose label, or whole content, occurs once in each whole input,
//!   whatever else they hold, as such items anchor where they are in order.
//!   Neither step pairs one of them with another item, which may have taken
//!   its place;
//! - items of equal content (label and tokens), found once on each side among
//!   what is unpaired;
//! - items that are each other's first choice by the tokens found once on each
//!   side among what is unpaired, similar enough to pair, and alike in at
//!   least half their tokens, so that an equal label alone does not do;
//! - an item at the same distance from a moved one on both sides, with only
//!   unpaired items between them, and similar enough to pair: it moved along.
//!
//! An item with neither label nor tokens says nothing about where it went and
//! never moves.
//!
//! A label that occurs once on each side need not be a name. It may be a
//! remark, or a category, that was put on another item. It says nothing when
//! an item that is not its namesake is as much like one of the two: each
//! other's first choice by the tokens found once on each side, and alike in at
//! least half of them, or in one place, between two items that are known to have
//! stayed. Those two pair where they are in order, as the weakest pair there can
//! be, so that names whose figures changed places stay where they are.
//!
//! A label shared by several items never pairs two of them ahead of their
//! content: rows under one label (a currency or entity column) are told
//! apart by their values in step 2.
//!
//! Step 2 compares every item of a gap with every other, which a large gap
//! cannot afford. A region with nothing unique that is too large for it is
//! split on weaker evidence first, each kind tried in turn:
//!
//! - a run of consecutive items whose contents occur once, as a run, on
//!   each side (rows that each repeat, as in a table stacked twice);
//! - a token found once on each side, which votes for the two items holding
//!   it: items that are each other's first choice, and similar enough to
//!   pair, anchor (every row edited, but not in every cell);
//! - a run of consecutive labels that occurs once on each side (sections
//!   of a schedule under names that repeat while every figure changed);
//! - failing all of those, items at the region's two ends that are similar
//!   enough to pair, taken in file order from each end until one is not
//!   (labels repeating in a cycle, with a block inserted in the middle).
//!
//! A gap still too large is searched only near its diagonal (rows mostly
//! keep their order and few come or go), and one too large even for that is
//! paired by position. Pairing from the ends, the search near the diagonal,
//! and pairing by position can each miss the best alignment, and the result
//! says when one was used.
//!
//! The result depends only on the input, never on hashing or iteration
//! order. Ties are broken by index order, so swapping the two sides need not
//! mirror the result; a caller that needs that puts the sides in a fixed
//! order first, as the comparison does.

// Index names (i, j for base and other positions) read best in this algorithm.
#![allow(clippy::many_single_char_names)]

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Pairs below this similarity are not made by similarity; only pairing by
/// position (see the module documentation) can make one.
pub const MIN_SIMILARITY: f64 = 0.5;
/// The largest region (base items × other items) step 2 takes without
/// first looking for weaker evidence to split it.
const DIRECT_GAP_WORK: usize = 1_000_000;
/// The most pairs of items the similarity pass compares in one gap: every
/// pair when the gap has no more, else those near its diagonal.
pub const MAX_GAP_WORK: usize = 4_000_000;
/// The most tokens and label characters the similarity pass compares in one
/// gap: enough for a gap of [`DIRECT_GAP_WORK`] with labels of 400
/// characters to be searched whole.
pub const MAX_GAP_TOKEN_WORK: usize = 800_000_000;
/// Lengths of the runs tried as anchors, shortest first: a short run that
/// is unique leaves the least unanchored around an edit.
const RUNS: [usize; 5] = [2, 4, 8, 16, 32];
/// The fewest spare diagonals worth searching a banded gap with; with
/// fewer the gap is paired by position.
const MIN_BAND: usize = 16;
/// How many times over the anchor search may read the whole input. Each
/// search reads its region once and regions nest, so only input built to
/// split one item at a time comes near this.
const ANCHOR_PASSES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The normalized label, when the item has one.
    pub key: Option<String>,
    /// Content tokens, sorted; equal tokens repeat.
    pub tokens: Vec<u64>,
    /// Which positions hold content (for a row: its aligned columns), as a
    /// hash; 0 when unknown. Equal-sized gaps whose items share shapes pair
    /// by position, so a row whose label alone was edited stays one row.
    pub shape: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Pair a gap of equal size by position when similarity finds nothing.
    /// Suits columns, whose headers often change wholesale between periods.
    pub positional_equal_gaps: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Alignment {
    /// Ordered, non-crossing `(base, other)` index pairs.
    pub pairs: Vec<(usize, usize)>,
    /// Items that moved: `(base, other)`, outside the ordered pairs. Their
    /// content may differ too (see the module documentation).
    pub moves: Vec<(usize, usize)>,
    /// A gap exceeded the work bounds: it was searched only near its
    /// diagonal, or paired by position, and the best alignment may have
    /// been missed.
    pub fell_back: bool,
}

impl Alignment {
    /// Pairs by position: the alignment of `--align position`.
    pub fn positional(base: usize, other: usize) -> Self {
        Self { pairs: (0..base.min(other)).map(|i| (i, i)).collect(), ..Self::default() }
    }

    /// How many of the tokens found once in each whole input are in two items
    /// that this alignment pairs: which of two alignments has more to say for it.
    pub fn evidence(&self, base: &[Item], other: &[Item]) -> usize {
        fn tokens(items: &[Item]) -> impl Iterator<Item = (u64, usize)> {
            items.iter().enumerate().flat_map(|(i, it)| it.tokens.iter().map(move |&token| (token, i)))
        }
        let paired: HashSet<(usize, usize)> = self.pairs.iter().chain(&self.moves).copied().collect();
        once_on_each_side(tokens(base), tokens(other)).iter().filter(|pair| paired.contains(pair)).count()
    }
}

pub fn align(base: &[Item], other: &[Item], options: Options) -> Alignment {
    let mut out = Alignment::default();
    let keys = Keys::new(base, other);
    let mut pairs = anchors(base, other, &keys, &mut out.fell_back);
    let mut filled = Vec::new();
    for (a, b) in gaps(&pairs, base.len(), other.len()) {
        let gap = Gap { left: keys.within(0, a.clone(), &b), right: keys.within(1, b, &a), base, other, keys: &keys };
        gap.fill(options, &mut filled, &mut out.fell_back);
    }
    pairs.extend(filled);
    pairs.sort_unstable();
    out.moves = find_moves(base, other, &keys, &pairs);
    out.pairs = pairs;
    out
}

/// The unpaired regions between ordered pairs, as the items of each side.
fn gaps(pairs: &[(usize, usize)], n: usize, m: usize) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out = Vec::new();
    let (mut a, mut b) = (0, 0);
    for &(i, j) in pairs.iter().chain(std::iter::once(&(n, m))) {
        if i > a || j > b {
            out.push((a..i, b..j));
        }
        (a, b) = (i + 1, j + 1);
    }
    out
}

/// A deterministic 64-bit FNV-1a hash.
pub fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Hashes of what the items of each side say.
struct Keys {
    /// Each item's label and tokens together; `None` for an item with neither.
    content: [Vec<Option<u64>>; 2],
    /// Each item's label, when it has one that may say which item it is: not
    /// one that was put on another item, or took the place of such a label.
    label: [Vec<Option<u64>>; 2],
    /// Each item's counterpart, when its content, or such a label, occurs once
    /// in each whole input.
    known: [Vec<Option<usize>>; 2],
    /// Each base item's counterpart by the rest of what it holds, when its
    /// label went to another item or came from one ([`relabelled`]).
    relabelled: Vec<Option<usize>>,
}

impl Keys {
    fn new(base: &[Item], other: &[Item]) -> Self {
        let content = |it: &Item| {
            (it.key.is_some() || !it.tokens.is_empty()).then(|| {
                let tokens: Vec<u8> = it.tokens.iter().flat_map(|t| t.to_le_bytes()).collect();
                fnv(&[it.key.as_deref().unwrap_or("").as_bytes(), &[u8::from(it.key.is_some())], &tokens])
            })
        };
        let label = |it: &Item| it.key.as_deref().map(|k| fnv(&[k.as_bytes()]));
        let content = [base, other].map(|items| items.iter().map(content).collect::<Vec<_>>());
        let mut label = [base, other].map(|items| items.iter().map(label).collect::<Vec<_>>());
        let once =
            |keys: &[Vec<Option<u64>>; 2]| once_on_each_side(keyed(&keys[0], |_| true), keyed(&keys[1], |_| true));
        let mut known = [vec![None; base.len()], vec![None; other.len()]];
        for (i, j) in once(&content) {
            (known[0][i], known[1][j]) = (Some(j), Some(i));
        }
        let mut named = once(&label);
        named.retain(|&(i, _)| known[0][i].is_none());
        let alike = relabelled(base, other, &label, &named, &known);
        for (label, alike) in label.iter_mut().zip(&alike) {
            for (label, _) in label.iter_mut().zip(alike).filter(|(_, alike)| alike.is_some()) {
                *label = None;
            }
        }
        for (i, j) in named {
            if label[0][i].is_some() && label[1][j].is_some() {
                (known[0][i], known[1][j]) = (Some(j), Some(i));
            } else {
                (label[0][i], label[1][j]) = (None, None);
            }
        }
        let [relabelled, _] = alike;
        Self { content, label, known, relabelled }
    }

    /// An item with a known counterpart pairs with that one or with none: in
    /// its own place there may be another item by now, which only looks like
    /// it.
    fn may_pair(&self, i: usize, j: usize) -> bool {
        self.known[0][i].is_none_or(|known| known == j) && self.known[1][j].is_none_or(|known| known == i)
    }

    /// Those of `items` on one side whose counterpart is not known.
    fn unknown(&self, side: usize, items: Range<usize>) -> impl Iterator<Item = usize> {
        items.filter(move |&i| self.known[side][i].is_none())
    }

    /// Those of `items` on one side whose counterpart, when it is known, is
    /// among `there` on the other: the ones a gap can still pair.
    fn within(&self, side: usize, items: Range<usize>, there: &Range<usize>) -> Vec<usize> {
        items.filter(|&i| self.known[side][i].is_none_or(|j| there.contains(&j))).collect()
    }
}

/// For each item whose label was put on another, or that got the label of
/// another, the item that is like it in the rest: a row whose remark, or whose
/// category, went to another row. `named` are the pairs with one label, found
/// once on each side, and other content, and `known` the counterparts by
/// content.
///
/// Two items are alike when at least half their tokens are the same, a share
/// no smaller than with the namesake of either, and they are each other's
/// first choice by the tokens found once in each whole input. Tokens found once
/// among the items without an equal one will do where one of the two has no
/// name of its own: it has no label, or one that others share. Where the items
/// before and after such two are known to be each other's, the two are in one
/// place, and any token in common will do.
fn relabelled(
    base: &[Item],
    other: &[Item],
    label: &[Vec<Option<u64>>; 2],
    named: &[(usize, usize)],
    known: &[Vec<Option<usize>>; 2],
) -> [Vec<Option<usize>>; 2] {
    let mut namesake = [vec![None; base.len()], vec![None; other.len()]];
    let mut found = namesake.clone();
    if named.is_empty() {
        return found;
    }
    for &(i, j) in named {
        (namesake[0][i], namesake[1][j]) = (Some(j), Some(i));
    }
    let alike = |i: usize, j: usize, least: f64| {
        let share = jaccard(&base[i], &other[j]);
        let namesakes = [namesake[0][i].map(|j| (i, j)), namesake[1][j].map(|i| (i, j))];
        // Under two labels one token is not enough: a line number, say, which
        // goes to the next name when a line is inserted.
        let labels = usize::from(base[i].key.is_some() && other[j].key.is_some());
        share >= least
            && common(&base[i].tokens, &other[j].tokens) > labels
            && namesakes != [None, None]
            && namesakes.into_iter().flatten().all(|(i, j)| share >= jaccard(&base[i], &other[j]))
    };
    let counts = [0, 1].map(|side| {
        let mut counts: HashMap<u64, usize> = HashMap::new();
        keyed(&label[side], |_| true).for_each(|(k, _)| *counts.entry(k).or_default() += 1);
        counts
    });
    let is_name = |side: usize, i: usize| label[side][i].is_some_and(|k| counts[side][&k] == 1);
    let by_name = |i: usize, j: usize| namesake[0][i] == Some(j);
    let unmatched = |side: usize| (0..known[side].len()).filter(move |&i| known[side][i].is_none());
    let certain = first_choices(base, other, 0..base.len(), 0..other.len(), by_name);
    let likely = first_choices(base, other, unmatched(0), unmatched(1), by_name);
    // The item that stands where this one stood: between the same two.
    let in_place = |side: usize, at: usize| {
        let beside = |at: Option<usize>| known[side].get(at?).copied().flatten();
        let (before, after) = (beside(at.checked_sub(1))?, beside(Some(at + 1))?);
        (after == before + 2 && known[1 - side][before + 1].is_none()).then_some(before + 1)
    };
    let placed = named.iter().flat_map(|&(i, j)| {
        [in_place(0, i).map(|there| (i, there)), in_place(1, j).map(|there| (there, j))].into_iter().flatten()
    });
    let placed = placed.filter(|&(i, j)| !by_name(i, j)).map(|pair| (pair, 0.0));
    let nameless = likely.into_iter().map(|pair| (pair, MIN_SIMILARITY)).chain(placed);
    let nameless = nameless.filter(|&((i, j), _)| !(is_name(0, i) && is_name(1, j)));
    for ((i, j), least) in certain.into_iter().map(|pair| (pair, MIN_SIMILARITY)).chain(nameless) {
        if found[0][i].is_none() && found[1][j].is_none() && alike(i, j, least) {
            (found[0][i], found[1][j]) = (Some(j), Some(i));
        }
    }
    found
}

/// The items at which `keep` holds that have a key, by key.
fn keyed(keys: &[Option<u64>], keep: impl Fn(usize) -> bool) -> impl Iterator<Item = (u64, usize)> {
    keys.iter().enumerate().filter_map(move |(i, k)| k.filter(|_| keep(i)).map(|k| (k, i)))
}

/// Step 1: the pairs certain enough to split the input before any
/// similarity is computed, in order. `fell_back` is set when a region too
/// large for step 2, with nothing else to go on, was paired from its ends.
fn anchors(base: &[Item], other: &[Item], keys: &Keys, fell_back: &mut bool) -> Vec<(usize, usize)> {
    let ([a, b], [la, lb]) = (&keys.content, &keys.label);
    let same = |i: usize, j: usize| a[i].is_some() && a[i] == b[j];
    let unique = |keys: (&[Option<u64>], &[Option<u64>]), (alo, ahi, blo, bhi): (usize, usize, usize, usize)| {
        once_on_each_side(
            (alo..ahi).filter_map(|i| keys.0[i].map(|k| (k, i))),
            (blo..bhi).filter_map(|j| keys.1[j].map(|k| (k, j))),
        )
    };
    let size = |items: &[Item]| items.iter().map(|it| it.tokens.len() + 1).sum::<usize>();
    let mut budget = ANCHOR_PASSES.saturating_mul(size(base) + size(other));
    let mut spend = |cost: usize| {
        let affordable = cost <= budget;
        budget = budget.saturating_sub(cost);
        affordable
    };
    let mut pairs = Vec::new();
    let mut regions = vec![(0, base.len(), 0, other.len())];
    while let Some((mut alo, mut ahi, mut blo, mut bhi)) = regions.pop() {
        // Equal items at the two ends belong to some best alignment: any
        // other partner for either could be exchanged for this one at no loss.
        while alo < ahi && blo < bhi && same(alo, blo) {
            pairs.push((alo, blo));
            alo += 1;
            blo += 1;
        }
        while alo < ahi && blo < bhi && same(ahi - 1, bhi - 1) {
            pairs.push((ahi - 1, bhi - 1));
            ahi -= 1;
            bhi -= 1;
        }
        if alo == ahi || blo == bhi || !spend(ahi - alo + bhi - blo) {
            continue;
        }
        // An item unique by content and by label names one pair both ways
        // (its partner carries the same label), so the candidates never
        // offer one item two partners. Taking the longest run of them all,
        // not of the content pairs first, keeps one unchanged line that
        // moved from anchoring across every line it passed.
        let region = (alo, ahi, blo, bhi);
        let by_content = unique((a, b), region);
        let mut candidates = by_content.clone();
        candidates.extend(unique((la, lb), region));
        candidates.sort_unstable();
        candidates.dedup();
        let mut found = in_order(&candidates);
        if candidates.len() > by_content.len() {
            // A label is weaker evidence than equal content. Anchoring on
            // one must not cost more equal rows than it gains pairs: an
            // edited line that moved across rows that repeat unchanged
            // would otherwise keep every one of them from pairing.
            let by_content = in_order(&by_content);
            let worth = |anchors: &[(usize, usize)]| anchors.len() + equal_left((a, b), region, anchors);
            if worth(&by_content) > worth(&found) {
                found = by_content;
            }
        }
        let (n, m) = (ahi - alo, bhi - blo);
        let large = n.saturating_mul(m) > DIRECT_GAP_WORK.min(full_search(&base[alo..ahi], &other[blo..bhi]));
        if found.is_empty() && large {
            let runs = |keys: (&[Option<u64>], &[Option<u64>]), spend: &mut dyn FnMut(usize) -> bool| {
                RUNS.iter()
                    .filter(|&&k| k <= n.min(m))
                    .map_while(|&k| spend((n + m) * k).then(|| run_anchors(keys, region, k)))
                    .find(|found| !found.is_empty())
                    .unwrap_or_default()
            };
            found = runs((a, b), &mut spend);
            if found.is_empty() && spend(size(&base[alo..ahi]) + size(&other[blo..bhi])) {
                let (left, right) = (keys.unknown(0, alo..ahi), keys.unknown(1, blo..bhi));
                let mut chosen = first_choices(base, other, left, right, |_, _| false);
                chosen.retain(|&(i, j)| similarity(&base[i], &other[j]) >= MIN_SIMILARITY);
                found = in_order(&chosen);
            }
            if found.is_empty() {
                found = runs((la, lb), &mut spend);
            }
            if found.is_empty() && spend(n + m) {
                // Nothing places any item. Rows in a large table mostly keep
                // their order, so the two ends are paired in file order for
                // as long as the items there could be the same item, and
                // what is left between them is searched again.
                let similar =
                    |i: usize, j: usize| keys.may_pair(i, j) && similarity(&base[i], &other[j]) >= MIN_SIMILARITY;
                let before = (alo, ahi);
                while alo < ahi && blo < bhi && similar(alo, blo) {
                    pairs.push((alo, blo));
                    alo += 1;
                    blo += 1;
                }
                while alo < ahi && blo < bhi && similar(ahi - 1, bhi - 1) {
                    pairs.push((ahi - 1, bhi - 1));
                    ahi -= 1;
                    bhi -= 1;
                }
                if (alo, ahi) != before {
                    *fell_back = true;
                    regions.push((alo, ahi, blo, bhi));
                }
                continue;
            }
        }
        if found.is_empty() {
            continue;
        }
        let (mut x, mut y) = (alo, blo);
        for &(i, j) in &found {
            regions.push((x, i, y, j));
            (x, y) = (i + 1, j + 1);
        }
        regions.push((x, ahi, y, bhi));
        pairs.extend(found);
    }
    pairs.sort_unstable();
    pairs
}

/// `(base index, other index)` for every key that occurs exactly once among
/// `base` and once among `other`, sorted.
fn once_on_each_side(
    base: impl Iterator<Item = (u64, usize)>,
    other: impl Iterator<Item = (u64, usize)>,
) -> Vec<(usize, usize)> {
    // key → (count in base, its last index there, the same for other)
    let mut seen: HashMap<u64, (usize, usize, usize, usize)> = HashMap::new();
    for (k, i) in base {
        let e = seen.entry(k).or_default();
        e.0 += 1;
        e.1 = i;
    }
    for (k, j) in other {
        if let Some(e) = seen.get_mut(&k) {
            e.2 += 1;
            e.3 = j;
        }
    }
    let mut found: Vec<(usize, usize)> =
        seen.into_values().filter(|e| e.0 == 1 && e.2 == 1).map(|e| (e.1, e.3)).collect();
    found.sort_unstable();
    found
}

/// Anchors on runs of `k` consecutive keys that occur once, as a run, on
/// each side of the region: the items the two runs start at. Keys that
/// repeat say little one at a time, but a run of them in an order found
/// nowhere else places its items. An item without a key breaks a run.
fn run_anchors(
    (a, b): (&[Option<u64>], &[Option<u64>]),
    (alo, ahi, blo, bhi): (usize, usize, usize, usize),
    k: usize,
) -> Vec<(usize, usize)> {
    let runs = |keys: &[Option<u64>], lo: usize, hi: usize| -> Vec<(u64, usize)> {
        (lo..(hi + 1).saturating_sub(k))
            .filter_map(|i| {
                let mut h = 0u64;
                for key in &keys[i..i + k] {
                    h = fnv(&[&h.to_le_bytes(), &(*key)?.to_le_bytes()]);
                }
                Some((h, i))
            })
            .collect()
    };
    in_order(&once_on_each_side(runs(a, alo, ahi).into_iter(), runs(b, blo, bhi).into_iter()))
}

/// How many items could still pair with an equal one once `anchors` have
/// split the region: equal keys counted gap by gap, whatever their order.
fn equal_left(
    (a, b): (&[Option<u64>], &[Option<u64>]),
    (alo, ahi, blo, bhi): (usize, usize, usize, usize),
    anchors: &[(usize, usize)],
) -> usize {
    let mut total = 0;
    let (mut x, mut y) = (alo, blo);
    for &(i, j) in anchors.iter().chain(std::iter::once(&(ahi, bhi))) {
        let mut counts: HashMap<u64, usize> = HashMap::new();
        for key in a[x..i].iter().flatten() {
            *counts.entry(*key).or_default() += 1;
        }
        for key in b[y..j].iter().flatten() {
            if let Some(count) = counts.get_mut(key).filter(|c| **c > 0) {
                *count -= 1;
                total += 1;
            }
        }
        (x, y) = (i + 1, j + 1);
    }
    total
}

/// How many pairs of items the similarity pass may compare in one gap.
/// Each comparison merges two token lists and, when both have labels,
/// two label bigram lists, so a pair costs itself plus an average item's
/// tokens and label length on each side.
fn full_search<T: Borrow<Item>>(base: &[T], other: &[T]) -> usize {
    let label = |it: &Item| it.key.as_ref().map_or(0, |key| key.chars().count());
    let size = |items: &[T]| items.iter().map(T::borrow).map(|it| it.tokens.len() + label(it)).sum::<usize>();
    let per_pair = 1 + size(base).div_ceil(base.len().max(1)) + size(other).div_ceil(other.len().max(1));
    MAX_GAP_WORK.min(MAX_GAP_TOKEN_WORK / per_pair)
}

/// The longest run of `pairs` (sorted, no index repeated) that is in order
/// on both sides.
fn in_order(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let order: Vec<usize> = pairs.iter().map(|p| p.1).collect();
    longest_increasing(&order).into_iter().map(|k| pairs[k]).collect()
}

/// Items that are each other's first choice, among the items of each side at
/// `left` and `right`, both in order: a token that occurs once on each side is
/// one vote for the two items holding it, and two items are chosen when each
/// has more votes for the other than for any third item, but for the pairs that
/// `out` leaves out. This finds the counterparts of edited items without
/// comparing every item with every other.
fn first_choices(
    base: &[Item],
    other: &[Item],
    left: impl Iterator<Item = usize>,
    right: impl Iterator<Item = usize>,
    out: impl Fn(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let votes = once_on_each_side(
        left.flat_map(|i| base[i].tokens.iter().map(move |&k| (k, i))),
        right.flat_map(|j| other[j].tokens.iter().map(move |&k| (k, j))),
    );
    // (base index, other index, votes), sorted.
    let mut tally: Vec<(usize, usize, usize)> = Vec::new();
    for (i, j) in votes {
        match tally.last_mut() {
            Some(t) if (t.0, t.1) == (i, j) => t.2 += 1,
            _ => tally.push((i, j, 1)),
        }
    }
    tally.retain(|&(i, j, _)| !out(i, j));
    // Each item's most votes for one partner, and how many partners have that many.
    let lead = |lead: &mut (usize, usize), votes: usize| match votes.cmp(&lead.0) {
        std::cmp::Ordering::Greater => *lead = (votes, 1),
        std::cmp::Ordering::Equal => lead.1 += 1,
        std::cmp::Ordering::Less => {}
    };
    let mut lead_base: HashMap<usize, (usize, usize)> = HashMap::new();
    let mut lead_other: HashMap<usize, (usize, usize)> = HashMap::new();
    for &(i, j, votes) in &tally {
        lead(lead_base.entry(i).or_default(), votes);
        lead(lead_other.entry(j).or_default(), votes);
    }
    tally
        .iter()
        .filter(|&&(i, j, votes)| lead_base[&i] == (votes, 1) && lead_other[&j] == (votes, 1))
        .map(|&(i, j, _)| (i, j))
        .collect()
}

/// Positions of one longest strictly increasing subsequence of `seq`. Of
/// several as long, one that most often keeps its distance: where two items
/// swap places around a third, the third is the one that stayed.
///
/// The distance is from an item's position to the rank of its value. An item
/// keeps it when it is as far from its place as the item before it in the
/// subsequence, and a first or last one when it is in its place.
pub fn longest_increasing(seq: &[usize]) -> Vec<usize> {
    let mut values = seq.to_vec();
    values.sort_unstable();
    values.dedup();
    let n = seq.len();
    // Item `i` is `seq[i - 1]`, item 0 stands before them all, and item
    // `n + 1` after. For each, the best subsequence that ends there: its
    // length, how often it keeps its distance, and the item before.
    let mut best = vec![(0, 0)];
    let mut before = vec![0];
    // The last item at each distance: it follows every earlier one there.
    let mut along = vec![0; n + values.len() + 1];
    // A Fenwick tree over the ranks: the best item among those each node covers.
    let mut tree = vec![0; values.len() + 2];
    for i in 1..=n + 1 {
        let rank = 1 + seq.get(i - 1).map_or(values.len(), |x| values.partition_point(|v| v < x));
        let distance = rank + n - i;
        let mut last = along[distance];
        let mut run = (best[last].0, best[last].1 + usize::from(last > 0 || rank == i));
        let mut node = rank - 1;
        while node > 0 {
            if best[tree[node]] > run {
                (last, run) = (tree[node], best[tree[node]]);
            }
            node &= node - 1;
        }
        best.push((run.0 + 1, run.1));
        before.push(last);
        along[distance] = i;
        node = rank;
        while node < tree.len() {
            if best[tree[node]] <= best[i] {
                tree[node] = i;
            }
            node += node & node.wrapping_neg();
        }
    }
    let mut keep = Vec::with_capacity(best[n + 1].0 - 1);
    let mut at = before[n + 1];
    while at > 0 {
        keep.push(at - 1);
        at = before[at];
    }
    keep.reverse();
    keep
}

/// A label's sorted character bigrams, for Dice similarity.
fn bigrams(s: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = s.chars().collect();
    let mut g: Vec<(char, char)> = chars.windows(2).map(|w| (w[0], w[1])).collect();
    g.sort_unstable();
    g
}

/// Bigram Dice similarity of two labels' bigrams, 0..=1.
fn dice(ga: &[(char, char)], gb: &[(char, char)]) -> f64 {
    if ga.is_empty() || gb.is_empty() {
        return 0.0;
    }
    2.0 * common(ga, gb) as f64 / (ga.len() + gb.len()) as f64
}

/// The size of the multiset intersection of two sorted slices.
fn common<T: Ord>(a: &[T], b: &[T]) -> usize {
    let (mut i, mut j, mut n) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                n += 1;
                i += 1;
                j += 1;
            }
        }
    }
    n
}

/// The share of two items' tokens that both have, 0..=1.
fn jaccard(a: &Item, b: &Item) -> f64 {
    let all = a.tokens.len() + b.tokens.len();
    if all == 0 {
        return 0.0;
    }
    let shared = common(&a.tokens, &b.tokens);
    shared as f64 / (all - shared) as f64
}

/// Token Jaccard averaged with label likeness when both have labels;
/// `grams` are the labels' bigrams (empty without a label).
fn similarity_with(a: &Item, ga: &[(char, char)], b: &Item, gb: &[(char, char)]) -> f64 {
    let tokens = jaccard(a, b);
    match (&a.key, &b.key) {
        (Some(ka), Some(kb)) => {
            let label = if ka == kb { 1.0 } else { dice(ga, gb) };
            0.5 * label + 0.5 * tokens
        }
        _ => tokens,
    }
}

/// How alike two items are, 0..=1: token Jaccard, averaged with label
/// likeness when both have labels.
pub fn similarity(a: &Item, b: &Item) -> f64 {
    let grams = |it: &Item| it.key.as_deref().map(bigrams).unwrap_or_default();
    similarity_with(a, &grams(a), b, &grams(b))
}

/// Labels this alike count as evidence that two same-layout rows are one
/// row edited, not a row replaced by an unrelated one.
const MIN_LABEL_EVIDENCE: f64 = 0.25;

/// What one gap may pair: the items of each side in order, without those
/// whose counterpart is known to be elsewhere.
struct Gap<'a> {
    base: &'a [Item],
    other: &'a [Item],
    keys: &'a Keys,
    left: Vec<usize>,
    right: Vec<usize>,
}

impl Gap<'_> {
    /// Pairs the gap's items by similarity, without crossing, maximizing
    /// total similarity (weighted LCS). Ties prefer the earlier base item.
    ///
    /// A gap too large to compare every item with every other is searched
    /// only near its diagonal. An alignment that inserts or deletes more than
    /// the band allows in one place is out of reach, and nothing found inside
    /// the band can show that a better one lies outside it, so `fell_back` is
    /// set whenever the band is used.
    fn fill(&self, options: Options, out: &mut Vec<(usize, usize)>, fell_back: &mut bool) {
        let Self { base, other, keys, left, right } = self;
        let (n, m) = (left.len(), right.len());
        if n == 0 || m == 0 {
            return;
        }
        let a: Vec<&Item> = left.iter().map(|&i| &base[i]).collect();
        let b: Vec<&Item> = right.iter().map(|&j| &other[j]).collect();
        let may_pair = |i: usize, j: usize| keys.may_pair(left[i], right[j]);
        let cells = full_search(&a, &b);
        // Diagonals are `other index - base index`. The two corners sit on 0
        // and `m - n`; a band keeps `spare` more on each side of those.
        let (n_, m_) = (n.cast_signed(), m.cast_signed());
        let band = if n.saturating_mul(m) <= cells {
            None
        } else {
            match (cells / n).checked_sub(n.abs_diff(m) + 1).map(|free| free / 2) {
                Some(spare) if spare >= MIN_BAND => Some(spare.cast_signed()),
                _ => {
                    *fell_back = true;
                    out.extend((0..n.min(m)).filter(|&k| may_pair(k, k)).map(|k| (left[k], right[k])));
                    return;
                }
            }
        };
        let (dmin, dmax) = match band {
            None => (-n_, m_),
            Some(spare) => (0.min(m_ - n_) - spare, 0.max(m_ - n_) + spare),
        };
        // Row `i` of the score table holds columns `first(i)..=last(i)`.
        let first = |i: usize| (i.cast_signed() + dmin).max(0).cast_unsigned();
        let last = |i: usize| (i.cast_signed() + dmax).min(m_).cast_unsigned();
        let mut start = Vec::with_capacity(n + 2);
        start.push(0);
        for i in 0..=n {
            start.push(start[i] + last(i) + 1 - first(i));
        }
        let mut score = vec![0.0f64; start[n + 1]];
        let at = |score: &[f64], i: usize, j: usize| {
            if j < first(i) || j > last(i) { f64::NEG_INFINITY } else { score[start[i] + j - first(i)] }
        };
        let grams = |items: &[&Item]| -> Vec<Vec<(char, char)>> {
            items.iter().map(|it| it.key.as_deref().map(bigrams).unwrap_or_default()).collect()
        };
        let (ga, gb) = (grams(&a), grams(&b));
        let sim = |i: usize, j: usize| {
            if !may_pair(i, j) {
                return 0.0;
            }
            // A pair whose label went elsewhere counts as one, but for less
            // than one by label: names that swap their figures stay in place.
            let least = if keys.relabelled[left[i]] == Some(right[j]) { MIN_SIMILARITY } else { 0.0 };
            similarity_with(a[i], &ga[i], b[j], &gb[j]).max(least)
        };
        for i in 1..=n {
            for j in first(i).max(1)..=last(i) {
                let s = sim(i - 1, j - 1);
                let diag = if s >= MIN_SIMILARITY { at(&score, i - 1, j - 1) + s } else { f64::NEG_INFINITY };
                score[start[i] + j - first(i)] = at(&score, i - 1, j).max(at(&score, i, j - 1)).max(diag);
            }
        }
        *fell_back |= band.is_some();
        let mut found = Vec::new();
        let (mut i, mut j) = (n, m);
        while i > 0 && j > 0 {
            let here = at(&score, i, j);
            let s = sim(i - 1, j - 1);
            if s >= MIN_SIMILARITY && (here - (at(&score, i - 1, j - 1) + s)).abs() < 1e-12 {
                found.push((i - 1, j - 1));
                i -= 1;
                j -= 1;
            } else if (here - at(&score, i - 1, j)).abs() < 1e-12 {
                i -= 1;
            } else {
                j -= 1;
            }
        }
        // Between the pairs found, an equal-sized run left over on both sides
        // pairs by position when the options allow (columns), or when every
        // row keeps its layout and shows some sign of being the same row (a
        // shared value or a similar label): a row whose label alone was
        // edited.
        found.reverse();
        let mut positional = Vec::new();
        let (mut x, mut y) = (0, 0);
        for &(i, j) in found.iter().chain(std::iter::once(&(n, m))) {
            let over: Vec<usize> = (x..i).filter(|&i| keys.known[0][left[i]].is_none()).collect();
            let under: Vec<usize> = (y..j).filter(|&j| keys.known[1][right[j]].is_none()).collect();
            let edited_in_place = || {
                over.iter().zip(&under).all(|(&i, &j)| {
                    let evidence = common(&a[i].tokens, &b[j].tokens) > 0 || dice(&ga[i], &gb[j]) >= MIN_LABEL_EVIDENCE;
                    a[i].shape != 0 && a[i].shape == b[j].shape && evidence
                })
            };
            if over.len() == under.len() && (options.positional_equal_gaps || edited_in_place()) {
                positional.extend(over.into_iter().zip(under));
            }
            (x, y) = (i + 1, j + 1);
        }
        out.extend(found.into_iter().chain(positional).map(|(i, j)| (left[i], right[j])));
    }
}

/// The unpaired items that moved, as the module documentation defines it.
fn find_moves(base: &[Item], other: &[Item], keys: &Keys, pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    /// What is unpaired on each side, and the moves found.
    struct Left {
        base: Vec<bool>,
        other: Vec<bool>,
        moves: Vec<(usize, usize)>,
    }
    impl Left {
        fn both(&self, i: usize, j: usize) -> bool {
            self.base.get(i) == Some(&true) && self.other.get(j) == Some(&true)
        }

        fn take(&mut self, found: Vec<(usize, usize)>) {
            for (i, j) in found {
                if self.both(i, j) {
                    (self.base[i], self.other[j]) = (false, false);
                    self.moves.push((i, j));
                }
            }
        }
    }
    let mut left = Left { base: vec![true; base.len()], other: vec![true; other.len()], moves: Vec::new() };
    for &(i, j) in pairs {
        (left.base[i], left.other[j]) = (false, false);
    }
    if !left.base.contains(&true) || !left.other.contains(&true) {
        return Vec::new();
    }
    left.take(keys.known[0].iter().enumerate().filter_map(|(i, j)| Some((i, (*j)?))).collect());
    let [a, b] = &keys.content;
    left.take(once_on_each_side(keyed(a, |i| left.base[i]), keyed(b, |j| left.other[j])));
    let still = |side: &[bool]| (0..side.len()).filter(|&i| side[i]).collect::<Vec<_>>().into_iter();
    let mut chosen = first_choices(base, other, still(&left.base), still(&left.other), |_, _| false);
    chosen.retain(|&(i, j)| jaccard(&base[i], &other[j]).min(similarity(&base[i], &other[j])) >= MIN_SIMILARITY);
    left.take(chosen);
    // Each way from a moved item, as far as nothing is paired: each unpaired
    // item is passed once from above and once from below at most.
    left.moves.sort_unstable();
    for (i, j) in left.moves.clone() {
        for step in [1, -1] {
            let next = |(i, j): (usize, usize)| i.checked_add_signed(step).zip(j.checked_add_signed(step));
            let mut at = next((i, j));
            while let Some((i, j)) = at.filter(|&(i, j)| left.both(i, j)) {
                if similarity(&base[i], &other[j]) >= MIN_SIMILARITY {
                    left.take(vec![(i, j)]);
                }
                at = next((i, j));
            }
        }
    }
    left.moves.sort_unstable();
    left.moves
}

#[cfg(test)]
mod tests {
    use super::{
        Alignment, Item, MAX_GAP_TOKEN_WORK, Options, align, fnv, full_search, longest_increasing, similarity,
    };

    fn item(key: Option<&str>, tokens: &[u64]) -> Item {
        let mut tokens = tokens.to_vec();
        tokens.sort_unstable();
        Item { key: key.map(str::to_owned), tokens, shape: 0 }
    }

    fn rows(keys: &[&str]) -> Vec<Item> {
        keys.iter().enumerate().map(|(i, k)| item(Some(k), &[i as u64 + 100])).collect()
    }

    const ROWS: Options = Options { positional_equal_gaps: false };

    #[test]
    fn full_search_charges_label_length() {
        // Enough tokens per item that the token budget, not the item cap, binds.
        let tokens: Vec<u64> = (0..100).collect();
        let bare = vec![item(None, &tokens); 4];
        let short = vec![item(Some("ab"), &tokens); 4];
        let long = vec![item(Some(&"x".repeat(400)), &tokens); 4];
        assert_eq!(full_search(&bare, &bare), MAX_GAP_TOKEN_WORK / 201);
        assert_eq!(full_search(&short, &short), MAX_GAP_TOKEN_WORK / 205);
        assert_eq!(full_search(&long, &long), MAX_GAP_TOKEN_WORK / 1001);
        assert_eq!(full_search(&long, &bare), MAX_GAP_TOKEN_WORK / 601);
        // Characters, not bytes: a Korean label costs what a Latin one does.
        let korean = vec![item(Some(&"가".repeat(400)), &tokens); 4];
        assert_eq!(full_search(&korean, &korean), full_search(&long, &long));
    }

    #[test]
    fn an_inserted_row_is_one_unpaired_item() {
        let a = rows(&["cash", "receivables", "inventory", "total"]);
        let b = rows(&["cash", "receivables", "prepaid", "inventory", "total"]);
        let al = align(&a, &b, ROWS);
        assert_eq!(al.pairs, [(0, 0), (1, 1), (2, 3), (3, 4)]);
        assert!(al.moves.is_empty() && !al.fell_back);
    }

    #[test]
    fn repeated_labels_anchor_on_rare_ones() {
        // Two sections, each ending in "subtotal"; the first section loses a row.
        let a = rows(&["A", "a1", "a2", "subtotal", "B", "b1", "subtotal"]);
        let b = rows(&["A", "a1", "subtotal", "B", "b1", "subtotal"]);
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (1, 1), (3, 2), (4, 3), (5, 4), (6, 5)]);
    }

    #[test]
    fn renamed_labels_pair_by_similarity() {
        let a = vec![item(Some("cash"), &[1]), item(Some("tradereceivables"), &[2, 3]), item(Some("total"), &[9])];
        let b = vec![item(Some("cash"), &[1]), item(Some("tradereceivablesnet"), &[2, 3]), item(Some("total"), &[9])];
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn unrelated_rows_stay_unpaired_unless_positional() {
        let a = vec![item(Some("x"), &[1, 2])];
        let b = vec![item(Some("yy"), &[7, 8])];
        assert!(align(&a, &b, ROWS).pairs.is_empty());
        let cols = Options { positional_equal_gaps: true };
        assert_eq!(align(&a, &b, cols).pairs, [(0, 0)]);
    }

    #[test]
    fn equal_gaps_of_the_same_shape_pair_by_position() {
        let mut a = vec![item(Some("cash"), &[1]), item(Some("netprofit"), &[]), item(Some("total"), &[9])];
        let mut b = vec![item(Some("cash"), &[1]), item(Some("netloss"), &[]), item(Some("total"), &[9])];
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (2, 2)]);
        a[1].shape = 7;
        b[1].shape = 7;
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (1, 1), (2, 2)]);
        // The same layout alone is no evidence: an unrelated row replacing
        // another stays a deletion and an insertion.
        b[1].key = Some("goodwill".into());
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (2, 2)]);
    }

    #[test]
    fn repeated_labels_do_not_shift_rows_after_an_insertion() {
        // Every row says "krw"; their values differ. One row is inserted at the top.
        let a: Vec<Item> = (0..50).map(|i| item(Some("krw"), &[1000 + i, 2000 + i])).collect();
        let mut b = a.clone();
        b.insert(0, item(Some("krw"), &[9999]));
        let al = align(&a, &b, ROWS);
        assert_eq!(al.pairs, (0..50).map(|i| (i, i + 1)).collect::<Vec<_>>());
    }

    #[test]
    fn unlabelled_tables_anchor_on_content() {
        let a: Vec<Item> = (0..3000).map(|i| item(None, &[i, i + 10_000])).collect();
        let mut b = a.clone();
        b.insert(1500, item(None, &[77_777]));
        let al = align(&a, &b, ROWS);
        assert!(!al.fell_back);
        assert_eq!(al.pairs.len(), 3000);
        assert!(al.pairs.iter().all(|&(i, j)| j == if i < 1500 { i } else { i + 1 }));
    }

    #[test]
    fn rows_sharing_a_label_pair_by_their_values() {
        // Every row says "krw" and every row had one value edited; a row was
        // inserted among them. The label must not pair them in file order.
        // (Rows after the insertion once paired with the row above their own.)
        let a: Vec<Item> = (0..30).map(|i| item(Some("krw"), &[1000 + i, 2000 + i])).collect();
        let mut b: Vec<Item> = (0..30).map(|i| item(Some("krw"), &[1000 + i, 3000 + i])).collect();
        b.insert(10, item(Some("krw"), &[5000, 6000]));
        let al = align(&a, &b, ROWS);
        assert_eq!(al.pairs, (0..30).map(|i| (i, if i < 10 { i } else { i + 1 })).collect::<Vec<_>>());
        assert!(al.moves.is_empty());
    }

    #[test]
    fn a_large_table_with_every_row_edited_still_aligns() {
        // No row is the same on both sides and none has a label, so nothing
        // anchors on whole content, and the table is too large to compare
        // every row with every other.
        let row = |i: u64, edit: u64| item(None, &[i, 100_000 + i, 200_000 + i, 300_000 + i + edit]);
        let a: Vec<Item> = (0..2500).map(|i| row(i, 0)).collect();
        let mut b: Vec<Item> = (0..2500).map(|i| row(i, 1_000_000)).collect();
        b.insert(1200, item(None, &[77_777, 88_888]));
        let al = align(&a, &b, ROWS);
        assert!(!al.fell_back);
        assert_eq!(al.pairs, (0..2500).map(|i| (i, if i < 1200 { i } else { i + 1 })).collect::<Vec<_>>());
    }

    /// A row under one of twelve labels in a cycle: its tokens are its
    /// label cell and its value.
    fn month(i: u64, value: u64) -> Item {
        item(Some(&format!("m{}", i % 12)), &[1_000_000 + i % 12, value])
    }

    #[test]
    fn a_large_table_under_repeating_labels_pairs_from_its_ends() {
        // Labels repeat in a cycle, every value changed, and one row was
        // inserted at the top: nothing anchors, and the table is too large
        // to compare every row with every other.
        let a: Vec<Item> = (0..3000).map(|i| month(i, i)).collect();
        let mut b: Vec<Item> = (0..3000).map(|i| month(i, i + 1)).collect();
        b.insert(0, item(Some("opening"), &[]));
        let al = align(&a, &b, ROWS);
        // Right here, but pairing in file order cannot know that.
        assert!(al.fell_back);
        assert_eq!(al.pairs, (0..3000).map(|i| (i, i + 1)).collect::<Vec<_>>());
    }

    #[test]
    fn a_large_table_with_unlike_ends_is_searched_near_its_diagonal() {
        // As above, but a row was inserted in the middle and the first and
        // last rows were replaced by unrelated ones, so nothing pairs from
        // the ends either.
        let a: Vec<Item> = (0..3000).map(|i| month(i, i)).collect();
        let mut b: Vec<Item> = (0..3000).map(|i| month(i, i + 1)).collect();
        b[0] = item(Some("opening"), &[7]);
        b[2999] = item(Some("closing"), &[8]);
        b.insert(1500, item(Some("adjustment"), &[9]));
        let al = align(&a, &b, ROWS);
        assert!(al.fell_back);
        let expected: Vec<(usize, usize)> = (1..2999).map(|i| (i, if i < 1500 { i } else { i + 1 })).collect();
        assert_eq!(al.pairs, expected);
    }

    #[test]
    fn a_table_stacked_twice_anchors_on_runs_of_rows() {
        // Every row occurs twice, so none anchors alone; 700 rows went from
        // the top and 700 new ones came at the bottom, too far for a search
        // near the diagonal.
        let row = |r: u64| item(Some(&format!("m{}", r % 12)), &[1_000_000 + r % 12, 5_000 + r]);
        let a: Vec<Item> = (0..3000).map(|i| row(i % 1500)).collect();
        let mut b: Vec<Item> = a[700..].to_vec();
        b.extend((0..700).map(|k| item(Some("new"), &[900_000 + k])));
        let al = align(&a, &b, ROWS);
        assert!(!al.fell_back);
        assert_eq!(al.pairs, (700..3000).map(|i| (i, i - 700)).collect::<Vec<_>>());
    }

    #[test]
    fn sections_under_repeating_names_anchor_on_runs_of_labels() {
        // Lines under seven names in no pattern, every figure changed, and
        // the first third moved to the end: no content, label, or token is
        // unique, the ends do not pair, and the move is too large for a
        // search near the diagonal. Only the order of the names places a line.
        let mut state = 7u64;
        let names: Vec<u64> = (0..2700)
            .map(|_| {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) % 7
            })
            .collect();
        let row = |i: usize, v: u64| item(Some(&format!("n{}", names[i])), &[1_000_000 + names[i], v + i as u64]);
        let a: Vec<Item> = (0..2700).map(|i| row(i, 10_000_000)).collect();
        let b: Vec<Item> = (900..2700).chain(0..900).map(|i| row(i, 50_000_000)).collect();
        let al = align(&a, &b, ROWS);
        // The larger part stays in order; the part that crossed it does not pair.
        let right = al.pairs.iter().filter(|&&(i, j)| i >= 900 && j == i - 900).count();
        assert!(right >= 1780, "{right} right of {} pairs", al.pairs.len());
    }

    #[test]
    fn a_large_ledger_with_a_block_inserted_pairs_from_both_ends() {
        // Account names in a near-cycle, every amount changed, and a block
        // inserted half-way that is too large for a search near the
        // diagonal: no content, label, token, or run is unique.
        let account = |i: u64| (i.wrapping_mul(2_654_435_761) >> 7) % 37;
        let row = |i: u64, v: u64| item(Some(&format!("acct{}", account(i))), &[1_000_000 + account(i), v]);
        let a: Vec<Item> = (0..6000).map(|i| row(i, 10_000_000 + i)).collect();
        let mut b: Vec<Item> = (0..6000).map(|i| row(i, 50_000_000 + i)).collect();
        b.splice(3000..3000, (0..700).map(|k| row(1_000_000 + k, 90_000_000 + k)));
        let al = align(&a, &b, ROWS);
        let right = al.pairs.iter().filter(|&&(i, j)| j == if i < 3000 { i } else { i + 700 }).count();
        // All but the odd row beside the block whose name happens to match.
        assert!(right >= 5990 && al.pairs.len() <= 6000, "{right} right of {} pairs", al.pairs.len());
        assert!(al.fell_back);
    }

    #[test]
    fn an_edited_line_that_moved_does_not_unpair_rows_that_repeat() {
        // The total changed and moved to the top; the two rows it passed
        // are the same row twice, unchanged. Anchoring on the total's label
        // would leave neither able to pair.
        let krw = item(Some("krw"), &[100]);
        let a = vec![krw.clone(), krw.clone(), item(Some("total"), &[200])];
        let b = vec![item(Some("total"), &[201]), krw.clone(), krw.clone()];
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 1), (1, 2)]);
        // Nor is a line named almost alike that took the total's place it.
        let named = |name: &str, figure: u64| item(Some(name), &[1, figure]);
        let a = vec![krw.clone(), krw.clone(), named("total", 200)];
        let b = vec![named("total", 201), krw.clone(), krw, named("subtotal", 300)];
        let al = align(&a, &b, ROWS);
        assert_eq!((al.pairs, al.moves), (vec![(0, 1), (1, 2)], vec![(2, 0)]));
    }

    #[test]
    fn one_unchanged_line_that_moved_does_not_split_a_statement() {
        // Every line keeps its name and changes its figure, except one,
        // which is unchanged and moved far down.
        let a: Vec<Item> = (0..60).map(|i| item(Some(&format!("line{i}")), &[i, 100 + i])).collect();
        let mut b: Vec<Item> = (0..60).map(|i| item(Some(&format!("line{i}")), &[i, 900 + i])).collect();
        b.remove(2);
        b.insert(40, a[2].clone());
        let al = align(&a, &b, ROWS);
        assert_eq!(al.pairs.len(), 59);
        assert_eq!(al.moves, [(2, 40)]);
    }

    #[test]
    fn evidence_shared_with_two_rows_anchors_neither() {
        // Too large for the similarity pass, and each base row's tokens are
        // split evenly between two other rows: no first choice, no anchor.
        let a: Vec<Item> = (0..2100).map(|i| item(None, &[i, 10_000 + i])).collect();
        let b: Vec<Item> =
            (0..2100).flat_map(|i| [item(None, &[i, 50_000 + i]), item(None, &[10_000 + i, 60_000 + i])]).collect();
        let al = align(&a, &b, ROWS);
        assert!(al.fell_back);
    }

    #[test]
    fn moved_rows_are_found() {
        let a = rows(&["cash", "receivables", "inventory", "total"]);
        let mut b = a.clone();
        let moved = b.remove(1);
        b.insert(3, moved);
        let al = align(&a, &b, ROWS);
        assert_eq!(al.pairs, [(0, 0), (2, 1), (3, 2)]);
        assert_eq!(al.moves, [(1, 3)]);
    }

    #[test]
    fn the_item_between_two_that_swap_places_stays() {
        let a = rows(&["cash", "receivables", "inventory", "land", "loans", "total"]);
        let mut b = a.clone();
        b.swap(1, 3);
        assert_eq!(align(&a, &b, ROWS).moves, [(1, 3), (3, 1)]);
        // Another item that moved past all three does not change that.
        b.rotate_left(1);
        assert_eq!(align(&a, &b, ROWS).moves, [(0, 5), (1, 2), (3, 0)]);
    }

    #[test]
    fn no_longer_run_and_none_as_long_that_keeps_its_distance_more_often() {
        fn orders(n: usize) -> Vec<Vec<usize>> {
            let with = |order: Vec<usize>| (0..n).map(move |at| [&order[..at], &[n - 1], &order[at..]].concat());
            if n == 0 { vec![Vec::new()] } else { orders(n - 1).into_iter().flat_map(with).collect() }
        }
        for seq in (0..=6).flat_map(orders) {
            let worth = |keep: &[usize]| {
                let distances = keep.iter().map(|&i| seq[i].wrapping_sub(i));
                let all: Vec<usize> = std::iter::once(0).chain(distances).chain([0]).collect();
                (keep.len(), all.windows(2).filter(|w| w[0] == w[1]).count())
            };
            let in_order = |keep: &[usize]| keep.windows(2).all(|w| w[0] < w[1] && seq[w[0]] < seq[w[1]]);
            let best = (0..1 << seq.len())
                .map(|set: usize| (0..seq.len()).filter(|i| set >> i & 1 == 1).collect::<Vec<_>>())
                .filter(|keep| in_order(keep))
                .map(|keep| worth(&keep))
                .max();
            let found = longest_increasing(&seq);
            assert!(in_order(&found), "{seq:?}: {found:?}");
            assert_eq!(Some(worth(&found)), best, "{seq:?}: {found:?}");
            // Only the order of the values counts, not how far apart they are.
            assert_eq!(longest_increasing(&seq.iter().map(|v| 3 * v * v + 1).collect::<Vec<_>>()), found);
        }
    }

    #[test]
    fn an_item_named_once_on_each_side_moves_whatever_it_holds() {
        let a = rows(&["cash", "receivables", "inventory", "land", "total"]);
        let mut b = a.clone();
        let mut moved = b.remove(1);
        moved.tokens = vec![7, 8, 9];
        b.insert(3, moved);
        assert_eq!(align(&a, &b, ROWS).moves, [(1, 3)]);
        // Named twice on one side, the label no longer says which one it is.
        b.push(item(Some("receivables"), &[10]));
        assert!(align(&a, &b, ROWS).moves.is_empty());
    }

    /// A line as a workbook has it: its name is a token too, and the same
    /// figure in two columns is two tokens.
    fn line(name: &str, figures: &[u64]) -> Item {
        let name = Some(name).filter(|name| !name.is_empty());
        let label = name.map(|name| fnv(&[name.as_bytes()]));
        let figures = figures.iter().zip(1..).map(|(figure, column)| 1_000 * column + figure);
        item(name, &label.into_iter().chain(figures).collect::<Vec<_>>())
    }

    #[test]
    fn a_remark_or_a_category_put_on_another_row_moves_neither() {
        let both_stay = |base: [&str; 6], other: [&str; 6], figures: &dyn Fn(u64) -> Vec<u64>| {
            let [a, b] = [base, other]
                .map(|names| (0..).zip(names).map(|(n, name)| line(name, &figures(n))).collect::<Vec<_>>());
            let al = align(&a, &b, ROWS);
            assert_eq!((al.pairs, al.moves), ((0..6).map(|i| (i, i)).collect(), vec![]), "{base:?} as {other:?}");
        };
        let remark = ["", "check", "", "", "", ""];
        let (apart, beside) = (["", "", "", "", "check", ""], ["", "", "check", "", "", ""]);
        let category = ["meals", "supplies", "rent", "meals", "supplies", "meals"];
        let on_another = ["meals", "supplies", "meals", "meals", "rent", "meals"];
        let on_the_next = ["meals", "supplies", "meals", "rent", "supplies", "meals"];
        let numbered = |n| vec![n, 100 + n];
        both_stay(remark, apart, &numbered);
        both_stay(remark, beside, &numbered);
        both_stay(remark, apart, &|n| vec![n]);
        both_stay(category, on_another, &numbered);
        both_stay(category, on_the_next, &numbered);
        // Two names that swap places, with nothing else changed.
        both_stay(["a", "b", "c", "d", "e", "f"], ["a", "e", "c", "d", "b", "f"], &numbered);
        // Each date and each amount is on two lines at least.
        let repeated = |n| vec![n / 2, n % 2];
        both_stay(remark, apart, &repeated);
        both_stay(category, on_another, &repeated);
    }

    #[test]
    fn a_line_between_two_that_stayed_loses_its_remark_with_other_figures() {
        // A day and an amount, and a remark put on the fifth line.
        let ledger = |edits: &[(usize, &str, [u64; 2])]| {
            let mut lines: Vec<Item> = (0..7).map(|n| line("", &[n, 100 + n])).collect();
            for &(at, name, figures) in edits {
                lines[at] = line(name, &figures);
            }
            lines
        };
        let base = ledger(&[(1, "check", [1, 101])]);
        let aligned = |b: &[Item]| {
            let (al, back) = (align(&base, b, ROWS), align(b, &base, ROWS));
            assert_eq!(al.pairs, back.pairs.iter().map(|&(j, i)| (i, j)).collect::<Vec<_>>());
            (al.pairs, al.moves)
        };
        let stay = ((0..7).map(|i| (i, i)).collect::<Vec<_>>(), vec![]);
        // The amount of the first line changed too, of the other one, or both.
        assert_eq!(aligned(&ledger(&[(1, "", [1, 900]), (5, "check", [5, 105])])), stay);
        assert_eq!(aligned(&ledger(&[(5, "check", [5, 900])])), stay);
        assert_eq!(aligned(&ledger(&[(1, "", [1, 900]), (5, "check", [5, 901])])), stay);
        // The line itself went, and another one of its day stands in its place.
        assert_eq!(aligned(&ledger(&[(1, "", [1, 900]), (5, "check", [1, 101])])).1, [(1, 5)]);
    }

    #[test]
    fn a_name_stays_with_its_line_when_the_figures_change() {
        let aligned = |a: &[Item], b: &[Item], options: Options| {
            let al = align(a, b, options);
            (al.pairs, al.moves)
        };
        // Two names swap their figures, and a line is inserted between them.
        let a = [line("cash", &[1, 2]), line("loans", &[3, 4]), line("land", &[5, 6]), line("total", &[7, 8])];
        let mut b = a.clone();
        (b[0], b[2]) = (line("cash", &[5, 6]), line("land", &[1, 2]));
        assert_eq!(aligned(&a, &b, ROWS), (vec![(0, 0), (1, 1), (2, 2), (3, 3)], vec![]));
        let mut inserted = b.to_vec();
        inserted.insert(1, line("stock", &[9, 9]));
        assert_eq!(aligned(&a, &inserted, ROWS), (vec![(0, 0), (1, 2), (2, 3), (3, 4)], vec![]));
        // The columns of three periods, a year later.
        let period = |name, year: u64| line(name, &(0..20).map(|row| 100 * year + row).collect::<Vec<_>>());
        let periods = |year| [period("current", year), period("prior", year - 1), period("before", year - 2)];
        let columns = Options { positional_equal_gaps: true };
        assert_eq!(aligned(&periods(5), &periods(6), columns), (vec![(0, 0), (1, 1), (2, 2)], vec![]));
        // A line of zeros moves with figures in it, and a new one takes its
        // place: that has a name of its own, and zeros are on every line.
        let mut a: Vec<Item> = ["a", "b", "c", "d", "e"].map(|name| line(name, &[0, 0, 0, 0])).to_vec();
        let mut b = a.clone();
        b[1] = line("new", &[0, 0, 0, 0]);
        b.push(line("b", &[0, 5, 0, 5]));
        assert_eq!(aligned(&a, &b, ROWS), (vec![(0, 0), (2, 2), (3, 3), (4, 4)], vec![(1, 5)]));
        // One without a name takes the place, with less of what the line held.
        a[1] = line("b", &[1, 2, 3, 4]);
        (b[1], b[5]) = (line("", &[1, 2, 8, 4]), line("b", &[1, 2, 3, 9]));
        assert_eq!(aligned(&a, &b, ROWS), (vec![(0, 0), (2, 2), (3, 3), (4, 4)], vec![(1, 5)]));
    }

    #[test]
    fn an_item_without_a_name_of_its_own_moves_on_half_its_content() {
        // Every row says "krw", as a token too, and one moved from the top to
        // the bottom with `kept` of its other three tokens.
        let krw = |tokens: &[u64]| item(Some("krw"), &[&[1], tokens].concat());
        let rest: Vec<Item> = (0..6).map(|i| krw(&[100 + i, 200 + i, 300 + i])).collect();
        let moves = |now: &[u64]| {
            let (mut a, mut b) = (rest.clone(), rest.clone());
            a.insert(0, krw(&[11, 12, 13]));
            b.push(krw(now));
            let al = align(&a, &b, ROWS);
            assert_eq!(al.pairs, (0..6).map(|i| (i + 1, i)).collect::<Vec<_>>());
            al.moves
        };
        assert_eq!(moves(&[11, 12, 13]), [(0, 6)]);
        assert_eq!(moves(&[11, 12, 99]), [(0, 6)]);
        // An equal label and one figure of three may be anything.
        assert!(moves(&[11, 98, 99]).is_empty());
        assert!(moves(&[97, 98, 99]).is_empty());
        // Two rows that could each be the one: neither is.
        let (mut a, mut b) = (rest.clone(), rest);
        a.insert(0, krw(&[11, 12, 13]));
        b.extend([krw(&[11, 12, 98]), krw(&[11, 12, 99])]);
        assert!(align(&a, &b, ROWS).moves.is_empty());
    }

    #[test]
    fn items_that_repeat_move_along_with_the_one_beside_them() {
        // A section whose lines repeat, moved below the total: only its
        // heading is named once.
        let line = |v: u64| item(Some("line"), &[50, v]);
        let section =
            |v: u64| vec![item(Some("section b"), &[60]), line(1), line(1), line(v), item(None, &[2]), line(1)];
        let rest = rows(&["cash", "receivables", "inventory", "land", "loans", "capital", "total"]);
        let (mut a, mut b) = (rest.clone(), rest);
        a.splice(1..1, section(5));
        let mut now = section(6);
        // A line of it was replaced by one unlike it.
        now[4] = item(None, &[3]);
        b.extend(now);
        let al = align(&a, &b, ROWS);
        assert_eq!(al.moves, [(1, 7), (2, 8), (3, 9), (4, 10), (6, 12)]);
        // The same upside down: the line named once closes the section.
        a.reverse();
        b.reverse();
        let al = align(&a, &b, ROWS);
        assert_eq!(al.moves, [(6, 0), (8, 2), (9, 3), (10, 4), (11, 5)]);
    }

    #[test]
    fn an_item_that_moved_is_not_paired_with_the_one_in_its_place() {
        // "Loans" went to the bottom, and a line laid out alike and with a
        // name a little like it took its place.
        let line = |key: &str, tokens: &[u64]| Item { shape: 7, ..item(Some(key), tokens) };
        let a = vec![line("cash", &[1]), line("loans", &[2, 3]), line("capital", &[4]), line("total", &[5])];
        let new = line("loan fees", &[2, 9]);
        let b = vec![a[0].clone(), new, a[2].clone(), a[3].clone(), line("loans", &[2, 8])];
        let al = align(&a, &b, ROWS);
        assert_eq!((al.pairs, al.moves), (vec![(0, 0), (2, 2), (3, 3)], vec![(1, 4)]));
        // Nor is a column, where a gap of one on each side pairs by position.
        let al = align(&a, &b, Options { positional_equal_gaps: true });
        assert_eq!((al.pairs, al.moves), (vec![(0, 0), (2, 2), (3, 3)], vec![(1, 4)]));
    }

    #[test]
    fn items_known_to_be_elsewhere_do_not_crowd_a_gap() {
        // A long ledger whose first and last thirds changed places, with a
        // figure changed in every row: before the middle third, 6,000 rows on
        // each side, more than a gap can compare, are all known to be
        // elsewhere.
        let row = |i: u64, v: u64| item(Some(&format!("line {i}")), &[10 * i + 1, 10 * i + 2, 1_000_000 + v]);
        let a: Vec<Item> = (0..18_100).map(|i| row(i, i)).collect();
        let b: Vec<Item> = (12_100..18_100).chain(6_000..12_100).chain(0..6_000).map(|i| row(i, 50_000 + i)).collect();
        let al = align(&a, &b, ROWS);
        assert_eq!((al.pairs.len(), al.moves.len(), al.fell_back), (6_100, 12_000, false));
        assert!(al.pairs.iter().chain(&al.moves).all(|&(i, j)| a[i].key == b[j].key));
    }

    #[test]
    fn a_label_alone_still_moves() {
        let mut a = rows(&["cash", "receivables", "inventory", "total"]);
        a[1].tokens.clear();
        let mut b = a.clone();
        let moved = b.remove(1);
        b.insert(3, moved);
        let al = align(&a, &b, ROWS);
        assert_eq!(al.moves, [(1, 3)]);
    }

    #[test]
    fn unlabeled_rows_pair_by_tokens() {
        let a = vec![item(None, &[1, 2, 3]), item(None, &[4, 5, 6]), item(None, &[7, 8, 9])];
        let b = vec![item(None, &[1, 2, 3]), item(None, &[10, 11]), item(None, &[4, 5, 6]), item(None, &[7, 8, 0])];
        assert_eq!(align(&a, &b, ROWS).pairs, [(0, 0), (1, 2), (2, 3)]);
    }

    #[test]
    fn identical_input_pairs_everything() {
        let a = rows(&["a", "b", "a", "b"]);
        let al = align(&a, &a, ROWS);
        assert_eq!(al, Alignment { pairs: vec![(0, 0), (1, 1), (2, 2), (3, 3)], ..Alignment::default() });
    }

    #[test]
    fn similarity_is_symmetric_and_bounded() {
        let a = item(Some("receivables"), &[1, 2, 2, 3]);
        let b = item(Some("receivable"), &[2, 3, 4]);
        let (ab, ba) = (similarity(&a, &b), similarity(&b, &a));
        assert!((ab - ba).abs() < 1e-12 && (0.0..=1.0).contains(&ab));
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::{Item, MIN_SIMILARITY, Options, align, jaccard, similarity};

        /// Items over a small alphabet, so labels and tokens repeat.
        fn items() -> impl Strategy<Value = Vec<Item>> {
            let item =
                (prop::option::of(0..4u8), prop::collection::vec(0..6u64, 0..4)).prop_map(|(key, mut tokens)| {
                    tokens.sort_unstable();
                    Item { key: key.map(|k| format!("label{k}")), tokens, shape: 0 }
                });
            prop::collection::vec(item, 0..24)
        }

        proptest! {
            #[test]
            fn pairs_keep_order_and_use_each_item_once(a in items(), b in items(), columns: bool) {
                let al = align(&a, &b, Options { positional_equal_gaps: columns });
                prop_assert!(al.pairs.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
                let mut base: Vec<usize> = al.pairs.iter().chain(&al.moves).map(|p| p.0).collect();
                let mut other: Vec<usize> = al.pairs.iter().chain(&al.moves).map(|p| p.1).collect();
                let count = base.len();
                base.sort_unstable();
                base.dedup();
                other.sort_unstable();
                other.dedup();
                prop_assert_eq!((base.len(), other.len()), (count, count));
                prop_assert!(base.last().is_none_or(|&i| i < a.len()) && other.last().is_none_or(|&j| j < b.len()));
                prop_assert!(!al.fell_back);
            }

            #[test]
            fn rows_pair_only_when_similar(a in items(), b in items()) {
                let al = align(&a, &b, Options { positional_equal_gaps: false });
                for &(i, j) in &al.pairs {
                    // Their tokens alone, when one's label went elsewhere.
                    let alike = similarity(&a[i], &b[j]).max(jaccard(&a[i], &b[j]));
                    prop_assert!(a[i] == b[j] || alike >= MIN_SIMILARITY, "{:?} with {:?}", a[i], b[j]);
                }
                // What moved is as similar, or has a label of its own.
                let once = |items: &[Item], key: &Option<String>| {
                    key.is_some() && items.iter().filter(|it| it.key == *key).count() == 1
                };
                for &(i, j) in &al.moves {
                    let named = a[i].key == b[j].key && once(&a, &a[i].key) && once(&b, &b[j].key);
                    prop_assert!(
                        a[i] == b[j] || named || similarity(&a[i], &b[j]) >= MIN_SIMILARITY,
                        "{:?} to {:?}", a[i], b[j]
                    );
                }
            }

            #[test]
            fn a_sequence_aligns_with_itself_in_place(a in items()) {
                let al = align(&a, &a, Options { positional_equal_gaps: false });
                // An item with neither label nor tokens is nothing to pair.
                let content: Vec<(usize, usize)> =
                    (0..a.len()).filter(|&i| a[i].key.is_some() || !a[i].tokens.is_empty()).map(|i| (i, i)).collect();
                prop_assert_eq!(al.pairs, content);
                prop_assert!(al.moves.is_empty());
            }

        }
    }
}
