# Comparing workbooks

## Run the comparison

In the summary, `value` counts every value change; `valueInput` is the
part between constants (what a person typed) and `valueComputed` the part on
cells a formula or a pivot table fills, mostly recalculation after an edit
elsewhere. Those
are counted but listed only with `--computed` (`computedListed` says which;
`omitted` counts them as `valueComputed`), so the listing shows the edits
themselves. Add `--computed` when the question is about a figure a formula
produces, such as a total or a valuation result; each such change carries
`computed: true`.

Start with the counts, then list only what matters:

1. `xldif compare BASE OTHER --summary --format text`: the header line
   counts every change by kind, then one line per changed sheet gives its
   status and counts by kind, and one line the workbook objects. Nothing is
   listed yet.
2. Pick the sheets and kinds the question needs (formulas and typed values
   first), then `xldif compare BASE OTHER --sheet NAME --kind formula,value`.
   A listing holds at most 100 changes (`--limit`), shared across sheets
   and kinds; `omitted` counts the rest. For more, write the full listing
   to a file (`--limit 0 -o changes.json`) and search it rather than read
   it whole.
3. `xldif cells OTHER --sheet NAME --range B10:F30 --format text` to read the
   surroundings of a change.
4. `xldif compare BASE OTHER --format html -o REPORT.html`: by default
   whenever a person asks to see or be told what changed (see the skill's
   routing). Write it beside the workbooks unless the user named a place,
   as `xldif_<base>_vs_<other>.html` from the two file names' distinguishing
   parts (their `_YYMMDD_HHMM` stamps when they have them). The report never
   replaces a compared workbook; `--force` replaces an existing file, so use
   it only for a report this task wrote. `--limit` does not apply to it. It
   lists up to 20,000 changes, shared as a listing's are. Where there are
   more, `listed` in the result is below the sum of the counts, and the report
   says which sheets and kinds have more: tell the user, and write another
   one with `--sheet` or `--kind` for the part they need. The report's labels
   are in Korean, and so is what it says of rules, formats, and tables
   (`목록 "정상,담보"` where the JSON says `type=list; formula="정상,담보"`), so
   quote that wording to someone who reads the report. It filters
   each kind of cell change: 입력값 (typed values) and 수식 (formulas)
   start on, 계산값 (values a formula or a pivot table fills) off, and 서식
   (formats) off unless `--formats` was given; a comparison with none of
   the kinds it starts on opens on the kinds it has. Selecting a change between
   two numbers shows its difference (차이) and percentage change (증감률).
   Each change on a sheet has a number, the same on both grids; search
   (`/`) covers only the cells the report draws, so a sheet with no change,
   the rows a large sheet leaves out, and folded rows are not searched.

Formatting is not compared unless asked: `formatsCompared` is false, and
cell formats and row and column size or style changes are left out of the
listing and the summary. Add `--formats` (or `--kind format`) when the user
asks about formatting. Hidden rows and columns are always reported. A
property that a format doesn't have reads `none`, which is also how `general`
and `bottom` alignment read. Sizes, widths, and tints are shown, and compared,
to four decimals.

`.xls`, `.xlsb`, and password-protected workbooks work where Excel is
installed (Windows): xldif reads a copy Excel saves as `.xlsx`, which takes
about fifteen seconds a file, and says so in a `converted_by_excel` warning.
Excel does not recalculate the copy, so values are as last saved; font and
colour differences against a file that was not converted may come from the
conversion. A password to open goes in the `XLDIF_PASSWORD` environment
variable; ask the user to set it rather than putting a password on a command
line. Excel gets at least three minutes a file, more for a large one; past
that the command fails with `excel_timeout`, and retrying often works. For a
very large workbook, set `XLDIF_EXCEL_TIMEOUT` to a number of seconds.

A workbook that is open in Excel is read as last saved, with an
`open_in_another_program` warning. When the user wants what is on their
screen, edits not yet saved included, add `--unsaved`: xldif reads a copy
the running Excel makes, and the open workbook is not saved or changed. It
fails with `excel_failed` when Excel is busy (a cell being edited, a dialog
open) or the workbook was opened from OneDrive or SharePoint; follow the
`hint`.

