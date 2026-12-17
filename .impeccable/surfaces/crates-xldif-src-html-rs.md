---
version: 1
slug: "crates-xldif-src-html-rs"
primary_target: "crates/xldif/src/html.rs"
related_targets: []
---

# Surface: xldif HTML comparison report

Scope: the self-contained report `compare --format html` writes. Mode: Operate.
Reader: the auditor who ran the comparison, at a desk, reviewing workpaper
revisions change by change. Constraints: one offline file, Excel-native grid,
colour only for change kinds and sides, every current function kept.

## Direction contract

Superseded on 2026-12-17: the user chose to have the report follow
pptdif's report ("The Metro Sign") in design and behaviour, and on
2026-12-18 its redesign, "Numbered Changes". DESIGN.md describes the
current look; the contract below is the 2026-12-07 history.

THESIS: The report reads like a reviewed workpaper: every change carries a review mark where an auditor would put one, in the row and column margins. It refuses the grey toolbar-and-chips diff tool and the coloured-box dashboard.

OWN-WORLD: Paper-white grids on a warm light ground, graphite ink, Excel-grey headers. Pencil colours do all colour work: red for the base side and removals, green for the other side and additions, ochre for moves, violet for formulas, blue-slate for formatting. A drawn tickmark (authored SVG) in the row-number gutter and column header marks every changed row and column in its kind's colour. Controls are plain bordered buttons; no pills, no left bars.

STORY: The auditor sees the two files and what changed in one line, steps through marks with J/K, reads the selected change as a two-sided note aligned under each grid, and moves between sheets on Excel-style tabs carrying counts.

FIRST VIEWPORT: A compact top bar: file pair as title, a one-line tally of change counts, then navigation (prev, position, next) and toggles. Below, the two grids side by side at full height with tickmarks in their gutters and file names over each. Sheet tabs run along the bottom edge like Excel. The details note docks under the grids when open; its halves align to the panes. Primary action: next change.

FORM: Review marks, my top grounded candidate (position 1), chosen by the user over the rolled direction; seed:24627ea3abe6ba5d. Translation: the card placed details beside the cell; it stays docked under the grids because its two halves align to the two panes.

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
