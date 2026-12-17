---
name: xldif report
description: Side-by-side Excel comparison report in pptdif's Metro Sign design
colors:
  ground: "#eef0ec"
  surface: "#f8f9f6"
  paper: "#ffffff"
  ink: "#1b2430"
  ink-soft: "#4a5563"
  rule: "#cfd4cc"
  gridline: "#e1e5de"
  head: "#f1f3ef"
  void: "#e4e8e2"
  sign: "#1f2a37"
  sign-ink: "#f4f5f2"
  sign-soft: "#b9c3cf"
  sign-raised: "#2a3747"
  sign-edge: "#44536a"
  sign-warn: "#ffd2a8"
  track: "#8b949e"
  mark: "#ffd98a"
  line-changed: "#e26b0a"
  line-added: "#00a84d"
  line-removed: "#d12c2c"
  line-moved: "#2f6fd8"
  line-format: "#9b51e0"
  text-changed: "#a94c00"
  text-added: "#00753a"
  text-removed: "#b01f1f"
  text-moved: "#2257b0"
typography:
  display:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "22px"
    fontWeight: 700
    letterSpacing: "-0.01em"
  headline:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "20px"
    fontWeight: 700
  title:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "16px"
    fontWeight: 700
  body:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
    fontFeature: "tnum"
  grid:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "12px"
    lineHeight: "22px"
  mono:
    fontFamily: "ui-monospace, Consolas, monospace"
    fontSize: "13px"
rounded:
  chip: "3px"
  tag: "4px"
  control: "6px"
  tooltip: "8px"
  pill: "10px"
---

# Design System: xldif report

The system has one surface: the self-contained HTML report that
`compare --format html` writes, from
[`crates/xldif/src/html.rs`](crates/xldif/src/html.rs) and its stylesheet
and script in [`crates/xldif/src/html/`](crates/xldif/src/html/). Layout
behavior and size limits (lazy sheets, changed-rows-only drawing, folding)
are owned by [PLAN.md, "HTML report"](PLAN.md#html-report).

## Overview

**Creative North Star: "The Metro Sign", shared with pptdif**

Since 2026-12-17 the report follows pptdif's report in look and behaviour,
so that one reviewer reads both tools the same way. The tokens above are
pptdif's, unchanged; pptdif's DESIGN.md is the reference for anything this
file does not say. What is xldif's own is the grid, which keeps Excel's
frame, the four cell-change filters, and the number differences.

**Key Characteristics:**
- Dark sign band (header, tooltip head) on a pale grey-green ground.
- Four line colours as status: orange changed, green added, red removed,
  blue moved, each with a shape cue as well; violet for formatting only.
- The sheet list drawn as a metro line, one station per sheet.
- Two Excel grids side by side, column letters and row numbers kept.
- One file, system fonts, nothing fetched. Labels in Korean.

## Colors

As in pptdif. **The Four Lines Rule** holds: orange, green, red, and blue
mean changed, added, removed, and moved, everywhere and only that. The kind
of a cell change (value, formula, format, object) has a shape cue (below)
and is named in the tooltip head.

**The Formatting Line Rule**, as in pptdif: violet (`line-format`) marks a
change that is formatting only, so a restyle never reads as an edit of a
value. It tints a cell, and colours a row's or column's station, when every
change the filters show there is formatting; it also colours the 서식
count's station, the format cue in the key, and a format change's tooltip
chip. A cell whose shown changes include a value, formula, or object keeps
its status colour. No other kind gets a colour.

xldif adds four neutrals for the grid: **Paper** (cells), **Head** (column
and row headers), **Gridline** (cell borders), and **Void** (placeholder
cells where the other side has no row or column).

## Typography

As in pptdif, with one addition: the **Grid** level (12px, 22px rows) for
cells and headers. Numbers right-align in cells and use tabular figures
everywhere. Formulas are the only monospace text.

## Layout

The page itself never scrolls (unlike pptdif's, whose slides stack): a
workbook's grids can be thousands of rows. Top to bottom: the sign band,
then the 248px sheet column (metro line over the key list) beside one
sheet at a time. A sheet shows its heading (navy number tag, name, status
word), two columns each labelled with file and sheet name over a scrolling
grid pane, the two panes scrolling together, and, when it has any, the
list of changes with no place in a cell.

Below 900px the band stacks and the sheet list sits above the grids, capped
at a quarter of the height; below 600px the panes stack.

## Components

### Sign band
File names joined by an arrow; status counts with their station marks
(sheets changed, rows and columns added, removed, moved, then input values,
calculated values, formulas, objects, formats, each count hidden while its
filter is off); the ride (이전, "n / N" for the open sheet's marks, 다음);
the 변경된 행만 toggle; the filter group, one checkbox per kind of cell
change with its key: 입력값 `V`, 계산값 `C`, 수식 `X`, 서식 `F`. Warnings
run under it in Sign Warn, scrolling past six lines.

### Metro line
pptdif's slide list for sheets. A station is filled orange for a changed
sheet, green for an added one, a red ring for a removed one, a blue square
for a moved one, and hollow for a sheet with nothing to show in the current
view. Its pill counts the changes the view shows. Two or more unchanged
sheets in a row fold into one dashed segment. The workbook's own changes
(defined names, external links, theme) are a last station, 통합 문서.

### Grid
- Headers in Head grey; a changed row's number and a changed column's
  letter turn bold and carry an 8px station in their status's shape.
- Inserted rows and columns are tinted green; removed ones red with a 135°
  hatch; moved ones blue with a horizontal hatch.
- A changed cell is tinted in its status colour (orange, or green or red
  when its changes only add or only remove what it holds; violet when the
  changes shown are formatting only), with a cue per
  kind: a value in bold, a formula underlined, a format outlined in
  dashes, an object with a corner mark like Excel's comment marker.
- A change a filter hides leaves its cell plain and its station gone.
- The key list ends with a small key to these four cues.
- Hover tints the cell and its counterpart on the other side at 40%. The
  current change has a 3px navy outline that contracts into place.

### Tooltip
pptdif's sign. Its head names the kind (입력값, 계산값, 수식, 서식, 메모,
...), a status chip, and the place. Short values sit on one 22px line,
old struck through, new after an arrow; texts and formulas that share
enough read as one line with the changes marked; others as an 이전/이후
list. Properties follow as a small table. The tooltip of the current change
is pinned until Esc; hovering another change shows that one meanwhile.
A hover lists up to 4 changes, the pinned tooltip up to 50 and scrolls.
A pinned tooltip whose cell scrolls out of its pane hides until the cell
is back.

### Number difference
Under the two values of a change between plain numbers: 차이, signed, in
the other cell's number format (a percentage format's difference in
percentage points, `%p`), and 증감률, the difference over the base value's
magnitude. A base of 0 has no rate. When the two numbers read alike, the
stored values follow as 저장된 값.

### Off-grid list
pptdif's off-slide items: surface rows outlined in their status colour
(dashed for removed, double for moved), under a heading with their count.

### Motion
pptdif's single arrival motion, on the current cell's outline; none under
`prefers-reduced-motion`.

## Do's and Don'ts

### Do:
- **Do** take a change to pptdif's report first: a shared look is the
  reason this design exists.
- **Do** keep Excel's frame: column letters, row numbers, gridlines.
- **Do** give every status and every kind of cell change a cue beyond
  colour.

### Don't:
- **Don't** colour by change kind (formatting's line apart) or by side;
  colour is status.
- **Don't** add a panel beside the grids for details; the tooltip is the
  details.
- **Don't** fetch fonts, images, or scripts; everything is inline.
