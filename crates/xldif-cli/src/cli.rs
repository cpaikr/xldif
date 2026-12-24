//! The command model. Help text here is the CLI's only command inventory.

use std::path::PathBuf;

use clap::{Parser, Subcommand, ValueEnum};

const ROOT_AFTER: &str = "\
Typical flow:
  1. xldif inspect book.xlsx                  sheets, ranges, counts (no contents)
  2. xldif compare old.xlsx new.xlsx --summary --format text
                                              where changes are, by sheet and kind
  3. xldif compare old.xlsx new.xlsx --sheet BS --kind formula,value --format text
                                              those changes, rows and columns aligned
  4. xldif cells new.xlsx --sheet BS --range A1:F40 --format text
  5. xldif series folder --format text        which saved versions are worth keeping

Output:
  Commands print one JSON object to stdout: {ok, command, result, warnings,
  error, metadata}. Exit status 0 = ok, 1 = failure, 2 = invalid invocation.
  Views accept --format text for a compact listing; failures stay JSON.
  --pretty indents JSON. Help and --version are plain text. A newer
  release, when published, is noted under `advisories`; see
  `xldif version --help`. `xldif upgrade` installs it over a release
  archive's xldif.exe.

Values are the results Excel last saved; xldif never recalculates. A warning
says when they may be stale (manual calculation, recalculate-on-open, or
formulas without a stored result).

Excel (Windows only) is used for two things, each with a warning:
  .xls, .xlsb, and password-protected workbooks are read through a copy a
  hidden Excel saves as .xlsx (set XLDIF_PASSWORD for a password to open,
  XLDIF_EXCEL_TIMEOUT for Excel's time limit in seconds).
  A workbook open in Excel is read as last saved; --unsaved reads what Excel
  holds now instead, without saving or changing the open workbook.";

#[derive(Debug, Parser)]
#[command(
    name = "xldif",
    bin_name = "xldif",
    version,
    about = "Compare Excel workbooks: values, formulas, formatting, and workbook objects.",
    after_help = ROOT_AFTER
)]
pub struct Cli {
    /// Indent JSON output.
    #[arg(long, global = true)]
    pub pretty: bool,

