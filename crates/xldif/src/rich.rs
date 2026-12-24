//! The formatting of part of a cell's text. A text is stored in pieces, and
//! each may have a font of its own beside the cell's.

use dif_core::xml::{Event, Parser};

use crate::diff::Property;
use crate::limits::{Budget, MAX_SHOWN, apart};
use crate::styles::{Font, read_font};
use crate::xstring::decode_xstring;
use crate::{Error, ErrorCode};

/// Furigana and its settings: not part of a text.
pub const PHONETIC: &[&str] = &["rPh", "phoneticPr"];

/// A piece of a text, and its font if it has its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRun {
    pub chars: usize,
    /// Without a name or a size, these are the cell's. Anything else it does
    /// not say is off (unverified: Excel writes all it has).
    pub font: Option<Font>,
}

/// Reads an `<si>` or `<is>` up to its end: the text of its `<t>` elements
/// without phonetic readings, and its pieces when one has its own font.
/// Whitespace between elements (an indented part) is not text.
pub fn read(p: &mut Parser<'_>, budget: &mut Budget) -> Result<(String, Vec<TextRun>), Error> {
    let (mut text, mut runs) = (String::new(), Vec::new());
    let mut font = None;
    let mut depth = 1;
    while depth > 0 {
        match p.next()? {
            Event::Start(e) if PHONETIC.contains(&e.name.as_str()) => p.skip_element()?,
            Event::Start(e) if e.name == "rPr" => font = Some(read_font(p, Font::default())?),
            Event::Start(e) if e.name == "t" => {
                let piece = decode_xstring(&p.text_until_end(&[])?);
                let font = font.take();
                if runs.is_empty() && font.is_some() && !text.is_empty() {
                    runs.push(TextRun { chars: text.chars().count(), font: None });
                }
                if !runs.is_empty() || font.is_some() {
                    // A font is about three records, and more with a long name.
                    budget.take_n(3 + font.as_ref().map_or(0, |f| f.name.len() / 100))?;
                    runs.push(TextRun { chars: piece.chars().count(), font });
                }
                text += &piece;
            }
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            Event::Text(_) => {}
            Event::Eof => return Err(Error::new(ErrorCode::InvalidXml, "a text is not closed")),
        }
    }
    Ok((text, runs))
}

/// The text of a cell, its pieces, and the font of the cell.
#[derive(PartialEq)]
pub struct Rich<'a> {
    pub text: &'a str,
    pub runs: &'a [TextRun],
    pub font: Font,
}

/// How many pieces that moved with their words are looked for in both texts.
/// Each takes a look at the whole of them, and a hostile text has any number.
const MAX_LOOKS: usize = 32;

/// A piece that looks unlike the rest of its cell.
struct Piece<'a> {
    text: &'a str,
    /// The byte it starts at.
    start: usize,
    /// How many characters are before it, and after it.
    before: usize,
    after: usize,
    says: String,
}

impl Rich<'_> {
    fn pieces(&self) -> Vec<Piece<'_>> {
        let cell = self.font.properties();
        let all = self.text.chars().count();
        let mut pieces: Vec<Piece<'_>> = Vec::new();
        let (mut at, mut before) = (0, 0);
        for run in self.runs.iter().filter(|run| run.chars > 0) {
            let rest = &self.text[at..];
            let start = at;
            at += rest.char_indices().nth(run.chars).map_or(rest.len(), |(end, _)| end);
            let after = all.saturating_sub(before + run.chars);
            if let Some(font) = &run.font {
                let mut font = font.clone();
                if font.name.is_empty() {
                    font.name.clone_from(&self.font.name);
                }
                if font.size.is_empty() {
                    font.size.clone_from(&self.font.size);
                }
                let own = font.properties();
                let unlike = own.iter().zip(&cell).filter(|(own, cell)| own != cell);
                let says: Vec<String> = unlike.map(|((name, value), _)| format!("{name} {value}")).collect();
                let says = says.join(", ");
                match pieces.last_mut() {
                    // One look written in two pieces.
                    Some(last) if last.says == says && last.after == after + run.chars => {
                        last.text = &self.text[start - last.text.len()..at];
                        last.after = after;
                    }
                    _ if says.is_empty() => {}
                    _ => pieces.push(Piece { text: &self.text[start..at], start, before, after, says }),
                }
            }
            before += run.chars;
        }
        pieces
    }

    /// How many times the words of a piece stand before it, and after it.
    fn elsewhere(&self, piece: &Piece<'_>) -> [usize; 2] {
        let around = [&self.text[..piece.start], &self.text[piece.start + piece.text.len()..]];
        around.map(|text| text.matches(piece.text).count())
    }
}

