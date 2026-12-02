# SolidCraft Improved 0.53.0 — migration status

**Target base:** upstream tag `v0.53.0`  
**Upstream tag commit:** `3e72c48cab23928618506027d7832d0477d56b56`  
**Working branch:** `migration/solidcraft-0.53.0-release`  
**Status:** multiple Assembly, Mate, Selection and UI source ports committed; compile and runtime validation pending.

The base was verified against the upstream tag before edits: the Fork branch's `Cargo.toml` and `crates/io/src/lib.rs` blob SHAs exactly matched upstream `v0.53.0`. Use this `-release` branch as the 0.53.0 migration baseline. The earlier `migration/improved-0.53.0` branch was created from the Fork's moving `main` and is superseded.

## Ported in this branch

### 1. Batch Ground / Unground for multi-selection

Adds engine command `occurrence.ground_selected` and exposes it from both viewport and Browser/Assembly context menus.

- Accepts occurrence IDs for the selected placements.
- Validates the full set and linked-occurrence restrictions before mutating anything.
- Rejects an empty list, more than 10,000 IDs, ID 0 and inactive/missing occurrence IDs.
- Deduplicates and sorts IDs.
- Default behavior: if any selected occurrence is free, ground all; otherwise unground all.
- Supports explicit `grounded: true|false`.
- Runs one assembly joint refresh after changing the set.
- Returns selected IDs, resulting state, moved occurrence names and the standard solve report.
- Existing single-occurrence `occurrence.ground` is unchanged.

Changed files:
- `crates/engine/src/cmd/component.rs`
- `crates/engine/src/schema/component.rs`
- `crates/engine/src/cmd/component_drag_tests.rs`
- `crates/ui-egui/src/context_menu.rs`

Tests added for set toggle, explicit state, duplicate IDs, invalid-ID atomicity, and both viewport and Browser multi-selection menus.

### 2. Concentric Mate — Lock Rotation

Adds `lock_rotation?: bool` to `assembly.constraint.create` and `assembly.constraint.edit`.

- For a Concentric Mate, Lock Rotation retains the current twist about the shared axis while leaving axial sliding available.
- Internally this is represented as a Slider joint, retaining one axial degree of freedom.
- Editing a locked Concentric Mate restores the checkbox state.
- The edit path refuses changing the lock state when motion links, limits or driven values would be discarded.
- A non-Concentric rule cannot request Lock Rotation.

Changed files:
- `crates/engine/src/cmd/assembly_constraint.rs`
- `crates/engine/src/schema/joints.rs`
- `crates/engine/src/cmd/joints_relations_tests.rs`
- `crates/ui-egui/src/dialogs_constrain.rs`
- `crates/ui-egui/src/dialogs_constrain_tests.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Tests added for preserved twist, one remaining axial DOF, edit unlock/relock, and dialog state/command generation.

### 3. Mate — Point / Face / Coincident Point

Extends `Constraint::Mate` beyond planar face pairs:
- planar face ↔ planar face: existing Planar joint behavior
- point ↔ planar face: PointOnPlane joint (the picked point lies on the face plane)
- point ↔ point: Ball joint (the two points coincide while rotation remains free)

The UI maps a vertex/corner pick to a point, so it is not mistakenly treated as the middle of an edge. Point-to-point Mate does not expose Flip or Offset, and the engine rejects an explicit offset for this joint.

Changed files:
- `crates/doc/src/joints.rs`
- `crates/engine/src/cmd/assembly_constraint.rs`
- `crates/ui-egui/src/dialogs_constrain.rs`
- `crates/ui-egui/src/dialogs_constrain_tests.rs`
- `crates/engine/src/cmd/joints_relations_tests.rs`

Added tests for point-on-plane placement, point-to-point coincidence, remaining DOF, corner mapping and rejection of an offset on point-to-point Mate.

### 4. Mate — Rigid Subassemblies

Adds `rigid_subassemblies?: bool` to `assembly.constraint.create`.

When enabled, a pick made on a nested child can be anchored to its containing subassembly placement. The child geometry remains the reference, but the parent placement is moved by the solver, so the rest of that subassembly travels with it.

- The path and ownership are validated before rewriting the joint origin.
- An ambiguous shared copy of the active parent is left on the existing exact-placement path rather than silently anchoring to the wrong copy.
- The Constrain dialog exposes the option for new Mate/Constrain operations.

Changed files:
- `crates/engine/src/cmd/assembly_constraint.rs`
- `crates/engine/src/schema/joints.rs`
- `crates/engine/src/cmd/joints_relations_tests.rs`
- `crates/ui-egui/src/dialogs_constrain.rs`
- `crates/ui-egui/src/dialogs_constrain_tests.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

An engine regression test checks that the non-mated child keeps its local position in the carrier while moving in world space with the carrier.

