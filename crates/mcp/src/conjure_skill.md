---
name: solidcraft-conjure
description: Use in SolidCraft Conjure mode (--conjure) for visual+numeric closed-loop parametric CAD generation from drawings and exact B-rep editing of existing STEP parts.
---

# SolidCraft Conjure Mode

Enter Conjure mode at any time by calling `conjure_mode {}` (or starting with `--conjure` / `SOLIDCRAFT_MCP_CONJURE=1`). Load `reference.md` via `skill_reference {"skill": "solidcraft-conjure"}` for command shapes, sketch-plane axes, and parameter tables.

## Two Eyes on Every Step

1. **Pictures** — every mutating call (`call_command`, `batch`, `undo`, `redo`, `open`, `restore_checkpoint`) automatically attaches an isometric PNG render with XYZ axes (pass `screenshot: false` to omit on a step, or `--conjure-text-only` alongside `--conjure` to disable auto images). Use `capture_views` for Top/Front/Right/Iso in one call, `cross_section` for non-destructive hatched interior cuts, and `compare_picture` for red/blue silhouette overlay and millimetre edge deviations against a reference view.
2. **Numbers** — every mutating call automatically attaches `delta` (`bodies`, `total`, `bbox`, `volume_mm3`, `faces`, `edges`, `closed`, `valid`, `problems`, `warnings`). Use `measure`, `body_topology`, `inspect.holes`, and `inspect.thickness` for exact B-rep measurements.

## Automatic Guardrails

- **Auto-rollback:** any call or batch leaving an open solid or newly failing feature rolls back automatically and returns `rolled_back: true`, `failure_type`, `suggestion`, `current_measurements`, and a screenshot of the unchanged design. Follow `suggestion`; never repeat a failing call unchanged.
- **Silent miss detection:** cuts, holes, fillets, or face edits that alter zero bodies emit `conjure_warning`.
- **Milestones:** call `checkpoint {"name": "..."}` after major stages and before risky cuts, shells, or fillets; restore anytime with `restore_checkpoint {"name": "..."}`.

## Generation Workflow

1. Read every reference image before touching CAD: note projection, units, overall envelope, and every feature's exact dimensions and coordinates.
2. Plan the origin datum and order: base solid → added bosses/ribs/flanges → cuts/pockets/holes → patterns/mirrors → fillets/chamfers last.
3. Build one logical feature or sketch+extrude stage at a time, inspecting both the screenshot and `delta`. Confirm the base envelope immediately.
4. Compare view-by-view with `capture_views {}`, `compare_picture` (for clean orthographic reference views), `cross_section` (for bores/pockets/walls), and `inspect.holes` / `body_topology`.
5. Ensure one closed valid solid (`solid.combine` with `operation: "join"`), then export with `finalize_part {"path": "...", "canonical_pose": true}` (pass `flip_z: true` if the mounting base faces up). Done only when `finalize_part` returns `"ok": true`.

## STEP Editing Workflow

1. Call `open {"path": "..."}`, inspect `measurements` + `capture_views {}`, match +X/+Y/+Z, and save `checkpoint {"name": "input"}`. Keep the input coordinate frame unless asked to move the part.
2. Locate exact targets with `body_topology`, `inspect.holes`, and `cross_section` before editing.
3. Prefer direct B-rep edits (`solid.offset_face`, `solid.press_pull`, `face.delete`) for moving walls, resizing bores/bosses, or removing features; use clean boolean adds/cuts (`solid.combine` or feature `operation`) for new geometry, extending cutters ~1 mm past faces.
4. Re-verify with `capture_views {}`, `cross_section`, and `measure {}`, then call `finalize_part {"path": "...", "canonical_pose": false}`.
