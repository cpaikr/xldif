# TODO

Open work after M1–M5. [PLAN.md](PLAN.md) holds the decisions and
milestones; this file holds what is left. Remove an item when it lands.

## Features

- **A renamed table column.** Excel rewrites every formula that names the
  column (`Sales[Amount]`), and each is listed as a formula change.
- **Row labels from date cells.** A row's label is its leftmost text, so a row
  that holds a date and figures has none. Where every figure of such a table
  changed (a schedule by month, a list of rates), all its rows read as deleted
  and inserted. Tried on 2026-12-24 and left out, because the real workbooks at
  hand don't show that it helps: almost none of their rows holds a date and no
  text. What the trial showed:
  - A date as the label wherever it stands left of the text pairs worse. Of 150
    pairs of real workbooks it changed 3, which together had 12 more rows on each
    side without a counterpart.
  - A date only for a row without text changed none of 179 pairs. In 880 invented
    ledgers it left 84 rows without their counterpart instead of 6,856, nearly all
    of them where every figure had changed, but paired 320 rows wrongly instead
    of 94: two rows of one day are alike by their label alone.
  - A date that also occurs once among those rows left 1,036 without their
    counterpart and paired 91 wrongly. This is the one to take up when a real
    workbook asks for it.

## Audit, 2026-12-24

"Reproduced" means seen with a release build on invented workbooks.
Everything else was found by reading and needs reproducing before it is
fixed. Each fix gets a regression test, or a note here on why it waits.
Numbers are never reused; a missing one has landed.

### Reproduced: wrong or missing results

56. **A remark put on another line reads as a moved line** when more than half
    of either line changed too, or no figure on it occurs once among the lines
    that changed, and a line beside it changed as well. Where the two beside it
    stayed as they were, they tell that it did.

57. **A rule split beside an earlier piece of it** reads as cut, with another
    one added. Where one rule is on `B2` and `C3:C9` and another one, on
    `C3:C5`, stands between the two, a split into `C3:C7` and `C8:C9` joins
    `C8:C9` to `B2` (`grouped` in `diff_rules.rs`). To tell would take the
    order of the rules cell by cell.
58. **Rows typed and rows inserted between the same two rows.** One reading is
    taken for the whole gap, so a rule that ends in it can be listed though
    nobody touched it: in 56 of 2,400 random pairs with up to three such
    edits. To tell would take a reading for each row.
59. **Columns without a heading of their own.** With a column put in and every
    figure new, none pairs in a table without headings, or under dates that
    show only their weekday. With one deleted, none does either for 당기 and
    전기 over two columns each, three months under one word, or four quarters
    under a year. A word over the closed months of a year (over 5, then 6 of 12)
    moves the months under it, and records that look like years mislead where
    their column's heading was put in or deleted.
60. **A line that the other workbook has twice** can pair with the farther one
    though the lines above it pair beside the nearer one. Which of the two is
    taken depends on the order the two sheets are aligned in (`align_grids` in
    `axis.rs`), and that is by a digest, so any edit can change it. Seen only
    between unrelated workbooks: turning the order round changes 18 of 276 real
    pairs, all of that kind.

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

- `series.rs::group` compares each file with every series.
- If xldif is killed while Excel converts a workbook, the copy stays in
  `%TEMP%\xldif-<pid>-<n>`. A later run could remove folders whose process is
  gone; it needs Windows to test.
- A run of more than 20,000 inserted or deleted rows: `html.rs::lines` keeps
  the first 20,000, so the last rows the report draws cannot be selected.
- The report has no content security policy; docdif's has one.
- A number format's `formatCode16`, which newer Excel reads instead of its
  `formatCode`, is not read. A literal `오전/오후` in a code shows as those
  letters. A note's number typed as `(1)` and changed to `(2)` has a `delta`,
  since `(1)` is also how a negative amount is typed.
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
- the Korean names of days, months, AM, and PM that `aaa`, `aaaa`, and a
  Korean locale tag show (`korean` in `numfmt.rs`), and `e` for the year:
  `scripts/display_parity.py --probe` asks Excel;
- the elements that `x12ac:list` stands in (a drop-down whose items hold
  commas), and that Excel 2007 writes a value for a lowest or highest
  threshold (`<cfvo type="min" val="0"/>`);
- a picture in a cell or a linked data type (`<c t="e" vm="1">` with the
  error `#VALUE!`), and the relationship kinds of the data model, query tables,
  data connections, slicer and timeline caches, and Python code;
- whether Excel joins the two halves of a data bar when their ids differ in
  letter case (xldif does), and how it writes a line break in the messages of
  a validation (xldif reads `&#10;` and `_x000a_` as one);
- a table's `totalsRowCount`, `headerRowCount="0"`, and `totalsRowFunction`;
- `calcPr`'s `iterate` and `fullPrecision`, and `sheetProtection`'s defaults;
- the `oleObject` and `control` relationship kinds named by the
  `not_compared` warning (`drawing`, `table`, `chartsheet`, `ctrlProp`, and
  `package` were observed in Excel-saved files);
- external links: the target Excel writes for a source outside the
  workbook's folder (only sources in the folder and a subfolder were
  observed, both relative), and DDE and OLE links, which are read as links
  that name no workbook file.
