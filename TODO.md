# TODO

Open work after M1–M5. [PLAN.md](PLAN.md) holds the decisions and
milestones; this file holds what is left. Remove an item when it lands.

## Features

- **`x14` validation and conditional formatting.** Newer Excel writes some
  data validation and conditional formatting rules in the worksheet's
  extension list (`<extLst>`, `x14:` elements), which xldif does not read
  yet. A `not_compared` warning names the extension list when a workbook
  has one. (Seen in Excel-saved files: `x14:dataValidation` in the extension
  whose `uri` starts `{CCE6A557-`, `x14:cfRule` in the one that starts
  `{78C0D931-`, and a `cfRule` pointing to its `x14` half by an `x14:id` in
  its own extension, `{B025F937-`.)
- **Tables.** Excel tables (`xl/tables/*.xml`) and their styles are not
  compared; the `not_compared` warning names them. (Seen in 15 tables Excel
  saved: `table`, `tableColumn`, and `tableStyleInfo` with the style's name
  and whether it marks the first and last column, rows, and columns.)
- **Row labels from date cells.** A row's label is its leftmost text. A row
  keyed by a date (a transaction list) has no label. Date-formatted column
  headers already read as ISO dates.

## Audit, 2026-12-24

"Reproduced" means seen with a release build on invented workbooks.
Everything else was found by reading and needs reproducing before it is
fixed. Each fix gets a regression test, or a note here on why it waits.
Numbers are never reused; a missing one has landed.

### Reproduced: wrong or missing results

3. **Note numbers get a difference.** `grid.rs::numeric_text` drops every
   comma, so the text `"4,5"` changed to `"4,6"` has `delta: 1`. Accept
   commas only between groups of three digits.
5. **Data tables.** Changing the input cell (`r1`) reports nothing, and a
   formula replaced by a data table reads as a formula removed. `r1`, `r2`,
   `dt2D`, `dtr`, `del1`, and `del2` are not read. Decided: read the text as
   Excel shows it, `TABLE(row input, column input)`: `TABLE(r1,r2)` with
   `dt2D`, `TABLE(r1,)` with `dtr`, `TABLE(,r1)` otherwise, and `#REF!` for a
   deleted input. (Excel saves `<f t="dataTable" ref r1 [r2] dt2D dtr [ca]/>`;
   which input is the row's is from ECMA-376, not seen.)
6. **Written-out defaults differ from absent ones:** `horizontal="general"`,
   `vertical="bottom"`, and a row height of `15` against `15.0`. In rules:
   `allowBlank`, `showInputMessage`, `showErrorMessage`, and `showDropDown`
   of `"0"`, `errorStyle="stop"`, `operator="between"`,
   `imeMode="noControl"`, `stopIfTrue`, `percent`, and `bottom` of `"0"`, and
   `true` against `1`.
   (Excel itself writes `horizontal="general"`, `vertical="bottom"`,
   `justifyLastLine="0"`, and `readingOrder="0"`.)
7. **Conditional formats that swap only their priority** report nothing,
   though PLAN.md says priority is compared. Decided: compare the order of
   the matched rules (`align::longest_increasing`), not the numbers, which
   any added rule renumbers; property `priority`.
8. **Weekday codes `aaa` and `aaaa`** are shown as those letters
   (`2025-12-19(aaa)`). They are common in Korean workbooks. Decided: `금`
   and `금요일`; the text Excel shows needs a check on Windows.
9. **Resolving a comment thread** (`done="1"`, from the format's
   documentation; not seen in a saved file) and **entering the same formula
   as an array** report nothing, and no document says so. Decided: properties
   `resolved` and `arrayRange`, the range carried through the alignment.
17. **With `--formats`**, a change to a gradient fill's colours, the reading
    order, or last-line justification (`justifyLastLine`) reports nothing,
    and no document says so.
18. **`-o DIR`** on a folder says it exists and to pass `--force`; with
    `--force` it says it is a folder. Check for a folder first.
21. **A total that ends on a row typed over, below an inserted row**, is
    listed: `SUM(B6:B10)` became `SUM(B7:B11)` and `SUM(B7:B10)` was
    expected. `carry.rs` accepts such a reference only as written. It could
    also accept the place the replaced row had between its neighbours. Count
    how often it happens on real workbooks first.
22. **Rules that read the row above** are listed with the same text on both
    sides when the first row they cover is deleted (`B3<>B2` on `B3:B10`),
    and when any row is, for a whole column (`B1<>B1048576`: Excel wraps
    round). Reading the rule at another of its cells would settle both.

### Reproduced: damaged or hostile files

12. Two sheets with one name, or with names equal but for their case, are
    accepted and paired wrongly. Two names in one scope, and two notes on one
    cell, make a workbook differ from itself: one of each is kept as the
    other's change. (A renamed sheet beside a new one with its old name keeps
    ids unique.) Decided: refuse the sheets (`invalid_xml`); keep the first
    name or note and warn (`duplicate_entry`, with Korean text in `html.rs`).
