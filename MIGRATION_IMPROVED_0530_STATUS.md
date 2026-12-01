# SolidCraft Improved 0.53.0 — migration status

**Target base:** upstream tag `v0.53.0`  
**Upstream tag commit:** `3e72c48cab23928618506027d7832d0477d56b56`  
**Working branch:** `migration/solidcraft-0.53.0-release`  
**Status:** first source feature port committed; compile and runtime validation pending.

The base was verified against the upstream tag: before edits, the fork branch's `Cargo.toml` and `crates/io/src/lib.rs` blob SHAs exactly matched the upstream `v0.53.0` tag. The separate branch `migration/improved-0.53.0` was created earlier from the fork's moving `main` branch and is superseded; use this `-release` branch for the 0.53.0 release baseline.

## Ported in this branch

### Batch Ground / Unground
Adds engine command `occurrence.ground_selected` and exposes it in the viewport multi-selection context menu.

- Accepts explicit occurrence IDs for a multi-selection.
- Validates every ID and linked-occurrence restriction before changing any placement.
- Rejects an empty list, more than 10,000 IDs, ID 0 and inactive/missing occurrence IDs.
- Deduplicates and sorts IDs.
- Default behavior: if any selected occurrence is free, ground all; otherwise unground all.
- Supports explicit `grounded: true|false`.
- Runs one assembly joint refresh after changing the set.
- Returns the selected IDs, resulting state, moved occurrence names and the normal solve report.
- Existing single-occurrence `occurrence.ground` remains unchanged.

Files changed:
- `crates/engine/src/cmd/component.rs`
- `crates/engine/src/schema/component.rs`
- `crates/engine/src/cmd/component_drag_tests.rs`
- `crates/ui-egui/src/context_menu.rs`

Tests added:
- mixed-state default toggle, explicit state, and duplicate ID handling
- invalid ID fails before partially changing the set
- viewport multi-selection exposes the action and toggles the selected placements without changing an unselected occurrence

**UI integration:** the viewport context menu now offers Ground Selected / Unground Selected when more than one occurrence is selected. It resolves selected occurrence paths and selected body/face/edge owners to occurrence IDs. The browser tree multi-selection menu is not yet wired to this command.

## Existing 0.53.0 features — preserve upstream

The 0.53.0 source already contains multi-document tabs, linked component Edit in Place, asynchronous file-operation queue/progress/cancellation, occurrence drag, quick menu and navigation systems, plus single-occurrence Ground/Unground. Do not overwrite these files with the older 0.49.1 versions. Port missing behavior surgically after comparing exact APIs.

## Parasolid X_T / X_B — not yet implemented

The old `parasolid_open.rs` helper launches a bundled Python converter and returns STEP. That is a STEP bridge, not direct Parasolid-to-B-rep import. The later XT checkpoint explicitly says native decoder/Rust integration was not compiled or validated end-to-end.

The 0.53.0 IO path recognizes STEP/IGES and the open-format CADIR codecs described in `crates/io/src/native_cad.rs`. Do not add `.x_t` or `.x_b` to `is_step_path()` until a genuine decoder/records adapter exists; otherwise files may be sent to the wrong parser.

Next X_T gate:
1. Confirm a redistributable/licensed Windows x64 Parasolid decoder.
2. Decode real X_T to CADIR/RecordsRead while preserving B-rep topology, units, component transforms and repeated instances.
3. Admit records through the 0.53.0 Import feature.
4. Test cylinder diameter, volume, repeated/rotated placements and malformed/unsupported entities.
5. Test GUI open → Measure → Save .sc → close → reopen → Measure on clean Windows x64.
6. Enable X_T/X_B filters only after those gates pass.

## Validation state

Source edits are committed to this branch through GitHub. No Rust/Cargo build or Windows GUI test has been run in this chat environment. Treat this branch as **uncompiled development source**, not a distributable release. CI or a local Windows/Rust build must pass before release packaging.