### 5. Move Face — Offset / Translate / Rotate

Ports the legacy Move Face behavior into the 0.53.0 Offset Face dialog without creating a replacement `Kind` or feature type.

- The existing `solid.offset_face` History feature remains the source for Offset and Translate modes.
- Translate uses a selected world axis and projects the typed distance onto the selected planar face's normal. It is refused if the chosen axis is parallel to the face plane.
- Rotate uses the existing `solid.draft` feature with a neutral plane through the picked point and a hinge axis along the selected world X/Y/Z direction. It is refused if the axis is not parallel to the face.
- The dialog shows the matching Distance or Angle field, mode and world-axis selectors, and an Exact Preview toggle.
- With Exact Preview off, the canvas draws the already-meshed face boundary at the projected translation/rotation. Rotate also uses the shared on-canvas angular dial.
- Existing Offset Face feature editing keeps its original behavior; the additional mode controls are hidden while editing an existing feature.

Changed files:
- `crates/ui-egui/src/dialogs.rs`
- `crates/ui-egui/src/dialogs_dense.rs`
- `crates/ui-egui/src/canvas.rs`
- `crates/ui-egui/src/context_menu.rs`
- `crates/ui-egui/src/dialogs_all_tests.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Added a geometry-level regression test: a 10 mm block translated 2 mm becomes 12 mm high; a further 5° draft rotates the selected face and yields the expected height change.

### 6. Mate Workspace — Standard / Advanced / Mechanical / Analysis

Ports the old Mate workspace navigation while keeping the current 0.53.0 Assembly forms and engine commands.

- **Standard:** Geometric Mate and Lock Current Position (As-built/Rigid).
- **Advanced:** Revolute with angle limits, Slider with distance limits, and Motion Link.
- **Mechanical:** Hinge, Pin–Slot, Gear, Rack-and-Pinion, Screw and Cam.
- **Analysis:** on a Constrain dialog, enables the saved-assembly degrees-of-freedom analysis and retains the existing live preview toggle.
- A scoped Mate list opens the corresponding existing Edit Joint or Constrain dialog.
- The Mate group follows the dialog when switching between commands or opening a joint from the list.
- Renames only the user-facing Assembly command/title to **Mate**; the underlying command ID `assembly.constraint.create` stays unchanged for existing macros and API clients.

Changed files:
- `crates/ui-egui/src/dialogs.rs`
- `crates/ui-egui/src/dialogs_assembly.rs`
- `crates/ui-egui/src/dialogs_constrain.rs`
- `crates/ui-egui/src/dialogs_constrain_tests.rs`
- `crates/engine/src/cmd/assembly_constraint.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Added a UI test for the default Standard group, all four tabs and the scoped Mate list.

### 7. Browser — Collapse All shortcut

Adds `Shift+C` to the existing `browser.collapse_all` command. No new command or tree-state behavior is introduced; the shortcut uses the same collapse operation that remains display-only and does not create an undo step.

Changed file:
- `crates/engine/src/cmd/browser.rs`

### 8. Selection Breadcrumbs and compact Selection Toolbar

Adds SolidWorks-preset selection breadcrumbs and a compact toolbar without replacing the 0.53.0 Quick Menu.

- Shows the selected occurrence chain and final body/face/edge/vertex crumb.
- Supports display beside the pointer or at the viewport corner.
- Breadcrumbs use the exact selected occurrence path, avoiding ambiguity when a component definition is instanced more than once.
- The compact toolbar shows commands accepted by the current selection; “More…” switches to the existing full Quick Menu.
- Adds optional pinned actions: Isolate, Zoom to Selection, Move/Copy, Properties, Export and View Mates.
- Pinned actions are copied from the current Browser/Viewport context-menu entries, preserving the existing commands and their validated parameters.
- Navigation Preferences expose breadcrumb visibility, placement and optional toolbar actions.
- English and Vietnamese labels are added.

