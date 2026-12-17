# Finish and fully verify the CAM profile-selection fix on Linux

## Goal
The change is code-complete and partially verified on Windows, but the owner reports that it
**breaks on Windows**, and the full `cargo xtask ci` cannot complete there (its first step,
`cargo fmt --all`, fails with Windows OS error 206, path too long). Finish the verification on
Linux, reproduce/explain the Windows breakage, and fix any real failure that belongs to this
change.

## Branch and worktree
- Branch: `linux/cam-contour-profile-selection` at `6369d2b8c`.
  It contains:
  - `9747dbd48` — use the selected sketch profiles/sketch for CAM operations;
  - `703b885e9` — translate the Profiles row and cover profile changes;
  - `6369d2b8c` — cover applying a different selected profile through edit.
- Base: `feat/cam` (`01962f95b`).
- Create a fresh worktree for it on the Linux machine; do not touch `C:\work\solidcraft` (the
  Windows main checkout has another session's uncommitted adaptive-clearing work).
- **Do not rewrite history.** The V-carve branch `aparfeno/cam-vcarve` (`2dbdda4a5`, on
  `6369d2b8c`) depends on this branch. New commits must go on top; if the base changes, say that
  the V-carve branch needs a rebase.

## What the change does
Starting a CAM operation (Contour/Pocket/Face/Drill) uses the selected sketch profile(s) or the
selected sketch instead of the newest sketch. The form gets a `Profiles` row (`All profiles`,
`Use selected profile(s)`, count), translated through `assets/locales/pending/cam-profiles.json`;
`profiles` is sent on create and preserved/edited on edit. Tests cover multi-sketch selection,
create/apply/edit (including a changed nonempty selection across sketches), all profiles, the
selected-sketch case and the no-selection default.

## What to investigate
1. **The Windows breakage.** The exact symptom is not written down yet: get it from the owner
   (what they ran, the error/panic text or the wrong result), or reproduce it with the app and the
   feature on Windows-built code. The Windows checks that passed are: `cargo fmt --check`,
   `cargo clippy -p solidcraft-engine -p solidcraft-ui-egui --all-targets -- -D warnings`, the
   targeted CAM tests (176+ passing), `cargo xtask lists`, `cargo xtask layers`,
   `scripts/test-format-pending.sh`; the full CI is what fails.
2. **Full Linux verification:** run `cargo xtask ci` (fmt, lints, clippy, tests, wasm). If it
   fails for a real reason in this change, fix it only in the change's files:
   `crates/ui-egui/src/cam_ui.rs`, `crates/ui-egui/src/cam_ui_tests.rs`,
   `crates/engine/src/cmd/cam_tests.rs`, and the pending locale file.
3. **End-to-end behaviour on Linux:** with profiles selected, start 2D Contour and confirm the
   operation's geometry is those indices and the toolpath follows them; edit to another nonempty
   selection and confirm it persists; `All profiles` resets; no selection uses the newest sketch.
4. If the Windows issue is environmental (path length, rustfmt 206), document it; do not change
   the repo to work around it.

## Environment
- Linux with Rust via rustup at the pinned `1.98.0` (components rustfmt, clippy; target
  wasm32-unknown-unknown) and a C linker.
- The paired server `192.168.1.53` already has rustup 1.98, a Zig `cc` linker in `~/.local/bin`,
  and this project registered at `/home/instock/work/solidcraft`; it does **not** have this branch
  yet (fetch/transfer it, e.g. as a bundle; no GitHub push access for this account). Or use any
  other Linux machine.
- Windows (only if comparing): `$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"`.

## Acceptance evidence
- `cargo xtask ci` passes on Linux.
- The Windows breakage is reproduced, its cause explained, and fixed if it is in this change;
  otherwise the report says why it is environmental and what the owner should do.
- The UI behaviour above is confirmed (a scenario test or a captured screenshot/recording).
- Report: outcome, commits, each command with its result, the Windows symptom and cause, and
  whether the V-carve branch needs a rebase.

## Out of scope
V-carve, other features, generated files, pushing/merging (the owner merges).
