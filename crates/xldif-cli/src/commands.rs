//! Runs one parsed command against the library.

use std::fmt::Write as _;
use std::path::Path;

use dif_cli::{Failure, Output, release_check, upgrade};
use serde::Serialize;
use xldif::cellref::Range;
use xldif::diff::{self, AlignMode, Change, CompareOptions, Counts, Filter, Listing, Location, Overview, Status};
use xldif::model::Warning;
use xldif::views::{self, AllCells, CellView, Cells, Inspection, JsonValue};
use xldif::{Error, ErrorCode};

use crate::APP;
use crate::cli::{Align, Command, CompareFormat, Format, Kind};

/// The warnings of a command that reads no workbook.
const NONE: Vec<Warning> = Vec::new();

fn file_label(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

pub fn run(command: Command, unsaved: bool) -> Result<Output, Failure> {
    match command {
        Command::Version { check } => {
            let mut result = serde_json::json!({
                "version": APP.version,
                "contract": dif_cli::CONTRACT_VERSION,
                "target": dif_cli::TARGET,
                "installation": upgrade::installation(&APP),
            });
            if check {
                result["release"] = serde_json::json!(release_check::explicit_check(&APP));
            }
            Ok(Output::json(result, NONE))
        }
        Command::Upgrade { check } => Ok(Output::json(upgrade::run(&APP, check)?, NONE)),
        Command::Inspect { book, format } => {
            let wb = crate::excel::read(&book, unsaved)?;
            let (inspection, warnings) = views::inspect(&file_label(&book), &wb);
            Ok(match format {
                Format::Json => Output::json(inspection, warnings),
                Format::Text => Output::Text(inspect_text(&inspection, &warnings)),
            })
        }
        Command::Compare {
            base,
            other,
            sheet,
            kind,
            formats,
            computed,
            limit,
            summary,
            all,
            tolerance,
            align,
            format,
            output,
            force,
        } => {
            if format == CompareFormat::Html && output.is_none() {
                return Err(Error::new(ErrorCode::InvalidArgument, "--format html needs -o FILE")
                    .with_hint("for example: xldif compare a.xlsx b.xlsx --format html -o report.html")
                    .into());
            }
            if summary && format == CompareFormat::Html {
                return Err(Error::new(ErrorCode::InvalidArgument, "--summary does not apply to --format html")
                    .with_hint("the report holds every change; use --summary with --format json or text")
                    .into());
            }
            if summary && !kind.is_empty() {
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    "--summary counts every kind; --kind narrows a listing",
                )
                .with_hint("read the counts with --summary, then list one kind with --kind and no --summary")
                .into());
            }
            if !(tolerance >= 0.0 && tolerance.is_finite()) {
                return Err(
                    Error::new(ErrorCode::InvalidArgument, "--tolerance must be a finite number of 0 or more").into()
                );
            }
            let (b, o) = (crate::excel::read(&base, unsaved)?, crate::excel::read(&other, unsaved)?);
            let options = CompareOptions {
                tolerance,
                align: match align {
                    Align::Content => AlignMode::Content,
                    Align::Position => AlignMode::Position,
                },
            };
            if let Some(name) = &sheet
                && b.sheet(name).is_none()
                && o.sheet(name).is_none()
            {
                let names: std::collections::BTreeSet<&str> =
                    b.sheets.iter().chain(&o.sheets).map(|s| s.name.as_str()).collect();
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    format!("neither workbook has a sheet named {name:?}"),
                )
                .with_hint(format!("sheets: {}", views::quoted_names(names.into_iter())))
                .into());
            }
            let comparison = diff::compare(&file_label(&base), &b, &file_label(&other), &o, options);
            let warnings = comparison.warnings.clone();
            let formats = formats || kind.contains(&Kind::Format);
            let kinds = kind
                .into_iter()
                .map(|k| match k {
                    Kind::Value => diff::Kind::Value,
                    Kind::Formula => diff::Kind::Formula,
                    Kind::Format => diff::Kind::Format,
                    Kind::Merge => diff::Kind::Merge,
                    Kind::Comment => diff::Kind::Comment,
                    Kind::Validation => diff::Kind::Validation,
                    Kind::ConditionalFormat => diff::Kind::ConditionalFormat,
                    Kind::Hyperlink => diff::Kind::Hyperlink,
                    Kind::Sheet => diff::Kind::Sheet,
                    Kind::Name => diff::Kind::Name,
                    Kind::Theme => diff::Kind::Theme,
                    Kind::ExternalLink => diff::Kind::ExternalLink,
                    Kind::Table => diff::Kind::Table,
                    Kind::Row => diff::Kind::Row,
                    Kind::Column => diff::Kind::Column,
                })
                .collect();
            if format == CompareFormat::Html {
                // The report shows every sheet, and every change that a browser
                // can take: --limit does not apply, and the report says what it
                // has no room for. It always holds formatting, behind a toggle
                // that starts in the state --formats asks for.
                let limit = Some(xldif::html::MAX_CHANGES);
                let (listing, mut overview) =
                    comparison.list_with_overview(&Filter { sheet, kinds, limit, all: true, ..Filter::default() });
                // stdout names every sheet that differs (every sheet with
                // --all), not every sheet the report draws. Its counts include
                // formatting, which the report holds, so formatsCompared is
                // true and, unlike --summary without --formats, a sheet whose
                // only changes are formatting is named.
                overview.sheets.retain(|s| all || s.status != Status::Same);
                let html = xldif::html::render_html(&listing, &b, &o, &warnings, formats);
                let path = output.expect("checked above");
                write_output(&path, html.as_bytes(), &[&base, &other], force)?;
                return Ok(Output::json(Saved::new(overview, &path, html.len(), Some(listing.listed)), warnings));
            }
            let filter = Filter {
                sheet,
                kinds,
                limit: (limit > 0).then_some(limit),
                all,
                without_formatting: !formats,
                without_computed: !computed,
            };
            let (view, overview) = if summary {
                let overview = comparison.overview(&filter);
                (View::Counts(overview.clone()), overview)
            } else {
                let (listing, overview) = comparison.list_with_overview(&filter);
                (View::Changes(listing), overview)
            };
            let Some(path) = output else {
                return Ok(match format {
                    CompareFormat::Text => Output::Text(view.text(&warnings)),
                    _ => Output::json(view, warnings),
                });
            };
            let text = match format {
                CompareFormat::Text => view.text(&warnings),
                _ => serde_json::to_string_pretty(&view).expect("views always serialize"),
            };
            write_output(&path, text.as_bytes(), &[&base, &other], force)?;
            Ok(Output::json(Saved::new(overview, &path, text.len(), view.listed()), warnings))
        }
        Command::Series { folder, recursive, min_edits, tolerance, format } => {
            crate::series::run(&folder, recursive, min_edits, tolerance, format, unsaved)
        }
        Command::Cells { book, sheet, range, limit, format } => {
            let range = range
                .map(|r| {
                    Range::parse(&r).ok_or_else(|| {
                        Error::new(ErrorCode::InvalidArgument, format!("--range {r:?} is not a cell or range"))
                            .with_hint("use A1 notation, such as B5, A1:F40, or B:D")
                    })
                })
                .transpose()?;
            let wb = crate::excel::read(&book, unsaved)?;
            let limit = (limit > 0).then_some(limit);
            let warnings = views::warnings(&wb);
            let Some(sheet) = sheet else {
                let listed = views::all_cells(&wb, range, limit);
                return Ok(match format {
                    Format::Json => Output::json(listed, warnings),
                    Format::Text => Output::Text(all_cells_text(&listed, &warnings)),
                });
            };
            let listed = views::cells(&wb, views::find_sheet(&wb, &sheet)?, range, limit);
            Ok(match format {
                Format::Json => Output::json(listed, warnings),
                Format::Text => Output::Text(cells_text(&listed, &warnings)),
            })
        }
    }
}

