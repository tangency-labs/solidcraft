# scx: API and feature gaps for SolidCraft's swap

This is rechecked against **scx `133bdf155`** (2026-12-05). The first version was written against
`9f0b69e29`, 3,237 commits earlier. **Bugs are left out on purpose:** they are reported once scx
believes it has parity.

The evidence comes from:
- the SolidCraft adapter (branch `scx-prototype`, brett19/solidcraft), which builds and passes
  its 59 tests against the new scx;
- the kernel rig (1,044 cases: 991 pass on both, 24 pass only on solidcore, down from 33);
- a source review of each item (reports/scx-inventory/recheck-133bdf155/ in the workspace).

Statuses:
- **Open:** scx still lacks it.
- **Partial:** part of it exists; the rest is described.
- **Closed:** the API exists. Wiring it in is SolidCraft's work, listed in
  [What SolidCraft must wire](#what-solidcraft-must-wire).

Of 47 items, 10 are closed, 18 partial and 19 open (item 8 is closed for lines and arcs, still partial for ellipses and cubics).

## Wired in the adapter against `f3c2a60f8` (2026-12-06)

The adapter now builds against scx `f3c2a60f8`, and its 66 tests pass.

| Item | Now | Test |
|---|---|---|
| 3 | Sheets are adopted as recorded; scx's import turns backward faces. `sheets_forward` is gone. | existing sheet tests |
| 4 | Conics of any weight (`Segment::conic`) and Béziers of any degree (`Segment::bezier`). | `conics_and_high_beziers_extrude` |
| 5 | One wall per run of one curve (`extrude_joined`, `revolve_joined`). A revolved run is a procedural wall the record cannot carry yet (22). | `runs_join_as_solidcore_joins_them` |
| 6 | Whole circles keep the sketch's seam (`Segment::circle_from`). | `circles_keep_their_seams` |
| 7 | `RevolveOptions.join_arcs` follows `RevolveSides`. `Wall::Split` stays unported. | `runs_join_as_solidcore_joins_them` |
| 9 | A foot is `scx_taper::extrude_footed` (PA-9). `Taper.from != 0` stays unported. | `a_footed_taper_matches_solidcore` |
| 11 | `fillet_removing` returns the picks `Blended::removed` names. | `removing_fillet_gives_no_gone_picks` |
| 26 | Loft walls are named by `LoftFaces::sources`. | `a_loft_between_unlike_sections_names_its_walls` |

The swap rules (scx's tracking document, section 1) are also wired:
- **Stop:** each scx call's `Stop` is set by a hook on SolidCraft's stop token (`Stop::on_stop`). A step that fails under a stopped token is cancelled, not unported.
- **Check:** `Scope::Full` answers a held body's check at every rigor.
  - Definite findings fail the step, one `Kind: detail` line each.
  - `VertexNotManifold` alone, anything undecided, or an exhausted budget passes with a warning (`Validity::Warned`, `take_check_warnings`).
  - A result that fails only what its held operands fail passes with a warning.

## Rechecked against `5951ed046` (2026-12-06)

The adapter builds unchanged against `5951ed046` and its 60 tests pass. The rows below take
precedence over the per-item text further down, which still describes `133bdf155`.

| Status | Items | API (scx `crates/`) |
|---|---|---|
| Closed | 3 | import turns backward sheet faces (`Opened::turned`, `scx-import-sc/src/open.rs:122`); drop the adapter's `sheets_forward` |
| Closed | 4 | hyperbola and Bezier segments everywhere (`Segment::conic`, `Segment::bezier`, `scx-planar/src/segment.rs:258,320`) |
| Closed | 5 | `extrude_joined`, `revolve_joined` (`scx-make/src/extrude.rs:119`, `revolve.rs:206`) |
| Closed | 6 | a circle's seam angle (`Segment::Circle` seam, `circle_from`) |
| Closed | 11 | `Blended::removed` (`scx-blend/src/insert.rs:136`) |
| Closed | 13 | `BlendOptions::edge_turns` (`scx-blend/src/corner.rs:393`); SolidCraft needs a kernel-api route to pass edge turns |
| Closed | 19, 47 | 47: the check mapping in `docs/api/scx-check.md:100` |
| Closed | 26 | `LoftFaces::sources` (`scx-make/src/loft/build.rs:162`) |
| Closed | 44 | `tight_boxes`, `tight_body_boxes` → `TightBox{inner, outer}` (`scx-bodyq/src/tight.rs:112,187`) |
| Closed, limited | 21 | smooth open paths only; the walls are procedural, so gap 22 still blocks them |
| Half closed | 7 | `RevolveOptions{join_arcs}`, `revolve_with` (`revolve.rs:176`); `Wall::Split` stays |
| Declined | 1 | the definition route measured 16–44× slower; screw sweeps become adapter work |
| Progress | 18, 27–30, 32–34, 37 | 34: `LooseTangentEdge` |
| No change | 9, 12, 17, 20, 22, 35, 36, 40, 43, 45 | |

**Budget:** check, boolean, offset and blend now charge the work budget, so a full check can be
bounded (thread case 2406: 0.1 s at 2^14 units, 3.1 s at 2^22).

**New, not on this list:** an exporter for procedural sweeps (more walls now come back
procedural); a kernel-api route for edge turns; new calls worth wiring (`extrude_sheet`,
`sweep_stations`). `scx-rig` maps SolidCraft's traced kernel calls to scx.

**"The application's" in scx's replies.** scx ports *the pin* (solidcore's crates); `app/` in its
docs is SolidCraft's `crates/`. Features SolidCraft builds in `crates/kernel` by composing
solidcore calls (taper foot `smlib_sweeps.rs`, trim keep `surface_trim.rs`, carried-face chamfer
`blend.rs`, curve sheet tools, record seams) must be recomposed on scx in SolidCraft: items 9, 22
(partly), 36, 38, 42, 43, 45.

## Reclassified with scx (2026-12-05)

scx's agent reviewed this list. Items are now in three groups.

**Beyond solidcore: no longer asks for the swap.** solidcore lacks these too, or scx ruled them
by design.

| # | What |
|---|---|
| 8 | Exact union of ellipses and cubics. solidcore chords them as well. |
| 10 | One-call carried-face fillet, and chamfers. The parts are ported. |
| 17 | Blend tolerances in `BlendOptions`. *Not verified on SolidCraft's side.* |
| 30 | Size and NotExact. solidcore refuses both. Chain and Standing are "not proved either way". |
| 35 | Drafting spheres, tori and general splines. solidcore refuses these. |
| 42 | A trim that keeps a side, or takes a bare plane. |
| 44 | An ungrown tight box. scx ruled the grown box is by design. |
| 47 | A map from `Scope::Full` to `CheckLevel::All`. |

**SolidCraft's own work: built in the adapter from existing scx calls.**

| # | What |
|---|---|
| 9 | Taper part-way up, and a straight foot: combine existing calls. |
| 22 | The screw's map, reached through `Sweep::motion()` and the `Screw` accessors. |
| 36 | `WallsMeetAcross`: map `OffsetError::WallTooThin` (`scx-offset/src/error.rs:539`). |
| 38 | Curve-built sheet tools. |
| 43 | Mesh seams and pick ids. |
| 45 | Mesh normals and edge flags (`scx_bodyq::continuity`). |

**Disputed: solidcore has these, and SolidCraft uses or needs them.**

- **13, a turn choice per edge, in precedence groups.** solidcore has
  `solidcore_ops::blend::EdgeTurn { turn, group }`, with "chronological precedence group (higher
  wins where two groups meet at one Turn corner)", through `blend_with_turns` /
  `blend_ordered_with_turns` (`solidcore-ops/src/blend.rs:235–246`). SolidCraft calls it in
  `crates/kernel/src/blend_smlib.rs:348`. This is needed when a later fillet re-runs the edges of
  earlier ones.
