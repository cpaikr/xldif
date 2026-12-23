//! Which parts of two texts differ, so that a report can mark the changed
//! words of a long cell or paragraph instead of colouring all of it.
//!
//! Texts are compared token by token: a run of letters and digits, a run of
//! whitespace, or one other character. That keeps a word of prose and a
//! reference or name of a formula whole. In a text that is not a formula
//! (one not starting with `=`), a number keeps its separators, so
//! `18,400원` is one token; in a formula a comma separates arguments, so
//! `A1,100` stays three.

use std::collections::HashMap;

use serde::Serialize;

/// The token table a comparison may fill, in cells (eight bytes each).
/// Beyond it, only what the texts share at their start and end is found,
/// and everything between is marked.
const MAX_TABLE: usize = 4_000_000;
/// The table cells all of one report's comparisons may fill: about a
/// hundred of the largest. A file with thousands of long changed texts
/// would otherwise take minutes to report. Once it is spent, the remaining
/// texts keep only their shared start and end.
const REPORT_TABLE: usize = 400_000_000;

/// Texts that share fewer tokens than this, whitespace aside, are not
/// marked: a short text found whole inside an unrelated longer one (`Q1`
/// in a sentence that mentions it) would otherwise count as shared.
const MIN_SHARED: usize = 3;

/// What one stretch of two texts read as one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Both texts have it.
    Same,
    /// Only the base has it.
    Removed,
    /// Only the other has it.
    Added,
}

/// A part is 0, 1, or 2 in the report's data: one report can carry
/// thousands of them.
impl Serialize for Part {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(match self {
            Self::Same => 0,
            Self::Removed => 1,
            Self::Added => 2,
        })
    }
}

/// Two texts read as one, in order: what both have, written once, and at
/// each change what the base had followed by what the other has. Each
/// part is a `[start, end)` range in UTF-16 code units (how the report's
/// script indexes a string) of the base's text, or of the other's for
/// [`Part::Added`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Marks(pub Vec<(Part, u32, u32)>);

impl Marks {
    /// The ranges of one kind of part.
    pub fn ranges(&self, part: Part) -> Vec<(u32, u32)> {
        self.0.iter().filter(|p| p.0 == part).map(|p| (p.1, p.2)).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Space,
    Other,
}

struct Token<'a> {
    text: &'a str,
    class: Class,
    /// Where the token starts and ends, in UTF-16 code units.
    span: (u32, u32),
}

impl Token<'_> {
    /// How much a word counts, towards two texts being alike and for being
    /// kept: its length, with a number in it as one unit however many digits
    /// it has when `figures` (see [`tokens`]).
    fn weight(&self, figures: bool) -> u32 {
        let digits = if figures {
            self.text.bytes().filter(|b| b.is_ascii_digit() || matches!(b, b',' | b'.')).count()
        } else {
            0
        };
        self.span.1 - self.span.0 - u32::try_from(digits.saturating_sub(1)).expect("within the span")
    }
}

/// Whether the separator `c`, which starts `rest`, continues the number that
/// `before` ends with: a point before a digit (`4.5`, `2026.12.11`), or a
/// comma before a group of three digits (`18,400`, but not the list `1,2`).
fn joins_number(before: &str, c: char, rest: &str) -> bool {
    let digits = || rest[c.len_utf8()..].bytes().take_while(u8::is_ascii_digit).count();
    before.ends_with(|c: char| c.is_ascii_digit())
        && match c {
            '.' => digits() > 0,
            ',' => digits() == 3,
            _ => false,
        }
}