    /// Read a workbook that is open in Excel as Excel holds it now, unsaved
    /// edits included, instead of as last saved.
    #[arg(long, global = true)]
    pub unsaved: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Kind {
    Value,
    Formula,
    Format,
    Row,
    Column,
    Merge,
    Comment,
    Validation,
    ConditionalFormat,
    Hyperlink,
    Sheet,
    Name,
    Theme,
    ExternalLink,
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Align {
    /// Match rows and columns by labels and values.
    Content,
    /// Compare A1 with A1.
    Position,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    Json,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CompareFormat {
    Json,
    Text,
    /// A self-contained side-by-side report; needs -o.
    Html,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Workbook structure without cell contents: sheets, kinds, visibility,
    /// used ranges, cell and formula counts, defined names, tables with
    /// their columns, calculation settings, the date system, and the files
    /// external links name (`externalLinks`, in the order formulas number
    /// them: `[1]` is the first).
    Inspect {
        /// The workbook.
        book: PathBuf,
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// What changed between two workbooks. Sheets pair by name (or by
    /// content when renamed); rows and columns pair by labels and values, so
    /// an inserted row is one `row` change. Values are compared on paired
    /// rows and columns; formulas are compared after Excel's adjustment for
    /// inserted and deleted rows; hidden rows and columns, merges, comments,
    /// validation, conditional formats, hyperlinks, tables, sheet visibility
    /// and protection, defined names, the theme, and the files external links
    /// name are compared too.
    /// Formatting (cell formats, row heights, column widths, and the styles of
    /// rows, columns, and tables) is compared only with --formats.
    #[command(after_help = "Examples:
  xldif compare v1.xlsx v2.xlsx --summary --format text
  xldif compare v1.xlsx v2.xlsx --sheet BS --kind formula,value --format text
  xldif compare v1.xlsx v2.xlsx --sheet BS --kind value --computed
  xldif compare v1.xlsx v2.xlsx --limit 0 --tolerance 0.005 -o changes.json
  xldif compare v1.xlsx v2.xlsx --format html -o report.html
  xldif compare v1.xlsx v2.xlsx --formats --kind format --format text

Reading the result:
  summary counts every change. Each sheet's counts, and objectCounts for the
  workbook, count its changes by kind, listed or not (valueComputed for
  values a formula fills, apart from value). --summary prints only these
  counts, with each sheet's status, and no changes: read it first, then
  narrow with --sheet and --kind. --limit is shared across sheets and kinds,
  so a listing samples every sheet: each sheet's changes of one kind (and
  the workbook's) get an equal share, what a share does not need goes to
  the others, and the rest goes to formulas, external links, names, sheets,
  rows, columns, and values first. `listed` counts the changes listed, and
  `omitted` what the filters and --limit left out, by sheet and the keys
  counts uses (valueComputed for values a formula fills, whatever left them
  out), so for every sheet and key, listed plus omitted is the count. With
  -o, stdout carries the --summary result plus `written`, `bytes`, and, for
  a listing (not --summary), `listed`. Each change has
  a stable id, a kind (value, formula, format, row, column, merge, comment, validation,
  conditional-format, hyperlink, table, sheet, name, theme, external-link), a status (changed, onlyBase, onlyOther, moved), base
  and other locations, and a numeric delta. A
  formula change shows both formulas and `expected`: the base formula as
  Excel would have adjusted it for inserted and deleted rows and columns
  (also on a changed validation, conditional format, or name). When that is
  what the other formula says, Excel made the change: what the formula read
  was deleted, and a reference became #REF!.
  The same change filled down or across folds into one change with a range;
  formulas that differ only by that adjustment are counted in
  summary.formulasAdjusted and not listed. summary.valueInput counts value
  changes between constants (typed by a person) and summary.valueComputed
  those on cells a formula or a pivot table fills, each marked computed: true;
  value is both. A reference to another workbook
  ([1]Prices!A1) is compared by the file its number names, not by the number;
  an externalLink change (id externalLink:<base number>:<other number>) names
  a file linked on one side only, or the two files one number names.
  alignment.rows/cols are runs [base start, other start, length].
  formatsCompared says whether formatting was compared (--formats, or
  --kind format). Value changes on cells a formula or a pivot table fills are listed only
  with --computed: one edit can recalculate thousands of cells and push the
  edits themselves past --limit. They are still counted in
  summary.valueComputed and in omitted as valueComputed, and computedListed
  says whether they are listed. An HTML report holds every kind of change
  behind filters: typed values and formulas shown at first, values a formula
  fills hidden, formatting shown only with --formats. Its stdout result
  counts formatting either way (formatsCompared is true), since the report
  holds it. --limit does not apply to it: it lists up to 20,000 changes, and
  says which sheets and kinds have more.")]
    Compare {
        /// The earlier workbook (left side).
        base: PathBuf,
        /// The later workbook (right side).
        other: PathBuf,
        /// Only the sheet with this name in either workbook.
        #[arg(long)]
        sheet: Option<String>,
        /// Only these kinds of change.
        #[arg(long, value_enum, value_delimiter = ',')]
        kind: Vec<Kind>,
        /// Also compare formatting: cell formats, row heights, column
        /// widths, and the styles of rows, columns, and tables. Implied by
        /// --kind format.
        #[arg(long)]
        formats: bool,
        /// Also list value changes on cells a formula or a pivot table fills
        /// (computed: true), such as results recalculated after an edit.
        #[arg(long)]
        computed: bool,
        /// The most changes to list, shared across sheets and kinds; 0
        /// lists every change the other options ask for. Not for a report.
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Count changes by sheet and kind without listing them. Not with
        /// --kind or --format html.
        #[arg(long)]
        summary: bool,
        /// Also list sheets with no changes.
        #[arg(long)]
        all: bool,
        /// Numbers closer than this are equal.
        #[arg(long, default_value_t = 0.0)]
        tolerance: f64,
        #[arg(long, value_enum, default_value_t = Align::Content)]
        align: Align,
        #[arg(long, value_enum, default_value_t = CompareFormat::Json)]
        format: CompareFormat,
        /// Write the report here (required for html); stdout then carries
        /// the --summary result, with `written` and `bytes`.
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Replace an existing output file (never a compared workbook).
        #[arg(long)]
        force: bool,
    },
    /// Cells with a value or formula, row by row: address, type, stored
    /// value, what the cell shows, number format, formula text, and whether
    /// its row or column is hidden. Without --sheet, every worksheet.
    #[command(after_help = "\
Examples:
  xldif cells book.xlsx --limit 0                  every cell of every worksheet
  xldif cells book.xlsx --sheet BS
  xldif cells book.xlsx --sheet BS --range B10:F30 --format text
  xldif cells book.xlsx --range A1:F40             that range on every worksheet

Without --sheet, result.sheets lists every worksheet in workbook order, hidden
ones included, each with its visibility, cells, and omitted; chartsheets hold
no cells and are left out. --limit caps the total across sheets, filled in
workbook order; each sheet's omitted counts its cells not listed, and
result.omitted the sum. With --sheet, result is that sheet's cells and
omitted.

numberFormat is the format code display follows (absent for General);
hiddenRow and hiddenColumn appear only when true. A shared formula shows, on
every cell that shares it, the formula as that cell reads it (formulaKind
\"shared\"); formulaRange appears on the anchor.")]
    Cells {
        /// The workbook (.xlsx or .xlsm).
        book: PathBuf,
        /// Only the sheet with this exact name; every worksheet when absent.
        #[arg(long)]
        sheet: Option<String>,
        /// Only cells inside this range, such as A1:F40, B5, B:D, or 3:5.
        #[arg(long)]
        range: Option<String>,
        /// The most cells to list; 0 lists every cell.
        #[arg(long, default_value_t = 1000)]
        limit: usize,
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// Saved versions of workbooks in a folder, and which are worth
    /// keeping. Versions are .xlsx/.xlsm files whose names differ only by a
    /// `_YYMMDD_HHMM` stamp (any suffix after it, such as `_review`, stays in
    /// the series), ordered by that stamp. Each version is compared with the
    /// last version kept, so small edits add up. Nothing is deleted.
    #[command(after_help = "Examples:
  xldif series WP --format text
  xldif series WP --recursive --min-edits 50 --format text

Reading the result:
  edits counts what a person changed since the last version kept: values
  typed, changed, or cleared between constants (summary.valueInput), formula
  changes (a fill counted once), and rows, columns, and sheets added,
  removed, moved, or renamed. Values recalculated by formulas
  (summary.valueComputed), formats, and workbook objects are reported but not
  counted. A version is kept when it is the first or the newest, has at least
  --min-edits edits, or could not be read (reason first, latest, edited,
  unreadable); the rest have reason fewEdits and keep false. removableBytes
  is the space the versions not kept take. Excel's lock files (~$name) and
  workbooks without a stamp are listed under skipped. Names alike apart from
  case are one series; a name's last stamp is its version. With --unsaved,
  only versions another program holds open are read through Excel.")]
    Series {
        /// The folder holding the versions.
        folder: PathBuf,
        /// Also look in subfolders; each folder's versions are their own
        /// series.
        #[arg(long)]
        recursive: bool,
        /// Keep a version with at least this many edits since the last
        /// version kept.
        #[arg(long, default_value_t = 200)]
        min_edits: usize,
        /// Numbers closer than this are equal.
        #[arg(long, default_value_t = 0.0)]
        tolerance: f64,
        #[arg(long, value_enum, default_value_t = Format::Json)]
        format: Format,
    },
    /// This executable's version, contract, and release target; with
    /// --check, also whether a newer release is published.
    #[command(after_help = "Examples:
  xldif version
  xldif version --check

Release checks:
  After a successful command that prints JSON, a release build may add an
  `advisories` entry (code update_available) when a newer release is
  published. It looks once a day (an hour after a failed look), within
  1.5 seconds, by fetching the latest release's manifest from github.com;
  nothing about workbooks is sent. The result is cached in
  %LOCALAPPDATA%\\xldif\\cache on Windows (XLDIF_CACHE_DIR overrides it). Set
  XLDIF_NO_UPDATE_CHECK=1 to turn every check off, this one included.
  --check always reports what it knows, including why it could not tell.
  installation says how this xldif was installed: release_archive (`xldif
  upgrade` updates it) or source (cargo install updates it). xldif installs
  nothing unless `xldif upgrade` is run.")]
    Version {
        /// Also report whether a newer release is published.
        #[arg(long)]
        check: bool,
    },
    /// Replace this xldif.exe with the latest release.
    #[command(after_help = "Examples:
  xldif upgrade --check
  xldif upgrade

Only an executable from a release archive upgrades itself; one built from
source (cargo install) fails with unmanaged_installation and names the cargo
command that updates it. upgrade asks GitHub for the latest release,
downloads this platform's archive, checks it against the release's SHA-256,
runs the new executable to confirm its version, and swaps it in beside the
running one, which stays as .xldif-old-<pid>.exe until the next upgrade
removes it. result.status is up_to_date, ahead, update_available or
incomplete_distribution (with --check), or upgraded. --check downloads no
archive. XLDIF_NO_UPDATE_CHECK does not apply: upgrade is always explicit.")]
    Upgrade {
        /// Report what an upgrade would do without downloading or changing
        /// anything.
        #[arg(long)]
        check: bool,
    },
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Inspect { .. } => "inspect",
            Self::Compare { .. } => "compare",
            Self::Cells { .. } => "cells",
            Self::Series { .. } => "series",
            Self::Version { .. } => "version",
            Self::Upgrade { .. } => "upgrade",
        }
    }
}