`--tolerance 0.005` ignores rounding noise between numbers.
`--align position` compares A1 with A1 when the user explicitly wants a
cell-by-cell comparison without row matching.

## Read a change

Each change has a stable `id` (`s0:value:D14:D15` = sheet 0, base D14, other
D15), a `kind`, a `status`, `base` and `other` locations, and often
`properties`. A value change's locations carry the stored `value` and,
when the number format changes how it reads, `display` (`1,234.50`, `(500)`);
date-formatted numbers also carry `date` (ISO 8601). Quote `display` or
`date` to a person and `value` for arithmetic. When the workbooks use
different date systems (a `date_system_mismatch` warning), the same date has
two serial numbers: date cells are then compared by `date`, and their
`delta` is in days.

| kind | meaning |
|---|---|
| `value` | a stored value changed on a cell present in both (`delta` for numbers, also numbers written as text) |
| `formula` | a formula was rewritten, added (`onlyOther`), or replaced by a typed value (`onlyBase`); `expected` is the base formula as Excel would have adjusted it; the same change filled down or across is one change with a range, whose formulas are its first cell's; `arrayRange` in `properties` says that it fills other cells as an array (`none` for one that is no array) |
| `format` | with `--formats`: number format, font, fill, borders, alignment, protection, named style, or the font of part of a text (`text.runs`); `properties` lists each one; neighbouring cells with the same change fold into a range |
| `row`, `column` | inserted (`onlyOther`), deleted (`onlyBase`), `moved`, or `changed` (hidden, or shown again, and then its height or width too; with `--formats` also height/width and row/column style alone) |
| `merge`, `comment`, `validation`, `conditionalFormat`, `hyperlink` | objects, compared on the cells both workbooks have; a changed `comment` has `text`, `author`, or `resolved` (its thread was marked as resolved, or opened again) in `properties`; a changed `validation` or `conditionalFormat` has `rule` (what it says), `ranges` (other cells), or `priority` (which of two rules on a cell comes first) in `properties`, and `expected` where Excel would have adjusted its formulas |
| `table` | an Excel table, with `name`, `range`, `headerRow`, `columns` (those whose name, column formula, or total function changed), `totalsRow`, or `style` (its name and what it marks; a table of which nothing else changed is listed with `--formats` only) in `properties` |
| `sheet` | `visibility`, or `protection`: `none`, `on`, or `on, allowing sort, autoFilter`, with what the protected sheet still allows; added, removed, renamed, and moved sheets are sheet statuses |
| `name`, `theme` | workbook-level, under `objects` |
| `externalLink` | workbook-level, under `objects`: a file another workbook is linked to on one side only (`onlyBase`, `onlyOther`), or a link that names another file on each side (`changed`, with both targets) |

`summary.formulasAdjusted` counts formulas whose text differs only because
Excel adjusted them for inserted, deleted, or moved rows; they are not
listed and are not changes. Two kinds are listed all the same: one whose
reference became `#REF!`, and a range that leaves out a line it covered
before, because the line was moved past the others or another one was typed
over it.

Objects are listed when they cover other cells or say something else, not
when Excel only wrote them another way:

- Rules that say the same are one rule on all their cells. Excel splits a rule
  into pieces when rows are copied or moved, and that is no change. Of a rule
  in pieces, the piece that changed is listed. A rule that compares its cells
  with each other (a color scale, data bars, icons, top or bottom ranks,
  averages, duplicates) stays one for each of its lists of ranges.
- A listed row or column covers the merges, rules, and links that are wholly
  on it. So a new row's rules aren't listed one by one, and neither is whether
  a rule or a merge was extended to it: `ranges` counts only cells both
  workbooks have. Look at the row itself if that matters.
- A blank row that was filled in is listed as `onlyOther`, and one typed over
  as `onlyBase` and `onlyOther`. The rules, merges, and links on it were there
  before, so a change of one of them is listed as well.
- A rule says the same whether Excel keeps it among the sheet's older rules or
  with its newer ones, where it puts a drop-down that takes its entries from
  another sheet. A data bar has two halves, and its text two `dataBar{…}`: the
  first has the colour, for every version of Excel; the second has the
  thresholds, lengths, border, and axis that versions after 2007 use.