- **34, moving faces next to a fillet, with re-filleting.** solidcore's offset re-fillets the
  blends it moved (`OffsetFacesExecutive::reblend`,
  `solidcore-offset/src/offset/offset_faces/holes.rs:433`, WR-212). scx refuses with
  `MoveRefusal::TouchesBlend`, and its own doc names "move with reblend" as the remedy it does
  not build (`scx-local/src/motion.rs:19–32`).

The open asks below still list every item for reference. For the swap, what scx still owes is
everything there except the two groups above, plus 13 and 34.

## What scx still needs to provide

This is the list to hand over. It is grouped by area, roughly in the order the rig hits it.

### Reading and holding SolidCraft's geometry

- **1. Solidcore's screw sweep, as a procedural screw (partial).** `scx-import-sc` now reads
  `sweep` surfaces, but builds them on their NURBS net and keeps the definition only as a label
  (`build/geom.rs:483`, `Kept::Form(Why::Sweep)`). Two things follow from that:
  - On a body carrying the adopted net, `scx_check` `Scope::Full` of a boolean's result did not
    finish in 15 min (threads/2152). One boolean took 343 s and 23 GB (threads/4726). Adoption
    and most booleans are fast (2–8 s). An earlier "booleans > 5 min" was an inference, now
    withdrawn. See `docs/scx-thread-timing.md`.
  - A result cannot carry the sweep back into the record.

  Needed: build `Surface::Procedural(Sweep{Screw})` from the definition: profile, axis, pitch,
  radial law, stations, half angles and map. SolidCraft keeps threaded bodies on solidcore until
  then. *Rig: about 12 thread and coil cases.*