/// What `compare` answers with: the changes, or with `--summary` how many
/// there are.
#[derive(Serialize)]
#[serde(untagged)]
enum View {
    Changes(Listing),
    Counts(Overview),
}

impl View {
    fn text(&self, warnings: &[Warning]) -> String {
        match self {
            Self::Changes(listing) => compare_text(listing, warnings),
            Self::Counts(overview) => summary_text(overview, warnings),
        }
    }

    /// How many changes it lists; a count lists none.
    fn listed(&self) -> Option<usize> {
        match self {
            Self::Changes(listing) => Some(listing.listed),
            Self::Counts(_) => None,
        }
    }
}

/// What stdout carries when a comparison goes to a file: the overview
/// `--summary` prints, plus where the file is, its size, and how many
/// changes it lists.
#[derive(Serialize)]
struct Saved {
    #[serde(flatten)]
    overview: Overview,
    written: String,
    bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    listed: Option<usize>,
}

impl Saved {
    fn new(overview: Overview, path: &Path, bytes: usize, listed: Option<usize>) -> Self {
        Self { overview, written: path.display().to_string(), bytes, listed }
    }
}

/// Writes a report through a temporary file and a rename, refusing to
/// replace a compared workbook at all and any other file without --force.
fn write_output(path: &Path, bytes: &[u8], inputs: &[&Path], force: bool) -> Result<(), Failure> {
    let same_file = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    };
    if inputs.iter().any(|input| same_file(path, input)) {
        return Err(Error::new(ErrorCode::OutputExists, "refusing to write the report over a compared workbook").into());
    }
    if path.is_dir() {
        return Err(Error::new(ErrorCode::InvalidArgument, format!("{} is a directory", path.display()))
            .with_hint("give -o a file name, such as report.html")
            .into());
    }
    if path.exists() && !force {
        return Err(Error::new(ErrorCode::OutputExists, format!("{} already exists", path.display()))
            .with_hint("pass --force to replace it")
            .into());
    }
    let io =
        |e: std::io::Error| Failure::from(Error::new(ErrorCode::IoError, format!("writing {}: {e}", path.display())));
    // A fresh temporary file beside the target (create_new never touches an
    // existing file, so it cannot clobber an input), renamed over the target
    // only once it is complete; rename replaces an existing file atomically.
    let mut attempt = 0u32;
    let (temp, mut file) = loop {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".xldif-{}-{attempt}.tmp", std::process::id()));
        let temp = std::path::PathBuf::from(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => break (temp, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => attempt += 1,
            Err(e) => return Err(io(e)),
        }
    };
    let written = std::io::Write::write_all(&mut file, bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written.and_then(|()| std::fs::rename(&temp, path)) {
        let _ = std::fs::remove_file(&temp);
        return Err(io(e));
    }
    Ok(())
}