/// The tokens of `text`. With `figures`, a number with its separators is
/// one token, as prose reads it.
fn tokens(text: &str, figures: bool) -> Vec<Token<'_>> {
    let mut out: Vec<Token<'_>> = Vec::new();
    let (mut start, mut units) = (0, 0u32);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let in_number =
            figures && out.last().is_some_and(|t| t.class == Class::Word && joins_number(t.text, c, &text[at..]));
        let class = if c.is_alphanumeric() || in_number {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        };
        if out.last().is_none_or(|t| t.class != class || class == Class::Other) {
            start = at;
            out.push(Token { text: "", class, span: (units, units) });
        }
        // A text's length in UTF-16 units is at most its length in bytes,
        // and the text of one cell or paragraph is far below 4 GiB.
        units += u32::try_from(c.len_utf16()).expect("one or two units");
        let end = chars.peek().map_or(text.len(), |(next, _)| *next);
        let token = out.last_mut().expect("pushed above");
        token.text = &text[start..end];
        token.span.1 = units;
    }
    out
}

/// For each token of each text, whether the other text has it too, in
/// the same order: after what the texts share at their start and end, the
/// common subsequence of the most weight ([`Token::weight`]), and of those
/// the one with the most spaces, so that spaces never stand in the way of a
/// word. The table may have `limit` cells; the last value is how many it
/// had.
fn kept<'a>(base: &[Token<'a>], other: &[Token<'a>], figures: bool, limit: usize) -> (Vec<bool>, Vec<bool>, usize) {
    let same = |x: &Token<'_>, y: &Token<'_>| x.text == y.text;
    let head = base.iter().zip(other).take_while(|(x, y)| same(x, y)).count();
    let tail = base[head..].iter().rev().zip(other[head..].iter().rev()).take_while(|(x, y)| same(x, y)).count();
    let (mid_a, mid_b) = (&base[head..base.len() - tail], &other[head..other.len() - tail]);
    let (mut keep_a, mut keep_b) = (vec![true; base.len()], vec![true; other.len()]);
    keep_a[head..head + mid_a.len()].fill(false);
    keep_b[head..head + mid_b.len()].fill(false);
    let (rows, cols) = (mid_a.len(), mid_b.len());
    let table = rows.saturating_mul(cols);
    if table == 0 || table > limit {
        return (keep_a, keep_b, 0);
    }
    // An id for each distinct token, so that a table cell compares two
    // numbers and not two possibly long texts.
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut id_of = |t: &Token<'a>| -> usize {
        let next = ids.len();
        *ids.entry(t.text).or_insert(next)
    };
    let id_a: Vec<usize> = mid_a.iter().map(&mut id_of).collect();
    let id_b: Vec<usize> = mid_b.iter().map(&mut id_of).collect();
    let worth = |t: &Token<'_>| if t.class == Class::Space { 1 } else { u64::from(t.weight(figures)) << 32 };
    let worth: Vec<u64> = mid_a.iter().map(worth).collect();
    // common[i * width + j]: what the best common subsequence of
    // mid_a[i..] and mid_b[j..] is worth.
    let width = cols + 1;
    let mut common = vec![0u64; (rows + 1) * width];
    for i in (0..rows).rev() {
        for j in (0..cols).rev() {
            common[i * width + j] = if id_a[i] == id_b[j] {
                common[(i + 1) * width + j + 1] + worth[i]
            } else {
                common[(i + 1) * width + j].max(common[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < rows && j < cols {
        if id_a[i] == id_b[j] {
            keep_a[head + i] = true;
            keep_b[head + j] = true;
            i += 1;
            j += 1;
        } else if common[(i + 1) * width + j] >= common[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    (keep_a, keep_b, table)
}

/// Moves each run of changed tokens as far towards the end of the text as
/// it can go while the tokens kept stay the same text: an added `,0)`
/// reads better than the equally true `),0`, and an added word takes the
/// space after it, not the one before.
fn slide(tokens: &[Token<'_>], kept: &mut [bool]) {
    let mut start = 0;
    while start < tokens.len() {
        if kept[start] {
            start += 1;
            continue;
        }
        let mut end = start + kept[start..].iter().take_while(|k| !**k).count();
        while end < tokens.len() && kept[end] && tokens[start].text == tokens[end].text {
            kept.swap(start, end);
            start += 1;
            end += 1;
        }
        start = end;
    }
}

/// The texts read as one (see [`Marks`]). The tokens each text keeps pair
/// up in order and have the same text. Whitespace both keep, between two
/// changes, joins them: a rewritten phrase reads as one change, not one
/// per word.
fn merge(base: &[Token<'_>], keep_base: &[bool], other: &[Token<'_>], keep_other: &[bool]) -> Marks {
    enum Step {
        Same(usize, usize),
        Removed(usize),
        Added(usize),
    }
    let (mut steps, mut i, mut j) = (Vec::new(), 0, 0);
    loop {
        if i < base.len() && !keep_base[i] {
            steps.push(Step::Removed(i));
            i += 1;
        } else if j < other.len() && !keep_other[j] {
            steps.push(Step::Added(j));
            j += 1;
        } else if i < base.len() && j < other.len() {
            steps.push(Step::Same(i, j));
            i += 1;
            j += 1;
        } else {
            break;
        }
    }
    let change = |at: usize| steps.get(at).is_some_and(|step| !matches!(step, Step::Same(..)));
    // A kept space between two changes, as the base and the other have it.
    let joins = |at: usize| match steps[at] {
        Step::Same(i, _) => base[i].class == Class::Space && at > 0 && change(at - 1) && change(at + 1),
        _ => false,
    };
    let mut parts = Vec::new();
    let mut at = 0;
    while at < steps.len() {
        if let Step::Same(i, _) = steps[at]
            && !joins(at)
        {
            extend(&mut parts, Part::Same, base[i].span);
            at += 1;
            continue;
        }
        // A change: what the base had, then what the other has.
        let end = (at..steps.len()).find(|&n| matches!(steps[n], Step::Same(..)) && !joins(n)).unwrap_or(steps.len());
        let mut added = Vec::new();
        for step in &steps[at..end] {
            match *step {
                Step::Removed(i) => extend(&mut parts, Part::Removed, base[i].span),
                Step::Added(j) => added.push(other[j].span),
                Step::Same(i, j) => {
                    extend(&mut parts, Part::Removed, base[i].span);
                    added.push(other[j].span);
                }
            }
        }
        for span in added {
            extend(&mut parts, Part::Added, span);
        }
        at = end;
    }
    Marks(parts)
}

/// Adds `span` to the last part when it is the same kind and continues it.
fn extend(parts: &mut Vec<(Part, u32, u32)>, part: Part, (start, end): (u32, u32)) {
    match parts.last_mut() {
        Some((last, _, at)) if *last == part && *at == start => *at = end,
        _ => parts.push((part, start, end)),
    }
}

/// Whether the texts share a word and differ only in their numbers, as
/// `성장률 4.5%` and `성장률 4.7%` do: the same text, however short.
fn only_figures_differ(base: &[Token<'_>], other: &[Token<'_>]) -> bool {
    let figure = |c: char| c.is_ascii_digit() || matches!(c, ',' | '.');
    let wording = |t: &Token<'_>| t.text.chars().filter(|&c| !figure(c)).collect::<String>();
    let numbered = |t: &Token<'_>| t.text.contains(|c: char| c.is_ascii_digit());
    base.len() == other.len()
        && base.iter().zip(other).any(|(x, y)| x.class == Class::Word && x.text == y.text)
        && base
            .iter()
            .zip(other)
            .all(|(x, y)| x.text == y.text || (numbered(x) && numbered(y) && wording(x) == wording(y)))
}

/// The parts of `base` and `other` that differ, or `None` when marking
/// parts would not help a reader: the texts are equal, one is empty, or
/// they share less than half the words of the shorter one or fewer than
/// [`MIN_SHARED`] tokens (two different texts, where the few tokens they
/// happen to share would only be noise), unless they are not formulas and
/// only their figures differ.
///
/// Words count by their length, so that a shared `on the` does not make
/// two sentences alike; outside formulas a number counts as one unit, so
/// that a long figure that changed does not make two sentences different.
fn marks_within(base: &str, other: &str, left: &mut usize) -> Option<Marks> {
    if base == other {
        return None;
    }
    // A report shows a formula with its `=`; other text rarely starts with
    // one.
    let figures = !(base.starts_with('=') || other.starts_with('='));
    let (a, b) = (tokens(base, figures), tokens(other, figures));
    // Compared in a fixed order: of two words as long, of which only one can
    // be kept, the common subsequence takes the one its order finds first, so
    // swapping the texts could otherwise keep the other one.
    let limit = MAX_TABLE.min(*left);
    let (mut keep_a, mut keep_b, used) = if base <= other {
        kept(&a, &b, figures, limit)
    } else {
        let (keep_b, keep_a, used) = kept(&b, &a, figures, limit);
        (keep_a, keep_b, used)
    };
    *left -= used;
    slide(&a, &mut keep_a);
    slide(&b, &mut keep_b);
    let words = |tokens: &[Token<'_>], keep: Option<&[bool]>| -> u32 {
        tokens
            .iter()
            .enumerate()
            .filter(|(i, t)| t.class == Class::Word && keep.is_none_or(|k| k[*i]))
            .map(|(_, t)| t.weight(figures))
            .sum()
    };
    let fewer = words(&a, None).min(words(&b, None));
    let shared = a.iter().zip(&keep_a).filter(|(t, keep)| **keep && t.class != Class::Space).count();
    let alike = words(&a, Some(&keep_a)) * 2 >= fewer && shared >= MIN_SHARED;
    if fewer == 0 || !(alike || (figures && only_figures_differ(&a, &b))) {
        return None;
    }
    Some(merge(&a, &keep_a, &b, &keep_b))
}

/// Marks the texts of one report, within [`REPORT_TABLE`].
pub struct Marker {
    left: usize,
}

impl Default for Marker {
    fn default() -> Self {
        Self::with_budget(REPORT_TABLE)
    }
}

impl Marker {
    /// A marker with `left` table cells to spend.
    pub const fn with_budget(left: usize) -> Self {
        Self { left }
    }

    /// See [`marks_within`].
    pub fn marks(&mut self, base: &str, other: &str) -> Option<Marks> {
        marks_within(base, other, &mut self.left)
    }
}

#[cfg(test)]
mod tests {
    use super::{Marker, Marks, Part};

    fn marks(base: &str, other: &str) -> Option<Marks> {
        Marker::default().marks(base, other)
    }

    /// The marked parts of each text, as text.
    fn marked(base: &str, other: &str) -> Option<(Vec<String>, Vec<String>)> {
        let cut = |text: &str, runs: &[(u32, u32)]| -> Vec<String> {
            let units: Vec<u16> = text.encode_utf16().collect();
            runs.iter().map(|(s, e)| String::from_utf16(&units[*s as usize..*e as usize]).unwrap()).collect()
        };
        marks(base, other).map(|m| (cut(base, &m.ranges(Part::Removed)), cut(other, &m.ranges(Part::Added))))
    }

    fn texts(base: &[&str], other: &[&str]) -> (Vec<String>, Vec<String>) {
        let own = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect();
        (own(base), own(other))
    }

    #[test]
    fn swapping_the_texts_mirrors_the_marks() {
        for (base, other) in [
            // `alpha` and `gamma` are as long, and cannot both be kept.
            ("one alpha gamma two three", "one gamma alpha two three"),
            ("fee library bindery volume", "fee shelf library volume"),
            ("Paid in cash by the buyer", "Paid by bank transfer by the buyer"),
            ("=SUM(B2:B10)", "=ROUND(SUM(B2:B10),0)"),
        ] {
            let (there, back) = (marks(base, other).unwrap(), marks(other, base).unwrap());
            assert_eq!(there.ranges(Part::Removed), back.ranges(Part::Added), "{base}");
            assert_eq!(there.ranges(Part::Added), back.ranges(Part::Removed), "{base}");
            for m in [(&there, base, other), (&back, other, base)] {
                assert_eq!(spell(m.1, m.2, m.0, Part::Removed), m.1);
                assert_eq!(spell(m.1, m.2, m.0, Part::Added), m.2);
            }
        }
    }

    #[test]
    fn an_appended_paragraph_is_the_only_mark() {
        let base = "1. Scope\nThe note covers bonds.";
        let other = "1. Scope\nThe note covers bonds.\n\n2. Model\nA tree is used.";
        assert_eq!(marked(base, other), Some(texts(&[], &["\n\n2. Model\nA tree is used."])));
        assert_eq!(marked(other, base), Some(texts(&["\n\n2. Model\nA tree is used."], &[])));
    }

    #[test]
    fn changed_words_are_marked_inside_the_text() {
        assert_eq!(
            marked("The rate is 4.5% at year end", "The rate was 4.7% at the year end"),
            Some(texts(&["is 4.5"], &["was 4.7", "the "]))
        );
    }

    #[test]
    fn a_number_is_marked_whole_outside_formulas() {
        assert_eq!(
            marked(
                "평가 결과 주당 가치는 18,400원이며, 영구성장률은 1.0%를 적용하였다.",
                "평가 결과 주당 가치는 17,250원이며, 영구성장률은 1.5%를 적용하였다."
            ),
            Some(texts(&["18,400원이며", "1.0"], &["17,250원이며", "1.5"]))
        );
        assert_eq!(
            marked("Total of 1,234,500.25 won.", "Total of 1,234,600.25 won."),
            Some(texts(&["1,234,500.25"], &["1,234,600.25"]))
        );
        // A short label is the same text when only its figure changed.
        assert_eq!(marked("성장률 4.5%", "성장률 4.7%"), Some(texts(&["4.5"], &["4.7"])));
        assert_eq!(marked("주가 18,400원", "주가 9,900원"), Some(texts(&["18,400원"], &["9,900원"])));
        assert_eq!(marks("18,400원", "17,250원"), None);
        // A list's commas and a sentence's end are not part of a number.
        assert_eq!(
            marked("See notes 1,2,3 in 2025.", "See notes 1,4,3 in 2026."),
            Some(texts(&["2", "2025"], &["4", "2026"]))
        );
        // In a formula a comma before three digits is still an argument
        // separator.
        assert_eq!(marked("=ROUND(A1,100)+B2", "=ROUND(A1,200)+B2"), Some(texts(&["100"], &["200"])));
    }

    #[test]
    fn a_shared_word_is_kept_before_shared_spaces() {
        assert_eq!(
            marked("fee library bindery volume", "fee shelf library volume"),
            Some(texts(&["bindery "], &["shelf "]))
        );
        // Of one character, against three spaces.
        assert_eq!(
            marked("Total of 3 new long leases in the year", "Total of old short sale 3 in the year"),
            Some(texts(&["new long leases "], &["old short sale "]))
        );
    }

    #[test]
    fn a_figure_that_moved_is_marked_and_not_the_words_it_passed() {
        assert_eq!(
            marked("Fees 1,234,567,890 due in May", "Fees due in May 1,234,567,890"),
            Some(texts(&["1,234,567,890 "], &[" 1,234,567,890"]))
        );
    }

    #[test]
    fn a_rewritten_phrase_is_one_mark() {
        assert_eq!(
            marked("Paid in cash by the buyer on closing", "Paid by bank transfer by the buyer on closing"),
            Some(texts(&["in cash"], &["by bank transfer"]))
        );
    }

    #[test]
    fn a_formula_is_marked_by_reference_and_name() {
        assert_eq!(
            marked("=SUM(B2:B10)*Rates!$C$4", "=SUM(B2:B11)*Rates!$C$5"),
            Some(texts(&["B10", "4"], &["B11", "5"]))
        );
        assert_eq!(marked("=SUM(B2:B10)", "=ROUND(SUM(B2:B10),0)"), Some(texts(&[], &["ROUND(", ",0)"])));
    }

    #[test]
    fn ranges_count_utf16_units() {
        // Hangul is three bytes and one unit; the emoji is four bytes and two units.
        let m = marks("전환권 😀 평가 완료", "전환권 😀 재평가 완료").unwrap();
        assert_eq!((m.ranges(Part::Removed), m.ranges(Part::Added)), (vec![(7, 9)], vec![(7, 10)]));
        assert_eq!(marked("가 나 😀 다", "가 나 😃 다"), Some(texts(&["😀"], &["😃"])));
    }

    /// The base's text from the parts it has, and the other's from its.
    fn spell(base: &str, other: &str, m: &Marks, side: Part) -> String {
        let (base, other): (Vec<u16>, Vec<u16>) = (base.encode_utf16().collect(), other.encode_utf16().collect());
        let units: Vec<u16> =
            m.0.iter()
                .filter(|p| p.0 == Part::Same || p.0 == side)
                .flat_map(|&(part, start, end)| {
                    let text = if part == Part::Added { &other } else { &base };
                    text[start as usize..end as usize].to_vec()
                })
                .collect();
        String::from_utf16(&units).unwrap()
    }

    #[test]
    fn the_parts_spell_both_texts_and_join_rewritten_phrases() {
        // The space before `회수액` is kept by both, and between two
        // changes only on the other's side.
        let base = "가: 가 검토 금액 (A), 나: 나 검토 회수액";
        let other = "가: 가 투자주식 검토 금액 (A), 나: 나 CGU 자산검토 회수액. 둘 다 같은 기준";
        for (base, other) in [(base, other), ("Paid in cash by the buyer", "Paid by bank transfer by the buyer")] {
            let m = marks(base, other).unwrap();
            assert_eq!(spell(base, other, &m, Part::Removed), base);
            assert_eq!(spell(base, other, &m, Part::Added), other);
            // Each change is what the base had, then what the other has.
            let kinds: Vec<Part> = m.0.iter().map(|p| p.0).collect();
            assert!(kinds.windows(2).all(|w| w != [Part::Added, Part::Removed] && w[0] != w[1]), "{kinds:?}");
        }
        assert_eq!(marked(base, other), Some(texts(&["검토 "], &["투자주식 ", "CGU 자산검토 ", ". 둘 다 같은 기준"])));
    }

    #[test]
    fn whitespace_changes_are_marked() {
        assert_eq!(marked("total due\nnet", "total due net"), Some(texts(&["\n"], &[" "])));
    }

    #[test]
    fn different_texts_are_not_marked() {
        assert_eq!(marks("same", "same"), None);
        assert_eq!(marks("", "added"), None);
        assert_eq!(marks("1,234", "1,235"), None);
        assert_eq!(marks("The cat sat on the mat", "A dog lay on the rug"), None);
        assert_eq!(marks("---", "n/a"), None);
        // The shorter text is all in the longer one, and is still another text.
        assert_eq!(marks("Q1", "Revenue for Q1 rose sharply on export demand"), None);
        assert_eq!(marks("N/A", "A new note"), None);
    }

    #[test]
    fn a_report_that_has_spent_its_work_keeps_shared_ends() {
        let (base, other) =
            ("alpha beta gamma delta one two three four five six", "alpha beta gamma delta one 2 three four 5 six");
        let mut marker = Marker::with_budget(60);
        // 7 × 7 tokens between the shared ends: within the bound once.
        assert_eq!(marker.marks(base, other).unwrap().ranges(Part::Removed), [(27, 30), (42, 46)]);
        assert_eq!(marker.left, 11);
        assert_eq!(marker.marks(base, other).unwrap().ranges(Part::Removed), [(27, 46)]);
        assert_eq!(marker.left, 11);
    }

    #[test]
    fn texts_too_long_to_compare_keep_their_shared_ends() {
        let word = |i: usize, salt: &str| format!("w{i}{salt} ");
        let middle = |salt: &str| (0..1500).map(|i| word(i, salt)).collect::<String>();
        let (base, other) = (format!("start {}end", middle("a")), format!("start {}end", middle("b")));
        let m = marks(&format!("{base} {base}"), &format!("{base} {other}")).unwrap();
        let (removed, added) = (m.ranges(Part::Removed), m.ranges(Part::Added));
        assert_eq!((removed.len(), added.len()), (1, 1));
        let first = u32::try_from(base.len() + 1 + "start ".len()).unwrap();
        assert_eq!(removed[0].0, first);
        assert_eq!(added[0].0, first);
    }
}
