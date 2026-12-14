---
name: xldif report
description: Side-by-side Excel comparison report that reads like a reviewed workpaper
colors:
  ground: "#f3f2ee"
  paper: "#ffffff"
  ink: "#22252b"
  muted: "#5f636b"
  line: "#d9d7d0"
  rule: "#e6e4de"
  line-strong: "#a9a69d"
  header: "#eeede8"
  void: "#ebe9e3"
  del: "#fbe4e1"
  del-ink: "#a8261d"
  ins: "#dcefe2"
  ins-ink: "#1c6a3d"
  mov: "#f8ecc9"
  mov-ink: "#80560a"
  fx: "#8b2fa8"
  fmt: "#3b6584"
  obj: "#1d6c73"
  warn: "#fbf3dc"
  warn-line: "#ecdcae"
  warn-ink: "#5c4206"
typography:
  title:
    fontFamily: "Malgun Gothic, 맑은 고딕, Apple SD Gothic Neo, system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 700
    lineHeight: 1.3
  body:
    fontFamily: "Malgun Gothic, 맑은 고딕, Apple SD Gothic Neo, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.5
  grid:
    fontFamily: "Malgun Gothic, 맑은 고딕, Apple SD Gothic Neo, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "22px"
    fontFeature: "tnum"
  label:
    fontFamily: "Malgun Gothic, 맑은 고딕, Apple SD Gothic Neo, system-ui, sans-serif"
    fontSize: "11px"
    fontWeight: 400
  mono:
    fontFamily: "ui-monospace, Consolas, monospace"
    fontSize: "12px"
    fontWeight: 400
rounded:
  swatch: "2px"
  key: "3px"
  chip: "4px"
  control: "5px"
spacing:
  hairline: "2px"
  tight: "6px"
  cell: "6px"
  gap: "14px"
  gutter: "16px"
components:
  button:
    backgroundColor: "{colors.paper}"
    textColor: "{colors.ink}"
    typography: "{typography.body}"
    rounded: "{rounded.control}"
    padding: "0 10px"
    height: "28px"
  button-pressed:
    backgroundColor: "{colors.header}"
    textColor: "{colors.ink}"
    rounded: "{rounded.control}"
  grid-header:
    backgroundColor: "{colors.header}"
    textColor: "{colors.muted}"
    typography: "{typography.grid}"
    padding: "0 6px"
    height: "22px"
  grid-cell:
    backgroundColor: "{colors.paper}"
    textColor: "{colors.ink}"
    typography: "{typography.grid}"
    padding: "0 6px"
    height: "22px"
  grid-cell-base-value:
    backgroundColor: "{colors.del}"
    textColor: "{colors.del-ink}"
  grid-cell-other-value:
    backgroundColor: "{colors.ins}"
    textColor: "{colors.ins-ink}"
  sheet-tab:
    backgroundColor: "{colors.header}"
    textColor: "{colors.ink}"
    typography: "{typography.grid}"
    padding: "5px 14px 6px"
  sheet-tab-active:
    backgroundColor: "{colors.paper}"
    textColor: "{colors.ink}"
  kind-chip:
    backgroundColor: "{colors.paper}"
    textColor: "{colors.muted}"
    typography: "{typography.label}"
    rounded: "{rounded.chip}"
    padding: "0 6px"
---

# Design System: xldif report

