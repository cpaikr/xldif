//! Format-neutral Office comparison primitives for `xldif` and `pptdif`.
//!
//! - [`package`]: the bounded ZIP container and its relationships.
//! - [`xml`]: a pull parser over one part.
//! - [`align`]: which items of two sequences are the same one.
//! - [`textdiff`]: which words of two texts differ.
//! - [`Error`] and its codes, which the tools' JSON carries.
//!
//! `pptdif` pins this crate to a revision of xldif. `docdif` still uses
//! its own modules (PLAN.md, "Shared crates").

pub mod align;
mod error;
pub mod package;
pub mod textdiff;
pub mod xml;

pub use error::{Error, ErrorCode};
