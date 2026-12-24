# Architecture

`xldif` is one Rust implementation of Excel workbook reading and comparison,
shipped as a standalone executable. [README.md](README.md) owns commands and
building; [PLAN.md](PLAN.md) owns the design decisions and milestones. This
file describes what exists now and the boundaries new code must respect.

## Boundaries

```text
skills/xldif ──(xldif …; JSON on stdout)──► crates/xldif-cli ──► crates/xldif ──► crates/dif-core
  routing, judgment                           commands, Excel      workbook rules   package, XML, alignment
                                                     │
                                                     └──► crates/dif-cli
                                                          process contract, release check, upgrade
```

- [`crates/dif-core`](crates/dif-core/src/lib.rs) and
  [`crates/dif-cli`](crates/dif-cli/src/lib.rs) are what `xldif`, `pptdif`,
  and `docdif` share. Nothing in them knows a workbook from a presentation:
  a tool passes its own words for messages (`package::Format`, `App`). The
  other two take them as Git dependencies pinned to a commit of this
  repository, so a change here reaches them only when they move that pin
  ([PLAN.md](PLAN.md#decisions), "Shared crates"). `dif-core` holds:
  - [package.rs](crates/dif-core/src/package.rs): the bounded ZIP archive,
    member lookup, content types, and relationships;
  - [xml.rs](crates/dif-core/src/xml.rs): a pull parser with local names,
    resolved references, and a depth cap, for parts with the one root
    element the reader asks for;
  - [align.rs](crates/dif-core/src/align.rs): sequence alignment of rows or
    columns (anchors on unique content, similarity in the gaps, and items that
    moved, whether or not their content changed; a label found once on each
    side names an item unless the rest of it says otherwise);
  - [textdiff.rs](crates/dif-core/src/textdiff.rs): which words of two texts
    differ, for the report's marks;
  - [error.rs](crates/dif-core/src/error.rs): stable error categories.

  `dif-cli` holds what a command line does around its commands:
  - [process.rs](crates/dif-cli/src/process.rs): runs a tool's command line
    (`Tool`) to one document and an exit status, also when it panics;
  - [envelope.rs](crates/dif-cli/src/envelope.rs): the JSON envelope, written
    straight from the result's own types. A tree of JSON values in between
    takes several times the memory of the document;
  - [release_check.rs](crates/dif-cli/src/release_check.rs): whether a newer
    release is published, and its cache;
  - [upgrade.rs](crates/dif-cli/src/upgrade.rs): replaces a release archive's
    executable with the latest release's;
  - [release.rs](crates/dif-cli/src/release.rs) and
    [http.rs](crates/dif-cli/src/http.rs): the release manifest and the
    addresses on GitHub, and requests to it, bounded in time and size.
- [`crates/xldif`](crates/xldif/src/lib.rs) owns every workbook rule and has
  no process I/O:
  - [reader.rs](crates/xldif/src/reader.rs): workbook, shared strings,
    sheet parts, and the files external links name, into the model;
  - [limits.rs](crates/xldif/src/limits.rs): what one workbook may cost: its
    records, the length of its names, and each use of a text it stores once;
  - [model.rs](crates/xldif/src/model.rs): the immutable workbook model;
  - [cellref.rs](crates/xldif/src/cellref.rs): A1 references and ranges;
  - [views.rs](crates/xldif/src/views.rs): `inspect` and `cells` results;
  - [formula.rs](crates/xldif/src/formula.rs): formula tokens, shifting
    (shared formulas), remapping through an alignment, and position-free
    forms for folding;
  - [links.rs](crates/xldif/src/links.rs): external workbook links paired
    by the file they name, so a formula's `[1]` is read in the other
    workbook's numbering, and a renamed sheet or table under its new name,
    before it is compared;
  - [carry.rs](crates/xldif/src/carry.rs): what a base reference, in a
    formula, a rule, or a name, should be in the other workbook: as Excel
    would have adjusted it, or in another form that is no change where the
    other workbook has that one. A row typed over aligns as one deleted and
    one inserted, so a reference to it may be as far from the rows around it
    as it was, and a range may take in new rows beside its own: as many as
    it lost at that end, or in all where its rows were put in another order.
    A range that leaves out a row it had, where it could still cover it, is
    a change;
  - [styles.rs](crates/xldif/src/styles.rs): cell formats from `styles.xml`,
    resolved into comparable properties with symbolic colors;
  - [rich.rs](crates/xldif/src/rich.rs): the formatting of part of a cell's
    text, kept beside the cells for the few that have some;
  - [numfmt.rs](crates/xldif/src/numfmt.rs): number format codes rendered
    as the text Excel shows, and date serials as ISO dates;
  - [sheet_objects.rs](crates/xldif/src/sheet_objects.rs): row and column
    records, merges, comments, validation, conditional formats, hyperlinks,
    sheet protection;
  - [tables.rs](crates/xldif/src/tables.rs): Excel tables, read, paired
    across a sheet pair, and compared;
  - [common.rs](crates/xldif/src/common.rs): the rows, columns, and cells
    both sheets of a pair have, numbered alike, so that what an object covers
    has one form however its ranges are written;
  - [diff_objects.rs](crates/xldif/src/diff_objects.rs): formats, layout,
    merges, and comments compared through the alignment, and
    [diff_rules.rs](crates/xldif/src/diff_rules.rs): validations, conditional
    formats, and hyperlinks;
  - [html.rs](crates/xldif/src/html.rs): the self-contained side-by-side
    report, built from a comparison listing and the two workbooks, over
    [html/words.rs](crates/xldif/src/html/words.rs) (what formats, rules, and
    tables say, in Korean);
  - [diff.rs](crates/xldif/src/diff.rs): the comparison's result types and
    sheet pairing (by name without regard to case, then by content), over
    [diff/grid.rs](crates/xldif/src/diff/grid.rs) (a sheet's content rows
    and columns, their labels and tokens),
    [diff/axis.rs](crates/xldif/src/diff/axis.rs) (column-then-row alignment
    of one sheet pair),
    [diff/cells.rs](crates/xldif/src/diff/cells.rs) (value and formula
    changes, folding), and
    [diff/listing.rs](crates/xldif/src/diff/listing.rs) (the `compare`
    listing and overview, and how a limit is shared);
  - [series.rs](crates/xldif/src/series.rs): file names grouped into
    version series by their `_YYMMDD_HHMM` stamp, what counts as an edit,
    and the walk that decides which versions to keep (reading through a
    closure the CLI supplies).

  The [`xldif` skill](skills/xldif/SKILL.md) never reads workbooks itself:
  it chooses commands, reads envelopes, and owns what to report.
- [`crates/xldif-cli`](crates/xldif-cli/src/main.rs) declares the command
  line (clap), runs one command, and gives its result to `dif-cli`, which
  writes the one stdout document. xldif starts another program in two places
  only: Excel ([excel.rs](crates/xldif-cli/src/excel.rs), with the PowerShell
  script beside it), saving a copy of a workbook the reader rejects, or of a
  workbook as Excel has it open; and `upgrade`, running a downloaded
  executable to confirm its version before it replaces this one. `series`
  ([series.rs](crates/xldif-cli/src/series.rs)) lists folders and file sizes
  and leaves every decision to the library.
- [`crates/xldif-fixtures`](crates/xldif-fixtures/src/lib.rs) writes synthetic
  workbooks with `rust_xlsxwriter` for tests. No shipped crate depends on it.

## Invariants

- **No writes to inputs.** xldif only reads workbooks. A report written with
  `-o` never replaces an input, even with `--force`.
- **Bounds.** File size, member count (before the list of members is read
  whole), each member's decompressed size (measured while reading), total
  decompressed size, relationships, XML depth, and cell count are capped
  ([package.rs](crates/dif-core/src/package.rs),
  [xml.rs](crates/dif-core/src/xml.rs), [reader.rs](crates/xldif/src/reader.rs)).
  Hostile input fails with `invalid_archive` instead of exhausting memory or
  the stack. So does a name longer than 256 characters, a number format code
  longer than 1,024, or a word of a format (a pattern, a color, a size)
  longer than 64 (`short` in [limits.rs](crates/xldif/src/limits.rs)): each
  change to a cell or sheet that uses it says it again. What may be long in a
  sound file, or is a list, is stored once for all that use it: a cell's
  text, a link's address, a conditional format's style, a rule's ranges, an
  author. Each use after the first counts toward the records for what a
  change to it writes, and rules are matched by a number for each such text
  or list, not by what it says. How two formats differ is worked out once for
  each pair of formats. A change shows at most 2,083 characters of an
  address, a style, or a cell's displayed text, how long the whole is, and
  whether what is left out differs too. An adjusted formula can say a long
  sheet or file name thousands of times (`Room`): 32,767 characters of each
  are shown until those of one comparison fill 256 MB, or those a report
  writes for folded cells 32 MB, and then 100. A formula of more than 64 KB,
  where Excel allows 8,192 characters, is compared as it is written. In the
  report, a sheet's object changes together mark at most as many cells as a
  grid may have (250,000), and those of all sheets 1,000,000, the narrowest
  first; the others are listed under the grids. A report lists at most 20,000
  changes, draws at most 1,000,000 cells, and writes long texts whole up to
  16 MB in its grids and as much again in its changes, then only their start,
  in both grids alike. It says what it leaves out, by sheet and kind, and its
  counts stay whole. Alignment work is capped per gap; a gap beyond the cap, with
  no evidence to split it, is paired from its ends, searched only near its
  diagonal, or paired by position, each with an `alignment_fallback`
  warning: the best alignment may have been missed. The same goes for sheets
  whose names have no counterpart: up to 200 on each side are always compared
  by content, each with every other, and more while the work stays within
  what one gap is allowed.
- **Damage is an error, not less content.** A part must hold the root
  element its reader asks for, and only that one (`Parser::root`). An empty
  part, or one of another kind, would otherwise read as a sheet or a style
  table with nothing in it, and the comparison would show everything
  deleted. A member is refused when the archive has another of that name
  with different contents, because which of them is read depends on the
  program. So is a workbook that lists no sheets, or two whose names are
  equal without regard to case: a formula would not say which one it reads.
  Of two defined names of one scope, two notes on one cell, or two tables of
  one name, the first is read and a `duplicate_entry` warning counts the
  others, so a workbook never differs from itself. A part or address that the file refers to but does not
  hold reads as absent, and so does the formula of a cell that shares it with
  a cell that is not there; `part_missing` and `formula_missing` count them.
  Those are warnings because a sound file may refer to a part it lacks.
- **Excel converts; it never reads.** Where a workbook reaches the reader
  only through Excel, Excel saves a copy and that copy goes through the same
  reader as any other file, in a scratch directory removed before the
  command returns; copies are never kept for a later run. A warning names
  the route (`converted_by_excel`, `unsaved_state`), because Excel rewrites
  fonts, and an open workbook holds what the running Excel last
  calculated. A conversion opens the file with calculation set to manual,
  so the copy holds the values as last saved. An open workbook is looked
  up among the objects running programs have registered and copied with
  `SaveCopyAs`; it is never saved, closed, or loaded by xldif. Excel is
  asked for a conversion only when the reader has already rejected the
  file as a compound or binary workbook, and the copy is refused unless
  Excel reports one of its own workbook formats: it would otherwise open
  any file as text.
- **Excel gets a time limit, and xldif ends only its own Excel.** The
  limit is three minutes, or a minute plus ten seconds a MiB of the file,
  unless `XLDIF_EXCEL_TIMEOUT` sets one in whole seconds; another value
  fails with `invalid_argument` before Excel starts
  ([excel.rs](crates/xldif-cli/src/excel.rs)).
  A conversion's script names the process of the Excel it started before
  opening the workbook; past the limit xldif ends PowerShell and then that
  process, through `taskkill` filtered to `EXCEL.EXE`. A snapshot asks the
  user's running Excel, which is never ended.
- **Deterministic results.** Content hashes are fixed (FNV-1a) and every
  alignment tie breaks by index, so the same inputs always give the same
  changes and ids. Change ids derive from locations, never from list order.
- **One pairing.** A renderer draws the rows and columns the comparison
  paired (`SheetComparison.axes`); it never works the pairing out again
  from the workbooks, so the report cannot disagree with the JSON. A change
  holds where it is as a typed `Place`, and `cell`, `range`, `row`, and
  `column` are written from it only when a change is serialized. No two
  changes of a comparison share an id.
- **A report runs nothing but its own script.** Its content security policy
  names the one style and the one script by their hashes, so whatever a browser
  made of a workbook's text could neither run nor load anything. Neither an
  element's own `style` nor an inline handler works in it.
- **Korean words never hide a difference.** Where two texts that differ would
  read the same in Korean, the report shows them as the comparison wrote them,
  and so any text that `words.rs` can't read to its end. Two texts of a
  workbook that look alike (a space at the end, composed and decomposed Hangul)
  get a line that says what differs, and so do an amount and the same amount
  typed as text, and two long texts that part after what is shown of them.
- **What Excel did is not laid to a person, nor the other way round.** The
  report says that Excel broke a formula by itself only of the one text that is
  what `expected` says and holds a `#REF!` that the earlier one doesn't. What
  else the same change says, someone did.
- **Swapped files mirror.** Each sheet pair is aligned in a fixed order,
  whichever file is the base, so the rows, columns, and values reported for
  `A B` are those for `B A` with the sides exchanged. Formula changes have
  a direction and are exempt.
- **An object is what it says of the cells both workbooks have.** Merges,
  rules, and tables compare by the numbers of the cells they cover
  ([common.rs](crates/xldif/src/common.rs)), never by their ranges as
  written, and rules that say the same are one rule on all their cells unless
  their result depends on the other cells of their ranges, or another
  conditional format on the same cells stands between them. What is wholly on
  rows or columns listed on its side is covered by those changes; comments and
  tables, which formulas can name, are listed all the same. An object on blank
  rows the other sheet lacks is listed, since no row says so, also when they
  came with an inserted one.
  A blank row that was typed into is an inserted one to the alignment, one
  that was cleared a deleted one, and one that was typed over is both. But
  their objects were there before, so these rows have a number on both sides
  too, and a change of a rule on one is listed. Only what the side has whose
  row is listed came or went with that row: a rule extended to it is no
  change. The alignment doesn't tell a row typed into a blank one from one
  inserted beside it. Between two paired rows that are as far apart as they
  were, someone typed. For any other gap that reading is taken under which
  more of the objects start and end on the same rows.
  The work is counted in intervals, of which a real sheet pair takes a few
  hundred. Past a million for one sheet pair (about 100 MB), ranges compare
  one by one. That can list a rule that was only split, or that passed one it
  shares no cell with, but hides no change. Past 32 million pairs of ranges,
  whether two conditional formats share a cell is not known: rules are not
  joined then, and every one that moved in the order is listed.
- **A table is its name, or else its cells.** Two tables of one name on a sheet
  pair are one table. Of the names that only one of the workbooks has, those on
  the same cells are one table renamed, and the base formulas that use it are
  read under the new name. Which cells are the same is known only once the rows
  are aligned, so until then every such name reads alike. A table that moved to
  another sheet is one removed and one added.
- **One rule, whichever list it is in.** Excel keeps what its 2007 version
  doesn't know of validations and conditional formats in the worksheet's
  extension list. The same readers take both lists, so a rule says the same in
  either, and one written in two halves (a data bar) is one rule. The id that
  ties the halves together is another one with each save and is never part of
  what a rule says. Where Excel writes a drop-down's items twice, because older
  programs divide them at each comma, the copy for those programs is not read.
- **Stored values only.** The reader takes each cell's cached result as
  written; nothing is recalculated. Each command warns when values may be stale
  (manual calculation, recalculate-on-open, formulas without a result), when
  Excel calculates circular references without reporting them, and when it
  stores values rounded to what they show. All but the last are said only of a
  workbook with formulas: typed numbers are rounded too.
- **Who wrote a figure.** A value change counts as computed when the cell on
  either side holds a formula or is in the range of an array formula or a data
  table: where one of those went away, a formula change says so. Nothing says
  that a pivot table went away. So its figures count as computed only when they
  are in a pivot table's `location`, the only thing read of one, on each side
  that has a value there. The rest was typed.
- **Say what is not read.** Content the model has no place for (charts and
  other drawings, pictures in cells and linked data types, chart sheets,
  pivot tables, slicers, timelines, sparklines, scenarios, embedded
  objects, data connections and the data model, workbook protection and
  protected ranges, external links that name no workbook file, VBA, Python) is
  counted while reading and named in one `not_compared` warning per workbook,
  so an empty comparison never silently covers it
  ([reader.rs](crates/xldif/src/reader.rs)). In a worksheet's extension list,
  what the reader doesn't know is counted as `other extensions`. Something is
  named only when it is there: a protection that locks nothing, which some
  programs write into every workbook, is not. Reading a workbook gives at
  most one warning of each code, with counts or the first place and how many
  more, so a small file cannot ask for any number. The HTML report shows every
  warning over the grids in Korean, with the original as its tooltip; a
  warning or unread name `html.rs` has no Korean for shows as it came.
  Two kinds of content are neither read nor named. A filter's criteria are
  not, because its range (a defined name) and the rows it hides (row layout)
  are compared. What every workbook has, or what changes nothing in its cells,
  is not, because a warning that is always there is not read: tab colours,
  frozen panes and other view settings, custom views, outline groups, page
  setup, print settings, ignored errors, cell watches, and the settings of a
  data consolidation ([comparing.md](skills/xldif/references/comparing.md)
  says so). A print area and the titles repeated on each page are defined
  names, and compared as such.
- **Read what Excel keeps.** Values stored under a merged range's hidden
  cells and phonetic runs are file content: the former are read, the latter
  are excluded from text, as Excel displays it.

## Process contract

Contract version 1 (`metadata.contract`), the same shape as `dsd`:

- stdout carries exactly one newline-terminated document: the JSON envelope
  `{ok, command, result, warnings, error, metadata}`, or plain text for help,
  `--version`, and successful `--format text` views. Failures are
  always JSON. stderr stays empty.
- Exit 0 means `ok: true`; 1 is an execution failure with a stable
  `error.code` (`file_not_found`, `invalid_archive`, `unsupported_format`,
  `invalid_xml`, `invalid_argument`, `output_exists`, `io_error`,
  `excel_failed` when Excel would not hand over an open workbook,
  `excel_timeout` when Excel did not finish a conversion or hand over an
  open workbook within its time limit,
  `internal_error` for a panic, which is a bug, and `upgrade`'s own codes,
  listed in [PLAN.md](PLAN.md#upgrade)); 2 is an invalid invocation
  (`invalid_invocation`). A stdout write that fails for another reason than
  a closed pipe exits 1.
- `compare` has three result shapes, all with `base`, `other`, `summary`,
  `formatsCompared`, `computedListed`, and `objectCounts` (workbook objects
  by kind). The listing adds `listed`, `omitted`, `sheets` with their
  `changes` and alignment runs, and `objects`. `--summary` has only
  `sheets`, each `{id, status, base, other, renamed, moved, counts,
  alignment: {method, fellBack}}`: every sheet that is not the same,
  including one whose changes are all computed values, and no changes, so
  it grows with the sheets, not the changes. With `-o`, stdout carries the
  `--summary` result plus `written`, `bytes`, and, for a listing, `listed`.
  For `--format html` that result always counts formatting
  (`formatsCompared: true`), because the report holds it behind a filter
  whatever `--formats` says, so it can name a sheet whose only changes are
  formatting where `--summary` without `--formats` would not. `--limit` does
  not apply to a report, which has a limit of its own (see "Bounds"), shared in
  the same way: past it, `listed` is below the sum of the counts.
  A sheet's `counts` and `objectCounts` count every change by kind,
  whatever a listing leaves out, with value changes on cells a formula or a
  pivot table fills apart as `valueComputed`. `omitted` uses the same keys,
  whichever filter or the limit left a change out, so for every sheet and key the
  changes listed (a computed value carries `computed: true`) plus those
  omitted are the count. `--limit` (default 100) is shared across
  buckets of one sheet's, or the workbook's, changes of one kind
  ([`fair_shares`](crates/xldif/src/diff/listing.rs)): equal shares, what a
  bucket does not need shared again, and the remainder one at a time in a
  fixed order of kinds (formula, externalLink, name, sheet, row, column,
  value, computed value, table, comment, validation, conditionalFormat, merge,
  hyperlink, theme, format), then sheet order. Inside a bucket the first
  changes in document order are listed.
- `cells` has two result shapes. With `--sheet`, `{sheet, range, cells,
  omitted}`. Without it, `{range, sheets: [{sheet, visibility, cells,
  omitted}], omitted}`: every worksheet in workbook order (chartsheets and
  other sheets without cells are left out), `--limit` counted over the
  total, and the top-level `omitted` the sum of each sheet's. Each cell may
  carry `numberFormat` (the code `display` follows, absent for General;
  for a built-in id without a code in the file, the code xldif renders it
  with; the system's long date and time, `[$-F800]` and `[$-F400]`, show in
  ISO form) and `hiddenRow` / `hiddenColumn` (only when true).
- Bare `xldif` prints exactly `xldif --help`.
- `metadata` is `{tool: "xldif", version, contract}`.
- A success may add `advisories`, notices about xldif itself kept apart
  from `warnings`; the key is absent when there are none. The only one is
  `update_available`, from the release check in
  [`release_check.rs`](crates/dif-cli/src/release_check.rs): after a
  successful JSON command, a release build may fetch the latest release's
  manifest from github.com (within 1.5 seconds), at most once a day, or an
  hour after a failed request. What it said is kept in the user cache
  directory, and nothing is asked when it cannot be kept. Apart from
  `upgrade`, this is the only network access. It sends nothing about
  workbooks, never changes the result or the exit status, and says nothing
  of its own trouble. `xldif version --check` asks every time and reports the
  comparison as its result, with what went wrong under `problems`.
- `xldif upgrade` is the only command that installs anything, and only
  for an executable from a release archive; it verifies the archive's
  SHA-256 from the release manifest and the new executable's version
  before swapping it in.

## Verification

- [`crates/xldif-cli/tests/cli.rs`](crates/xldif-cli/tests/cli.rs) runs the
  executable as an external process and checks the process contract.
- [`release_check.rs`](crates/xldif-cli/tests/release_check.rs) and
  [`upgrade.rs`](crates/xldif-cli/tests/upgrade.rs) beside it do the same for
  what `dif-cli` does with releases, with a local server in GitHub's place.
  Only debug builds take that server's address, or pose as another version or
  as an archive's executable (`XLDIF_RELEASE_ORIGIN`, `XLDIF_FIXTURE_…`).
  `dif-cli`'s own tests use an invented tool.
- [`crates/xldif/tests/reader.rs`](crates/xldif/tests/reader.rs) reads
  synthetic workbooks, including hand-assembled parts in shapes writer
  libraries never produce.
- [`crates/xldif/tests/excel_saved.rs`](crates/xldif/tests/excel_saved.rs)
  reads `fixtures/excel/`: one invented workbook that Excel built and saved,
  in the usual format and as Strict Open XML
  ([`scripts/excel_fixture.py`](scripts/excel_fixture.py)). Its assertions
  are the file-format facts observed in Excel's own output.
- [`crates/xldif-cli/tests/excel.rs`](crates/xldif-cli/tests/excel.rs)
  drives Excel: a `.xls` and a `.xlsb` come back with the figures they were
  saved from, and a workbook held open with an unsaved edit reads as saved,
  or with the edit under `--unsaved`, and is byte-for-byte unchanged on disk
  afterwards. It runs only with `XLDIF_TEST_EXCEL=1`, which
  `scripts/check.py` sets where Excel is installed.
- [`scripts/parity.py`](scripts/parity.py) compares every cell's value and
  formula with openpyxl, an independent reader, and counts the known,
  intended differences it skips.
- [`crates/xldif/tests/formulas.rs`](crates/xldif/tests/formulas.rs) covers
  formulas adjusted by inserted rows and by other sheets' rows, renamed and
  deleted sheets, references lost with a deleted row or sheet, ranges on rows
  that moved, totals that leave out a line they had, rewrites with `expected`,
  formulas replaced by values, unchanged text that reads a different cell
  after rows moved, references over a row typed over, malformed formulas,
  folding down and across, external links renumbered or pointed at another
  file, and defined names.
- [`crates/xldif/tests/objects.rs`](crates/xldif/tests/objects.rs) covers
  formats, layout, and every object kind on `rust_xlsxwriter` output,
  including an inserted row that every object must follow, and, on written
  XML, rules in pieces, their order, what they leave unsaid, rules past the
  work limit, objects on inserted, deleted, blank, filled-in, and typed-over
  rows, and rules whose ranges or formulas read deleted, inserted, moved, or
  typed-over rows and other sheets; and tables, also renamed ones and the
  formulas that name them.
- [`crates/xldif/tests/compare.rs`](crates/xldif/tests/compare.rs) covers each
  alignment case: inserted, deleted, and moved rows, also with a figure
  changed; a remark, a category, or a heading put elsewhere; an inserted
  column with inserted rows; spacer rows; renumbered labels; renamed and
  moved sheets; swap symmetry; rows under one repeated label; a tolerance.
- [`crates/xldif/tests/properties.rs`](crates/xldif/tests/properties.rs)
  holds two properties over random small workbooks: a workbook against
  itself shows nothing in JSON or in the report, and swapping the files
  mirrors the comparison. [align.rs](crates/dif-core/src/align.rs) holds the
  alignment's own (pairs keep order, use each item once, and are similar).
- [`scripts/report_check.py`](scripts/report_check.py) opens a report on two
  invented workbooks in a headless Chrome or Edge, steps through its changes
  with the keyboard, and compares what the cards, the counts, and a search say.
  No Rust test runs the report's script.
- [`scripts/display_parity.py`](scripts/display_parity.py) compares display
  text with Excel's own (`Range.Text`, through COM on Windows) on a
  synthetic probe of format codes, and on given workbooks with counts only.
- [`scripts/format_parity.py`](scripts/format_parity.py) compares the cell
  formats the reader resolves (font, fill, borders, alignment, protection)
  with Excel's own, one cell for each distinct format of a workbook. Theme
  and indexed colours, which xldif holds symbolically, are not compared.
- [`scripts/check.py`](scripts/check.py) runs fmt, clippy, tests, a CLI smoke
  run, parity over the public fixtures and, when present, the private corpus,
  and a corpus compare smoke run: every workbook against itself must show no
  changes, and consecutive versions must compare, with `--summary` counts
  that add up to the summary, counting pairs that do not mirror when
  swapped (counts only). Where Excel is installed it also runs
  the display probe and the format check on the Excel-saved fixtures;
  `--excel` adds the private corpus to both.
