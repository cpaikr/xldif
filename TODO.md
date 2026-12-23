# TODO

Open work after M1–M5. [PLAN.md](PLAN.md) holds the decisions and
milestones; this file holds what is left. Remove an item when it lands.

## Features

- **`x14` validation and conditional formatting.** Newer Excel writes some
  data validation and conditional formatting rules in the worksheet's
  extension list (`<extLst>`, `x14:` elements), which xldif does not read
  yet. A `not_compared` warning names the extension list when a workbook
  has one.
- **Tables.** Excel tables (`xl/tables/*.xml`) and their styles are not
  compared; the `not_compared` warning names them.
- **Row labels from date cells.** A row's label is its leftmost text. A row
  keyed by a date (a transaction list) has no label. Date-formatted column
  headers already read as ISO dates.

## Audit, 2026-12-24

"Reproduced" means seen with the release build of `05c8691` on invented
workbooks. Everything else was found by reading and needs reproducing before
it is fixed. Each fix gets a regression test, or a note here on why it waits.

### Reproduced: wrong or missing results

1. **Rules lose their letter case.** `diff_objects.rs::rule_text` upper-cases
   the whole formula of a validation or conditional format. The list
   `"Yes,No"` is shown as `"YES,NO"`, and changing it to `"yes,no"` reports
   nothing. Keep the case for display and inside string literals.
2. **Rules do not follow other sheets.** `rule_text` maps other sheets with
   `|_| None`. A validation list on `Lists!$A$2:$A$4` reports a change nobody
   made when a row is inserted on `Lists` or the sheet is renamed. Pass the
   sheet maps, as `diff_formulas` does. Tried with validation only;
   conditional formats share the code.
3. **Note numbers get a difference.** `grid.rs::numeric_text` drops every
   comma, so the text `"4,5"` changed to `"4,6"` has `delta: 1`. Accept
   commas only between groups of three digits.
4. **A renamed sheet leaves false formula changes** where a formula names it
   as `Sheet1!Rate` (a sheet-scoped name), `Sheet1!#REF!`, or an end of a 3-D
   range (`Sheet1:Calc!B9`). `Sheet1!B2` is handled.
5. **Data tables.** Changing the input cell (`r1`) reports nothing, and a
   formula replaced by a data table reads as a formula removed. `r1`, `r2`,
   `dt2D`, `dtr`, `del1`, and `del2` are not read.
6. **Written-out defaults differ from absent ones:** `horizontal="general"`,
   `vertical="bottom"`, and a row height of `15` against `15.0`.
7. **Conditional formats that swap only their priority** report nothing,
   though PLAN.md says priority is compared.
8. **Weekday codes `aaa` and `aaaa`** are shown as those letters
   (`2025-12-19(aaa)`). They are common in Korean workbooks. The text Excel
   shows for them needs a check on Windows.
9. **Resolving a comment thread** (`done="1"`) and **entering the same formula
   as an array** report nothing, and no document says so.

### Reproduced: damaged or hostile files

10. A worksheet part that is empty, blank, or has another root element reads
    as an empty sheet: every row is reported as deleted, with no warning. A
    styles part with another root is accepted too; shared strings were not
    tried.
11. A second root element is read as more of the sheet.
12. Two sheets with one name are accepted and paired wrongly, and two global
    names with one name give two changes the same id. (A renamed sheet beside
    a new one with its old name keeps ids unique.)
13. A shared-formula cell whose first cell is missing loses its formula
    without a warning.

### Reproduced: quadratic time or memory

14. Running totals (`SUM(B$2:Bn)`) after the top half of a ledger is deleted:
    0.16, 0.61, and 2.6 s for 5,000, 10,000, and 20,000 rows, against 0.26 s
    for the largest compared with itself. `AxisMap::map_forward` and
    `map_backward` step over deleted rows one at a time. An ordinary
    roll-forward does this, so it comes before the two below.
15. One `<conditionalFormatting>` with n rules on n ranges: 2,000 of each take
    2.7 s and 395 MB, four times as much per doubling. The record budget
    charges the sum, not the product.
16. A formula of n `#` characters: 0.17 s for 8,000, four times as much per
    doubling (`tokenize` calls `bracketed_len` for each).

Ordinary large files are fine: two ledgers of 100,000 cells take 0.41 s and
70 MB, two of 1,000,000 cells 4.2 s and 592 MB, and the time is linear.

### Found by reading only

- Formulas: `'[1]Price list'!Rate` is not relinked when external links are
  renumbered; escaped brackets in a structured reference
  (`Table1[Weight'[kg']]`) miscount in `bracketed_len`.
- The `x14:id` in a conditional format's description may differ between saves
  of the same rule.
- Comments, merges, and rules on inserted rows are reported and those on
  deleted rows are not. Decide, then document it.
- Sheets whose names differ only in case pair only by content, and names
  scoped to a removed sheet are listed one by one.
- `not_compared` does not name data connections, Power Query, the data model,
  slicers, or timelines. No document says that tab colours, frozen panes, and
  page setup are left out.
- Bounds: comments, persons, and relationships are outside the record budget;
  the zip's whole directory is read before `max_members` is checked; sheets
  have no cap while pairing is quadratic in them; `num_fmts` is scanned
  linearly, and `is_computed` scans every array range for each changed cell;
  very many attributes on one element may be quadratic in quick-xml.
- The report has no content security policy; docdif's has one.
- Clean-ups: `read_xf`'s `nested` is always true; `grid::fnv` repeats
  `align::fnv`; `usable` in `cells.rs` needs no `pub(super)`; doc comments sit
  on the wrong item in the tests of `formula.rs`, above `rule_text` in
  `diff_objects.rs`, and at the end of `cells.rs`; `toggles` in `html.rs` has
  two versions of its comment.
- Stale: README's status line and "once one is published"; "M5 is done except
  publishing" in PLAN.md.

### Carry over from docdif

Its `TODO.md`, "Shared modules", has the full list. xldif lacks these:

- `xml.rs`: refuse a second root element; quote values in `describe_rest`.
  `package.rs`: hold any reader to the file size, and charge a rejected read
  to the budget. `align.rs`: count label length in a gap's work.
  `textdiff.rs`: compare token ids, and compare the two texts in a fixed order
  so that swapping them mirrors the marks. xldif's `Marks` is one merged
  sequence, so fix the order for the kept flags and merge in the given order.
  Port docdif's tests with them.
- `release_check.rs`, `upgrade.rs`, `http.rs`, and the release workflow: check
  each point in that list, then port what is missing.
- Licence notices in the archive (`scripts/notices.py`). **Released versions
  of `xldif upgrade` accept only an archive of exactly `xldif.exe`,
  `README.md`, and `LICENSE.md`**, so a fourth file would stop them from
  upgrading. Appending the notices to the packaged `LICENSE.md` avoids that.
- One shared crate or three copies: undecided. `align`, `package`, `xml`, and
  `error` are nearly identical in the three tools; `textdiff` differs. All
  three repositories are public, so a git dependency pinned by revision would
  need no credentials in CI. Record the decision in all three plans.

### Not read yet

`numfmt.rs` from line 1284; `html/report.js`, `html/report.css`; every file of
`xldif-cli` and `xldif-fixtures`; all tests, read for whether they would still
pass with the feature broken; `scripts/` except `check.py`; `skills/xldif`;
`DESIGN.md` and `PRODUCT.md`.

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