- **3. A sheet face used backward (open).** `build.rs:515` / `393` still raise
  `BuildCause::BackwardSheetFace`.
- **22. The `SweepMap` of a screw (partial).** `Procedural::definition()` already exposes the
  generator, the motion (`Screw{origin, axis, pitch, law, stations}`) and the bound. That is
  enough for SolidCraft to write solidcore's `Surface::Sweep` for screws, except for the
  (u, v) → (w, t) map, which nothing exposes. Half angles look derivable from the stations.

### Profiles (`scx_planar`, `scx_make`)

- **4. More `Segment` kinds (open).** SolidCraft needs Béziers of degree 4–9, rational conics of
  weight ≥ 1 (parabola, hyperbola), or a NURBS segment. They are needed in `Region`, `extrude`,
  `revolve`, `screw`, `sweep` and `scx_taper`. `segment.rs:18–86` is still Line, Arc, Circle,
  Ellipse and Cubic. *Rig: text and conic profiles, G2 blend curves.*
- **5. One extrude or revolve wall over a run of segments (open),** with each wall reporting which
  input segments it covers. Only `loft::Section::with_joins` does this today. *Rig: 11 calls
  (ellipses, multi-span splines).*
- **6. A seam angle on `Segment::Circle` (open).** The seam is fixed at `centre + (r, 0)`.
- **7. Revolve options (open):** keep one wall per arc (it always joins, `arc_runs.rs`), and don't
  split a segment that touches the axis (`Wall::Split`).
- **9. `scx_taper::extrude` (partial).** These are still open:
  - a section height inside the span (`from ≠ 0`);
  - a straight foot before the slope.

  Conics and splines were already taken. The new staged events past walls meeting are a gain.
- **8. An exact planar union of ellipses and cubics (partial).** `boolean_with_sources` exists, but
  it handles ellipses and cubics through chords (`basis: CHORDED`): a crossing between two
  samples is not seen.

### Blends (`scx_blend`)

- **10. A one-call carried-face blend (partial).** `carried_faces` (`carried.rs:311`) measures the
  slab. Building it is left to the caller: slab prism, boolean, `blend_with`, then clipping to
  the face outline. It is unclear whether chamfers are covered.
- **11. `Blended::removed` (open):** the asked edges that a larger overflowing round consumed.
- **12. Overflow roll coverage (partial).** Partial rolls, chamfer rolls, NURBS rolls and both
  sides rolling are new. Partway, Chain, Concave, NotPlane, NotLine, NotStrip, Crowded,
  NoCrossing and Blocked are still `RollWhy` refusals, and there are new ones: ConeWall,
  KeepsNothing, OffFace.
- **13. A turn choice per edge, in precedence groups (open).** `BlendOptions.turn` is still one
  value.
- **16. A tie rule for a lone edge (partial).** `sides_kept_along_chains` (`query.rs:96`) settles
  ties along a chain. A lone edge where both faces lean alike still falls to fin order.
- **17. Blend tolerances in `BlendOptions` (open).** Tangency is fixed at 10°.

