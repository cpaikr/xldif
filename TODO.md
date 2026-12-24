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
22. **Rules that read the row above** are listed with the same text on both
    sides when the first row they cover is deleted (`B3<>B2` on `B3:B10`),
    and when any row is, for a whole column (`B1<>B1048576`: Excel wraps
    round). Reading the rule at another of its cells would settle both.
29. **An object on a row that moved** follows it when all its rows moved as
    one block. When only some of them did, its ranges are judged as if they
    had been deleted. Goes with 32, which numbers the rows both workbooks have.
30. **A rule that lost a reference to a deletion says nothing.** A formula
    or a name that did is listed, with `expected` equal to what the other
    workbook has. The same for a rule. (For a deleted sheet it is listed
    already, without `expected`.)
32. **Rules are matched on their ranges as written**, so the same rule on the
    same cells is a change when Excel wrote it in pieces: `B2:B20` against
    `B2:B10 B11:B20`, one rule against two with the halves, an inserted row
    whose cell has its own piece or none. Copying and moving rows makes
    Excel write such pieces. Decided: compare what each rule covers of the
    rows and columns both workbooks have, joining a side's rules that say the
    same, except those whose result depends on the other cells of their range
    (colour scales, data bars, icon sets, top or bottom ranks, averages,
    duplicates).
33. **What a listed row or column covers.** Objects on inserted rows are
    listed and those on deleted rows are not. Decided: merges, rules, and
    links wholly on inserted or deleted rows or columns are covered by that
    change, and so is a merge that shrank to one cell. Comments are always
    listed, since nothing else shows them.
34. **Names scoped to a sheet only one workbook has** are listed one by one.
    Decided: the sheet's change covers them.
35. **False changes in a conditional format's text:** an `x14:id` that differs
    between saves (leave `extLst` out), a style whose `numFmtId` alone was
    renumbered, and `<b/>` against `<b val="1"/>`. Decided: describe the style
    in the words cell formats use, without ids.
36. **Formatting of part of a cell's text** changes without a word. Report it
    with `--formats`, or say in comparing.md that it is not compared.
37. **`not_compared` misses** data connections, query tables, the data model,
    slicer and timeline caches, and scenarios. No document says that tab
    colours, frozen panes, and page setup are left out.
38. **More codes of the kind of 8:** under `[$-412]`, `ddd`, `dddd`, `mmmm`,
    and `AM/PM` show English; `[$-F800]` shows an English long date; `e` for
    the year shows the letter.
43. **A drop-down whose items hold commas** compares by a flattened copy. Excel
    keeps the list as typed in `<mc:Choice><x12ac:list>` and a copy without
    its quotes in `<mc:Fallback><formula1>`, which is what xldif reads, so
    `"1,000",2` against `1,"000,2"` is no change. (The element is from
    [MS-XLSX] 2.4.66, not seen in a saved file.)
44. **Warnings for nothing.** `not_compared` names an empty
    `<workbookProtection/>`, which openpyxl writes into every workbook: in 29
    of 53 real workbooks it is the only thing named. It names
    `<sheetProtection sheet="0"/>` too. `full_calc_on_load` and
    `manual_calculation` warn about a workbook without a formula (8 of 53).
45. **Sheet protection** is named by `not_compared` and could be compared.
47. **Calculation settings that decide what a figure is** say nothing:
    iterative calculation (`calcPr iterate="1"`: circular references are
    calculated, and Excel no longer reports them) and precision as displayed
    (`fullPrecision="0"`: stored values are rounded to what the format shows).
48. **A picture placed in a cell, or a linked data type,** can be swapped
    without a word, and `not_compared` does not name it. (Such a cell is
    `<c t="e" vm="1"><v>#VALUE!</v>` with its content in `xl/richData`: from
    memory, not seen in a saved file.)
50. **A refreshed pivot table's figures count as typed** (`valueInput`, 입력값
    in the report), since its cells are plain values. Decided: a value change
    inside a pivot table's `location` is computed, as one inside an array
    formula's range is.