fn inspect_text(i: &Inspection, warnings: &[Warning]) -> String {
    let mut out = String::new();
    let settings = [
        (i.calculation.full_calc_on_load, ", recalculates on open"),
        (i.calculation.iterative, ", iterative"),
        (i.calculation.precision_as_displayed, ", precision as displayed"),
    ];
    let settings: String = settings.into_iter().filter(|(on, _)| *on).map(|(_, says)| says).collect();
    let _ = writeln!(
        out,
        "{} ({:?}, {} dates, calculation {:?}{settings})",
        escape(&i.file),
        i.format,
        if i.date1904 { "1904" } else { "1900" },
        i.calculation.mode,
    );
    for s in &i.sheets {
        let _ = writeln!(
            out,
            "{}\t{}\t{:?}\t{:?}\t{}\tcells {}\tformulas {}",
            s.index + 1,
            escape(&s.name),
            s.kind,
            s.visibility,
            s.used_range.as_deref().unwrap_or("-"),
            s.cells,
            s.formulas
        );
    }
    for n in &i.defined_names {
        let scope = escape(n.scope.as_deref().unwrap_or("workbook"));
        let _ = writeln!(out, "name\t{}\t{scope}\t{}", escape(&n.name), escape(&n.refers_to));
    }
    for t in &i.tables {
        let columns: Vec<String> = t.columns.iter().map(|column| escape(column)).collect();
        let _ = writeln!(out, "table\t{}\t{}\t{}\t{}", escape(&t.name), escape(&t.sheet), t.range, columns.join(", "));
    }
    for (n, target) in (1..).zip(&i.external_links) {
        let _ = writeln!(out, "link\t[{n}]\t{}", escape(target));
    }
    write_warnings(&mut out, warnings);
    out
}

pub(crate) fn write_warnings(out: &mut String, warnings: &[Warning]) {
    for w in warnings {
        let _ = writeln!(out, "warning\t{}\t{}", w.code, escape(&w.message));
    }
}

/// Text from a workbook, made safe for a one-record-per-line listing in a
/// terminal: backslashes, tabs, and line breaks are escaped so they cannot
/// split or blur a line, and every other control character (such as ESC,
/// which could start a terminal escape sequence) is shown as `\u{..}`.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

fn cells_text(c: &Cells, warnings: &[Warning]) -> String {
    let mut out = String::new();
    write_cells(&mut out, &c.cells);
    if c.cells.is_empty() && c.omitted == 0 {
        out.push_str("(no cells)\n");
    }
    if c.omitted > 0 {
        let _ = writeln!(out, "... {} more cells (raise --limit, or 0 for all)", c.omitted);
    }
    write_warnings(&mut out, warnings);
    out
}

