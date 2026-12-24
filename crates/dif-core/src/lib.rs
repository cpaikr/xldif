//! What `xldif`, `pptdif`, and `docdif` share: nothing here knows a
//! workbook from a presentation.
//!
//! - [`package`]: the bounded ZIP container and its relationships.
//! - [`xml`]: a pull parser over one part.
//! - [`align`]: which items of two sequences are the same one.
//! - [`textdiff`]: which words of two texts differ.
//! - [`Error`] and its codes, which the tools' JSON carries.
//!
//! The crate lives in xldif's repository; the other two take it as a Git
//! dependency pinned to a revision (PLAN.md, "Shared crates"). A change here
//! reaches them when they move that revision, so it must not depend on
//! which of the three asks.

pub mod align;
mod error;
pub mod package;
pub mod textdiff;
pub mod xml;

pub use error::{Error, ErrorCode};