53. **A missing argument is not named.** `xldif compare a.xlsx` answers "the
    following required arguments were not provided:" and stops there, since
    `main.rs` keeps the first line of clap's text. pptdif and docdif do the
    same, so it goes with the shared CLI crate below.
54. **Columns under plain numbers.** Month headings that are the numbers 1 to
    12 name no column, so when a column is inserted and every figure in them
    changed, all twelve read as removed and added.
55. **An amount passes for a year.** A number from 1900 to 2100 among the top
    ten rows becomes part of its column's heading (`grid.rs::header_text`), so
    a column under `1월` whose first amount went from 1,950 to 1,963 no longer
    has the heading it had. With a column inserted and every figure changed,
    all twelve months read as removed and added; with amounts from 11,950 on
    they pair. Decided for 54 and 55: a number is a heading only in a row whose
    numbers are all whole and step by at most one from cell to cell (years, or
    1 to 12), or alone in its row with nothing above it in its column.
56. **A remark put on another line reads as a moved line** when more than half
    of either line changed too, or no figure on it occurs once among the lines
    that changed. The lines around it could tell.

### Reproduced: time and memory

39. **JSON is built as a tree before it is written.** `compare --limit 0
    --computed` with 200,000 changes peaks at 952 MB as JSON and 347 MB as
    text, `cells --limit 0` with 300,000 cells at 412 MB against 159 MB.
    Decided: serialize the result straight into the envelope, with the shared
    CLI crate below.

### Reproduced: the report

27. Once a report has spent its budget for marking changed words, which texts
    are still marked depends on which file is the base. docdif sorts the
    texts first (`mark` in its `diff.rs`).
41. The card's `예상 수식` row shows `(없음)` in the old column.
42. **Nothing bounds what a report writes.** It lists every change, about 1 KB
    each, and writes a text again for each cell that has it: one text of
    30,000 characters in 2,000 cells (a file of 23 KB) gives 561 MB of HTML
    and takes 1.4 GB. Decided: as with adjusted formulas, texts are whole
    while there is room and then their start, and past a number of changes
    the list says how many it leaves out. The counts stay whole.
46. **The card strikes out what did not change.** With a memo changed on an
    amount, `표시` shows the amount struck out and then the same amount in
    bold. And an amount of ten digits or more is cut in the grids, because
    every column has one width.
49. **Two texts that read alike.** One that differs only in a trailing space, a
    no-break space, the form of a line break, or composed against decomposed
    Hangul shows in the card as the same word twice, struck out and bold.
51. **Cells inserted within rows** ("shift cells down") read as a value change
    on every row below, and comparing.md does not say how to recognize that.

Ordinary large files are fine: two ledgers of 100,000 cells take 0.41 s and
70 MB, two of 1,000,000 cells 4.2 s and 592 MB, and the time is linear.
Checked and fine too: 2,000 renamed sheets, 16,000 attributes on one element,
16,000 number formats.

### Found by reading only

- Validations that refer to another sheet may be stored in
  `x14:dataValidations` by newer Excel (from memory), which would put common
  lists among the content that is not compared.
- `is_computed` scans every array range for each changed cell.
- `series.rs::group` compares each file with every series.
- If xldif is killed while Excel converts a workbook, the copy stays in
  `%TEMP%\xldif-<pid>-<n>`. A later run could remove folders whose process is
  gone; it needs Windows to test.
- A run of more than 20,000 inserted or deleted rows: `html.rs::lines` keeps
  the first 20,000, so the last rows the report draws cannot be selected.
- The report has no content security policy; docdif's has one.
- Clean-ups: `read_xf`'s `nested` is always true; a doc comment sits on the
  wrong item at the end of `cells.rs`; `toggles` in `html.rs` has two versions
  of its comment.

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

### Weak tests

Every test has been read for assertions that cannot fail. A sample of
mutations (`cargo-mutants`) is still to be run, since reading does not find
behaviour without a test. Known to have none: the failures
`upgrade_in_progress` and `upgrade_recovery_required`. docdif's copy has them,
and they come with the shared crate.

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