/// Every worksheet under a `[name]` heading (with its visibility when not
/// visible), then the lines `cells_text` prints for one sheet.
fn all_cells_text(c: &AllCells, warnings: &[Warning]) -> String {
    let mut out = String::new();
    for (i, sheet) in c.sheets.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let visibility = match sheet.visibility {
            xldif::model::Visibility::Visible => "",
            xldif::model::Visibility::Hidden => " hidden",
            xldif::model::Visibility::VeryHidden => " very hidden",
        };
        let _ = writeln!(out, "[{}]{visibility}", escape(&sheet.sheet));
        write_cells(&mut out, &sheet.cells);
        if sheet.cells.is_empty() && sheet.omitted == 0 {
            out.push_str("(no cells)\n");
        }
        if sheet.omitted > 0 {
            let _ = writeln!(out, "... {} more cells", sheet.omitted);
        }
    }
    if c.sheets.is_empty() {
        out.push_str("(no worksheets)\n");
    }
    if c.omitted > 0 {
        let _ = writeln!(out, "\n... {} more cells in all (raise --limit, or 0 for all)", c.omitted);
    }
    write_warnings(&mut out, warnings);
    out
}

/// One line per cell: address, type, value, what it shows, and formula.
fn write_cells(out: &mut String, cells: &[CellView]) {
    for cell in cells {
        let value = match &cell.value {
            None => String::new(),
            Some(JsonValue::Number(n)) => n.to_string(),
            Some(JsonValue::Text(t)) => escape(t),
            Some(JsonValue::Bool(b)) => b.to_string(),
        };
        let _ = write!(out, "{}\t{}\t{value}", cell.cell, cell.kind);
        if let Some(shown) = &cell.display {
            let _ = write!(out, " [{}]", escape(shown));
        }
        if let Some(f) = &cell.formula {
            let _ = write!(out, "\t={}", escape(f));
        }
        out.push('\n');
    }
}

fn value_text(v: Option<&JsonValue>) -> String {
    match v {
        None => "(empty)".to_owned(),
        Some(JsonValue::Number(n)) => n.to_string(),
        // Debug quoting also escapes control characters.
        Some(JsonValue::Text(t)) => format!("{t:?}"),
        Some(JsonValue::Bool(b)) => b.to_string(),
    }
}

/// A value with what the cell shows, when that differs: `45382 [31-Mar-24]`.
fn located_value(l: Option<&Location>) -> String {
    let value = value_text(l.and_then(|l| l.value.as_ref()));
    match l.and_then(|l| l.display.as_deref()) {
        Some(shown) => format!("{value} [{}]", escape(shown)),
        None => value,
    }
}

fn reference(l: Option<&Location>) -> String {
    l.and_then(|l| l.place.reference()).unwrap_or_else(|| "-".to_owned())
}

fn change_text(c: &Change) -> String {
    let mut line = format!(
        "{}\t{}\t{}→{}",
        c.kind.as_str(),
        c.status.as_str(),
        reference(c.base.as_ref()),
        reference(c.other.as_ref())
    );
    if c.kind == diff::Kind::Value {
        let _ = write!(line, "\t{} → {}", located_value(c.base.as_ref()), located_value(c.other.as_ref()));
        if let Some(d) = c.delta {
            let _ = write!(line, " ({d:+})");
        }
    }
    let none = || "(none)".to_owned();
    if c.kind == diff::Kind::Formula {
        let shown = |l: Option<&Location>| {
            l.and_then(|l| l.formula.as_deref()).map_or_else(none, |f| format!("={}", escape(f)))
        };
        let _ = write!(line, "\t{} → {}", shown(c.base.as_ref()), shown(c.other.as_ref()));
        if let Some(e) = &c.expected {
            let _ = write!(line, " (expected ={})", escape(e));
        }
    }
    for p in &c.properties {
        // A comment may have no author, and a rule nothing to say.
        let [base, other] = [&p.base, &p.other].map(|text| if text.is_empty() { none() } else { escape(text) });
        let _ = write!(line, "\t{}: {base} → {other}", p.name);
    }
    if c.kind != diff::Kind::Formula
        && let Some(e) = &c.expected
    {
        let _ = write!(line, " (expected {})", escape(e));
    }
    if c.properties.is_empty()
        && let Some(text) = c.other.as_ref().or(c.base.as_ref()).and_then(|l| l.text.as_deref())
    {
        let _ = write!(line, "\t{}", escape(text));
    }
    line
}

