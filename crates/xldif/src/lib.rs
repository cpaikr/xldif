//! `xldif`: reading and content-aligned comparison of Excel workbooks.
//!
//! The library owns every workbook rule and has no process I/O; the
//! `xldif-cli` crate adapts it to the process contract. See `ARCHITECTURE.md`
//! for the module map and `PLAN.md` for the milestones.

mod carry;
pub mod cellref;
mod common;
pub mod diff;
mod diff_objects;
mod diff_rules;
pub mod formula;
pub mod html;
mod limits;
mod links;
pub mod model;
pub mod numfmt;
pub mod reader;
pub mod rich;
pub mod series;
mod sheet_objects;
pub mod styles;
pub mod tables;
pub mod views;
mod xstring;

pub use dif_core::{Error, ErrorCode};
pub use limits::Limits;
pub use reader::{read_bytes, read_bytes_with, read_path, read_path_with};