The system has one surface: the self-contained HTML report that
`compare --format html` writes, built from the `STYLE` constant in
[`crates/xldif/src/html.rs`](crates/xldif/src/html.rs). Layout behavior and size
limits (lazy sheets, changed-rows-only drawing, folding) are owned by
[PLAN.md, "HTML report"](PLAN.md#html-report).

## Overview

**Creative North Star: "The Reviewed Workpaper"**

The report looks like an auditor's working paper after review: Excel's own
grid on white paper, set on a warm light ground, written in graphite, with a
pencil tickmark in the row and column margins wherever something changed.
Colour belongs to the reviewer's pencils and to nothing else. Chrome is thin
and flat so the grids get the height of the window.

Density is the point. Rows are 22px, cells 12px, and the controls, tally, and
legend share a two-line bar. The reader knows Excel, so the report keeps
Excel's vocabulary (column letters, row numbers, sheet tabs along the bottom)
and adds only marks.

**Key Characteristics:**
- Two paper grids side by side, base left and other right, aligned row for row.
- Drawn tickmarks in the gutter and column header, coloured by change kind.
- Pencil colours carry meaning only: side, change kind.
- Flat surfaces separated by 1px lines, no cards.
- Excel-style sheet tabs at the bottom edge, each carrying its change count.

## Colors

Warm neutral paper and graphite, plus six pencil colours, each a pale wash
and a deep ink.

### Primary
- **Graphite** (ink): all text, focus rings, the selected-cell outline, and
  the border of the primary Next button. The accent of the system is the
  absence of colour.

### Pencils (change kinds)
- **Correction Red** (del / del-ink): the base side and anything removed.
  Wash fills removed rows and base-side changed cells; ink colours their text,
  ticks, and the "Base" label.
- **Tick Green** (ins / ins-ink): the other side and anything added.
- **Ochre** (mov / mov-ink): moved rows and columns.
- **Formula Violet** (fx): formula changes, as a 2px inset ring on the cell.
- **Blue Slate** (fmt): formatting changes, as a 1px dashed outline inset
  3px; visible only while the Formats filter is on.
- **Object Teal** (obj): comments, validation, conditional formatting, links
  and other workbook objects, as a 1px inset ring.

### Neutral
- **Warm Ground** (ground): page behind the panes, file-name strip, keycaps.
- **Paper** (paper): grids, top bar, details note, active sheet tab.
- **Header Grey** (header): column and row headers, sheet tab strip, pressed
  buttons. Excel's header grey, warmed.
- **Void** (void): filler cells where the other side has no row.
- **Muted** (muted): headers, tally, legend, secondary labels.
- **Line / Rule / Line Strong**: structural borders, cell gridlines, and
  hover or pressed control borders and the details-note top edge.
- **Warning Ochre** (warn, warn-line, warn-ink): the warning strip only.

### Named Rules
**The Pencil Rule.** Outside the warning strip, every hue on the page names
a side or a change kind, and the legend lists each one. A colour without a
legend entry does not ship.

**The Two-Sides Rule.** Red always means base and removal, green always
means other and addition; neither is used for status, success, or error.

## Typography

**Body Font:** Malgun Gothic (with Apple SD Gothic Neo, system-ui)
**Mono Font:** ui-monospace (with Consolas), for formulas and keycaps

**Character:** The workbook's own system face, chosen because the file is
offline and must render Korean and English text the way Excel shows it. No
webfonts are embedded.

### Hierarchy
- **Title** (700, 16px, 1.3): the file pair, "base vs other".
- **Body** (400, 13px, 1.5): bar controls and the details note.
- **Grid** (400, 12px, 22px rows, tabular figures): cells, headers, tally,
  sheet tabs. Numbers right-align.
- **Label** (400, 11px): legend, side labels, change-kind chips.
- **Keycap** (600, 10px mono): the shortcut hint inside each control.

### Named Rules
**The Tabular Figures Rule.** Every number a reader compares (cells, row
numbers, counts, position) uses tabular figures so columns of amounts align.

**The Bold Means Changed Rule.** Inside the grid, bold marks a changed value
or a changed column header; unchanged content is never bold.

## Layout

A full-height column: top bar, optional warning strip, file-name strip, the
two panes, the docked details note, and the sheet-tab strip. Only the panes
scroll; headers and row numbers stay sticky inside each pane. Two-sided rows
of the details note split into halves that line up with the two panes.
Gutters are 16px,
control gaps 6px, tally and legend gaps 14px.

Below 900px the bar stacks (title, tally, legend, controls) and keycaps hide.
Below 600px the panes stack vertically, each captioned Base or Other, as do
the two halves of a details-note row, and the tally stays on one scrolling
line. Grid behavior beyond this belongs to
[PLAN.md, "HTML report"](PLAN.md#html-report).

## Elevation & Depth

Flat. Depth comes from tone (ground, header grey, paper) and 1px lines, not
shadows. The only shadows are state cues: an inset 1px shade on a pressed
toggle and a 1px graphite ledge under the primary button that echoes the
keycaps' thick bottom border.

### Named Rules
**The Paper Stack Rule.** Surfaces sit on the same plane; a new region gets a
1px line, never a shadow or a card.

## Shapes

Square by default: grids, panes, bars, and tabs have no radius. Small radii
appear only on things a hand touches or reads as a token: controls (5px),
kind chips (4px), keycaps (3px), legend swatches (2px). The tickmark is the
one drawn shape, a single authored SVG check used as a mask and tinted per
kind.

## Components

### Buttons
Plain bordered buttons, like Excel's ribbon in its quietest form.
- **Shape:** 5px corners, 28px tall, 1px line border, paper fill.
- **Hover:** border darkens to line strong, fill warms slightly.
- **Pressed toggle:** header-grey fill, inset shade, `aria-pressed`
  (Details).
- **Primary (Next):** bold label, graphite border and 1px graphite ledge.
- **Checkbox control:** the same box as a button, native checkbox tinted
  graphite (Changes only).
- **Filter group:** one such box led by a muted "Show", holding one
  checkbox per kind of cell change, split by rule lines: Inputs (typed
  values), Calculated (values a formula recalculated), Formulas, Formats.
  Inputs and Formulas start on, Calculated off, Formats off unless
  `--formats`; a change they hide leaves its cell plain, its tick gone,
  and its count out of the tally and tabs. A row's tick takes the colour
  of the first kind shown: value, formula, object, format.
- Each control carries its shortcut as a keycap (N, P, V, C, X, F, I).
  Shift+N and Shift+P, from changed sheet to changed sheet, are named in
  the Next and Previous buttons' tooltips rather than in more keycaps.

### Grid
- **Headers:** header grey, muted, centered letters and right-aligned row
  numbers; a changed column's letter turns bold ink or its side's ink.
- **Tickmark:** 11px check in the row gutter (left) and column header
  (right), in the kind's colour.
- **Cells:** a changed value takes its side's wash, ink, and bold. Formula,
  format, and object changes add rings or outlines over that.
- **Selected change:** 2px graphite outline inset 2px.
- **Folded runs:** muted italic row standing in for hidden unchanged rows.

### Sheet tabs
Excel-style tabs on a header-grey strip at the bottom. Each tab shows the
sheet name and a bold count; the active tab turns paper white and bold and
joins the panes above. Sheets with nothing to show render their count muted.

### Details note
Docked under the panes, paper with a line-strong top edge, max 38% of the
viewport. Each change opens with one heading line: kind chip, status,
location (once when both sides agree), and the delta. Two texts that share enough read as one
line in the body face: what the base had struck through in its wash and ink,
what the other has after it in its own. Anything else (numbers, unrelated
texts) runs as two halves aligned to the panes, base left and other right.
Formulas are the only monospace text. Below that, the selected cell adds
only what the heading and value do not already say: its address, formula,
or shown text such as `(1,234)` for -1234.

### Warning strip
Ochre band under the bar, capped at 7.5 lines and scrollable; used only for
comparison warnings.

## Do's and Don'ts

### Do:
- **Do** mark a changed row or column with the tickmark in its kind's colour.
- **Do** keep base on the left in red and other on the right in green,
  everywhere: panes, labels, note halves, tab counts.
- **Do** add a legend entry for any new change kind before giving it a colour.
- **Do** separate regions with 1px line or rule borders on flat tone.

### Don't:
- **Don't** use colour for decoration, status, or emphasis outside change
  kinds and sides.
- **Don't** use pills, left accent bars, cards, or chip toolbars.
- **Don't** replace Excel's frame: keep column letters, row numbers, and
  bottom sheet tabs.
- **Don't** load external fonts, scripts, images, or URLs.
