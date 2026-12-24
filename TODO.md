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
   `vertical="bottom"`, and a row height of `15` against `15.0`.
   (Excel itself writes `horizontal="general"`, `vertical="bottom"`,
   `justifyLastLine="0"`, and `readingOrder="0"`.)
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

57. **A rule split beside an earlier piece of it** reads as cut, with another
    one added. Where one rule is on `B2` and `C3:C9` and another one, on
    `C3:C5`, stands between the two, a split into `C3:C7` and `C8:C9` joins
    `C8:C9` to `B2` (`grouped` in `diff_rules.rs`). To tell would take the
    order of the rules cell by cell.
58. **Rows typed and rows inserted between the same two rows.** One reading is
    taken for the whole gap, so a rule that ends in it can be listed though
    nobody touched it: in 56 of 2,400 random pairs with up to three such
    edits. To tell would take a reading for each row.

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

### Weak tests

Every test has been read for assertions that cannot fail. A sample of
mutations (`cargo-mutants`) is still to be run, since reading does not find
behaviour without a test.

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
