---
name: xldif report
description: Side-by-side Excel comparison report in pptdif's Numbered Changes design; every change has one number, the same on both grids.
colors:
  page: "#ffffff"
  rail: "#f4f8ff"
  rail-hover: "#dfeaff"
  rule: "#d5deee"
  edge: "#b9c7e0"
  ink: "#0a1222"
  ink-soft: "#3f4b63"
  ink-faint: "#66728a"
  accent: "#1257eb"
  added: "#067a48"
  removed: "#d0211c"
  place: "#7433e0"
  format: "#55627a"
  find: "#ffe45c"
  find-now: "#ffc21a"
  switch-off: "#7d8aa3"
  absent: "#e6eaf0"
  head: "#f2f5fa"
  gridline: "#e3e8f1"
  cell-ink: "#222222"
typography:
  display:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "22px"
    fontWeight: 600
    lineHeight: 1.35
  value-old:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "17px"
    fontWeight: 400
  title:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "16px"
    fontWeight: 600
  body:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.5
  body-small:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "13px"
    fontWeight: 400
  grid:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "12px"
    lineHeight: "22px"
  tag:
    fontFamily: "system-ui, Segoe UI, Malgun Gothic, Apple SD Gothic Neo, Noto Sans KR, sans-serif"
    fontSize: "11px"
    fontWeight: 600
    lineHeight: "16px"
  mono:
    fontFamily: "ui-monospace, Consolas, monospace"
    fontSize: "13px"
rounded:
  tag: "3px"
  control: "6px"
  card: "8px"
---

# Design System: xldif report

