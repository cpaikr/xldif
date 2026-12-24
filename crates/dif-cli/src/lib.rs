//! What the command lines of `xldif`, `pptdif`, and `docdif` share: nothing
//! here knows a workbook from a presentation.
//!
//! - [`main`]: the process boundary: arguments in, one document and an exit
//!   status out. A tool says what its command line does ([`Tool`]) and what
//!   it is called ([`App`]).
//! - [`Output`] and [`Failure`]: what a command prints, in the JSON envelope
//!   of the process contract ([`CONTRACT_VERSION`]).
//! - [`release_check`]: whether a newer release is published.
//! - [`upgrade`]: replacing a release archive's executable with it.
//!
//! The crate lives in xldif's repository, and the other two take it as a Git
//! dependency pinned to a revision, as they do `dif-core` (PLAN.md, "Shared
//! crates").

mod envelope;
mod http;
mod process;
mod release;
pub mod release_check;
pub mod upgrade;

pub use envelope::{CONTRACT_VERSION, Failure, Output};
pub use process::{Tool, main};
pub use release::TARGET;

/// One of the tools: all this crate needs to know of it.
#[derive(Debug, Clone, Copy)]
pub struct App {
    /// Its command, its executable, and what its release archives are named
    /// for: `xldif`.
    pub name: &'static str,
    pub version: &'static str,
    /// Its repository on GitHub, where its releases are: `cpaikr/xldif`.
    pub repository: &'static str,
    /// What the names of its environment variables begin with: `XLDIF`.
    pub env: &'static str,
    /// What it reads, as messages say it: `workbook`.
    pub noun: &'static str,
    /// The target of the release archive it was built for, which the release
    /// workflow sets; `None` for a build from source.
    pub archive_target: Option<&'static str>,
}

impl App {
    /// The name of one of its environment variables.
    fn variable(&self, name: &str) -> String {
        format!("{}_{name}", self.env)
    }

    /// The value of a variable that only debug builds honor, so that tests can
    /// put a local server in GitHub's place or pose as another build.
    fn fixture(&self, name: &str) -> Option<String> {
        std::env::var(self.variable(name)).ok().filter(|value| cfg!(debug_assertions) && !value.is_empty())
    }
}

/// The tool the unit tests stand in for.
#[cfg(test)]
const TEST: App = App {
    name: "tooldif",
    version: "1.2.3",
    repository: "cpaikr/tooldif",
    env: "TOOLDIF",
    noun: "drawing",
    archive_target: None,
};
