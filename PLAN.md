# xldif build plan

`xldif` compares two Excel workbooks and reports what changed: values,
formulas, formatting, and workbook objects. Rows and columns are matched by
content, so an inserted row is one change, not every cell below it. It ships
as a standalone CLI with two outputs: JSON for agents, and a self-contained
side-by-side HTML report for people. An agent skill teaches agents to drive
it. The process contract and report style follow `../dsdai`'s `dsd compare`
(`render_html` in `crates/dsd/src/compare.rs`). The grid-alignment
algorithm is new.

Status:
- M0 (scaffold) is done.
- M1 is done: the reader (`inspect`, `cells`, openpyxl parity clean on 29
  private workbooks) and values-only `compare` with content alignment
  (self-compare and swap symmetry clean on the corpus).
- M2 is done: the formula tokenizer, shared formulas expanded (all 13,954
  in the private corpus match openpyxl's expansion), and formulas compared
  through the alignment, including references to other sheets and renamed
  sheets, with runs folded.
- M3 is done: number-format display text and ISO dates (`display` and
  `date` on cells and value changes; the HTML grid shows display text),
  checked against Excel's `Range.Text` on a synthetic probe and the private
  corpus (every cell matches except locale-dependent built-in formats);
  formats (resolved per cell, colors symbolic, folded into rectangles),
  row and column layout, merges, comments (threaded ones replacing their
  legacy copy), data validation, conditional formatting (as rules),
  hyperlinks, sheet visibility, defined names (references carried through
  the alignment), and the theme, all mapped through the alignment.
- M4 is done: `compare --format html -o FILE` writes one self-contained
  report (aligned grids side by side, inserted/deleted/moved rows and
  columns marked, cells colored by status, next/previous navigation,
  a sheet list, a card for the selected change, search, "changes only" view, large sheets trimmed to
  changed rows and their context, long added or removed runs folded). Checked in a browser on a synthetic
  demo pair (`cargo run -p xldif-fixtures --example write_demo -- DIR`).
- M5 is done: the `xldif` agent skill (`skills/xldif`, with evals on the
  synthetic demo pair) and a release workflow that builds the Windows x64
  archive when a `v*` tag is pushed. Windows is the only release target: the
  tool is used beside Excel. CI still checks Linux, and other platforms build
  from source.
- The project review (2026-11-11) kept Rust and the own reader and put
  correctness of the comparison ahead of new features. Its first fixes
  are in; the rest, in order, is in [TODO.md](TODO.md).
- The review's follow-ups are done (alignment, the comparison model, Excel
  as converter and oracle, the smaller defects).