The system has one surface: the self-contained HTML report that
`compare --format html` writes, from
[`crates/xldif/src/html.rs`](crates/xldif/src/html.rs) and its stylesheet
and script in [`crates/xldif/src/html/`](crates/xldif/src/html/). Layout
behavior and size limits (lazy sheets, changed-rows-only drawing, folding)
are owned by [PLAN.md, "HTML report"](PLAN.md#html-report).

## Overview

**Creative North Star: "Numbered Changes", shared with pptdif**

Since 2026-12-18 the report follows pptdif's "Numbered Changes" report
(its DESIGN.md, from its commit `8ca9191`), which replaced the Metro Sign
both reports wore before. The tokens above are pptdif's, plus the grid's
neutrals; pptdif's DESIGN.md is the reference for anything this file does
not say. What is xldif's own: the grid, which keeps Excel's frame; one sheet
at a time instead of a scroll of slides; the four cell-change filters; and
the number differences.

**Key Characteristics:**
- White page, a pale blue left panel, cobalt for "changed" and "you are
  here". No dark bands.
- Every change on the open sheet has a number, the same on both grids, in
  the stepper ("3 / 12"), and on the card. Numbers restart on each sheet.
- Two Excel grids side by side, column letters and row numbers kept.
- One file, system fonts, nothing fetched. Labels in Korean.

## Colors

As in pptdif. **The One Tone Rule**: a change has one tone, set once as
`--c`, and its tint, ring, number tag, card, and status word take it.
Cobalt is changed, green added, red removed, violet moved (Position
Violet), slate formatting only. Yellow is search and nothing else.

**The Formatting Tone Rule**: a cell whose changes, as the filters show
them, are all formatting takes the slate tone at a lighter tint, so a
restyle never reads as an edit of a value. A cell whose shown changes
include a value, formula, or object keeps its status tone.

**The Not By Colour Alone Rule**, with xldif's cues: an inserted row or
column has a solid edge once around the run, a removed one a 135° hatch, a
moved one a dashed edge. In a changed cell the kind has its cue: a value in
semibold, a formula underlined, formatting edged in dots, an object
(comment, validation, link) with a corner mark like Excel's comment
marker. A cell changed only by adding has a solid outline, one only by
removing a hatch.

**The Unchanged Recedes Rule**: unchanged sheets are faint in the list.

xldif adds three neutrals for the grid: **Head** (column and row headers),
**Gridline** (cell borders), and **Cell Ink**. Where one side has no such
row or column, the placeholder cells are **Absent** grey.

## Typography

As in pptdif (two weights, 400 and 600; **The Tabular Rule**; **The Plain
Range Rule**: ranges read `6 ~ 7`, an empty value reads `(없음)`, and the
report's own words have no en or em dashes), with one addition: the
**Grid** level (12px, 22px rows) for cells and headers. Numbers right-align
in cells. Formulas are the only monospace text.

## Layout

The page itself never scrolls (unlike pptdif's, whose slides stack): a
workbook's grids can be thousands of rows. A white header holds the panel
button, the two file names, the counts, search, and the stepper. Under it
the 264px panel holds the switches, the sheet list (the only part that
scrolls), and the key list; beside it one sheet at a time: warnings, its
heading (number, name, status word), two columns each labelled 이전 or 이후
with the sheet and file name over a scrolling grid pane, the two panes
scrolling together, and, when it has any, the list of changes with no
place in a cell.

From 1280px the header stays on one line; below 1600px the counts make room
while a search is on. At 900px and below the panel becomes a strip of
switches over a short sheet list; at 600px and below the panes stack.
Hiding the panel (B) gives its width to the grids.

A column is 92px wide, enough for an amount of nine digits, and wider only
where a longer number is drawn in it, on either side, up to 160px (fifteen
digits). Both grids have the same widths. A text is cut at the column's edge,
where its start still tells what it is; an amount without its end is another
amount.

## Components

### Header
File names joined by an arrow; the counts in groups (시트, 행, 열, then 입력값,
계산값, 수식, 서식, 개체), each in its tone and hidden while its filter is
off; search; the stepper (이전, "n / N" for the open sheet, 다음). A sheet
changed as a whole with nothing inside to step through says what happened
instead: 시트 추가, 시트 삭제, 이름 변경, or 시트 이동.

### Switches
pptdif's switches, each with its keycap: 변경된 행만 `O`, then the four
filters, 입력값 변경 `V`, 계산값 변경 `C`, 수식 변경 `X`, 서식 변경 `F`.
A switch that would have no effect is disabled, keeping its state, and its
tooltip says why: a filter for a kind the comparison does not have, for
the whole report (the filters reach every sheet's counts and stepping);
변경된 행만 on a sheet where it would hide no row, and while a search covers
every cell. A comparison with no change the starting filters show (only
recalculated values, or only formatting) opens with the filters it needs
on, rather than looking unchanged.

### Sheet list
Sheets only, never their changes: number, name, and a count or a status
word. The order and numbers are the later workbook's; a removed sheet sits
after the sheet it followed, as `이전 3`. Two or more unchanged sheets in a
row fold into one faint line (`4 ~ 6 같은 시트 3개`). The workbook's own
changes (defined names, external links, theme) are the last row, 전체 통합
문서. The open sheet is filled cobalt. During a search only sheets with
matches are listed, each with its count on yellow.

### Grid
- Headers in Head grey; a changed row's number and a changed column's
  letter take the tone of what changed there.
- Inserted, removed, and moved rows and columns as in the colour rules.
- A changed cell is tinted in its tone (20%; formatting only 12%) with its
  kind's cue. A change a filter hides leaves its cell plain.
- Hover deepens the tint of the cell and its counterpart on the other side
  and shows their number tag. The current change is ringed in its tone with
  white between and carries its tag on both sides.

### Number tags
White on the change's tone, at the cell's corner, only while hovered or
current (a grid never numbers every cell at rest). A number belongs to a
place: every change there, on either side (a value edited and a comment
removed), shares it and its card. Changes with no place in a cell carry
their tag in the list under the grids. A change over several cells has one
number, shown on whichever of them is hovered or current; a cell where
another change starts carries that one's, and its card tags both. Grid
changes come first in row and column order, then the list's.

### Card
pptdif's detail card, beside the change: number tag, kind (입력값, 계산값, 수식, 서식,
메모, ...), status word, and place (the selected cell in ink, then in soft
grey the group a repeated change covers), then the old value (17px, struck
through) and the new one (22px, 600), with no arrow. Texts and formulas that
share enough read as one line with the changes marked. Properties follow as
a small table. Where its two sides are the same, a row says that once and
plainly, over both columns: struck out and repeated in bold, it would read as
a change. The card of the current change is pinned until Esc; hovering another
change shows that one meanwhile.

`예상 수식`, or `예상` for a rule, a table, or a name, is what Excel's own
adjustment makes of the earlier side, so it stands over both columns too.
Where the later side says just that, it is left out, and if a `#REF!` came with
it, a sentence under that formula says that Excel changed it because what it
read was deleted. A line under two texts that look
the same says what tells them apart (a space at the end, the form of a line
break, 완성형 and 조합형).

What a rule, a format, or a table says is put as Excel's Korean dialogs put
it, a line each for the condition, the format, the messages, and the settings
(`셀 값 > 0.3`, `서식 굵게, 채우기 배경색 #FFC7CE`, `공백 무시`).

### Number difference
Under two plain numbers: 차이, signed, in the later cell's number format (a
percentage format's difference in percentage points, `%p`), and 증감률, the
difference over the earlier value's magnitude. An earlier 0 has no rate.
When the two numbers read alike, the stored values follow as 저장된 값, with
all their digits where 15 don't tell them apart. A value of another type
(5 and the text 5) has both types as 데이터 형식.

### Search
pptdif's search, over the cells the report draws, both sides and every
sheet: sheets with no change, rows a large sheet leaves out, and the
middle of a folded run are not drawn, so they are not searched; the
field's tooltip says so, and that a text cut for want of room is found only
by its start. Commas
between digits are ignored. Enter steps through matches, opening their
sheet, and goes on from the open sheet when the reader has moved; the 변경
내역만 switch (Alt+C) limits it to changed cells.

### Warnings
In Korean over the grids, each naming the workbook it is about; one both
workbooks give is said once (두 파일 모두). The original is the tooltip.
First, where there is any, what the report has no room for: how many changes it
holds of how many, and how to get the rest. Each sheet that lacks some says so
over its own grids, by kind, and the counts in the header and the sheet list
include them.

### Motion
pptdif's two: the current change's ring closes in from 12px over 260ms,
and switches slide in 150ms. Both stop under `prefers-reduced-motion`.

## Do's and Don'ts

### Do:
- **Do** take a change to pptdif's report first: a shared look is the
  reason this design exists.
- **Do** keep one number per change, the same wherever it appears.
- **Do** keep Excel's frame: column letters, row numbers, gridlines.
- **Do** give every status and every kind of cell change a cue beyond
  colour.
- **Do** name a control's key beside it, and read keys by physical key so
  a Korean input method does not swallow them.

### Don't:
- **Don't** list changes in the panel; the grids are the change list.
- **Don't** colour by change kind (formatting's tone apart) or by side.
- **Don't** use yellow for anything but search, or dark bands anywhere.
- **Don't** fetch fonts, images, or scripts; everything is inline.
