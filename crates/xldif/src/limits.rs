//! What one workbook may cost: how many things it may hold, how long its
//! names may be, and how often it may use one long text again.

use std::borrow::Cow;
use std::cell::Cell;
use std::fmt;
use std::sync::Arc;

use dif_core::package;

use crate::{Error, ErrorCode};

/// Bounds on what one workbook may make the reader do. The defaults sit far
/// above real workbooks; tests lower them to exercise each bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// What the container may hold.
    pub package: package::Limits,
    /// Cells, rows, shared strings, sheets, names, comments, rules, and the
    /// rest a workbook has many of, together (about 100 bytes of memory
    /// each).
    pub max_records: usize,
    /// Formula text written out for the cells of shared formulas, which the
    /// file stores once: a long anchor shared by many cells would otherwise
    /// cost its length once per cell.
    pub max_formula_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { package: package::Limits::default(), max_records: 20_000_000, max_formula_bytes: 1 << 29 }
    }
}

/// Counts records against [`Limits::max_records`], so memory stays
/// proportional to the limit whatever the file's compression ratio.
pub struct Budget {
    left: usize,
    limit: usize,
    pub formula_bytes_left: u64,
}

impl Budget {
    pub const fn new(limits: &Limits) -> Self {
        Self { left: limits.max_records, limit: limits.max_records, formula_bytes_left: limits.max_formula_bytes }
    }

    pub fn take(&mut self) -> Result<(), Error> {
        self.take_n(1)
    }

    pub fn take_n(&mut self, n: usize) -> Result<(), Error> {
        self.left = self.left.checked_sub(n).ok_or_else(|| {
            Error::new(ErrorCode::InvalidArchive, format!("the workbook has more than {} records", self.limit))
                .with_hint("cells, rows, shared strings, sheets, names, and the like all count toward this bound")
        })?;
        Ok(())
    }

    /// One more use of a text that is stored once. Each use after the first
    /// is charged for what a change may write out of it ([`cut`]; a character
    /// takes up to four bytes), a record for eight bytes: all 65,530 links a
    /// sheet can have may go to one address as long as Excel takes.
    pub fn share(&mut self, text: &Arc<str>) -> Result<Arc<str>, Error> {
        if Arc::strong_count(text) > 1 {
            self.take_n(text.len().min(4 * MAX_SHOWN) / 8)?;
        }
        Ok(Arc::clone(text))
    }
}

/// The most a change shows of a text that others may share, in characters:
/// the longest address Excel takes.
pub const MAX_SHOWN: usize = 2_083;

/// A text as a change shows it: whole, or its start and how long it is.
pub fn cut(text: &str, most: usize) -> Cow<'_, str> {
    match text.char_indices().nth(most) {
        None => Cow::Borrowed(text),
        Some((end, _)) => Cow::Owned(format!("{}… (cut here, {} bytes in all)", &text[..end], text.len())),
    }
}

/// Two texts cut alike, as a change shows them beside each other. Where both
/// are cut before they part, the second says that they do.
pub fn apart<'a>(base: &'a str, other: &'a str, most: usize) -> (Cow<'a, str>, Cow<'a, str>) {
    let (a, mut b) = (cut(base, most), cut(other, most));
    if a == b && base != other {
        b.to_mut().push_str(" (the two differ further on)");
    }
    (a, b)
}

/// The most characters shown of a formula that is written out: as many as a
/// cell can hold.
const MAX_WRITTEN: usize = 32_767;

/// Room for the formulas written out for each of many cells or rules. A file
/// stores a sheet's name once, and a formula of a few bytes says it any number
/// of times.
#[derive(Debug, Clone)]
pub struct Room(Cell<usize>);

impl Room {
    pub const fn new(bytes: usize) -> Self {
        Self(Cell::new(bytes))
    }

    /// Takes so many bytes of the room, if it has them.
    pub fn take(&self, bytes: usize) -> bool {
        let left = self.0.get().checked_sub(bytes);
        self.0.set(left.unwrap_or(self.0.get()));
        left.is_some()
    }

    /// The text while there is room for it, no longer than a cell's, and then
    /// only its first hundred characters.
    pub fn place(&self, text: String) -> String {
        let start = match cut(&text, MAX_WRITTEN) {
            Cow::Borrowed(_) => None,
            Cow::Owned(start) => Some(start),
        };
        let text = start.unwrap_or(text);
        if self.take(text.len()) { text } else { cut(&text, 100).into_owned() }
    }
}

/// The longest name read, in characters. Excel allows a sheet or a font 31,
/// and a defined name or a cell style 255.
pub const MAX_NAME: usize = 256;

/// The longest number format code read, in characters. Excel allows 255 as
/// typed, and the file may spell the same code longer: in English, and with a
/// backslash before each plain character.
pub const MAX_CODE: usize = 1_024;

/// The longest word of a format read, in characters: a pattern, a color, or a
/// size as written.
pub const MAX_WORD: usize = 64;

/// A text of at most `most` characters, or a refusal: many cells may use one
/// name or format, and each change to one of them says it again.
pub fn short(what: impl fmt::Display, text: &str, most: usize) -> Result<String, Error> {
    if text.len() > most && text.chars().nth(most).is_some() {
        let long = format!("{what} is longer than {most} characters");
        return Err(Error::new(ErrorCode::InvalidArchive, long).with_hint("Excel writes none so long"));
    }
    Ok(text.to_owned())
}

/// A measure as its number says it, with at most four decimals: a font's size,
/// a row's height, a column's width, a color's tint. Programs write `15` or
/// `15.0`, and versions of Excel differ from the fifth decimal of a tint on.
/// What is no number stays as it is written.
pub fn measure(text: &str) -> String {
    match text.trim().parse::<f64>() {
        // Excel's widths are in 256ths, and many of those lie halfway between
        // two numbers of four decimals. So these round a little below half.
        Ok(n) if n.abs() < 1e9 => ((n * 1e4 + 0.5001).floor() / 1e4).to_string(),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Room, measure};

    #[test]
    fn a_measure_is_its_number_however_it_is_written() {
        for (written, shown) in [
            ("15", "15"),
            ("15.0", "15"),
            ("1.5E1", "15"),
            ("0.79998168889431442", "0.8"),
            ("-0.249977111117893", "-0.25"),
            ("-0.14999847407452621", "-0.15"),
            ("8.7109375", "8.7109"),
            // 10 + 8/256, whole and cut short by another program.
            ("10.03125", "10.0313"),
            ("10.031249999999", "10.0313"),
            ("-0.00001", "0"),
            ("", ""),
            ("wide", "wide"),
            ("NaN", "NaN"),
            ("1e300", "1e300"),
        ] {
            assert_eq!(measure(written), shown, "{written}");
        }
        assert_ne!(measure("15.75"), measure("15.7501"));
    }

    #[test]
    fn a_text_is_placed_whole_until_the_room_is_used() {
        let room = Room::new(500);
        let text = |n: usize| "k".repeat(n);
        assert_eq!(room.place(text(300)), text(300));
        // The next does not fit, and leaves what room there is to the others.
        assert_eq!(room.place(text(300)), format!("{}… (cut here, 300 bytes in all)", text(100)));
        assert_eq!(room.place(text(200)), text(200));
        assert_eq!(room.place(text(101)), format!("{}… (cut here, 101 bytes in all)", text(100)));
        assert_eq!(room.place(text(100)), text(100));
        // However much room there is, one text takes no more than a cell's.
        let shown = Room::new(1 << 20).place(text(40_000));
        assert_eq!(shown, format!("{}… (cut here, 40000 bytes in all)", text(32_767)));
    }
}
