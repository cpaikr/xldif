# Product

<!-- impeccable:product-schema 1 -->

This file records product truth for design work (Impeccable). Decisions,
milestones, and behavior live in [PLAN.md](PLAN.md) and
[ARCHITECTURE.md](ARCHITECTURE.md); this file does not repeat them.

## Platform

web

## Users

The primary reader of the HTML report is the auditor who ran `xldif`
(directly or through an agent), at their desk, checking what changed between
two versions of a workpaper, schedule, or client export before relying on
the revised one. They read it change by change, often keyboard-driven, and
compare figures and formulas closely.

## Product Purpose

`xldif` compares two Excel workbooks and reports what changed: values,
formulas, formatting, inserted, deleted, and moved rows, columns, and
sheets, and workbook objects. Agents read its JSON; people read its
self-contained side-by-side HTML report. Success for the report: the auditor
finds every change, understands it in place, and trusts that nothing was
missed.

## Positioning

Rows and columns are aligned by content, so an inserted row is one change,
not every cell below it, and formulas are compared after Excel's own
reference adjustment. The report draws the comparison's own alignment, so it
cannot disagree with the JSON.

## Operating Context

- The report is one HTML file opened offline in a desktop browser, often
  handed over by an agent.
- Workbooks are audit workpapers with Korean and English text; amounts use
  accounting formats such as `(1,234)`.
- Readers know Excel deeply: row numbers, column letters, and the grid
  are their native frame.
- The same reviewers read pptdif's reports on PowerPoint decks; the two
  reports look and work alike.

## Capabilities and Constraints

- One self-contained file: no external fonts, scripts, images, or URLs.
- Large workbooks must stay responsive (sheets are laid out lazily; large
  sheets draw only changed rows; see PLAN.md "HTML report").
- Every function the report has today stays: next and previous change,
  changes-only, the input, calculated, formula, and format filters, sheet list with
  counts, details for the selected change with marked text differences,
  search, warnings, workbook-level changes. The page structure itself may
  change.
- Confirmed reader preferences: the grid must still read as Excel (grid,
  row numbers, column letters) (2026-12-07); the report follows pptdif's
  report in design and behaviour, labels in Korean, colour meaning status
  (2026-12-17), including its "Numbered Changes" redesign (2026-12-18); a
  change between two numbers shows its difference and rate (2026-12-17);
  change numbers restart on each sheet, and search covers the cells the
  report draws rather than whole workbooks, so it costs no file size
  (2026-12-18).

## Evidence on Hand

Real audit workbooks under `fixtures/private/` are confidential and must
never appear in docs, screenshots that leave the machine, or commits. Demo
reports use synthetic workbooks only.

## Product Principles

1. Every change is findable, and nothing unchanged looks changed.
2. The grid is the reader's native frame; the report adds to Excel's
   vocabulary rather than replacing it.
3. Colour carries meaning (status: changed, added, removed, moved) and
   nothing else.
4. Density serves review: as many cells on screen as stay legible.
5. The report never contradicts the comparison it was built from.
