# Sketch relations manager with a Suppress toggle (#26053): plan

This file is removed before the PR leaves draft.

1. Design: a panel listing the active sketch's constraints and dimensions (all, or those on the selected curves), each with a Suppress toggle and Delete.
2. A suppressed constraint stays in the design but the solver skips it; it is drawn greyed. This is saved, so the design format gains one pending change.
3. Commands for suppress, unsuppress and delete, with I/O schemas; programmatic calls open no dialog.
4. Failing tests first for the solver skipping a suppressed constraint, save and reopen, undo and redo.
5. New UI text in a pending locale file. Screenshots before and after.