13. A shared-formula cell whose first cell is missing loses its formula
    without a warning. Decided: one warning with a count.
23. A part that a relationship names but the archive lacks reads as absent
    without a warning, unless it is a sheet: with `comments1.xml` missing a
    comment is "deleted", with `styles.xml` missing formats change, and the
    same goes for a sheet's own relationships. Decided: warn, as
    `sheet_part_missing` does; good files may have dangling relationships.
24. A workbook part that lists no sheets is accepted. Decided: refuse
    (`invalid_xml`).

### Reproduced: quadratic time or memory

15. One `<conditionalFormatting>` with n rules on n ranges: 2,000 of each take
    2.7 s and 395 MB, four times as much per doubling. The record budget
    charges the sum, not the product. Decided: place each shared list of
    ranges once and match rules by its number.
25. A link's address and a comment's author are copied into every link and
    comment: 400 links to one address of 1 MB, a 3 KB file, take 397 MB.
    Decided: share them (`Arc<str>`), and count comments, persons, and
    threads in the record budget (1,000,000 comments in 46 KB take 140 MB).
26. Threads are put in a set again for each comments relationship: 20,000 of
    each take 15 s. Build the set once.

### Reproduced: the report

27. Once a report has spent its budget for marking changed words, which texts
    are still marked depends on which file is the base. docdif sorts the
    texts first (`mark` in its `diff.rs`).

Ordinary large files are fine: two ledgers of 100,000 cells take 0.41 s and
70 MB, two of 1,000,000 cells 4.2 s and 592 MB, and the time is linear.
Checked and fine too: 2,000 renamed sheets, 16,000 attributes on one element,
16,000 number formats.

### Found by reading only

- The `x14:id` in a conditional format's description may differ between saves
  of the same rule. Decided: leave a `cfRule`'s `extLst` out of it.
- Comments, merges, and rules on inserted rows are reported and those on
  deleted rows are not; a moved row's merge or rule shows as added. Decide,
  then document it.
- `Calc!B2` becoming `#REF!B2` because the sheet was deleted is listed as a
  formula change, and `SUM(B3:C3)` on a row moved to row 8 is expected to be
  `SUM(#REF!)` there.
- Sheets whose names differ only in case pair only by content, and names
  scoped to a removed sheet are listed one by one.
- `not_compared` does not name data connections, query tables, Power Query,
  the data model, slicer and timeline caches, or scenarios. No document says
  that tab colours, frozen panes, and page setup are left out.
- Validations that refer to another sheet may be stored in
  `x14:dataValidations` by newer Excel (from memory), which would put common
  lists among the content that is not compared.
- `is_computed` scans every array range for each changed cell.
- A run of more than 20,000 inserted or deleted rows: `html.rs::lines` keeps
  the first 20,000, so the last rows the report draws cannot be selected.
- The report has no content security policy; docdif's has one.
- Clean-ups: `read_xf`'s `nested` is always true; a doc comment sits on the
  wrong item at the end of `cells.rs`; `toggles` in `html.rs` has two versions
  of its comment.
- Stale: README's status line and "once one is published"; "M5 is done except
  publishing" in PLAN.md; the skill's description excludes `.xls` and `.xlsb`,
  which `references/comparing.md` says work where Excel is installed.

### Carry over from docdif: the shared CLI crate, `crates/dif-cli`