### Sweeps and lofts (`scx_make`, `scx-paths`)

- **18. Sweep walls for every frame (partial).**
  - `scx_make::sweep` still answers `NeedsKind{ProceduralSweep}` for Parallel and Direction
    orientation, law sweeps with corners and closed law sweeps (`sweep/mod.rs:870`). A mitre next
    to an arc is still `CornerOnArc`.
  - `scx_paths::sweep_point_path` now does closed free-form paths, corners and rails, as a sampled
    skin. Rails at a corner are still refused.

  *Rig: 45 sweep fallbacks.*
- **19. Cubic and ellipse profile segments** in plain sweep walls and in `screw` (open).
- **20. Free-form path pieces in `scx_make::Path` (partial).** These exist only through
  `scx-paths`, as a sampled skin.
- **21. An oblique profile (open).** It is a deliberate departure (`path_sweep.rs:78`), but SMLib
  sweeps it and the rig has cases.
- **26. Wall-to-segment provenance on `loft::loft` (partial).** It exists on `loft_capped` /
  `loft_capped_loops` (`SheetFace.sources`), but not on the plain loft.

### Offsets, shells, local edits (`scx_offset`, `scx_local`)

- **27. Thicken multi-face sheets (open):** `SheetWhy` Crease, Corner, Mixed and Wall are
  unchanged.
- **28. Offsets that change topology on curved faces and under Join::Round (partial).** Many plane
  cases now build: crossing loops, lenses, consumed and extinct features. *Rig: 4 shell calls
  before.*
- **29. Carrying procedural neighbours through an offset (open):**
  `ReplaceUnsupported::Procedural`.
- **30. Blends through an offset (partial).** Rounds offset in place are new. NotExact, Chain, Size
  and Standing remain. *Rig: 5 shells with rounds before.*
- **31. Shell rims and hollow bodies (open):** RimSplits, Shells, and thin features.
- **32. Tangent joins on curved faces (partial).** Joins are resolved on planar bodies only.
- **33. NURBS offsets (partial).** `Net{Uncertified, Apart}` remains, reached less often.
- **34. Move faces next to a blend, with reblend (open):** `MoveRefusal::TouchesBlend`.
- **35. Draft spheres and tori (open).** NURBS other than extruded splines are still refused
  (`NotSweptAlongPull`). Trimming improved and faces are named.
- **36. `WallsMeetAcross` as a named cause (open).** WallsTouch now exists.

### Booleans, splits, trims (`scx_boolean`, `scx-ssi`)

- **37. NURBS intersection (partial).** Seams between NURBS faces now build, and scx-ssi grew a
  lot. Still refused:
  - `BooleanUnsupported::Nurbs` (`faceface.rs:2766`, `imprint.rs:1280`, `contact.rs:1113`,
    `classify.rs:974`);
  - `SsiPair` (Unresolved, Stalled, Singular, Uncertified).
- **38. Sheet tools built from curves (partial).** There is still no `Tool::Curves{chains, sweep}`.
  `exact_strip` and `scx_local::project_and_trim` handle one curve.
- **40. Two curved tools crossing on one face (partial):** `SplitUnsupported::Crossing`
  (`split_faces.rs:708`). Torus and NURBS tools are now taken.
- **42. `trim` that keeps a side, with a plane as the tool (partial).** `split_sheet` returns every
  piece, and SolidCraft can choose the side itself.

### Queries (`scx_tess`, `scx_bodyq`, `scx_check`)

- **43. Seam-aware mesh and pick ids (open).**
- **44. An ungrown tight box, or the growth reported (open).** `tight.rs` is unchanged.
- **45. Outward per-position normals and G1/G2 edge flags in `Mesh` (open).** The flags can come
  from `scx_bodyq::continuity` per edge.
- **47. What `check` `Scope::Full` guarantees against solidcore's `CheckLevel::All` (partial).**
  The findings are now well documented, but no mapping is given.
- **Default work budget (open).** `Settings::new()` is still `u64::MAX`. SolidCraft sets its own.

## Closed in scx since `9f0b69e29`

