# Gridwork's copy of ironcalc_base 0.9.1

IronCalc's spreadsheet core, from crates.io, with a few additions Gridwork needs. The
crate's own test suite (`src/test`) is left out to keep the repository small.

Additions, all in `src/user_model` and marked "Gridwork":

- `begin_batch` / `end_batch`: changes made between them undo and redo as one step
  (e.g. a filter hides many separate runs of rows).
- `app_state` / `set_app_state` / `put_app_state` and `Diff::SetAppState`: state the
  app keeps beside the workbook (tables, filters), undone and redone with the cells.
- `set_tables`: replaces the workbook's tables, which structured references resolve
  against.

To move to a newer IronCalc, copy the new release here and carry these over
(`diff -r` against the released crate shows them).
