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

/// A piece that looks unlike the rest of its cell.
struct Piece<'a> {
    text: &'a str,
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
                    _ => pieces.push(Piece { text: &self.text[start..at], before, after, says }),
                }
            }
            before += run.chars;
        }
        pieces
    }
}

/// How the pieces of two texts that look unlike the rest of their cells
/// differ, each by its first and last character. Where the text changed too, a
/// piece that only moved with its words, or was edited where it is, is the same.
pub fn difference(base: &Rich<'_>, other: &Rich<'_>) -> Option<Property> {
    if base == other {
        return None;
    }
    let (b, o) = (base.pieces(), other.pieces());
    let in_place = |a: &Piece<'_>, b: &Piece<'_>| a.before == b.before && a.after == b.after;
    let same = |(a, b): (&Piece<'_>, &Piece<'_>)| {
        a.says == b.says && (in_place(a, b) || (base.text != other.text && a.text == b.text))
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