- A threshold of a color scale, data bar, or icon set that reads a cell says
  `val=formula`, and the formulas stand after the rule in the order of the
  thresholds: `; formula=$C$5`. They follow the cells, like a rule's own.
- A drop-down whose items hold commas shows them quoted, and each quote twice:
  `"""1,000"",2"` offers `1,000` and `2`.
- A comment or a table is always listed, on inserted and deleted rows too.
- The `range` of a table counts only cells both workbooks have, like `ranges`:
  a table that grew by the rows typed below it has the same range. A row typed
  below a table that did not take it in is outside its totals and its column
  formulas; compare the row with the table's range in `inspect` if that matters.
  A table that leaves out its last row where that was typed over is listed, for
  its totals leave it out too. `A1:C5 (gone)` means that none of the cells it
  had are left, and it covers others now.
- The formulas that use a renamed table are not listed. Those that use a
  renamed column (`Sales[Amount]`) are, though Excel adjusted them.
- A rule or a table's column that lost a reference because its row, column, or
  sheet was deleted is listed with `rule` or `columns`, and `expected` is what
  the other workbook has: it no longer works, which the deletion doesn't say.
- `priority` has the numbers as written. It's listed only for a rule that
  passed another one on the same cells.
- The names that belong to a sheet only one workbook has are covered by that
  sheet's own change.

## Explain what matters

- Lead with the figures the user cares about: totals, the line items that
  explain them, then formulas that were rewritten or replaced by typed
  values (`formula` `onlyBase`): those break a model silently.
- A formula whose text did not change but now reads a different cell, or a
  total that does not cover a row inserted among its lines, is listed with
  `expected`; explain it as "Excel would have adjusted this to …, but it
  still reads …". The same goes for a validation, a conditional format, a
  table's column, or a defined name with the same text on both sides.
- A row inserted right below the last line of a total, or above its first, is
  not in the total: Excel does not extend the range for it. The total has not
  changed then and is not listed. When an inserted row lies beside a total,
  read the total's formula (`xldif cells OTHER --sheet NAME --range D14`), and
  say so if the new figure is not in it.
- A formula or defined name whose `expected` is what the other workbook has
  (`B2+B3` became `B2+#REF!`) was not edited: the row, column, or sheet it
  read was deleted, and Excel wrote `#REF!`. Report it as broken by that
  deletion, and name the deleted row, column, or sheet.
- `arrayRange` (`none` to `D2`) on a formula whose text is the same means it
  was entered as an array: it now reads whole ranges where it took one cell of
  each, so its result can differ. How many cells a result spills over is not
  listed: that changes with the data, and the values there say so.
- `text.runs` says which characters of a text look unlike the rest of the
  cell, and how: `6-8 font.color rgb:FFFF0000` is the sixth to the eighth in
  red, `none` a text that looks alike throughout. Words set in red or struck
  through often mark what a reviewer wants changed. Where the text itself
  changed too, a part that only moved with its words is not reported.
- A data table's formula reads `TABLE(row input, column input)`, as Excel
  shows it: the cells its values are tried in, one of them blank for a table
  with one input.
- A formula names another workbook by number (`[1]Prices!A1`), and the
  number is only a position in that workbook's list of links: xldif
  compares the files, so a renumbered link is not a change. A link
  pointed at another file is one `externalLink` change that names both
  files (`externalLink:1:1`); the formulas through it are not listed, and
  every one of them reads the new file. Say so when reporting it.
  `xldif inspect BOOK` lists each workbook's links in order. A file name
  in a formula's `expected` (`[FY2024.xlsx]Sheet1!A1`) means the other
  workbook no longer links to that file at all.
- A `moved` row or column is the same line in another place. What changed in
  it is listed as its own `value` and `formula` changes, whose base and other
  cells then lie on different rows. A line that moved from one section to
  another leaves the first total and enters the second, and neither formula
  is listed when Excel adjusted it: list the totals with `--computed` and say
  which figures the move changed. Otherwise mention a move only when order
  matters.
- Format-only changes are rarely material; when `--formats` was asked for,
  summarize them unless the user wants detail. Column widths that differ by
  a fraction of a character usually come from saving on another PC.