/// How many characters two texts have in common from where these begin.
fn in_common(a: impl Iterator<Item = char>, b: impl Iterator<Item = char>) -> usize {
    a.zip(b).take_while(|(a, b)| a == b).count()
}

/// How the pieces of two texts that look unlike the rest of their cells
/// differ, each by its first and last character.
///
/// Where the text changed too, a piece is the same when it was edited where it
/// is or only moved with its words. The same words can be there twice, so one
/// that stands before what changed must still be as far from the start, and one
/// after it as far from the end. One among what changed must still be the first
/// of them, or the last, or whichever it was from the start or from the end.
pub fn difference(base: &Rich<'_>, other: &Rich<'_>) -> Option<Property> {
    if base == other {
        return None;
    }
    let (b, o) = (base.pieces(), other.pieces());
    let start = in_common(base.text.chars(), other.text.chars());
    let end = in_common(base.text.chars().rev(), other.text.chars().rev());
    let in_start = |p: &Piece<'_>| p.before + p.text.chars().count() <= start;
    let in_end = |p: &Piece<'_>| p.after + p.text.chars().count() <= end;
    // Words put in beside the same ones ("paid" became "paid paid") can be the
    // first or the second. The pieces then say which: from one that keeps its
    // place from the end on, all do.
    let mut passed = false;
    let mut looks = 0;
    let same = |(b, o): (&Piece<'_>, &Piece<'_>)| {
        let (from_start, from_end) = (b.before == o.before, b.after == o.after);
        let words = b.text == o.text;
        let before_it = words && from_start && in_start(b) && !passed;
        let after_it = words && from_end && in_end(b);
        passed |= after_it && !before_it;
        let in_it = words && ![b, o].into_iter().any(|p| in_start(p) || in_end(p)) && {
            looks += 1;
            looks > MAX_LOOKS || base.elsewhere(b).iter().zip(other.elsewhere(o)).any(|(was, is)| *was == is)
        };
        b.says == o.says && (from_start && from_end || before_it || after_it || in_it)
    };
    if b.len() == o.len() && b.iter().zip(&o).all(same) {
        return None;
    }
    let show = |pieces: &[Piece<'_>]| {
        let show = |p: &Piece<'_>| format!("{}-{} {}", p.before + 1, p.before + p.text.chars().count(), p.says);
        if pieces.is_empty() { "none".to_owned() } else { pieces.iter().map(show).collect::<Vec<_>>().join("; ") }
    };
    let (b, o) = (show(&b), show(&o));
    if b == o {
        return None;
    }
    let (b, o) = apart(&b, &o, MAX_SHOWN);
    Some(Property::new("text.runs", &*b, &*o))
}

#[cfg(test)]
mod tests {
    use super::{Rich, TextRun, difference};
    use crate::styles::Font;

    /// Whether the words in brackets, which are bold, have not changed.
    fn same(base: &str, other: &str) -> bool {
        let [base, other] = [base, other].map(|marked| {
            let run = |(i, piece): (usize, &str)| {
                let font = (i % 2 == 1).then(|| Font { bold: true, ..Font::default() });
                TextRun { chars: piece.chars().count(), font }
            };
            let runs: Vec<TextRun> = marked.split(['[', ']']).enumerate().map(run).collect();
            (marked.replace(['[', ']'], ""), runs)
        });
        let [base, other] = [&base, &other].map(|(text, runs)| Rich { text, runs, font: Font::default() });
        let same = difference(&base, &other).is_none();
        assert_eq!(difference(&other, &base).is_none(), same, "{} and {}", base.text, other.text);
        same
    }

