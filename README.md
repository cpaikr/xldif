# xldif

`xldif` compares two Excel workbooks (`.xlsx`, `.xlsm`) and reports what
changed: values, formulas, formatting, and workbook objects. Rows and columns
are matched by content, so an inserted row is one change, not every cell
below it. Agents read its JSON; people read its side-by-side HTML report.
`.xlsx` and `.xlsm` need no Excel. On Windows with Excel installed, `.xls`,
`.xlsb`, and password-protected workbooks are read through a copy Excel
saves, and `--unsaved` reads a workbook as Excel has it open.

`compare` reports value, formula, and format changes; inserted, deleted, and
moved rows, columns, and sheets; row and column layout; and merges, comments,
data validation, conditional formatting, hyperlinks, tables, sheet visibility and
protection, defined names, the theme, and the files external links name.
`--format html -o report.html` writes a self-contained side-by-side report
for people, and the [`xldif` agent skill](skills/xldif/SKILL.md) teaches
agents to drive the CLI. [PLAN.md](PLAN.md) says what is done and what is
next.

## Commands

- `xldif inspect BOOK` shows sheets (kind, visibility, used range, cell and
  formula counts), defined names, tables with their ranges and columns,
  calculation settings, the date system, and the files external links name.
  It prints no cell contents.
- `xldif compare BASE OTHER [--summary] [--sheet NAME] [--kind value,formula,format,...]
  [--formats] [--computed] [--limit N] [--all] [--tolerance X] [--align content|position]` reports
  what changed. `--summary` counts the changes of each changed sheet by
  kind without listing them, so an agent sees where they are before
  narrowing with `--sheet` and `--kind`. A listing shows at most `--limit`
  changes (default 100, 0 for all), shared across sheets and kinds with
  formulas, links, names, and structure first, and counts the rest. Rows and columns pair by their labels and values, so an
  inserted row is one `row` change; each change has a stable id, base and
  other locations, and a numeric delta (also for numbers stored as text).
  Formulas are compared after Excel's own
  adjustment for inserted and deleted rows, so `=D30` becoming `=D31` under
  an inserted row is not a change, while a rewrite shows both formulas and
  the one Excel would have kept (`expected`). So does a formula that lost
  what it read with a deleted row, column, or sheet (`#REF!`). A reference to another
  workbook (`[1]Prices!A1`) is compared by the file its number names.
  Formatting (cell formats, row heights, column widths, and the styles of
  rows, columns, and tables) is compared only with `--formats` or
  `--kind format`; hidden rows and columns are always compared. Value changes
  on cells a formula or a pivot table fills are counted (`valueComputed`) but
  listed only with `--computed`, so the listing opens on the edits themselves. `--format html -o FILE`
  writes the side-by-side report instead (it never replaces a compared
  workbook, and replaces another file only with `--force`). The report
  looks and works like pptdif's, with Korean labels. It has one filter per
  kind of cell change: 입력값 (`V`) and 수식 (`X`) on at first, 계산값
  (`C`, value changes on cells a formula or a pivot table fills) off, so it opens on the
  edits themselves, and 서식 (`F`) on only with `--formats`. A comparison
  with none of the kinds it starts on opens on the kinds it has, and a
  filter for a kind it lacks is greyed out. A change between two plain
  numbers shows its difference and percentage change.
  Each change on the open sheet has a number, the same on both grids, and
  `/` searches the cells the report draws. `--limit` does not apply to a
  report. It lists up to 20,000 changes, which a browser still opens, and says
  of each sheet how many of which kind it leaves out; the counts stay whole.
- `xldif cells BOOK [--sheet NAME] [--range A1:F40] [--limit N]` lists cells
  with a value or formula: address, type, stored value, formula text, the
  text the cell shows when its number format changes it (`display`),
  date-formatted numbers as ISO dates (`date`), the number format code
  (`numberFormat`, absent for General), and `hiddenRow` / `hiddenColumn`
  when the cell's row or column is hidden. Value changes in `compare` carry
  `display` and `date` too. Without `--sheet` it lists every worksheet,
  hidden ones included, under `result.sheets`; `--range` applies to each
  sheet and `--limit` to the total.