Changed files:
- `crates/ui-egui/src/quick_menu.rs`
- `crates/ui-egui/src/quick_menu_tests.rs`
- `crates/ui-egui/src/context_menu.rs`
- `crates/ui-egui/src/prefs/fields/navigation.rs`
- `crates/ui-egui/src/prefs/navigation.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Added tests for single-occurrence breadcrumb paths and the absence of a misleading breadcrumb for multi-selection. The existing synthetic Quick Menu click tests now explicitly mark their pointer press as a viewport click.

### 9. View Mates from an Occurrence

Adds a context-menu action for an occurrence when one or more assembly joints reference that placement.

- Resolves direct and nested joint-origin references against the selected occurrence path.
- Lists only the joints that touch the selected placement or its nested child references.
- Each row opens the existing joint/constraint editor.
- Does not copy or replace the Browser Joints subsystem.

Changed file:
- `crates/ui-egui/src/context_menu.rs`

Added a UI test covering a revolute mate between two placements and verifies the selected occurrence's list does not include an unrelated placement.

### 10. Open Part in Position

Adds an occurrence-scoped Model view in the original design session.

- Each embedded view subject stores the exact occurrence path and the source Assembly view ID.
- Repeated instances of the same component open independently at their own assembly transforms.
- View switching activates the corresponding component and occurrence path; returning to the Assembly restores the root component scope.
- The same document/session, undo history and feature tree are shared; this is not a detached copy.
- The part view hides geometry outside the selected occurrence (including unrelated placements of the same component).
- A Back to Assembly action is shown in the viewport corner.
- Native linked SolidCraft parts route through the existing Edit in Place flow, with the current Assembly camera transformed into the part frame.
- The linked-part context snapshot excludes only the exact selected occurrence's bodies, rather than every instance of the same component definition.
- Embedded views are not persisted as restorable views after closing/reopening the design, preventing stale occurrence paths.

Changed files:
- `crates/ui-egui/src/documents.rs`
- `crates/ui-egui/src/edit_in_place.rs`
- `crates/ui-egui/src/view_windows.rs`
- `crates/ui-egui/src/lib.rs`
- `crates/ui-egui/src/context_menu.rs`
- `crates/ui-egui/src/quick_menu.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Added a UI regression test for keeping the original session and world transform, isolating the exact part placement, and returning to the Assembly view.

## Existing 0.53.0 features — preserve upstream

The upstream 0.53.0 source already contains multi-document tabs, linked-component Edit in Place, asynchronous file-operation queue/progress/cancellation, occurrence drag, quick menu and navigation systems, as well as single-occurrence Ground/Unground. Do not overwrite these modules with the older 0.49.1 versions. Port any remaining behavior surgically after comparing exact APIs.

## Low-spec PC mode and display-cache optimization

The 0.49.1 patch's Low-spec viewport preference has been ported to 0.53.0 using the current Preferences/settings architecture.

- New Graphics preference: `low_spec_viewport` (default off).
- English and Vietnamese labels/help added.
- When enabled, optional Ambient Occlusion, dark-parts sky fill and studio material finish are suppressed through the same central `safe_graphics` gates used by the viewport. The saved preferences remain unchanged; turning the mode off restores the user's choices.
- This toggle does **not** change CAD geometry, feature evaluation, export quality or saved design data. Curved-face display tessellation remains separately controlled by Graphics → Curved Surfaces; choose Coarse there for an additional display-only reduction.
- The UI exposes the setting in the Curved Surfaces quality section.

### Reuse of placed-part display caches

The document evaluator now exposes `ModelBody::cached_mesh_in_place()` and uses it, together with the existing `plan_mesh_in_place_made()`, when deciding what must be warmed before the first viewport frame. A placed copy checks the shared definition's mesh and display-plan cache rather than appearing cold merely because its per-occurrence mesh cell is empty. The warm step uses `mesh_in_place()` and `plan_mesh_in_place_at()`, preserving the definition mesh plus placement transform instead of creating redundant moved meshes.

Files changed:
- `crates/doc/src/eval.rs`
- `crates/ui-egui/src/prefs/fields/graphics.rs`
- `crates/ui-egui/src/prefs/graphics.rs`
- `crates/ui-egui/src/safe_graphics.rs`
- `assets/locales/en.json`
- `assets/locales/vi.json`

Validation for these changes is pending the updated workflow's check of `solidcraft-doc` and `solidcraft-ui-egui`. No performance benchmark has been run yet.

## Parasolid X_T / X_B — Rust source preflight added; native SolidCraft import still pending

### Read-only parser foundation

The IO crate now pins `parasolid-core` v0.4.0 at immutable upstream commit `e3885422b28fdc55e86f2a43ff3cba9cc7692964` (MIT AND Apache-2.0). The adapter in `crates/io/src/parasolid.rs` provides:

- Case-insensitive `.x_t` / `.x_b` extension recognition (a helper only; File → Open is not routed to it yet).
- Header inspection without parsing the body.
- Full raw-stream parsing and source B-rep mapping when a reviewed built-in exact/family profile exists.
- An explicit `sch_*.sch_txt` catalog path for schemas outside the built-in profile set; the catalog ID must exactly match the transmit stream's provider-schema ID.
- A summary with body/face/edge/vertex counts, assembly/instance counts, topology validity, completeness, diagnostic count and the schema basis used.
- An exact external-catalog route and a separately labelled experimental V10/13006 route for key `SCH_1000000_100040`.
- Unit tests for the two V10 field-layout differences, plus opt-in ignored real-file tests for catalog and experimental paths; `scripts/parasolid-preflight.ps1` selects the catalog if available or falls back to the experimental path.

The parsed model remains a Parasolid source model. It is not yet converted to `solidcore_record::brep::Brep` or `ImportRecords`. The adapter deliberately does not insert geometry into an active design, advertise the file in the Open dialog, infer source units, or convert assembly transforms.