    #[test]
    fn a_mark_is_the_same_where_its_words_are_and_not_on_the_same_words_elsewhere() {
        for (base, other) in [
            // Something changed after it, before it, or on both sides.
            ("매출 [1,000] 원가 1,000", "매출 [1,000] 원가 1,000."),
            ("매출 1,000 원가 [1,000]", "총매출 1,000 원가 [1,000]"),
            ("a [b] c [d] e", "a [b] cc [d] e"),
            ("one [two] three", "1 [two] 3"),
            // It was edited where it is.
            ("매출 [1,000] 원가", "매출 [1,250] 원가"),
            ("매출 [1,000] 원가", "매출 [1,000 천원] 원가"),
            // It went with its words to another place among what changed.
            ("one [two] three", "three [two] one"),
            ("[not] paid yet", "yet to be paid, [not]"),
            ("10) 매출 [1,000] 원가 1,000", "9) 매출 [1,000] 원가 1,000 급여 1,000."),
            ("10) 매출 1,000 원가 [1,000]", "9) 급여 1,000 매출 1,000 원가 [1,000]."),
            // The same words were put in before it or after it.
            ("[paid]", "[paid] paid"),
            ("[paid]", "paid [paid]"),
            ("[x] x [x]", "[x] x x [x]"),
            ("[x] x [x]", "x [x] x [x]"),
            ("[x] x [x]", "[x] x [x] x"),
            // A piece without a character, which nobody sees.
            ("매출[] 원가", "매출 원가"),
        ] {
            assert!(same(base, other), "{base} and {other}");
        }
        for (base, other) in [
            ("매출 [1,000] 원가 1,000", "매출 1,000 원가 [1,000]"),
            ("매출 [1,000] 원가 1,000", "매출 1,000 원가 [1,000]."),
            ("매출 [1,000] 원가 1,000", "총매출 1,000 원가 [1,000]"),
            ("매출 1,000 원가 [1,000]", "매출 [1,000] 1,000"),
            // Both ends were edited too.
            ("1) 매출 [1,000] 원가 1,000", "2) 매출 1,000 원가 [1,000]."),
            // The marked one was deleted, or one of what is left was marked.
            ("x [A] B A", "x B [A]"),
            ("[x] x [x]", "x [x] [x] x"),
            ("a [b] c", "a b [c] d"),
            ("a [b] c", "a b c d"),
        ] {
            assert!(!same(base, other), "{base} and {other}");
        }
    }

    #[test]
    fn a_part_has_the_name_and_size_of_its_cells_font_where_it_says_none() {
        let font =
            |name: &str, size: &str, bold: bool| Font { name: name.into(), size: size.into(), bold, ..Font::default() };
        let runs = |font: Font| [TextRun { chars: 3, font: None }, TextRun { chars: 3, font: Some(font) }];
        let says = |runs: &[TextRun]| {
            let cell = font("맑은 고딕", "11", false);
            let rich = |runs| Rich { text: "매출 원가액", runs, font: cell.clone() };
            difference(&rich(&[]), &rich(runs)).map(|property| property.other.to_string())
        };
        assert_eq!(says(&runs(font("", "", true))).as_deref(), Some("4-6 font.bold yes"));
        assert_eq!(says(&runs(font("", "9", false))).as_deref(), Some("4-6 font.size 9"));
        assert_eq!(says(&runs(font("돋움", "", false))).as_deref(), Some("4-6 font.name 돋움"));
        assert_eq!(says(&runs(font("", "", false))), None);
    }

    #[test]
    fn a_text_of_many_parts_is_looked_through_a_few_times_only() {
        // Each of 20,000 words is marked, and both ends of the text changed.
        let marked = |first: &str, last: &str| {
            let words = (0..20_000).map(|n| format!("[w{n}]")).collect::<Vec<_>>().join(" ");
            format!("{first} {words} {last}")
        };
        let start = std::time::Instant::now();
        assert!(same(&marked("1)", "."), &marked("2)", "!")));
        assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
    }
}