`dif-core` took the first four files of the list in docdif's `TODO.md`,
"Shared modules". The rest is in the CLIs: the envelope, HTTP, the release
check, and `upgrade`, which are copies too. Settled after reading all three;
nothing is written yet:

- Modules `envelope`, `process` (writing the one document, the exit code,
  the command's name, catching a panic), `http`, `release_check`, and
  `upgrade`, around one constant for each tool: `App { name, version,
  repository, env: "XLDIF", noun: "workbook", archive_target }`. Messages in
  xldif's style: lower case, without a final period.
- `Envelope::success` takes warnings of any type that serializes, so each
  tool keeps its own. `Failure` gets `internal` and `From<dif_core::Error>`.
  `Failure::excel` stays in xldif, and the 16 MB stack for commands in
  docdif.
- `GetError` has `TimedOut`, as in pptdif. The proxy comes from
  `ureq::Proxy::try_from_env()`, for HTTPS only; with ureq's
  `win-system-proxy` feature (on in xldif, off in docdif) that also reads
  Windows' own setting.
- One rule for what is said unasked: `update_available` and nothing else.
  Trouble with the check shows only in `version --check`, and never a local
  path. The other two skills already tell agents to ignore
  `update_check_*`.
- Start from docdif's `release_check.rs` and `upgrade.rs`: at most 64 KB of
  the cache read, a new temporary name for each save (`tempfile`), a cache
  that is not a regular file left alone, the time of the last request in a
  problem, 5 s for another process's attempt, files in use waited for, 60 s
  for a new executable to report its version, links followed, the system's
  own error in a failure, documents allowed beside the executable.
- `version --check` returns every field any of the three has: `archiveUrl`
  stays, and `distribution`, `observedAt`, and `lastRefreshFailedAt` are
  new. Times are RFC 3339 (`humantime`), in a cache file under a new name,
  `release-check-v2.json`, since xldif's holds seconds.
- The new executable is staged as `.xnew.exe`, no longer than `xldif.exe`;
  leftovers of released versions (`.xldif-new-…`) are cleared too, and the
  running executable never is.
- The release workflow follows docdif's: tags `v<x>.<y>.<z>` on main only,
  tests, a static C runtime and a check that none is imported, a smoke test
  of the packaged executable, licence notices, one `gh release create
  --verify-tag`.
- Licence notices (docdif's `scripts/notices.py`, and Rust's own). **Released
  versions of `xldif upgrade` accept only an archive of exactly `xldif.exe`,
  `README.md`, and `LICENSE.md`**, so a fourth file would stop them from
  upgrading. Append the notices to the packaged `LICENSE.md`.
- Dev builds compile `crc32fast`, `flate2`, `sha2`, `zlib-rs`, and `zip`
  optimized, which the tests of `upgrade` need to be quick.

### Not read yet

For whether they would still pass with the feature broken: `compare.rs` from
line 331, `series.rs`, and `excel_saved.rs` in `crates/xldif/tests`, and all of
`crates/xldif-cli/tests`. A sample of mutations finds such tests faster than
reading.

## Verification

- `xldif upgrade` replacing one published release by the next on Windows
  (passed for pptdif's copy). `crates/xldif-cli/tests/upgrade.rs` passes
  in CI on Windows, where the running executable is renamed aside.

Facts from memory that need an Excel-saved file before they count as
verified. See [PLAN.md](PLAN.md#risks-to-watch) for details:

- reader facts: `_xHHHH_` escapes in `<f>` and `<definedName>` (seen in
  strings only), macro-sheet roots, and a cell reference naming another row
  than its `<row>`;
- built-in number formats 27–36 and 50–58 other than 31 (only 31 has been
  observed in Excel), and the currency, negative-number, and accounting
  formats 5–8 and 37–44 under regional settings other than Korean;
- the `oleObject` and `control` relationship kinds named by the
  `not_compared` warning (`drawing`, `table`, `chartsheet`, `ctrlProp`, and
  `package` were observed in Excel-saved files);
- external links: the target Excel writes for a source outside the
  workbook's folder (only sources in the folder and a subfolder were
  observed, both relative), and DDE and OLE links, which are read as links
  that name no workbook file.