### Actual 0.49.1 fixture schema finding

The archived fixture `TOOLS TEST-1.x_t` has a common header identifying SolidWorks 2024 / Parasolid 35.1, but the internal text-stream key is `SCH_1000000_100040`. The `parasolid-core` built-in support matrix does **not** list provider schema `100040`; the built-in SolidWorks key `SCH_3501256_35102_13006` is not a substitute for this stream key.

There are now two explicit ways to investigate it:

1. **Preferred / exact:** supply `sch_100040.sch_txt` from the local licensed SolidWorks/Parasolid installation. The catalog route validates that its numeric schema ID is exactly `100040` before parsing. The catalog itself is not copied into this repository.
2. **Experimental / no catalog:** `parse_parasolid_experimental_v10_100040` builds an in-memory provider from the compiled SolidWorks 13006 definitions and applies the two V10 differences documented by an independent parser: FIN has no leading attributes pointer; ATTRIB_DEF has no field-label pointer and has 13 rather than 14 legal owners. This evidence was reported against a separate SolidWorks V10 part with 10 faces, not against our multi-body assembly. The API therefore marks its result as `ExperimentalV10Standard13006`; it is not a built-in profile and must not be treated as a generally supported 100040 schema. Reference note: https://github.com/omerbasavul/cadconvert/blob/main/docs/parasolid-xt-notes.md.

Both routes only return a Parasolid source model. Even if parsing and topological mapping succeed, completeness, diagnostics, geometry fidelity, units and instance transforms must still be checked before a SolidCraft record adapter is written.

Changed files for this step:
- `Cargo.toml` — pinned parser dependency
- `deny.toml` — allowlist only the pinned parser Git source
- `Cargo.lock` — locked exact Git revision
- `crates/io/Cargo.toml` — IO dependency
- `crates/io/src/lib.rs` — public module
- `crates/io/src/parasolid.rs` — source inspection, parsing, summary API, schema-basis tracking, an experimental V10 provider and optional real-fixture tests (catalog and experimental V10)
- `scripts/parasolid-preflight.ps1` — Windows local-fixture preflight
- `.github/workflows/parasolid-preflight.yml` — branch-scoped IO compile/test workflow

### Remaining direct-import work

1. Run the parser against the actual fixture with the locally obtained `100040` catalog; record `complete`, topology validity, all diagnostics and counts.
2. Build a strict adapter from Parasolid topology/geometry into SolidCraft's canonical B-rep record (including p-curves, domains, edge uses, face orientation, voids and repeated instances).
3. Convert source units to SolidCraft millimetres only after an explicit unit decision; preserve assembly transforms and repeated-part identity.
4. Validate every generated `Brep` using the native record validator and kernel admission checks; fail closed on unsupported surfaces/curves.
5. Add GUI open → Measure cylinder → Save `.sc` → close → reopen → Measure tests on Windows x64.
6. Enable `.x_t` / `.x_b` in the File → Open filter only after those tests pass.

To run the opt-in local test from the repository root on Windows, use:
```powershell
.\scripts\parasolid-preflight.ps1 -XtPath "D:\CAD\TOOLS TEST-1.x_t"
```
The script first searches common SOLIDWORKS installation folders for `sch_100040.sch_txt`; pass `-SchemaCatalogPath` for a custom location. If no catalog is found, it runs the explicitly experimental V10/13006 fallback and labels the result as such. It does not upload the X_T or catalog.

The branch-scoped workflow completed successfully as run `46622379796`, attempt 2, on commit `977cb2493c6ef9502f002af08db0c975eb6ad54a` (2026-12-02). The runner installed the pinned Rust toolchain, compiled the `solidcraft-io` test target and its dependency graph, then ran `parasolid::tests::recognizes_transmit_extensions_without_claiming_other_formats`: **1 passed, 0 failed**. This validates the IO crate build/test target and case-insensitive `.x_t` / `.x_b` extension recognition only. It does not run the ignored real-file tests, validate the source B-rep against a real fixture, compile the document/UI crates, or exercise File → Open.

The previous OCCT/CADIR experiment remains reference material only. Its real fixture was not fully imported (38/38 body coverage was not reached). The 224 MiB / 20-second target remains unverified.

## Validation state

The Parasolid preflight CI check is green, but **native X_T/X_B import is still not implemented**. No Windows GUI acceptance run, real-file topology validation, cylinder measurement, `.sc` save/reopen test, or 224 MiB performance benchmark has been recorded. Treat this as development source, not a distributable release. The next blocking evidence is a real X_T fixture plus the matching `sch_100040.sch_txt` catalog (or explicit acceptance of the experimental V10 fallback), followed by a reviewed conversion into SolidCraft's native B-rep records.
