# Sketch Cell Grid: generate cell profiles in a sketch for Emboss or Extrude (#33160)

Status: design for review, with a prototype of build stage 1 (section 10). The prototype is the
command `sketch.cell_grid`: it adds whole cells as plain curves, with no tool form, no saved
settings and no regeneration. Everything else in this note is still proposed. This note asks
maintainers to agree the scope and the open decisions in section 8 before the later stages. It does
not close #33160.

## 1. What and why

Cell Grid today fills the closed profiles of a sketch with cells and cuts them into a solid, or
raises them from it, in one step (`solid.cell_grid`). The cells never exist as sketch geometry.

Two workflows need the cells as sketch profiles instead:

1. **A honeycomb on a cylinder.** The user wants hexagon or circle cells embossed or debossed on a
   cylinder wall. Today the user builds the grid on a temporary flat solid, projects the cell edges
   into a sketch, and uses that sketch with Emboss. The temporary solid and the projection are the
   steps this proposal removes.
2. **Cells cut into a flat body with Extrude.** The user wants the same cells as a normal sketch, so
   that Extrude with **Cut** (or any other sketch-based feature) can use them, with its own extent,
   direction and target.

The proposal: a **Cell Grid** tool inside the sketch. The user draws the area to fill and any areas to
leave clear, sets the grid controls, and gets closed cell profiles. The grid settings and the outline
stay editable. The cells regenerate when either changes.

This complements #23010 and its draft PR #23011, which cut cells directly through a cylinder wall.
That work is a solid operation for one target shape. This proposal produces ordinary sketch geometry
that existing features consume. It does not compete with #23011 and does not change it.

## 2. Goals and non-goals

Goals for a first version:

- A sketch tool and a command that generate whole cells of the five regular shapes: hexagon, square,
  triangle, circle and regular polygon.
- The existing Cell Grid controls with their existing meanings: cell size, web width, grid angle,
  anchor, edge clearance (margin), polygon sides and the dot grid for circles and polygons.
- An outline and keep-outs drawn by the user, kept editable, with the cells following edits.
- Cells that stay associated with their settings until the user detaches them into plain curves.
- One planner: the sketch tool calls the same layout code as the solid Cell Grid.

Non-goals for a first version, as the issue lists:

- Automatic closure around a full cylinder (fitting the pitch so the pattern meets itself).
- Partial cells trimmed at the outline (`clip: free` and `clip: snap`).
- Voronoi cells and custom sketched cells.
- Any change to `solid.cell_grid`: its results, parameters, defaults and saved designs stay as they
  are.
- Any change to Emboss or Extrude, or to their limits.

Not wanted at all: a new workspace or mode, a title-bar item, or custom widgets. The tool uses the
existing sketch tool form, preview, cancel and undo.

## 3. The two workflows

### 3.1 Emboss on a cylinder

