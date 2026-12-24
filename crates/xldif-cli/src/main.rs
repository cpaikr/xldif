//! `xldif`: the command line over the `xldif` library. The process boundary,
//! the JSON envelope, release checks, and upgrades are `dif-cli`'s, shared with
//! `pptdif` and `docdif`.

mod cli;
mod commands;
mod excel;
mod series;

use std::path::PathBuf;
use std::process::ExitCode;

use dif_cli::{App, Failure, Output, Tool};

use crate::cli::{Cli, Command};

const APP: App = App {
    name: "xldif",
    version: env!("CARGO_PKG_VERSION"),
    repository: "cpaikr/xldif",
    env: "XLDIF",
    noun: "workbook",
    archive_target: option_env!("XLDIF_ARCHIVE_TARGET"),
};

impl Tool for Cli {
    const APP: App = APP;

    fn name(&self) -> &'static str {
        self.command.name()
    }

    fn pretty(&self) -> bool {
        self.pretty
    }

    fn files_beside_a_check(&self) -> Option<Vec<PathBuf>> {
        match &self.command {
            Command::Inspect { book, .. } | Command::Cells { book, .. } => Some(vec![book.clone()]),
            Command::Compare { base, other, output, .. } => {
                Some([Some(base), Some(other), output.as_ref()].into_iter().flatten().cloned().collect())
            }
            Command::Series { .. } => Some(Vec::new()),
            // These report releases themselves.
            Command::Version { .. } | Command::Upgrade { .. } => None,
        }
    }

    fn run(self) -> Result<Output, Failure> {
        commands::run(self.command, self.unsaved)
    }
}

fn main() -> ExitCode {
    dif_cli::main::<Cli>()
}