- v0.1.0, the first release, was published on 2026-12-07. Next features
  are in [TODO.md](TODO.md#features).
- `xldif upgrade` (2026-12-14; see "Upgrade"), ported from pptdif, where
  it replaced v0.0.2 with v0.0.3 on Windows, first ships in the release
  after v0.1.0. v0.1.0 has neither the command nor archive digests in its
  manifest, so its users replace `xldif.exe` by hand once.
- v0.2.0 (2026-12-14) is the second release: `upgrade`, the size-based
  Excel conversion time limit and `excel_timeout`, `cells` across every
  sheet, and `compare --summary` with per-sheet counts and a shared limit.
- v0.3.0 (2026-12-17) is the third release: the HTML report in pptdif's
  design with Korean labels, and the difference and rate of a change
  between two plain numbers.
- v0.3.1 (2026-12-17) steps through the report's changes with J/K
  only; N/P are no longer shortcuts.
- v0.3.2 (2026-12-17) colours formatting-only changes violet in the
  report, as pptdif does.
- v0.4.0 (2026-12-18) is the fourth release: the report follows pptdif's
  "Numbered Changes" redesign, with numbered changes, search, Korean
  warnings, and switches greyed out where they would do nothing (see
  "HTML report").
- v0.4.1 (2026-12-21) renews two dependencies. Not released yet: the report's
  card with the selected cell's own formula, and the audit below.

## Unattended run, 2026-12-24

An audit of the whole project, due by 2026-12-25 14:30 KST. Findings and the
files still to read are in [TODO.md](TODO.md#audit-2026-12-24).

**Landed:**

- The test for a path that is not Unicode runs on Linux only, since APFS
  refuses such a name. Every step of `scripts/check.py` that can run on this
  Mac then passes.
- Formulas, validation and conditional-format rules, defined names, merges,
  and notes are carried to the other workbook by one module
  ([carry.rs](crates/xldif/src/carry.rs)): other sheets' rows, renamed
  sheets, and rows typed over no longer list changes nobody made, and a
  rule's text compares as written. Rows of formulas pair either way round.
  Against an independent model of Excel's adjustment, 1,500 random pairs
  gave a wrong change in 3 (in 1,149 before). A ledger whose top half was
  deleted takes 0.23 s instead of 2.2 s, a formula of `#` characters is read
  once.
- The modules xldif, pptdif, and docdif had copied from one another are one
  crate ([dif-core](crates/dif-core/src/lib.rs)), with docdif's seven fixes.
  A damaged part is an error instead of deleted content. A file that lists
  4,000,000 members is refused after 0.3 s and 106 MB instead of 5.1 s and
  1.1 GB, and 40,000 hyperlinks take 0.1 s instead of 1.4 s. 200 pairs of
  real workbooks compare as before.
- Damaged and hostile files. A workbook that lists no sheets, or two of one
  name, is refused. Of two names or notes where Excel allows one, the first is
  read, and a part or a shared formula the file lacks is named, each in one
  warning with a count. A text or list that the file holds once is held once
  in memory too and counts for each use
  ([limits.rs](crates/xldif/src/limits.rs)): 400 links to one address of 1 MB
  take 15 MB instead of 2.2 GB, 40,000 number formats 0.2 s instead of 3.4 s,
  and one text of 30,000 characters in 2,000 cells 50 MB instead of 360 MB.
  Of 26 kinds of hostile workbook, each at two sizes, none takes more than
  linear time or memory to compare. A sound workbook gains too: 120,000 formulas
  over sheets with Korean names take 1.3 s instead of 2.4 s. Real workbooks compare as before, except that
  sheets pair whatever the case of their names.
- Moved rows and columns, and the references to them. A line that moved is
  reported as moved whatever changed in it, with each figure that changed; a
  remark, a category, or a heading put on another line is a changed cell. A
  range follows its rows when they moved together, and a reference to a line
  typed over is judged by its place. A formula or name that lost what it read,
  and a total that leaves out a line it had, are listed. One edit filled over a
  table is one change. On 276 pairs of real workbooks, 8 lines that read as
  removed and added are moved lines, 54 formula changes are 18, 156 rules on
  lines typed over are no longer listed, and 24 removed links that nothing
  mentioned are. Of 600 random pairs with moved rows 4 differ from what was
  done, 86 before. A ledger of 100,000 rows with its blocks reordered takes
  2.2 s instead of 3.6 s and leaves no row unpaired, where 33,195 on each side
  were.
- Rules, merges, links, comments, and names. An object is what it says of the
  rows and columns both workbooks have
  ([common.rs](crates/xldif/src/common.rs),
  [diff_rules.rs](crates/xldif/src/diff_rules.rs)). So a rule that Excel cut
  into pieces, or that another program wrote another way, is no change, and
  what lies wholly on an inserted or deleted row is covered by that row, but
  for comments, which are always listed. A change of a rule, a merge, or a link
  on a blank row that was filled in, or on a row typed over, is listed. A
  conditional format that passed another one on the same cells is, and so is a
  rule that lost what it read. Of 600 random pairs with such objects 2 differ from what was done, 163
  before; on 276 pairs of real workbooks 252 objects are listed instead of
  1,231, and nothing else changed.
- The command lines. What xldif, pptdif, and docdif had copied from one another
  there is one crate too ([dif-cli](crates/dif-cli/src/lib.rs)). JSON is
  written as it is made: a comparison that lists 200,000 changes takes 398 MB
  instead of 1,000 MB. A missing argument is named. `upgrade` on Windows leaves
  `xldif.exe` where it is until the new one can be moved, waits for a file that
  a virus scanner holds, and refuses to upgrade what an earlier one left
  behind, saying how to put that right. The release workflow builds an
  executable that needs no Visual C++ redistributable, and its `LICENSE.md`
  has the notices of the 72 crates in it and of the standard library's 29,
  which `check.py` tests with every commit.
- What a cell and a format say. Two programs that write one format in two ways
  no longer make it a change. `--formats` lists the font of part of a text
  ([rich.rs](crates/xldif/src/rich.rs)), a gradient, the reading order, and the
  last line's justification. The other cell a data table reads, a thread marked
  as resolved, and the cells an array formula was entered in are compared.
  Korean weekdays and months show as Excel should show them (`금`, `12월`).
  Years, months, and days that stand as plain numbers at the top of a table
  head their columns, and amounts do not
  ([grid.rs](crates/xldif/src/diff/grid.rs)): with a column put in and every
  figure new, twelve months read as one column added, where all twelve read as
  removed and added. Of 67 kinds of invented schedules, 55 pair every column
  that way, also with one deleted, and 22 did before. 276 pairs of real
  workbooks and 2,400 random ones compare as before, in the same time.
  A review then found tables where such numbers got in the way of the words
  beside them, such as columns numbered 1 to 8 over their headings. Where words
  tell the columns apart too, they are aligned with and without the numbers, and
  the reading that more of the figures agree with is taken. Of 1,500 random
  layouts with every figure new, 68 have a column that is paired wrongly or not
  at all, 189 before that and 491 before numbers were read as headings.
- Rules that newer Excel keeps elsewhere, and what a warning says. A drop-down
  that takes its entries from another sheet, a data bar's border and axis, an
  icon set of one's own, and a drop-down whose items hold commas are compared
  like any other rule, in whichever list a version of Excel put them. So is
  what a protected sheet still allows. `not_compared` names what is there by
  what it is, and only when it is: 12 of 53 real workbooks have the warning,
  where 41 had, 29 of them for the empty protection that openpyxl writes. It
  names more too: data connections and the data model, query tables, scenarios,
  pictures in cells, and Python. Two settings that decide what a figure is have
  a warning: iterative calculation, and precision as displayed. Values,
  formulas, and formats compare as before in 276 pairs of real workbooks and
  2,400 random ones.
- Tables, the figures of pivot tables, and thresholds. A table's name, range,
  columns, their formulas, totals, and style are compared
  ([tables.rs](crates/xldif/src/tables.rs)). One that was renamed is known by its
  cells, and the formulas that Excel wrote its new name into are no longer
  listed. A column's formula that should have followed is listed with
  `expected`, and so is the range of a table that leaves out a row it had. The
  figures a pivot table fills count as computed, unless they were pasted as
  values or typed over. A threshold of a color scale, data bar, or icon set that
  reads a cell follows it like any formula. Of 36 real workbooks only 3 have
  tables and 1 has pivot tables, so this rests on invented ones, among them 635
  random pairs of tables, each compared both ways.

- The report. An amount is never cut in the grids, and the card says only what
  changed. A formula that Excel broke because what it read was deleted has a
  sentence that says so, and so have two texts that look the same and an amount
  typed as text. Rules, formats, and tables read as Excel's Korean dialogs put
  them ([words.rs](crates/xldif/src/html/words.rs)). The report runs only its
  own script. What it writes is bounded: one text of 30,000 characters in 2,000
  cells gives 34 MB instead of 561 MB, 300,000 changes on one sheet 8 MB instead
  of 67 MB, and 150 sheets full of rules 9 MB instead of 140 MB, with a note of
  what is left out. The largest of the invented ones opens in Chrome in about
  5 s on a busy Mac. `check.py` now runs the report's script in a browser. JSON
  is as before in 276 pairs of real workbooks and 2,400 random ones.
- Weak tests. Every sentence of comparing.md and every invariant of
  ARCHITECTURE.md was matched with a test, and 177 breaks were put into the
  code to see which ones no test notices. 12 showed a rule without a test, which
  has one now, and none a bug. What is still without one is in
  [TODO.md](TODO.md#rules-without-a-test).

**Next action:** none in this run: the audit is finished. For the next one:

1. The checks under "Waiting for Windows", with the private corpus first.
2. The release. Everything above is on main and in no release yet. Set the
   version in `Cargo.toml` and follow AGENTS.md; the owner pushes the tag.
3. 56 to 61 of [TODO.md](TODO.md#audit-2026-12-24) and what stands under
   [Features](TODO.md#features). All of them were seen on invented workbooks
   only, so a real one that shows one of them decides which comes first.

**Assumed for the owner** (tell the next run to change any of these):

- The two shared crates live in this repository, and pptdif and docdif pin
  them to a commit. Alternative: a repository of their own.
- The `LICENSE.md` in a release archive has the notices of everything in the
  executable, because the versions released so far refuse an archive with a
  fourth file. Alternative: a file of its own, once nobody runs v0.4.1 or
  older.
- Two members of one name make a workbook unreadable only where they differ
  and one of them is needed. Alternative: refuse every such file.
- A workbook with two sheets of one name, or with none, is refused, since a
  formula would not say which one it reads. Alternative: read it and warn.
- A sheet, defined name, font, cell style, or author of more than 256
  characters makes a workbook unreadable; Excel allows at most 255. So does a
  number format code of more than 1,024, or a color, pattern, or size of more
  than 64. Alternative: cut the text and warn.
- Rules that list millions of ranges between them (2,000 rules of 2,000
  ranges each) are refused. Alternative: a higher bound, and more memory for
  a damaged file.
- A formula or a name that lost a reference to a deleted row, column, or
  sheet is listed as a change, though nobody typed it. Alternative: count it
  as adjusted, as before, and list only the deleted row.
- A total that leaves out a line it had, and could still cover, is listed,
  though Excel's own adjustment makes it so when that line was moved past the
  others or deleted with another inserted in its place. Alternative: count it
  as adjusted, and list only the row.
- A line inserted right below a total's last one, or above its first, and not
  covered by it is not pointed out, since the total did not change; the skill
  tells agents to look. Alternative: list such a total with what it would be.
- A rule, a merge, or a link that lies wholly on inserted or deleted rows or
  columns is not listed, since the row or column is, and neither is whether a
  rule or a merge was extended to an inserted row. Comments are listed.
  Alternative: list them all on inserted rows, as before.
- A row typed over counts as deleted and inserted there: a rule that was only
  on it and is gone is not listed, while one that says something else now is.
  Alternative: list it, which would also list the rules of every row that was
  deleted with another inserted in its place.
- Rules that say the same are one rule on all their cells, so one that Excel or
  a person split is no change. Alternative: list a split.
- The names that belong to a sheet only one workbook has are covered by that
  sheet's change. Alternative: list each.
- The line beside one that moved goes with it when their labels are the same on
  both sides, though all its figures changed (`KRW` under a currency that
  moved). Alternative: ask for a figure in common, and list the subtotals of a
  section that moved as removed and added.
- A formula whose result spills over more or fewer cells than before is not
  listed, since its values say so. One that was entered as an array of cells
  is, when its range changed. Alternative: list both.
- A date or time in the computer's own format (`[$-F800]`, `[$-F400]`) shows in
  ISO form, because the file doesn't say how Excel shows it. Alternative: as a
  Korean Windows does.
- A figure where a pivot table stood in one workbook and none does in the other
  counts as typed, since nothing else says that the pivot table is gone. So all
  figures that differ are listed when one was refreshed and then pasted as
  values. Alternative: count them as computed, and say that a pivot table went
  away.
- A table that leaves out a row at its end that was typed over is listed, as a
  total is. Alternative: list only the row.
- A table without a name or a range is left out with a warning. Alternative:
  refuse the workbook, as for a part that is cut off.
- Whether a sheet's protection has a password is not said, because the file
  keeps only a hash that is another one each time. Alternative: say that there
  is one, or that there is none.

- A report lists at most 20,000 changes, whatever `--limit` says, and tells the
  reader what is missing. Alternatives: a higher number, which a browser takes
  longer to open, or refusing to write such a report.
- The report puts rules, formats, and tables in Korean, while the JSON keeps its
  own texts. So someone who reads the report and an agent that quotes the JSON
  see two wordings. Alternative: Korean texts in the JSON too, beside the others.
- The opacity in a color is not shown in the report, since Excel shows every
  color as opaque. Two colors that differ in nothing else are listed, with the
  opacity. Alternative: do not count them as a change.

**Waiting for Windows:**

- display and format parity with Excel, and the tests that drive Excel;
- parity and the compare smoke run over the private corpus, which is not on
  this Mac;
- the cell a rule's relative references are written for when it has several
  ranges (xldif takes the top left of the box around them);
- what becomes of a rule that reads the row above when the first row it
  covers is deleted, and of `B1<>B1048576` on a whole column;
- whether a solid fill in a rule's style looks the same with and without its
  `patternType`, which reads as a change now;
- that `upgrade` puts the new executable in place while a program holds the old
  or the new one: its tests run only in CI's Windows job;
- the report in Edge: `check.py` runs its script there, which has run only in
  Chrome on this Mac;
- the words Excel's Korean dialogs have for fill patterns, gradients, and what
  a validation allows, against those of `words.rs`, which come from memory;
- the text Excel shows for the Korean and weekday codes, which
  `scripts/display_parity.py --probe` asks for. xldif shows `aaa` and
  `[$-412]ddd` as 금, `aaaa` and `[$-412]dddd` as 금요일, `[$-412]mmm` as 12,
  `[$-412]mmmm` as 12월, `[$-412]AM/PM h:mm` as 오후 2:30, `[$-412]a/p h:mm` as
  p 2:30, and `e` as the year;
- that a resolved thread has `done="1"` on the comment the others answer, and
  which of a data table's two input cells is the row's;
- whether part of a text has what its own font leaves out (bold, a color) from
  the cell's font or not at all. xldif takes it for not at all;
- what Insert Cut Cells does to a range: that it gets shorter when only its
  first or last row is moved away (reported for
  [cut and paste](https://techcommunity.microsoft.com/discussions/excelgeneral/in-excel-cut-and-paste-may-change-the-cell-range-set-in-a-formula/4465923)),
  that it follows its rows when all of them are moved, even without a blank
  row at its edge, and that it gets longer when rows are inserted between them
  where they went;
- that a reference to a deleted sheet reads `#REF!B2`;
- whether Excel allows a name that belongs to a sheet and is also a table's. A
  formula on that sheet that uses it is listed when the table is renamed.

**For the owner to look at:** Excel for Mac is installed on this Mac, and
some of these questions need Excel but not Windows: what a range does under
Insert Cut Cells, which cell a rule with several ranges is written for, what
becomes of a rule that reads the row above, and what the Korean codes show. A
few minutes by hand would settle them. The run does not open or drive programs
on the owner's screen.

The next release is the first that the new workflow builds. Its scripts have run
on this Mac, and the version now on main upgraded itself to what they packed. The
build for Windows with the C++ runtime linked in has not run anywhere yet, so
watch the `build` job.

**When pptdif and docdif take the shared crates** (both still have copies of
what is in them):

- `Alignment::moves` holds items whose content changed too. pptdif reports a
  moved paragraph without comparing it (`Status::Moved` in its `diff.rs`), so
  an edit in one would go unreported: compare every moved pair first.
- An item whose label or content occurs once on each side pairs with that one
  or with none, no longer with what took its place, unless the rest of it says
  that the label was put on another item.
- Large inputs in another order reach `alignment_fallback` less often.
- With `dif-cli`, each states its `App`, implements `Tool`, and deletes its
  `envelope`, `http`, `release_check`, and `upgrade`. What `version` prints
  stays its own, with the key for the check (`release` in xldif,
  `releaseCheck` in docdif). docdif's commands need their 16 MB stack: start
  that thread inside its `Tool::run`.
- xldif's `tests/release_check.rs` and `tests/upgrade.rs` cover what the crate
  does. The other two need only what is their own: their names, their
  workflow's list of files, and one upgrade.
- The new executable is staged as `.dnew.exe` in docdif, where its releases so
  far say `.ddnew.exe`. One that an interrupted upgrade left stays.

**Checking on this Mac:** `check.py` runs Python with `-I`, which hides
packages in the user folder. Use a virtual environment, and make it again after
`cargo clean`: `python3 -m venv target/check-venv`, then
`target/check-venv/bin/python -m pip install openpyxl==3.1.5`, then
`target/check-venv/bin/python scripts/check.py`.
Windows-only code can be linted here, though not run: after `rustup target add
x86_64-pc-windows-msvc --toolchain 1.89.0`, add `--target
x86_64-pc-windows-msvc` to the clippy command of AGENTS.md, with
`CC_x86_64_pc_windows_msvc`, `CXX_x86_64_pc_windows_msvc`, and
`AR_x86_64_pc_windows_msvc` naming a script that writes an empty file for each
output it is asked for (`-Fo…`, `-out:…`). Linting links nothing.

## Decisions

| Decision | Choice | Why |
|---|---|---|
| Build or reuse | Build. Borrow ideas, and permissively licensed code with attribution | The GitHub survey (2026-11-10) found no tool that combines formatting diffs, row and column alignment, and an HTML report. workbooklens (Apache-2.0) compares by position; xlsx-review (MIT) aligns but skips formatting |
| Language and layout | Rust workspace: `crates/xldif` (library, no process I/O) and `crates/xldif-cli` (clap, process contract) | Same boundaries, lints, and release tooling as dsdai |
| Shared crates | `crates/dif-core` holds what the libraries of xldif, pptdif, and docdif had copied from one another: the package reader, the XML parser, sequence alignment, text differences, and the error codes. `crates/dif-cli` holds what their command lines had: one document per run, the JSON envelope, requests to GitHub, the release check, and `upgrade`. Both live here; the other two take them as Git dependencies pinned to a commit (`dif-core = { git = "https://github.com/cpaikr/xldif", rev = "…" }`) (2026-12-24) | pptdif's plan was to extract a crate once a fix had to land in both copies, and docdif's audit then fixed seven faults that the other two copies still had. A pinned commit keeps each tool's build and release its own, which a path to `../xldif` would not, and all three repositories are public, so CI needs no credentials. A repository of its own is the alternative if a fourth tool comes; until then it would only be one more to keep |
| Workbook reader | Own read-only OOXML reader on `zip` + `quick-xml` | `calamine` cannot read styles, comments, or validation. `umya-spreadsheet` is a read/write object model that doesn't resolve effective formatting and isn't built around input bounds. A diff needs exact control over style inheritance, formulas, and hostile-input bounds |
| File types | `.xlsx` and `.xlsm` (macros not diffed), read as saved. `.xls`, `.xlsb`, and password-protected workbooks are read through a copy Excel saves as `.xlsx`, where Excel is installed; elsewhere they fail with `unsupported_format` | A second reader for a binary format would double the format knowledge to keep right; Excel already has it, on every machine that runs xldif |
| Values | Stored (cached) values; no recalculation, no Excel needed | Deterministic and portable. Warn on manual calculation, `fullCalcOnLoad`, formulas with no cached value, and date-system mismatches |
| Scope | Two-file comparison, plus `series`: which saved versions of a workbook in a folder are worth keeping | Merging and range-to-range comparison are out of v1. `series` (2026-11-26) serves cleaning up folders of timestamped saves: it reuses the two-file comparison pairwise and only recommends; it never deletes |
| Series rules | Versions are names differing only by a trailing `_YYMMDD_HHMM` stamp, ordered by it. Each is compared with the last version kept, and kept with at least `--min-edits` edits: typed values between constants, formula changes, and rows, columns, and sheets added, removed, moved, or renamed. Recalculated values, formats, and objects are reported, not counted. The first, the newest, and unreadable versions are always kept | Recalculation ripple swamps raw counts (one changed rate changes thousands of values). Measuring from the last kept version stops a chain of small saves from all being dropped. Cells inside an array formula's or data table's range count as recalculated |
| JSON style | camelCase fields and dsdai's status words (`same`, `changed`, `onlyBase`, `onlyOther`, plus `moved`) | One vocabulary across the user's tools |
| Fixtures | Synthetic workbooks written by `rust_xlsxwriter` with explicit formula results, plus hand-made Excel-saved files with invented content | rust_xlsxwriter stores 0 as every formula result unless told otherwise. Shared formulas, threaded comments, dynamic arrays, and real style inheritance only come from Excel |
| Oracles | openpyxl for values and formulas; Excel COM on Windows for display strings (`Range.Text`) and for the cell's own format (`Range.Font`, `Interior`, `Borders`, alignment, protection) | Independent checks of the reader, not of xldif against itself. The format check reads the cell's own format, not `DisplayFormat`, which adds conditional formatting and table styles that xldif compares as rules or not at all. Theme and indexed colours stay symbolic in xldif and are not compared. Two cells share an edge and Excel reports one border for it, so a border agrees when it is the cell's own or its written neighbour's. On the private corpus (2026-11-13): 69,788 properties over 3,686 distinct formats agree, none differ |
| Excel's role | A converter for inputs the reader rejects and a test oracle; never the reader | Reviewed 2026-11-11 with Excel on every machine that runs xldif: Excel reads formats one cell at a time through COM, which is far too slow, recalculates on open, and cannot run in CI. The reader's stored values stay the basis of a comparison |
| Excel conversions | Excel opens the file with calculation set to manual, so the copy holds the values as last saved. Excel gets the larger of 180 s and 60 s plus 10 s a MiB of the file; `XLDIF_EXCEL_TIMEOUT` (whole seconds) overrides it. Past the limit the command fails with `excel_timeout`, and the hidden Excel xldif started, which the script names by process id before opening the workbook, is ended, and reported as ended only once it has exited; one that had already exited is not claimed, and no other Excel is touched. Converted copies are never cached between runs (2026-12-14, issue #36) | A fixed 180 s was too short for a large `.xlsb` (issue #36), was reported as `unsupported_format` (so an agent concluded the file could never be read), and left the hidden Excel running to slow later runs. Manual calculation, observed 2026-12-14 with one Excel build (`calcId` 191029) on synthetic Excel-saved `.xlsb` files with 4,000 `SUMPRODUCT` formulas over 20,000 rows: a workbook with a volatile formula converted in 6.8-9.3 s instead of 19.4-24.6 s, one without in 7.5-11.4 s instead of 12.7-18.7 s (three runs each). The copy kept the workbook's own mode (`auto` stayed `auto`, `manual` stayed `manual`) and a `=RAND()` cell's saved value, now asserted for `.xls` and `.xlsb` in `tests/excel.rs`; a manual-calculation `.xls` is unverified. No cache: the workbooks are confidential client files, so no copy outlives the command |
| Open workbooks | Read as last saved, with an `open_in_another_program` warning; `--unsaved` reads a copy the running Excel makes with `SaveCopyAs` | The saved file is what anyone else would get, so it stays the default. The copy leaves the open workbook unsaved and untouched. The workbook is found among registered running objects, never asked for by name, which would make Excel load a file that is not open. Not handled: a workbook opened from OneDrive or SharePoint (Excel knows it by its web address), Protected View, and Excel while a cell is being edited; each fails with `excel_failed` and a hint |
| Release checks | `xldif version [--check]`; release builds add an `update_available` advisory to a successful JSON envelope when a newer release is published. Evidence is the latest release's `release-manifest.json` through GitHub's latest-release download link, cached a day (an hour after a failure), fetched within 1.5 seconds. Only a known update is reported unasked; `version --check` asks every time and reports missing or stale evidence and why. `XLDIF_NO_UPDATE_CHECK=1` turns checks off. The cache is read only when it is a regular file, and a command that reads or writes the cache file itself (possible only with `XLDIF_CACHE_DIR`) does not check. The advisory names `xldif upgrade` for a release archive build and the `cargo install` command for a source build (2026-12-07; upgrade 2026-12-14) | Follows darty's CLI version checking, smaller: xldif runs offline beside Excel, often on networks that block GitHub, so an advisory on every command saying it could not look would be noise. The request carries only the version in the user agent. Development builds never look on their own, so tests and smoke runs stay offline. `upgrade` waited until releases were in use; v0.1.0 was, and pptdif's upgrade had proven itself on a real release |
| Progressive compare output | `compare --summary` counts changes by sheet and kind without listing them; every sheet gains `counts` and the result `objectCounts`. `--limit` drops from 500 to 100 and is shared fairly: each (sheet, kind) and (workbook, kind) bucket gets an equal share, unused shares are shared again, and the remainder goes in a fixed materiality order (formula, externalLink, name, sheet, row, column, value, computed value, comment, validation, conditionalFormat, merge, hyperlink, theme, format), then sheet order. No denser text listing: `--summary --format text` and `--sheet`/`--kind` narrowing replace it. `--summary` refuses `--kind` (its counts already cover every kind) and `--format html`. Contract stays 1: fields were only added, and `omitted` already says what a lower limit cuts. `omitted` uses the keys `counts` does, whatever left a change out, so listed plus omitted is each sheet's count per key; under `--computed` a computed value the limit cuts therefore counts as `valueComputed`, no longer `value`. dsdai has no summary mode to align with (2026-12-14, issue #20) | A listing of 500 changes was over 100 KB on a large workbook, filled in sheet order so the first busy sheet starved every later sheet and the workbook objects, and gave no way to see where changes were without reading it. An agent now reads a few KB of counts first and lists only what matters |
| Confidentiality | Same rule as dsdai: real workbooks only under git-ignored `fixtures/private/`. Their contents, file names, and derived values never appear in tests, docs, or commits | Real inputs are audit workpapers |

## Architecture

```text
skills/xldif ──(xldif …; JSON on stdout)──► crates/xldif-cli ──► crates/xldif ──► crates/dif-core
  routing, judgment                           commands, Excel      reader, model,   package, xml,
                                                     │             diff, render     align, textdiff
                                                     └──► crates/dif-cli
                                                          process contract, release check, upgrade
```

The library's modules, as built. [ARCHITECTURE.md](ARCHITECTURE.md) lists
every file and the invariants; this list keeps the choices made inside
them, including what the first plan named and the code does not do.

- **`package`, `xml`:** zip access with bounds (archive size, member count,
  each member's and the total decompressed size), relationship and
  content-type resolution, and a pull parser with a depth cap. The reader
  bounds the number of records (cells, rows, strings, sheets, names,
  styles).
- **`reader`:**
  - Workbook level: `workbook.xml` (sheet order, visibility, defined names,
    `calcPr`, and the `workbookPr date1904` flag), shared strings (their text,
    with the parts that have a font of their own; phonetic runs dropped),
    `styles.xml` (through `styles`), the theme's colour scheme (kept as a
    fingerprint only),
    `persons.xml` for the authors of threaded comments, and the file each
    external link names (`externalReferences`, in the order formulas
    number them).
  - Each sheet's XML: cells, types, cached values, and formulas, and through
    `sheet_objects` merges, row and column records, data validation,
    conditional formatting, hyperlinks, legacy notes, and threaded comments.
  - Content with no place in the model is counted for the `not_compared`
    warning.
  - Not built: `indexedColors` (an indexed colour compares by its index,
    whatever palette the workbook defines) and `metadata.xml`. An array
    formula whose cell has an entry there spills; one that was entered as an
    array has none (seen in a workbook Excel saved).
- **`model`:** an immutable `Workbook` → `Sheet` → rows of written cells.
  - Each written cell holds a typed `Value` (number, text, bool, error,
    empty), an optional `Formula`, and a style index.
  - A `Formula` has a kind (normal, shared, array, data table), its text,
    and for an anchor the range it covers. A shared formula's text is
    expanded for each of its cells. An array formula sits on its anchor
    only; the other cells of its range are plain values with no mark of
    where they came from.
  - Row and column records keep their own style, height or width, and hidden
    flag.
- **`styles`:** resolves a cell's style index into comparable properties.
  - A written `<c>` always uses its own `s`, which defaults to 0.
  - Cells that aren't written get no format of their own: a row's style
    (kept when the row has `customFormat="1"`) and a column's style are
    compared as row and column records.
  - A `cellXfs` entry is taken as the whole format, which is how Excel
    writes it. The named-style parent (`cellStyleXfs`) contributes only its
    name, and the `applyX` flags are not consulted (unverified against
    files that rely on inheriting from the named style).
  - Colours are kept symbolic: a theme index with tint, an indexed colour,
    an RGB value, or auto. Nothing resolves them to RGB.
  - A `dxf` (conditional-formatting style) is kept as a canonical
    description of its XML, so rules compare by what they apply, not by
    index.
- **`formula`:**
  - A tokenizer for A1 references: sheet-qualified, absolute and relative,
    ranges, whole rows and columns, 3-D spans, external workbooks' sheets,
    and the names a sheet or workbook qualifies (`Calc!Rate`, `[1]!Rate`).
    Structured table references and anything it doesn't know pass through
    verbatim.
  - It shifts a shared formula to each of its cells, rewrites references
    through a row and column map, and produces a position-free form
    (relative parts as offsets) for folding and for alignment tokens.
- **`align`:** row and column sequence alignment and move detection (see
  Alignment).
- **`links`:** external workbook links paired by the file they name, and
  a base formula read under the other workbook's names: its link numbers
  and its renamed sheets.
- **`diff`, `diff_objects`:** sheet pairing, column-then-row alignment of
  each pair, value and formula changes, formats, layout, and objects over
  the alignment, plus change folding and the summary.
- **`numfmt`:** an Excel number-format renderer for display strings,
  covering sections, conditions, dates and times, fractions, scientific
  notation, and literal text. Every code renders. Built-in ids whose code
  depends on the locale show dates in ISO form. The currency,
  negative-number, and accounting ids (5–8, 37–44) show as Excel does under
  Korean regional settings (`₩`, a leading minus, no parentheses), observed in Excel on 2026-11-11 for a workbook that
  names the ids without a code; Excel writes the code itself when it saves,
  so only files from other writers depend on this. What Excel shows under
  other regional settings (ECMA-376 lists `$` and parentheses for the US)
  is not observed and not reproduced.
  Column width (`####`), `*` fill, edge padding, colors, and the locale's
  date separator are not reproduced. Display strings are a convenience
  only: comparisons use typed values. Rules that could only be learned from
  Excel (the sign under conditional sections, negative zero, continued-
  fraction denominators, the case of `am/pm`) were observed through
  `scripts/display_parity.py` and are pinned by unit tests.
- **`views`, `html`:** the `inspect` and `cells` results, and the HTML
  report. Results are serde structs; the CLI serializes them as JSON or
  prints its own text listing.

The CLI owns its commands and their options, the text listings, Excel, and
refusing to overwrite files. The envelope, the exit codes, the release check
(`version --check` and update advisories), and `upgrade` are `dif-cli`'s.

## Process contract

Based on dsdai's contract version 1:

- stdout carries exactly one newline-terminated document: the JSON envelope
  `{ok, command, result, warnings, error, metadata}`, or plain text for help,
  `--version`, and `--format text`. Failures are always JSON.
- **Exit codes:** 0 means ok, 1 an execution failure, 2 an invalid invocation
  (`invalid_invocation`).
- **Error codes:** dsdai's `file_not_found`, `invalid_archive` (also used for
  bounds violations, as in dsdai), `invalid_xml`, `invalid_argument`,
  `output_exists`, and `io_error`, plus `unsupported_format`, which is new
  for `.xlsb` and `.xls` where Excel cannot convert them, `excel_failed`
  for `--unsaved` when Excel does not hand the workbook over,
  `excel_timeout` when Excel does not finish either within its time limit,
  and `internal_error` for a panic. `upgrade` adds its own (see "Upgrade").
- `metadata.contract` starts at 1; new fields are added without removing old
  ones.

Commands:

- `xldif inspect BOOK` gives an agent its first look without cell contents:
  sheets (order, visibility, used range, cell, formula, and comment counts),
  defined names, calculation settings, date system, the files external
  links name, and reader warnings.
- `xldif cells BOOK [--sheet NAME] [--range A1:F40] [--limit N (default
  1000)]` lists cells with content and what each shows, with its number
  format code and whether its row or column is hidden. Without `--sheet` it
  lists every worksheet in one read (`result.sheets`, hidden ones included,
  chartsheets left out); `--range` applies to each sheet and `--limit` to
  the total, with `omitted` per sheet. Decided 2026-12-14 (issue #35): an
  agent looking up figures across a workbook otherwise read it once per
  sheet, and inferred percentages from `display`.
- `xldif compare BASE OTHER [--format json|text|html] [-o FILE] [--sheet NAME]
  [--kind KIND,...] [--formats] [--computed] [--limit N (default 100)]
  [--summary] [--all] [--tolerance X] [--align content|position] [--force]`
  - `--summary` gives each changed sheet's status and counts by kind and no
    changes: the overview an agent reads first. Not with `--kind` or
    `--format html`.
  - HTML requires `-o`. With `-o`, stdout carries the `--summary` result
    plus `written`, `bytes`, and, for a listing, `listed`. For HTML that
    result counts formatting whatever `--formats` says
    (`formatsCompared: true`), since the report holds it behind a filter.
  - Formatting is compared only with `--formats` or `--kind format`;
    `formatsCompared`, beside `summary`, says which. Without it, `format`
    changes and `row`/`column` changes that are only a size or style are
    dropped from the listing and the summary, and a sheet whose only
    changes they were is `same`.
  - Value changes on cells a formula fills (`computed: true`) are listed
    only with `--computed`, decided 2026-12-09 to match the report's
    default: one edit can recalculate thousands of cells and push the
    edits past `--limit`. Unlike formatting they are compared, so the
    summary counts them; `omitted`, keyed as `counts` is, counts them as
    `valueComputed` whatever left them out, and `computedListed` says
    whether they are listed; a sheet whose changes
    are all computed values is left out of `sheets` unless `--all`. The
    report lists them regardless, behind its Calculated filter.
  - `--all` also lists sheets that are the same.
  - It never overwrites either input, even with `--force`.

### JSON result shape (sketch)

M1 implements this for `value`, `row`, `column`, and sheet changes. As
built, `listed` and `omitted` sit beside `summary`, and alignment runs list
paired rows only (one-sided
rows are `row` changes). `xldif compare --help` describes the output.

There is one `kind` vocabulary, shared by `--kind` and the output: `value`,
`formula`, `format`, `row`, `column`, `sheet`, `name`, `comment`, `merge`,
`validation`, `conditionalFormat`, `hyperlink`, `theme`, `externalLink`
(`--kind external-link`).

```jsonc
{
  "base": {"file": "a.xlsx", "sheets": 5, "date1904": false},
  "other": {"file": "b.xlsx", "sheets": 6, "date1904": false},
  "summary": {"sheetsChanged": 2, "onlyOther": 1, "rowsOnlyBase": 1, "rowsOnlyOther": 3,
              "rowsMoved": 1, "value": 12, "formula": 4, "format": 7, "comment": 2,
              "listed": 26, "omitted": {"BS": {"format": 0}}},
  "sheets": [{
    "id": "s0",                      // sheet-pair index: base order first, then only-other sheets
    "status": "changed",             // same | changed | onlyBase | onlyOther
    "base": "BS", "other": "BS", "renamed": false, "moved": false,
    "counts": {"value": 9, "valueComputed": 3, "formula": 1, "format": 1, "row": 1},
    "alignment": {
      "method": "content",           // content | position (fallback, with a warning)
      "rows": [[1,1,40],[41,null,1],[42,41,60]],   // runs of [base start, other start, length]
      "rowMoves": [[105,12,1]],      // moved runs, kept separate from the ordered runs
      "cols": [[1,1,12]], "colMoves": []
    },
    "changes": [
      {"id": "s0:value:D14:D15", "kind": "value", "status": "changed",
       "base": {"cell": "D14", "value": 1200, "type": "number", "display": "1,200"},
       "other": {"cell": "D15", "value": 1350, "type": "number", "display": "1,350"},
       "delta": 150},
      {"id": "s0:formula:D20:D21", "kind": "formula", "status": "changed",
       "base": {"cell": "D20", "formula": "SUM(D10:D19)"},
       "other": {"cell": "D21", "formula": "SUM(D10:D18)"},
       "expected": "SUM(D10:D20)"},  // base formula rewritten through the alignment
      {"id": "s0:format:B3:H40:B3:H40", "kind": "format", "status": "changed",
       "base": {"range": "B3:H40"}, "other": {"range": "B3:H40"},
       "properties": [{"name": "fill.fg", "base": "theme:4", "other": "rgb:FFFF00"}]},
      {"id": "s0:row:-:41", "kind": "row", "status": "onlyOther", "other": {"row": 41}}
    ]
  }],
  "objectCounts": {"name": 1},
  "objects": [{"id": "name:TaxRate:workbook", "kind": "name", "status": "changed",
               "base": {"refersTo": "Inputs!$B$2"}, "other": {"refersTo": "Inputs!$B$3"}}]
}
```

- **Ids:** an id is built from the change's location (sheet pair, kind, base
  reference, other reference), so it stays the same across filters, limits,
  and reruns. Sheet names never go inside an id.
- **No labels (2026-12-07):** a change names its place by cell, range, row,
  or column only. Earlier versions added `labels` (the row's leftmost text
  and the column's header or the text above it); in a sheet that is not a
  table they named the wrong thing, so they were removed. `labels` was
  always optional, so readers already handled its absence and the contract
  version stays 1. Row text still keys alignment; it is never reported.
- **Folding:** a rectangular block of cells that share the same change
  becomes a single change with a range. This applies to formats and to
  formulas, so restyling a 50k-cell table is one entry, and so is an edit
  filled over 12 months and 3 lines.
- **Limits:** `--limit` (default 100) caps the listed changes and is
  shared across sheets and kinds (see the decision above), so a first
  listing samples every sheet and the workbook objects, the most material
  kinds first. `omitted` counts what was cut for each sheet under the keys
  `counts` uses, so listed plus omitted is each count, and
  `counts` and `--summary` say where every change is, so an agent knows
  where to narrow with `--sheet` and `--kind`.

## Alignment

The tool exists to handle inserted rows and columns, so whatever an
alignment signal is built from must survive a row or column insertion.
Implemented in M1 (`align.rs`, `diff.rs`); tuned on the private corpus.

1. **Sheet pairing.** Pair sheets by exact name first. Pair the remaining
   sheets by content similarity (at least 0.5) and report them as renamed.
   A paired sheet outside the longest in-order run is reported as moved.
   Visibility changes come with the other workbook objects in M3.
2. **Items.** Each sheet's content rows and columns become items with a
   label key and a multiset of content tokens:
   - A row's key is its leftmost text cell; a column's key is the header
     text in the sheet's top ten content rows, or a date there, or a number
     that is a year, a month, or a day. Which numbers are, the row decides
     (`heads` in `grid.rs`): a heading that changes with the figures would
     keep its column from pairing. Where words tell the columns of that row
     apart too, the columns are aligned with and without those numbers, and
     the alignment that pairs more of the values that occur once on each side
     is taken (`align_columns` in `axis.rs`).
   - Keys drop whitespace (Korean statements space out characters), case,
     and one leading outline marker ("Ⅰ.", "(1)", "1.", "가."), so a
     renumbered section still matches.
   - Column tokens are the column's values. Row tokens tie each value to its
     aligned column, so a value counts as shared only in the matching column.
   - Blank and formatting-only rows are not items, so spacer rows never
     anchor anything and inserting one is not a change.
3. **Order: columns, then rows.** Column alignment uses values only, which
   an inserted row barely changes; row alignment then uses the column map,
   so an inserted column cannot break row matching.
4. **Matching each axis.** Two items are the same row or column to the
   degree their similarity says (bigram label likeness averaged with token
   Jaccard). Within each gap between anchors, the pairs chosen never
   cross and have the greatest total similarity: the optimum given the
   anchors, not over every possible pairing. A pair below 0.5 is made only
   by position (below). Two steps find it without comparing every item
   with every other:
   - **Anchors.** Items whose whole content (label plus tokens) occurs once
     on each side of a region are candidates to pair, and so are items
     whose label does: a statement line keeps its name while its figures
     change. The longest in-order run of all candidates anchors, so one
     line that moved, changed or not, cannot pull its neighbours out of
     line or split the region across every line it passed. Equal items at
     a region's two ends pair as well. Each anchor splits its region and
     the parts are searched again.
   - A label shared by several rows (a currency or entity column) never
     pairs two of them ahead of their content. An earlier version matched
     runs of equal labels first, which paired every row after an insertion
     with the row above its own.
   - **Gaps.** Between anchors a weighted LCS picks the pairs.
   - A leftover equal-sized run pairs by position for columns (headers often
     change wholesale between periods), and for rows when every row keeps
     its layout and shows some sign of being the same row (a shared value,
     or labels at least 0.25 alike): a row whose label alone was edited is
     one value change, while an unrelated row replacing another stays a
     deletion and an insertion.
   - `--tolerance` reaches the tokens: a number at least eight buckets
     from zero is put in a bucket eight tolerances wide, so rows that
     differ only by float noise still pair. Bucket edges sit off round
     decimals. Smaller numbers keep exact tokens, or rates under a
     tolerance sized for amounts would all be one token. Two numbers on
     either side of an edge differ as tokens; their row then pairs on the
     rest of its content.
5. **Moves.** An unpaired item may have moved, whatever changed in it
   (`rowMoves`, `colMoves`). In turn:
   - its label, or its whole content, occurs once in each whole sheet. Such an
     item pairs with that counterpart or with none, so what took its place is
     not mistaken for it;
   - its content is equal to that of one unpaired item on the other side;
   - the two are each other's first choice by the values they share, and share
     at least half;
   - it is as far from a moved item on both sides, and similar enough to pair:
     it moved along.

   A row with a label and nothing else (a heading) can move too; one with
   neither cannot. Of several longest runs in order, one that most often keeps
   its distance stays, so what lies between two rows that swap places has not
   moved. The price is a line replaced by another of the same name elsewhere,
   which reads as one that moved and changed (2026-12-24).
6. **Determinism and symmetry.** Hashes are fixed (FNV-1a) and every tie
   breaks by index, never by hash order. Ties broken by index would depend
   on which file is the base, so each sheet pair is aligned in a fixed
   order (by a hash of the two sheets' content) and the result turned round
   when that is not the order given: swapping the files mirrors the rows,
   columns, and values reported. Formula changes have a direction and do
   not mirror: a total extended to a line added below it is a change, and
   the same total without that line, deleted, is not. Property tests over
   random workbooks hold both this and
   "a workbook against itself shows nothing, in JSON and in the report"
   (`crates/xldif/tests/properties.rs`); `scripts/check.py` counts the same
   on the private corpus.
7. **Bounds.** The gap pass compares every item of a gap with every other,
   up to 4 million pairs or 200 million token comparisons. A region with
   no anchor that is larger than 1 million pairs, or than that budget, is
   split on weaker evidence first, each kind tried in turn:
   - a run of 2 to 32 consecutive rows whose contents occur once, as a run,
     on each side (a table stacked twice);
   - a token that occurs once on each side, which votes for the two rows
     holding it: rows that are each other's first choice, and similar
     enough to pair, anchor (every row edited, but not in every cell);
   - a run of consecutive labels that occurs once on each side;
   - failing those, rows at the region's two ends, paired in file order for
     as long as they are similar enough to pair (labels repeating in a
     cycle, with a block inserted in the middle).

   A gap still over the budget is searched only near its diagonal (rows
   mostly keep their order and few come or go); with no room for even that
   it is paired by position. Pairing from the ends, the search near the
   diagonal, and pairing by position can each miss the best alignment, and
   nothing they find can show that they did not, so each sets
   `fellBack: true` and an `alignment_fallback` warning.
   `--align position` compares A1 with A1 throughout.
8. **Objects follow the alignment (M3).** Merges, comments, data
   validation, conditional formatting ranges, and hyperlinks are mapped
   through the row and column maps before they are compared, so an inserted
   row doesn't flag every comment below it.

## Cell and object comparison

- **Values:**
  - Compare by type, then by value. Numbers report a `delta`; `--tolerance`
    suppresses tiny float noise.
  - Numbers formatted as dates also carry an ISO date, taken from each
    side's own date system. A date1904 mismatch gives a warning, and cells
    formatted as dates on both sides compare by their ISO dates instead of
    the raw serials, with `delta` in days. Alignment still reads the
    serials.
  - A change of type is a change of its own.
- **Formulas:**
  - Rewrite the base formula's references through the row and column maps
    into other-side coordinates, then compare token streams with the other
    formula.
  - When the base formula's text differs from the other formula's but the
    rewritten one matches, Excel adjusted it for an insertion, a deletion, or
    a move. It is counted in `summary.formulasAdjusted` and not listed.
  - A real rewrite reports the base and other formulas plus `expected`.
  - A deleted range corner moves inward to the nearest surviving row, as Excel
    shrinks a range, and a range whose rows moved together goes with them.
    References to other sheets follow those sheets' alignments, and a renamed
    sheet is renamed wherever a formula names it: before cells, a sheet-scoped
    name (`Calc!Rate`), or `#REF!`, and at either end of a 3-D span. Row
    alignment reads formulas the same way. A formula that still names the
    old sheet is a change: Excel would have renamed it.
  - A single reference to a deleted row, column, or sheet becomes `#REF!`.
    Nobody typed that, but the formula is broken, so it is listed, with
    `expected` equal to the text the other workbook has (2026-12-24).
  - Array formulas compare by the text of their first cell, and one that was
    entered as an array also by its range (`arrayRange`). The range of one that
    spills changes with the data, so it is not listed (2026-12-24).
  - The alignment can't tell everything: a row typed over in place looks
    deleted with another one inserted, and rows sorted within a total look
    moved, while Excel adjusts nothing for either. So a reference has a few
    forms that are no change, and the one the other workbook has decides. Each
    end is where Excel's adjustment puts it, or as far as it was from the
    nearest rows that have a counterpart, or on another row of the same range.
    Text left as written is one case of this.
  - A range takes in no row from outside it, and leaves out no row it had and
    could still cover. So these are changes: a total that does not cover a
    line inserted among its own, one that lost its first or last line when
    that line was moved past the others or another was typed over it, and
    unchanged text whose cell still exists under another address or now holds
    one that came from elsewhere.
  - 3-D references (`Jan:Dec!B5`), external ones (`[1]Prices!A1`), and those
    to a deleted sheet (`#REF!A1`) shift in shared formulas but never follow
    this workbook's alignment.
  - An external reference is compared by the file its number names, not by
    the number, which is only a position in each workbook's list of links.
    Links pair by target (without case); the base formula is read in the
    other workbook's numbering, so `[1]` against `[2]` for one file is no
    change. A link pointed at another file (`[1]` naming last year's file
    on one side and this year's on the other) is one `externalLink` change;
    the formulas through it are not listed one by one. A file the other
    workbook does not link to at all is written by name in `expected`
    (`[FY2024.xlsx]Sheet1!A1`), since no number there means it. This covers
    cell formulas and defined names, including external names
    (`[1]!Rate`), validation and conditional-format formulas, and the
    formula tokens rows are aligned on.
  - Blank rows between two paired rows are matched in order with the other
    side's blank rows in the same gap, so a spacer row next to an inserted
    or deleted line maps where Excel moved it. When the two gaps hold
    different numbers of blank rows, a blank row keeps its offset from the
    pair before it (a blank row someone typed into is still that row), and
    one carried past the end of the other side's gap is a deleted row: the
    blank row was removed, and formulas, merges, comments, and rules over
    it are treated as Excel treats a deleted row.
  - Cached values are compared separately, as values.
- **Formatting:**
  - Compared only when asked (`--formats`, or `--kind format`), decided
    2026-12-06: formatting changes outnumbered the content changes a
    reviewer reads, and are rarely what they are looking for. Hidden rows
    and columns hide content, so they are always compared. The HTML report
    always holds formatting behind a filter, off unless `--formats` was
    given.
  - Compare each written cell's resolved properties: number format, font
    (name, size, bold, italic, underline, strike, colour), fill (pattern and
    colours), each border edge (style and colour), alignment, protection,
    and the named style. A built-in style is named by its `builtinId`
    (`Normal`), since Excel names it in its own language (`표준`); seen in
    Excel-saved workbooks, 2026-12-06.
  - Row and column styles, heights, widths, and hidden flags are compared as
    `row` and `column` records. They are not expanded to every unwritten
    cell.
  - Colours compare symbolically.
  - Any change to theme1.xml is one `theme` change. Themed cells don't each
    report it.
  - Conditional formatting is compared as rules: range, type, formula, `dxf`
    overrides, and priority. Rules are not evaluated against cells.
  - Table styles are out of v1.
- **Workbook objects:**
  - Sheets: onlyBase, onlyOther, renamed, reordered, visibility.
  - Defined names, compared by name and scope, with `refersTo`.
  - External links (`externalLink`), compared by the file each names: one
    linked on a single side is `onlyBase` or `onlyOther`; a number that
    names another file on each side is one `changed` with both targets.
    The id carries the numbers formulas use
    (`externalLink:<base>:<other>`), and `inspect` lists each workbook's
    links in that order. The target is the link part's `externalBook`
    relationship as Excel writes it, usually relative to the workbook's
    folder, so the same file reached by another path is another link.
  - Comments:
    - A threaded comment is compared as its thread: author, resolved through
      `persons.xml`, and each reply's text.
    - Excel also saves a legacy-note copy of each threaded comment. That
      copy is suppressed so the comment isn't reported twice.
    - Plain legacy notes are compared on their own.
  - Merged ranges, data validation (type, operator, formulas, list), and
    hyperlinks.

## Upgrade

`xldif upgrade [--check]` came from pptdif on 2026-12-14, itself modeled on
darty's upgrade without its installers and receipts. docdif's audit made its
copy sturdier, and since 2026-12-24 that one serves all three
(`crates/dif-cli/src/upgrade.rs`). Every release upgrades by the rules it
shipped with, so what is looser here helps only the releases after v0.4.1.

- **Ownership.** xldif has no installer, so the build records its origin:
  the release workflow sets `XLDIF_ARCHIVE_TARGET` when it builds the
  archive, and only an executable built with it replaces itself. A source
  build (`cargo install`, a checkout) fails with `unmanaged_installation`
  before any request, so `upgrade` never fights cargo over an executable.
  `xldif version` reports `installation: release_archive | source`. An
  archive's `xldif.exe` may be moved anywhere and still upgrades in place.
- **Release discovery and trust.** The same latest-release manifest as the
  check (15 s timeout), then
  `releases/download/<tag>/xldif-<tag>-<target>.zip` (at most 64 MiB,
  300 s). That name comes from the version and the target, not from the
  manifest, whose `sha256` must match the bytes. In the archive's one
  folder, `xldif.exe` may stand beside documents only (`.md`, `.txt`,
  `.html`), which an upgrade leaves out; the staged executable must print
  `xldif <version>` for `--version` within 60 seconds, as an antivirus
  checks it first. GitHub immutable releases are not enabled, so trust
  rests on these checks and the maintainer-only release workflow.
- **What released versions accept.** v0.2.0 to v0.4.1 upgrade only to an
  archive of exactly `xldif.exe`, `README.md`, and `LICENSE.md`, under the
  name the manifest gives. So the release workflow packs these three, and
  `scripts/notices.py` appends the licence notices to the packaged
  `LICENSE.md` where a file of their own would stop every upgrade.
- **Replacement.** Stage beside the executable as `.xnew.exe`, no longer
  than `xldif.exe`, since Windows starts no program whose path has 260
  characters; refuse when its canonical path leaves the directory (a
  packaged app's shell redirecting writes). Windows renames the running
  executable aside to `.xldif-old-<pid>.exe` and moves the new one in; Unix
  keeps a hard-link backup and renames over it. Where the command is a
  link, the file it leads to is replaced. A file that another program is
  using is tried again for 10 seconds, and for 30 to put the old executable
  back. The new one is waited for before the old one moves, since on Windows
  there is no `xldif.exe` between the two moves. A failed move restores the
  old executable, or fails with `upgrade_recovery_required` naming the rename
  that restores it. The next upgrade removes leftovers, those of released
  versions too (`.xldif-new-<pid>.exe`). A leftover that someone runs to
  recover refuses to upgrade, with the same code and the name it should
  have: the new version would otherwise be installed under the leftover's.
- **Concurrency.** `.xldif-upgrade.lock` beside the executable, held with
  `File::try_lock` (Rust 1.89, the reason for the toolchain bump) before
  the manifest is read, so an upgrade that waited on another never
  installs an older release than that one did; a second upgrade fails with
  `upgrade_in_progress`. The lock file stays after the upgrade.
- **Output.** One envelope; `result` is `{status, currentVersion,
  latestVersion, target, releaseUrl, executable}` with `status`
  `up_to_date`, `ahead`, `update_available` or `incomplete_distribution`
  (`--check` only), or `upgraded`. `--check` downloads no archive. Failure
  codes: `unmanaged_installation`, `release_unavailable`,
  `release_invalid`, `release_incomplete` (no archive for this target),
  `verification_failed`, `upgrade_in_progress`, `upgrade_failed`,
  `upgrade_recovery_required`, and `version_uncomparable`. stderr stays
  empty (no progress lines). `XLDIF_NO_UPDATE_CHECK` does not apply.
- **Tests.** Debug builds honor `XLDIF_RELEASE_ORIGIN`,
  `XLDIF_FIXTURE_ARCHIVE_TARGET`, and `XLDIF_FIXTURE_VERSION`, so
  `tests/upgrade.rs` can run a copied test executable as an older archive
  build against a local origin. The first version's tests passed on
  Linux and in CI on Windows (windows-2025, 2026-12-14), where the running
  executable is renamed aside rather than hard-linked. A real replacement
  of one published release by the next is still to be seen.

## HTML report

- **Format:** one self-contained file with no external assets, rendered in
  Rust as static HTML plus a small inline script, the way dsdai's
  `render_html` is.
- **Layout:** the functions of dsdai's report in pptdif's look and
  behaviour (2026-12-17, the user's decision, replacing xldif's own
  "Reviewed Workpaper" look of 2026-12-07): one reviewer reads both tools'
  reports the same way. On 2026-12-18 it followed pptdif's redesign,
  "Numbered Changes" (pptdif `8ca9191`), the user's decision.
  [DESIGN.md](DESIGN.md) owns the look. Labels are in Korean, as in
  pptdif, and so are the comparison's warnings, with the original as the
  tooltip.
  - A white header with the panel button (`B`), the two file names, the
    change counts, search, and the stepper through the changes.
  - Previous and next change buttons (`J`/`K`; `N`/`P` dropped 2026-12-17, the user's decision, as in pptdif). Past a sheet's
    last mark they open the next sheet with changes at its first mark
    (going back, the previous one at its last), skipping unchanged
    sheets and wrapping at the ends. With Shift (2026-12-14, from pptdif)
    they go straight to the first mark of the next or previous changed
    sheet, so a sheet with hundreds of marks need not be stepped through.
    Keys are read by physical key (`e.code`), as in pptdif, so a Korean
    input method does not swallow them.
  - Every change on the open sheet has a number, the same on both grids,
    in the stepper, and on the card; numbers restart on each sheet
    (2026-12-18, the user's decision: one count per open sheet keeps
    numbers small in a workbook of hundreds of changes). Grid changes are
    numbered in row and column order, then the changes listed under the
    grids. A change over several cells is one number and one stop, at its
    first cell (2026-12-22, the user's decision; every cell had been a
    stop); a cell of it where another change starts is that change's stop.
  - Search (`/`, Enter to step) covers the cells the report draws, both
    sides, every sheet, with each sheet's count in the list; a switch
    (Alt+C) limits it to changed cells (2026-12-18, the user's decision).
    Sheets with no change, rows a large sheet leaves out, and the middle
    of a folded run are not drawn and so not searched, which costs no file
    size; the field's tooltip says so.
  - A "changes only" switch; four filter switches, one per
    kind of cell change: Inputs (`V`, typed values), Calculated (`C`,
    values a formula recalculated), Formulas (`X`), and Formats (`F`).
    Inputs and Formulas start on, Calculated off, Formats off unless
    `--formats`, decided 2026-12-09: one edited input or formula
    recalculates many cells, and the reviewer reads the edits first. Each
    switch names one kind (a reader found "Formula results" beside
    "Formats" unclear), and typed values have their own switch so hiding
    recalculation never hides a hardcoded edit. Rows, columns, and objects
    always show. A computed value is `Change::computed`, so the report
    and the JSON agree on it. A switch that would have no effect is
    disabled (2026-12-18, the user's request): a filter for a kind the
    comparison lacks, and "changes only" on a sheet where it would hide
    no row or during a search of every cell. A comparison with no typed
    value or formula change (nor formatting under `--formats`) opens with
    the filters for what it has on, so it never opens looking
    unchanged.
  - The sheet list in the left panel, as pptdif's slide list: sheets
    only, in the later workbook's order and numbering, a removed sheet
    after the one it followed (`이전 3`), each with its change count or
    status word; the workbook's own changes are the last row, with their
    list.
  - One sheet at a time: two panes side by side, scrolling together, each
    labelled with its file and sheet. Unlike pptdif's stacked slides the
    page does not scroll, since a sheet's grid can be thousands of rows.
  - Colour means status, as in pptdif: cobalt changed, green added, red
    removed, violet moved. The kind of a cell change has a shape cue
    instead (semibold value, underlined formula, dotted format,
    corner-marked object). The one exception, also pptdif's: a cell, row,
    or column whose shown changes are all formatting takes slate, so a
    restyle does not read as an edit (2026-12-17, DESIGN.md's Formatting
    Tone Rule).
- **Grid:**
  - Each pane shows its own row numbers and column letters.
  - A column is as narrow as an amount of nine digits allows, so that as many
    as possible fit in a pane, and wider only for a longer number, since an
    amount without its end reads as another one (2026-12-24). A cell too narrow
    for its text shows all of it as a tooltip.
  - Inserted and deleted rows and columns appear as blank placeholder rows
    and columns opposite them, and moved rows are marked.
  - A changed row's number and a changed column's letter take the tone of
    what changed there.
  - Selecting a change (J/K or a click) pins pptdif's card by it, and
    hovering another shows that one until the pointer leaves; Esc closes
    it. For each change: kind, status, and location, then its old and new
    value or formula (with `expected`) and changed properties, then the
    cell's address and formula where the head and values do not already
    say them, and what the cell shows when no value says it (a changed
    formula's result). For a folded formula or format change all of this
    is the selected cell's, with the group after its address
    (`P11 (P9:P15, 같은 변경 7개)`): the change holds only its first cell's
    formulas, so the card reads the cell's own from the grids, and the
    report's data adds each cell's `expected` and the word marks where they
    differ from the cell above. A number shows as its cell shows it; when the two
    read alike the stored values follow, and when one is text, both types.
  - A value change between two plain numbers also shows its difference
    and rate (2026-12-17): 차이, the comparison's `delta`, signed, in the
    other cell's number format (a percentage format's in `%p`, and in
    General when the format would round it to 0), and 증감률, `delta` over
    the base value's magnitude, absent for a base of 0. A difference the
    format would show as 0 is written in General, in the cell's own units
    even under a scaling format such as `#,##0,`. Plain means both
    cells hold a number and neither shows it as a date, time, or duration;
    numbers stored as text keep only their JSON `delta`. Computed in Rust
    (`number_dif`), so the report cannot disagree with the comparison.
  - A changed text or formula whose two sides share at least half the
    words of the shorter one (by length) and at least three tokens,
    compared word by word, reads as one line: the removed parts struck
    through, the added parts after them. Otherwise the base's side sits
    under the base pane and the other's under the other pane, each
    coloured whole. The grid marks the cell, not parts of its text.
    Outside formulas a number with its separators is one word and counts
    as one unit, so `18,400원 → 17,250원` is marked whole and a label
    whose figure alone changed (`성장률 4.5% → 4.7%`) reads as one line;
    in a formula a comma is an argument separator, so `A1,100` stays
    split (2026-12-14, from pptdif).
  - Cell text uses the display string; fonts and fills are not drawn.
- **Size:** the report draws what changed, so that a workbook of large
  sheets still opens and responds in a browser. Drawing every sheet whole
  made a report too heavy to use (seen on a real pair, 2026-11-13).
  - A sheet with no changes has no grid, and neither has one whose changes
    touch none of its rows (a sheet property, an object, the format of an
    empty column); those are listed under the grids.
  - A changed sheet of up to 20,000 cells is drawn whole, and "changes
    only" hides its unchanged rows. A larger one has only its changed rows
    and two rows of context each way.
  - A run of more than 20 rows that are all added or all removed is folded
    to five rows at each end and one row that counts the rest. The folded
    rows' content is not in the report.
  - A sheet whose drawn rows still exceed 250,000 cells has no grid; its
    changes are listed. Neither has one that would bring the whole report
    over 1,000,000.
  - A report lists at most 20,000 changes, shared among sheets and kinds as
    `--limit` shares a listing, and writes long texts whole up to 16 MB in its
    grids and as much again in its changes (2026-12-24). It says for each
    sheet and kind what it leaves out. 300,000 scattered changes gave 67 MB
    before.
  - Each sheet waits in a `<template>` and is laid out when first opened.

## Agent skill

`skills/xldif/SKILL.md`, structured like dsdai's `dart-dsd`:
- `SKILL.md` covers when to use the tool, `compare --summary` first, then
  narrowing with `--sheet` and `--kind`, reading the envelope, and handing
  people the HTML.
- A reference file explains the change kinds and how alignment can mislead:
  position fallback, `adjusted` formulas, and stale cached
  values.
- Evals pose realistic questions such as "what changed in the BS sheet
  between v1 and vFinal?"

`.agents/skills/` and `.claude/skills/` stay generated by `sjskills`.

## Milestones

Each milestone ends with `python scripts/check.py` green: fmt, clippy
pedantic, tests, and the CLI smoke run. Alignment is the largest risk, so it
is proven on real files before the full reader is built.

- **M0 Scaffold.**
  - `git init` and the workspace with dsdai's lints and release profile.
  - `AGENTS.md`, `ARCHITECTURE.md`, `README.md`, and a `.gitignore` that
    covers `fixtures/private/`.
  - `scripts/check.py`, and the fixture helper on `rust_xlsxwriter`.
- **M1 Values reader and alignment spike.**
  - Build `package`, plus a `reader` limited to values and formula text,
    `inspect`, and `align`.
  - Run a values-only `compare --format json` with a temporary
    `--format text` dump.
  - Done when:
    - a parity script matches values and formulas against openpyxl on every
      fixture and the private corpus;
    - on version pairs in the private corpus, the alignment is reviewed by
      hand and the cost weights are recorded;
    - fixtures with inserted, deleted, and moved rows and columns, an
      inserted column combined with inserted rows, and spacer rows give
      exactly the expected alignment.
- **M2 Formulas.**
  - The `formula` module: tokenizer, shape, and rewriting through the
    alignment. Shared and array formulas, dynamic arrays, and `adjusted`
    detection.
  - Done when: fixtures with absolute references, relative references, and
    ranges spanning an insertion show no false formula changes, and real
    rewrites are reported with `expected`.
- **M3 Formatting and objects.**
  - `format` (style precedence, symbolic colours, `dxf`), `numfmt`, and the
    objects (names, comments with threaded handling, merges, validation,
    conditional formatting, hyperlinks, theme).
  - Change folding, limits, labels, and the full JSON.
  - Done when: an Excel COM oracle script checks display strings and
    effective formats per cell on the hand-made files; a variant fixture for
    each object kind gives exactly the expected changes; self-compare and
    the symmetry criterion pass; and a private-corpus smoke run passes
    without printing content.
- **M4 HTML report.**
  - The renderer and its script.
  - Done when: reports for the fixtures are checked in a browser
    (navigation, synced scrolling, details, collapse, mobile width), and a
    structure test asserts the report has no external URLs and stays within
    the size limits.
- **M5 Skill and release.**
  - The skill with its evals.
  - A Windows x64 release (`.github/workflows/release.yml`). Other targets
    were built at first and dropped: nobody uses them.
  - `version --check` and update advisories, and `upgrade` (done).

## Risks to watch

- **Alignment quality** on sheets without text labels: pure numeric grids
  and pivot-like layouts. Those fall back to value similarity alone, so
  tune and test them specifically in M1.
- **Values hidden under merges:** Excel keeps values in a merged range's
  non-anchor cells (the private corpus has them). The diff must decide
  whether to report changes there, and say they are hidden.
- **Unverified reader facts:** the root element of macro sheets, and
  whether a cell reference naming another row than its `<row>` really wins.
  Confirm each on an Excel-saved file. (Strict-save `t="d"` dates and
  `_xHHHH_` escapes in strings were observed in `fixtures/excel/`; the
  dates were read as text until then.)
- **Format facts:** row `customFormat`, `dxf` `bgColor`, the note Excel
  writes beside a threaded comment, and dynamic-array `cm` were observed in
  the Excel-saved fixtures and are asserted in
  `crates/xldif/tests/excel_saved.rs`, which is the record of what was seen.
- **Formula tokenizer:** edge cases include structured references, external
  workbooks, and names that look like cell references. Unknown tokens pass
  through, and one bad formula never fails a whole comparison.
- **Large workbooks:** the target is two 100k-cell workbooks compared in a
  few seconds. Measure in M1 before optimizing.
