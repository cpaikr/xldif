//! What one workbook may cost: how many things it may hold, how long its
//! names may be, and how often it may use one long text again.

use std::borrow::Cow;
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
    /// is charged for what a change may write out of it ([`cut`]), a record
    /// for eight bytes: all 65,530 links a sheet can have may go to one
    /// address as long as Excel takes.
    pub fn share(&mut self, text: &Arc<str>) -> Result<Arc<str>, Error> {
        if Arc::strong_count(text) > 1 {
            self.take_n(text.len().min(MAX_SHOWN) / 8)?;
        }
        Ok(Arc::clone(text))
    }
}

/// The most a change shows of a text that others may share, in characters.
/// Excel takes an address of up to 2,083.
pub const MAX_SHOWN: usize = 4_096;

/// What stands where a text is cut.
const CUT: &str = "… (cut here, ";

/// A text as a change shows it: whole, or its start and how long it is.
pub fn cut(text: &str, most: usize) -> Cow<'_, str> {
    match text.char_indices().nth(most) {
        None => Cow::Borrowed(text),
        Some((end, _)) => Cow::Owned(format!("{}{CUT}{} bytes in all)", &text[..end], text.len())),
    }
}

/// Two texts that differ, as a change shows them beside each other. Where
/// both are cut before they part, the second says that they do.
pub fn apart(base: String, other: String) -> (String, String) {
    let unseen = base == other && base.contains(CUT);
    (base, if unseen { other + " (the two differ further on)" } else { other })
}

/// The longest name read, in characters. Excel allows a sheet or a font 31,
/// and a number format, a defined name, or a cell style 255.
pub const MAX_NAME: usize = 1_024;

/// A name, or a refusal when it is longer than any program writes. Many
/// cells may use one name, and each change to one of them says it again.
pub fn short(what: impl fmt::Display, name: &str) -> Result<String, Error> {
    if name.len() > MAX_NAME && name.chars().nth(MAX_NAME).is_some() {
        let long = format!("{what} is longer than {MAX_NAME} characters");
        return Err(Error::new(ErrorCode::InvalidArchive, long).with_hint("Excel writes none longer than 255"));
    }
    Ok(name.to_owned())
}