1. Start a sketch on a plane tangent to the cylinder wall. (Emboss wraps a tangent sketch along the
   wall's arc length: `crates/doc/src/eval_more.rs`.)
2. Draw the outline of the area to cover, for example a rectangle whose width is part of the
   circumference, and any keep-outs (circles, slots) inside it.
3. Choose **Cell Grid** in the sketch tools. Pick the outline and keep-outs. Set shape, size, web,
   angle, anchor and margin. The preview shows the cells. Accept.
4. Finish the sketch. Use **Emboss** with the sketch's cell profiles, the cylinder wall, a depth and
   Emboss or Deboss.

### 3.2 Extrude Cut on a flat body

1. Start a sketch on the face or plane of the flat body.
2. Draw the outline and keep-outs, and generate the cells as above.
3. Finish the sketch. Use **Extrude** with operation **Cut**, the cell profiles, a depth or Through All,
   and the target body.

In both workflows, editing the outline or the grid settings later regenerates the cells, and the
downstream Emboss or Extrude rebuilds.

## 4. Behaviour

### 4.1 The outline and keep-outs

The outline (the field) and the keep-outs are closed loops of lines and arcs. The generator reads
them; it does not own them, and it never changes them.

The outline must not become a profile of its own. A rectangle with circles in it gives the rectangle
with holes and the discs as profiles (`crates/sketch/src/profiles.rs`). If the outline stayed
ordinary geometry next to the cells, "all profiles" would pick the outline region too. Section 8,
decision 1, sets out two ways to avoid this.

### 4.2 Cells

The first version keeps whole cells only: a cell is kept when it fits inside the outline and outside
every keep-out, with at least the margin's clearance. This is the planner's existing `clip: whole`.
Whole cells keep the number and shape of each cell's edges fixed, which makes regeneration and
identity simple (section 4.4). A command call that asks for a deferred option (`free`, `snap`,
Voronoi, custom cell) is refused with a clear reason; it is never silently replaced with whole cells.

Each cell becomes exact sketch curves: lines for polygon edges and a circle for a circular cell. No
tessellation is involved.

### 4.3 Editable settings

The settings are stored as expressions, like other sketch tools that keep parameters (sketch
patterns: `crates/sketch/src/pattern.rs`). Editing the generator reopens the tool form with the stored
values. A rename of a parameter follows into the stored expressions. Undo and redo cover generation,
edits and detach as single steps.

### 4.4 Grouped cells and detaching them

While associated, the generated curves belong to the generator. They are picked as one unit, the way
a sketch group is picked whole (`docs/design/sketch-groups.md`). They cannot be dragged or edited
one by one, because the next regeneration would overwrite the edit.

A **Detach** action (working name) ends the association. The curves become plain sketch geometry,
and the settings are dropped. Undo restores the association. There are no per-cell overrides,
suppressed cells or mixed generated-and-manual cells in the first version.

Cell identity follows the planner's lattice indices `(i, j)`. A cell that survives a regeneration
keeps its curve and point ids; a vanished cell's ids are not reused for another cell. Downstream
features that use "all profiles" pick up new cells. Features that picked a subset keep exactly that
subset; a picked cell that disappears is reported by the existing missing-reference diagnostics, not
swapped for a neighbour.

How the association is saved is a design-format change and needs its own review (section 8,
decision 3). This note does not fix a file shape.

## 5. What exists to build on

- **The planner already produces 2D cells.** `plan_cell_grid(field, spec)` in
  `crates/feature-cell-grid/src/route.rs` returns a `CellGridPlan` whose `GridCell`s carry closed
  `cad_values::Loop2` boundaries (`crates/feature-cell-grid/src/data.rs`). The solid feature
  (`crates/doc/src/eval_cell_grid.rs`, `tools`) calls this planner first, and only then turns each
  cell into a prism with `centered_extrude`. The sketch tool stops before the prism step. No temporary
  solid, boolean or projection is needed.
- **Exact segment to sketch curve conversion** exists in `LinkGeom::from_seg`
  (`crates/sketch/src/link.rs`). It can be reused as a conversion helper. The output is not a model
  projection, so it must not carry a projection link.
- **One batched sketch edit per generation**, rather than one command per curve: the pattern in
  `crates/engine/src/cmd/gears.rs` (`sketch_profile`).
- **Stored expressions and surviving copy ids**: sketch patterns (`crates/engine/src/cmd/sketch_pattern.rs`).
  A rectangular pattern is not a substitute: it has no field, clipping or cell shapes.
- **Grouped, picked-whole geometry**: sketch groups (`crates/engine/src/cmd/sketch_group.rs`).
- **Emboss already wraps many separate profiles on a cylinder**, including circles and polygons, across
  the wall's seam and on a cup: `crates/feature-plastic/src/emboss.rs` tests
  `a_hundred_profiles_wrap_a_cylinder`, `curved_and_slanted_profiles_wrap_to_the_analytic_volume`,
  `a_complete_wall_wraps_profiles_across_its_seam` and `a_cup_wall_wraps_profiles_across_its_seam`.

## 6. Where the code goes

- **Layout maths** stays in one place: the existing Cell Grid planner. The new command calls it and
  copies none of its lattice or clipping maths. The planner currently lives in
  `crates/feature-cell-grid`; the layers rule now asks for geometry maths in `solidcore/`. This
  proposal does not move the planner. If maintainers want a move first, it is a separate change
  (#21394 is the older issue about it).
- **Command** in `crates/engine`: `sketch.cell_grid` (working name) with an input and output schema.
  It takes the target sketch, the outline and keep-out references, and the layout expressions. Given
  an existing generator id, it edits that generator. It returns the generator id, the created and kept
  curve ids, the cell count and the planner's warnings. It takes no depth, target body or solid
  operation. The detach action is its own command. A programmatic call never opens the form.
- **Sketch model** in `crates/sketch`: the generator record and its regeneration during the sketch
  solve, before downstream features resolve profiles.
- **Tool form** in `crates/ui-egui`: the existing sketch tool form and controls from the UI kit. New
  labels go in a pending locale file.
- **Saving**: one pending design-format file in `crates/doc/src/format/pending/`, with round-trip and
  hostile-reader cases.

## 7. Questions to validate before or during the build

These are facts to measure, not assumptions to design around. The stage 1 prototype measured the
first three on a cylinder of radius 15 (circumference 94.25 mm) with hexagons of size 3 and web 1,
embossed 0.3 mm from a tangent sketch with "all profiles". The answers follow each question.

1. **Emboss budgets.** Emboss takes 1 to 4096 regions and at most 4096 profile segments in total
   (`crates/feature-plastic/src/emboss.rs`). A hexagon uses six segments, so the real ceiling is far
   below 4096 hexagons. The tool should state the expected segment count before the user reaches
   Emboss. What counts do real honeycomb rings reach?
   *Measured:* a 90 × 24 mm outline gives 137 cells and 822 segments, well inside the budget. Hexagons
   of size 1.2 over the same outline give 913 cells and 5478 segments, and Emboss refuses them with
   "profile geometry budget". The command returns `segments` so the count is known before Emboss.
2. **Picked-profile limit.** Picking profiles one by one is capped at 128 (`MAX_SELECTIONS` in
   `crates/doc/src/profile_refs.rs`), and #33081 reports a 133-cell ring that cannot be picked or
   saved. "All profiles" takes another path. Does the cells-only workflow avoid the cap through the
   UI, and does it save and reopen with more than 128 cells? This proposal does not raise the cap or
   claim to fix #33081.
   *Measured:* 137 and 145 cells emboss through "all profiles" and the design saves. Picking more
   than 128 cells one by one, and reopening the saved design, are not tested yet.
3. **The seam.** Emboss moves the wall's representation seam away from the profiles only when the
   whole footprint fits in the free angle (`turned_clear` in `emboss.rs`). A grid that covers the
   whole circumference does not close on itself: the pitch is not fitted. What does the user see when
   the outline is as wide as the circumference, and is the refusal clear?
   *Measured:* a 90 mm outline, almost the whole circumference, embosses with exactly the volume the
   formula predicts. A 100 mm outline, wider than the circumference, is **not refused**: Emboss
   succeeds, and the measured volume equals all 149 cells counted separately, although the cells at
   the two ends must overlap where the wrap meets itself. This looks like overlapping material that
   was not merged. It needs a check of the result, and is a question for Emboss, not for this
   command. The prototype does not change Emboss.
4. **Sketch size.** A sketch holds 20,000 curves and points by default (`crates/sketch/src/limits.rs`).
   The generator should check the planned output against that budget before it adds anything, and
   fail without a partial edit.
5. **Plane mismatch.** When the outline comes from another sketch (section 8, decision 1, option B),
   that sketch's plane must match. The first version refuses a mismatch instead of projecting.

## 8. Decisions for maintainers

1. **Where the outline lives.**
   - Option A: in the same sketch, as construction geometry. Construction curves are not profiles,
     so "all profiles" gives exactly the cells. The user draws everything in one sketch, which is the
     issue's workflow. The generator needs to read closed loops from construction curves, which the
     profile finder skips today.
   - Option B: in an earlier sketch on the same plane, with the cells in a cells-only sketch. Profile
     detection needs no change, but the user manages two sketches and the generator needs a
     cross-sketch reference with ordering and cycle checks.
   - Recommendation: option A, with the tool refusing outline loops that are not construction
     geometry rather than converting them silently.
   - The prototype uses option A without changing the profile finder: it runs the finder on a copy
     of the sketch with the construction flags swapped, and takes each found profile's outer loop.
     Normal curves are not read as the outline, and a sketch without a closed construction loop is
     refused.
2. **Scope of the first version.** Five regular shapes and whole cells only, as in section 2. Or
   also partial cells, Voronoi and custom cells now; the planner supports them, but their UI and
   regeneration rules would join this review.
3. **How the association is saved.** A generator record owned by the sketch, like a sketch pattern,
   with source references, expressions and generated-curve ownership. Or reuse of the sketch group
   record with a generator attached. The exact record goes to its own review with the pending format
   file.
4. **Names.** The tool name in the sketch (**Cell Grid** like the solid tool, or another name), the
   detach action's name (**Detach**, or **Ungroup** to match sketch groups), and the command ids.
5. **Coordination with #23011.** Both serve Cell Grid users with cylinders, and #23011 also changes
   the planner's entry points in `crates/feature-cell-grid/src/route.rs`. The sketch tool only calls
   the planner, so the overlap should be small. Should this work wait for #23011 to land, or go
   first?

## 9. Testing

Tests go in the existing area suites, not new per-feature files.

1. Planner to sketch: each of the five shapes gives exact lines, arcs and circles, closed profiles,
   the expected count, and an area that matches the planner's.
2. Keep-outs and margin stay empty. The outline never becomes an extra profile. An open or invalid
   outline and invalid settings fail with no partial edit.
3. Editing size, web, angle, anchor or the outline regenerates the cells. Surviving cells keep their
   ids. "All profiles" picks up new cells; a picked subset does not move to other cells. Save and
   reopen, parameter rename, undo and redo, and a deleted outline.
4. Detach leaves plain editable curves and stops regeneration; undo restores the association.
5. Square cells cut into a plate remove `count × size² × depth`. Circles and hexagons cut the volume
   the planner's areas predict.
6. Hexagon and circle cells emboss and deboss a cylinder from a tangent sketch, including across the
   seam and on a cup, with the radial volume change `A × |r_new² − r²| / (2r)`.
7. More than 128 generated cells go through the UI workflow into Emboss, then save and reopen.
8. An outline wider than the free angle, a footprint over an end cap, and an unsuitable target fail
   clearly and leave the design unchanged.
9. UI scenarios: generate, finish, Emboss; generate, finish, Extrude Cut; edit, cancel and undo.
   The implementation PRs carry 1280×720 screenshots and a small-window check.

## 10. Build stages

Once the decisions in section 8 are made:

1. The command and its schema, generating whole cells into a sketch from the planner, with no saved
   association (detached output only), and engine tests. *Prototyped:* `sketch.cell_grid` in
   `crates/engine/src/cmd/sketch_cell_grid.rs`, with tests in
   `crates/engine/tests/unit/cmd/cell_grid_tests.rs` for an Extrude Cut with a keep-out, an Emboss
   and Deboss of hexagons on a cylinder, and refusals. Settings are plain numbers, not expressions.
   `clip`, `keepout_clip`, `snap_inset`, Voronoi and sketched cells are refused as not supported yet.
2. The saved association: regeneration, identity, detach, the pending format file and its tests.
3. The sketch tool form, preview and UI scenarios, with screenshots.
4. The Emboss and Extrude Cut acceptance cases from section 9.

Each stage is its own PR and links #33160.
