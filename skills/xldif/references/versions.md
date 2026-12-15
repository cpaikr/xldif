# Pruning saved versions

`xldif series FOLDER` finds workbooks saved as timestamped copies
(`name_YYMMDD_HHMM.xlsx`, optionally with a suffix such as `_review`) and
suggests which versions are worth keeping. It only reports; it never moves or
deletes a file.

## Run it

1. `xldif series FOLDER --format text` for the overview: totals, then one
   table per series with each version's verdict and counts. Add `--recursive`
   when versions sit in subfolders; each folder's versions are their own
   series.
2. Read the JSON (`xldif series FOLDER`) when the counts drive a decision:
   each version has `keep`, `reason`, `edits`, `comparedWith`, `bytes`, and the
   full comparison `summary`.
3. When a version's verdict needs explaining, compare it with the version it
   was measured from: `xldif compare COMPARED_WITH FILE --summary --format
   text`, then narrow as in [comparing](comparing.md).

A large workbook takes seconds to compare, so a folder of dozens of large
versions can take ten minutes or more. Run it once in the background, save
its output to a file, and work from that file.

## How versions are judged

Each version is compared with the last version kept, not with the one saved
just before it, so many small saves add up until they amount to a revision.
`edits` counts what a person changed: values typed, changed, or cleared
between constants (`summary.valueInput`), formula changes (a fill down
counted once), and rows, columns, and sheets added, removed, moved, or
renamed. Values that formulas recalculated (`summary.valueComputed`),
formats, and workbook objects are listed in the counts but do not count:
one changed input can change thousands of computed values.

A version is kept when it is the first, the newest readable one, could not be read
(`unreadable`, with its `error`), or has at least `--min-edits` edits
(`edited`; default 200). The rest have reason `fewEdits` and `keep: false`.
`removableBytes` is the space they take. Lock files (`~$name.xlsx`, a
workbook open in Excel) and workbooks without a stamp are listed under
`skipped` and never judged. Names alike apart from case are one series,
and a name's last stamp is its version (`Plan_260101_0900_261123_1102`
belongs to `Plan_260101_0900`).

The default of 200 edits suits a working model saved every few minutes:
small saves fold into the next real revision. Lower it for small workbooks
whose revisions are a handful of figures.

## Archiving old versions

When the user asks to archive, prune, or tidy old versions:

1. Record paths, sizes, and modification times before scanning. Save the
   JSON from `xldif series FOLDER` once. Exclude existing archive folders
   when reviewing recursive results. The report can omit `bytes` and
   doesn't include modification times.
2. Start with files marked `keep: false`. Set aside these files for review:
   - versions with a suffix such as `_review`, `_final`, or `_formatted`;
   - stamps cited in project instructions, memos, or other project records
     as a milestone or a baseline;
   - versions with substantial format or object changes despite few edits;
   - open files and comparisons with `not_compared` warnings, since the
     saved data or the comparison may miss important changes.

   Series warnings may name only the first affected file followed by
   “and N more”. If a warning could apply to a candidate or its baseline,
   check that pair with `xldif compare COMPARED_WITH FILE --summary`.
   Keep both in place if the warning persists or the result is uncertain.
3. Show the proposed files with their stamps, edits, and total bytes, plus
   the kept and excluded counts and the reason for each exclusion. Moving
   files into a sibling folder on the same drive frees no disk space.
   Obtain approval for the list before moving workpapers.
4. Move only approved files into an `archive` subfolder beside the originals.
   Recheck each file and its baseline against the recorded metadata first.
   Skip and report missing, changed, open, or unverifiable files. Check that
   the destination resolves inside the intended folder and never overwrite
   an existing file or manifest. Record each successful move in a
   new manifest with the original and destination paths. Verify the files at
   their destinations and report the actual file count, since two files can
   share a stamp.

Leave all `skipped` entries in place, including lock files and unstamped copies.

## Other choices

- Raise or lower `--min-edits` and rerun when the user wants fewer or more
  versions kept; each threshold gives its own chain of comparisons.
- When the user wants files deleted rather than archived, prefer the
  Recycle Bin over permanent deletion, and confirm the list first.
- A version that is open in Excel (`open_in_another_program`) was judged as
  last saved; `--unsaved` reads it as Excel holds it now.
