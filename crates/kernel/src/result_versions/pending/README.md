# Pending kernel result changes

One file per change to the kernel that makes a family's operations give another result for the
same input, which no release has folded yet. Adding a file here is the whole result-number bump:
never edit `BASE` or `RESULT_VERSIONS` in `../../result_versions.rs`, or another change's file.

- Name it `<family>-<what-changed>.txt`, lowercase with dashes: `boolean-grazing-cylinder-cut.txt`.
- Write one line in it, `<family>: <why>`:

  ```text
  boolean: a cut whose flat end grazes a cylindrical face keeps the face whole (#27975)
  ```

- The families are `make`, `boolean`, `blend`, `offset`, `split`, `exchange` and `sketch`
  (`Family` in `../../result_versions.rs`). A change to two families adds two files.
- `sketch` is the sketch solver and what a sketch feature makes of its curves (offsets,
  profiles): a solver change that solves some sketch to another place, or solves one whose
  constraints conflicted before, adds a `sketch-` file, so designs saved with the old solve solve
  it again on open. (Such a sketch is no failed feature: it is saved as it was, with a warning.)
- A change that only makes features build that failed adds no file: a failed feature has no saved
  result to keep. One that succeeded with a second choice (a reduced fillet, a loft blended
  instead) has one, so a change that makes the first choice adds a file.

Each file raises its family's number by one: the build reads this folder (`crates/kernel/build.rs`)
and gives each family its `BASE` number plus the number of its files here. Two pull requests that
each add a file merge without a conflict, and each still raises the number. Two changes to one
family in one release raise it by two; that is fine, because a saved result's tag holds only when
its number is this build's, so a number must change but need not be dense.

A revert keeps the file (or adds another): a number is never lowered or reused.

At release time `scripts/fold-format-pending.sh` runs `scripts/fold-result-versions-pending.sh`,
which adds each family's count to its `BASE` number and deletes these files, so every number stays
what development builds have been writing. `scripts/test-result-versions-pending.sh` runs in CI.