/// The files and every count in one line, then whether formatting was
/// compared.
fn write_summary(out: &mut String, base: &diff::Side, other: &diff::Side, s: &diff::Summary, formats_compared: bool) {
    let _ = writeln!(
        out,
        "{} → {}: {} sheet(s) changed, {} only in base, {} only in other, {} renamed; rows +{} -{} moved {} restyled {}; columns +{} -{} moved {} restyled {}; {} value, {} formula, {} format, {} object change(s)",
        escape(&base.file),
        escape(&other.file),
        s.sheets_changed,
        s.sheets_only_base,
        s.sheets_only_other,
        s.sheets_renamed,
        s.rows_only_other,
        s.rows_only_base,
        s.rows_moved,
        s.rows_changed,
        s.columns_only_other,
        s.columns_only_base,
        s.columns_moved,
        s.columns_changed,
        s.value,
        s.formula,
        s.format,
        s.objects
    );
    if !formats_compared {
        out.push_str("formatting not compared (add --formats)\n");
    }
}

/// Counts by kind, the most material first: `2 formula, 5 value`.
fn counts_text(counts: &Counts) -> String {
    diff::MATERIALITY
        .iter()
        .map(|&(kind, computed)| diff::count_key(kind, computed))
        .filter_map(|key| counts.get(key).map(|n| format!("{n} {key}")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A sheet's line: `[name] status`, both names when renamed, then its
/// counts after a tab.
fn sheet_heading(
    base: Option<&String>,
    other: Option<&String>,
    status: Status,
    moved: bool,
    counts: &Counts,
) -> String {
    let name = match (base, other) {
        (Some(b), Some(o)) if b != o => format!("{} → {}", escape(b), escape(o)),
        (Some(n), _) | (None, Some(n)) => escape(n),
        (None, None) => String::new(),
    };
    let moved = if moved { ", moved" } else { "" };
    let mut line = format!("[{name}] {}{moved}", status.as_str());
    if !counts.is_empty() {
        let _ = write!(line, "\t{}", counts_text(counts));
    }
    line
}

/// `--summary --format text`: the summary line, then one line per sheet and
/// one for workbook objects, each with its counts by kind.
fn summary_text(o: &Overview, warnings: &[Warning]) -> String {
    let mut out = String::new();
    write_summary(&mut out, &o.base, &o.other, &o.summary, o.formats_compared);
    if !o.sheets.is_empty() || !o.object_counts.is_empty() {
        out.push('\n');
    }
    for sheet in &o.sheets {
        let heading =
            sheet_heading(sheet.base.as_ref(), sheet.other.as_ref(), sheet.status, sheet.moved, &sheet.counts);
        let _ = writeln!(out, "{heading}");
    }
    if !o.object_counts.is_empty() {
        let _ = writeln!(out, "[workbook]\t{}", counts_text(&o.object_counts));
    }
    write_warnings(&mut out, warnings);
    out
}

fn compare_text(l: &Listing, warnings: &[Warning]) -> String {
    let mut out = String::new();
    write_summary(&mut out, &l.base, &l.other, &l.summary, l.formats_compared);
    // Computed values --computed would list are said apart from what
    // --sheet, --kind, and --limit left out.
    let computed = l.computed_unlisted;
    if computed > 0 {
        let _ = writeln!(
            out,
            "{computed} value change(s) on cells a formula or a pivot table fills not listed (add --computed)"
        );
    }
    for sheet in &l.sheets {
        let heading =
            sheet_heading(sheet.base.as_ref(), sheet.other.as_ref(), sheet.status, sheet.moved, &sheet.counts);
        let _ = writeln!(out, "\n{heading}");
        for c in &sheet.changes {
            let _ = writeln!(out, "{}", change_text(c));
        }
    }
    if !l.objects.is_empty() {
        let _ = writeln!(out, "\n[workbook]\t{}", counts_text(&l.object_counts));
        for c in &l.objects {
            // Workbook objects have no cell; their id names them (name:Rate).
            let _ = writeln!(out, "{}\t{}", escape(&c.id), change_text(c));
        }
    }
    let omitted: usize = l.omitted.values().flat_map(|k| k.values()).sum::<usize>() - computed;
    if omitted > 0 {
        let _ = writeln!(out, "\n... {omitted} more change(s) left out (narrow with --sheet/--kind, or --limit 0)");
    }
    write_warnings(&mut out, warnings);
    out
}