- `xldif series FOLDER [--recursive] [--min-edits N]` sorts saved versions
  (`.xlsx`/`.xlsm` names that differ only by a `_YYMMDD_HHMM` stamp) into
  series and suggests which to keep: the first, the newest, unreadable ones,
  and each version with at least `N` edits (default 200) since the last one
  kept. Edits are what a person changed: typed values, formulas, and rows,
  columns, and sheets added, removed, moved, or renamed; values that formulas
  recalculated are counted apart (`valueComputed`) and do not count. It
  reports each version's counts and size and the space the rest take; it
  deletes nothing. `compare`'s summary carries the same split
  (`valueInput`, `valueComputed`).

All accept `--format text`. Run `xldif <command> --help` for details.

- `xldif version [--check]` reports this executable's version and how it
  was installed; with `--check`, how it compares with the latest release.
- `xldif upgrade [--check]` replaces a release archive's `xldif.exe` with
  the latest release, after checking its SHA-256 and version. A build from
  source fails with `unmanaged_installation`; update it with cargo. See
  [installation](skills/xldif/references/installation.md#updating).

Excel, where installed (Windows), is used for two things, each reported in a
warning:

- A `.xls`, `.xlsb`, or password-protected workbook is read through a copy
  that a hidden Excel saves as `.xlsx` without recalculating it (about
  fifteen seconds a file). Set `XLDIF_PASSWORD` for a password to open.
  Excel gets three minutes, or a minute plus ten seconds a MiB for a larger
  file; `XLDIF_EXCEL_TIMEOUT` sets another limit in seconds. Past the limit
  the command fails with `excel_timeout` and the hidden Excel is ended.
- A workbook that is open in Excel is read as last saved. `--unsaved` reads
  what Excel holds now instead, unsaved edits included; the open workbook is
  not saved, closed, or changed.

| Path | Purpose |
|---|---|
| [crates/xldif](crates/xldif/) | The library: workbook reader, diff, and reports |
| [crates/dif-core](crates/dif-core/) | What xldif shares with pptdif and docdif: Office packages, XML, alignment, and text differences |
| [crates/dif-cli](crates/dif-cli/) | What their command lines share: the JSON envelope, release checks, and upgrades |
| [crates/xldif-cli](crates/xldif-cli/) | The `xldif` executable |
| [crates/xldif-fixtures](crates/xldif-fixtures/) | Synthetic test workbooks |
| [skills/xldif](skills/xldif/SKILL.md) | The agent skill: routing, [comparing](skills/xldif/references/comparing.md), [installation](skills/xldif/references/installation.md) |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Boundaries, invariants, and the process contract |
| [PLAN.md](PLAN.md) | Design decisions and milestones |
| [TODO.md](TODO.md) | Open items and pending verification |
| `fixtures/private/` | Git-ignored real workbooks for local checks only |

## Installing

Download the archive for Windows x64 from the
[latest release](https://github.com/cpaikr/xldif/releases/latest), or build
from source on any platform; see
[installation](skills/xldif/references/installation.md).

## Building

```bash
cargo build --release
```

The executable is `target/release/xldif` (`xldif.exe` on Windows).

## Output

Every command prints one JSON object to stdout,
`{ok, command, result, warnings, error, metadata}`, and exits 0 on success,
1 on failure, and 2 on an invalid invocation. Help, `--version`, and
`--format text` views are plain text.

A successful JSON envelope from a release build may also carry
`advisories` with an `update_available` notice when a newer release is
published. To decide, xldif fetches the latest release's manifest from
github.com within 1.5 seconds, once a day (an hour after a failed fetch), and caches the answer in
`%LOCALAPPDATA%\xldif\cache` (`XLDIF_CACHE_DIR` overrides it); nothing
about workbooks is sent. `xldif version --check` asks directly and says why
when it cannot tell. Set `XLDIF_NO_UPDATE_CHECK=1` to turn checks off.

Values are the results Excel last saved; xldif never recalculates. Warnings
say when they may be stale.

## Demo report

```bash
cargo run -p xldif-fixtures --example write_demo -- target/demo
cargo run -p xldif-cli -- compare target/demo/demo-v1.xlsx target/demo/demo-v2.xlsx --format html -o target/demo/report.html
```

writes a report on an invented pair of workbooks. The `demo-report` entry
in `.claude/launch.json` serves `target/demo` on `127.0.0.1:8765`, so the
Claude desktop app's browser can open `report.html`.

## Checks

```bash
python scripts/check.py
```

The reader parity check needs `openpyxl` (`pip install openpyxl`).