| # | What | API |
|---|---|---|
| 2 | Blend supports' `plane` field (and `blend_offset`) | `scx-import-sc` `record/blend.rs:471` |
| 8 | Planar union keeping segment sources (exact for lines and arcs) | `scx_planar::boolean_with_sources`, `boolean.rs:214` |
| 14 | Open set-back corners | `scx_blend::blend_open`, `open_corners.rs:101` |
| 15 | Two-sided chamfer fit as a scale | already derivable: `fits / max(d1, d2)` |
| 23 | `loft_to_point` with multi-segment sections | `loft/build.rs:281` (PF1047) |
| 24 | Dome loft | `scx_make::loft::loft_to_point_tangent`, `loft/dome.rs:94` |
| 25 | Loft sections with holes | `scx_make::loft::loft_capped_loops`, `loft/sheet.rs:967` |
| 39 | `split` by cylinder, cone, sphere, torus, NURBS | `scx_boolean::split`, `split.rs:191–192` |
| 41 | One region as its own body | `scx_brep::Brep::part`, `part.rs:278`; `scx_boolean::split_sheet` |
| 46 | Id-preserving transform carrying the mesh | `Draft::transform`, `Mesh::transformed` (already present) |

## What SolidCraft must wire

This is adapter work in `crates/kernel-scx`, to use what scx now has. None of it needs anything
from scx.

- **Lofts:**
  - `loft_to_point` with multi-segment sections works with no change (item 23).
  - Wire `loft_to_point_tangent` (24).
  - Route lofts with holes through `loft_capped_loops` (25), and use `SheetFace.sources` for
    wall naming (26).
- **Splits:**
  - Pass curved faces to `split` as `Tool::Surface`, flipped to face out (39).
  - Accept torus and NURBS tools in `split_faces` (40).
  - Replace the hand-written region extraction with `Brep::part` (41).
  - Use `split_sheet` for trims (42).
- **Blends:**
  - Build set-back corners through `blend_open` (14).
  - Build carried faces from `carried_faces` plus booleans (10).
  - Chamfer sides from `sides_kept_along_chains` (16).
  - Report a two-sided chamfer's fit as a scale (15).
- **Profiles:**
  - `extrude_material` from `boolean_with_sources` (8).
  - Use `scx_make::sweep_path` instead of `Path::new`; it smooths near-tangent joints.
- **Screws:** write solidcore's `Surface::Sweep` from `Procedural::definition()` (22, once the map
  is known). Then screw sweeps made on scx can stay on scx.
- **Sweeps:** consider `scx_paths::sweep_point_path` for rails and free-form paths (18, 20).
- **Queries:**
  - Use `classify_with_normals` for classify.
  - Use `scx_bodyq::continuity` for the mesh's smooth and sharp flags.
  - Cache meshes and move them with `Mesh::transformed`.
- **Error mapping:**
  - `OffsetError::WallsTouch` / `SeamOpens` onto solidcore's names (36).
  - Note the renamed variants: `TubeFolds`, `TaperUnsupported::WallsMeet`, and the removed
    `BooleanUnsupported::Chain`.
- **Exporter:** sheets in `ExactBody`. scx now makes many sheets (`split_sheet`, `blend_open`,
  `iso_sheet`).

## Added at the catch-up to 0711cd35e3 (c28)

- **`ClosedSheetExport`:** closed by scx PF7473 (main #35269): a closed surface body is written to STEP and IGES, and a
  face scx cannot place is refused by name instead of being left out. The adapter's own refusal is gone (decision 136).

## Added at the catch-up to 6589c047a1 (c40)

- **A mid-sheet's exact round edges** (main #38637): PF11836, planned for scx-bodyq. Until then
  `crates/kernel/src/midsurface_ops/outline.rs` is main's `mid_outline`, which wall each side of the
  sheet comes from and its exact outline, over `scx_bodyq`'s plane by cylinder section.

## Not scx's (SolidCraft's own)

These are in the SolidCraft adapter or router, not in scx:
- sheets and wires in `ExactBody`;
- record assembly speed;
- the record having no hyperbola;
- router paths that never reach the held kernel (`loft_*_joined`, `*_shaped`,
  `sweep_point_path_with`);
- rounds re-blending at mitre corners;
- solidcore's blend pre-checks made callable from the adapter;
- polyline rails for lofts;
- a lazy record.