## When the result looks wrong

- Many value changes on one sheet together with `alignment.fellBack: true`
  or an `alignment_fallback` warning: part of the sheet was too large to
  align fully by content, and rows there may be paired with the wrong ones.
  The warning alone, without a run of implausible value changes, usually
  means the pairing is fine. Narrow the question or say so.
- A sheet reported as removed and another added with similar content:
  sheets pair by name, then by content; if the content changed too much,
  they are reported separately. Compare the two sheets' cells directly.
  An `alignment_fallback` warning about too many sheets means that sheets
  both renamed and edited were not looked for at all.
- Rows whose labels repeat (a currency or entity column) or tables without
  labels align by their values; heavily edited rows can then show as a
  deletion plus an insertion. Check with `cells` before concluding a row
  was deleted.
- Value changes in the same columns on every row down to the end of a table,
  each row holding what the row above or below it held: cells were inserted or
  deleted there without their rows (Excel's "shift cells down" or "up"). Report
  it as one edit, at the first of these rows, and check whether the figures
  still stand beside the labels they belong to.
- Swapping BASE and OTHER mirrors the rows, columns, and values reported.
  Formula changes do not mirror: a total extended to a line added below it
  is a change, and the same total without that line, deleted, is not.
- Warnings about stale values mean the stored results may not match the
  formulas; say that figures come from the last save.
- An `iterative_calculation` warning means that Excel calculates circular
  references in that workbook and does not report them, so a figure can feed
  on itself. `precision_as_displayed` means that Excel stores each value
  rounded to what its number format shows, so a changed format changes
  figures. A typed figure stays rounded when the setting is turned off again.
- A warning about a setting in only one of the two workbooks doesn't say that
  the setting changed: most are given only where there are formulas. Compare
  `calculation` in the `xldif inspect` output of both. Even then nobody need
  have changed manual or iterative calculation: Excel uses the settings of the
  first workbook it opened for every other one, and saves them with it.
- A `not_compared` warning names content xldif does not read in that
  workbook (charts, pivot tables, slicers, pictures in cells, data
  connections, workbook protection, links to something other than a
  workbook, macros, and more). "No changes" does not cover it; say what was
  left out. Tables are compared; one named there lacks its name or its range.
- Of a pivot table xldif compares the cells it fills, and nothing else: not its
  source, fields, or calculated items. Its figures and labels count as
  `valueComputed`, since a refresh writes them. The filter above it is a cell
  someone chose, and counts as typed. Where a refresh made it longer or
  shorter, the cells it filled before or fills now count as computed too.
  Where it was pasted as values, moved, or removed, the figures that differ
  count as typed. No other change says that it is gone, so say it.
- Some things are left out without a warning, since every workbook has them
  or they change nothing in its cells: tab colours, frozen panes, other view
  settings (hidden zeros, shown formulas, zoom), custom views, outline groups,
  page setup, print settings, ignored errors, cell watches, and the settings of
  a data consolidation (its results are cells). So are the criteria of a filter (the rows it hides are compared)
  and whether a sheet's protection has a password, or which. If the question
  is about one of these, say that xldif does not compare it. A print area, the
  rows and columns repeated on each page, and the range of a filter are
  compared all the same: Excel keeps them as defined names
  (`_xlnm.Print_Area`, `_xlnm.Print_Titles`, `_xlnm._FilterDatabase`), so a
  change of one is a `name` change.
- `(cut here, N bytes in all)` in a rule, link, address, or displayed text
  means that only its first 2,083 characters are shown (fewer of a file's name
  in a formula). The whole text was compared; `(the two differ further on)`
  says that the difference is in the part left out.
- A `duplicate_entry` warning means the file holds two defined names, two
  notes, or two tables of one name where Excel allows one, and only the first
  was compared. A program other than Excel wrote or damaged it.
- A `part_missing`, `formula_missing`, or `sheet_part_missing` warning means
  the file lacks something it refers to: comments, styles, link addresses, a
  shared formula's first cell, or a sheet. What is missing reads as absent, so
  the comparison can show it as deleted. Do not report it as an edit; say what
  the file lacks, and ask for another copy when that matters to the question.
