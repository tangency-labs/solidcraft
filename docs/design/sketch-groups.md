# Sketch groups: a set of sketch geometry that keeps its shape

Status: built for #4069 and the DXF case in #22102, in pull request #22726. The steps at the end
are how the work can be reviewed in parts.

## What the user gets

Select some sketch geometry and choose **Make Group**. The selection becomes one group. Its
curves keep their shape relative to each other, and the group as a whole can still move and turn.
The user then places the group with ordinary constraints, for example:

- **Position:** coincident between the group's origin, or any of its points, and other geometry.
- **Turn:** parallel, perpendicular or an angle between the group's axis, or any of its lines, and
  other geometry.
- **Size:** with **Scale: Free**, one length dimension sets the group's size and its proportions
  stay as they are.

A rigid group has 3 degrees of freedom (x, y, angle); a scale-free group has 4. When the
constraints take all of them, the group turns black like any fully constrained geometry. Dragging
any member moves the whole group rigidly.

**Insert DXF** and **Insert SVG** get an **Insert as group** checkbox. With it, the inserted
profile arrives as one group: no auto-constraining and no constraining point by point. For the
first case in #4069, a dovetail placed along an angled centre line, the user needs two
constraints: one coincident and one parallel.

**Ungroup** turns a group back into plain geometry. The constraints that held inside it
come back where they still hold. A turned or resized group can leave some that don't: those are
removed, and Ungroup reports them.

**Edit Group Contents** opens a group to change its curves in place without ungrouping it, and **Close
Group** keeps the new shape in the same group (see "Editing a group in place"). Outside Edit
Contents a group is picked whole: a click on any of its curves selects the group, never one curve
of it.

## Name

The user-facing name is **group** (Make Group, Group Properties, Edit Group Contents, Close Group,
Ungroup). It is the word people look for, and it reads plainly to someone who has not used other
CAD tools. This proposal first said "block", the drafting term other CAD programs use and the word
in #22102, and the review chose "group".

"Group" already names three other things, so labels say which group where it could be read either
way:

- Browser and timeline folders (the glossary's *group*): New Group, Rename Group and Ungroup in
  the Browser and the timeline. A sketch group's own commands appear only in a sketch: in its
  tools, on its curves, and on a sketch group's glyph and Browser row.
- The Rigid Group joint.
- The Equal and Parallel links between sketch curves, which their command calls a "constraint
  group" (Unlink Curve From Constraint Group). That label keeps "Constraint" in it.

The glossary has a *sketch group* entry. A group here is not a shared definition with instances:
copies are independent (see phase 5 under "Phases").

## How it is stored

A group is an id-keyed object on the sketch, like `Sketch.patterns`
(`crates/sketch/src/model.rs:876`, `crates/sketch/src/pattern.rs:77`). It is **not** a new
`ConstraintKind`:

```rust
pub struct SketchGroup {
    pub id: String,              // "k1", from Sketch::fresh
    pub name: Option<String>,
    pub curves: Vec<String>,     // member curve ids
    pub axis: String,            // id of the group's own construction line (origin → +x)
    pub scale: GroupScale,       // Fixed | Free
    pub length: f64,             // the axis length when the shape was captured (L0)
    /// Each member point: its id and its place in the group's frame, (u, v) in units of L0.
    pub points: Vec<(String, [f64; 2])>,
    /// Each member circle or ellipse: its id and its radii at capture, in units of L0.
    pub radii: Vec<(String, f64)>,
    /// The constraints wholly inside the group, kept but not solved while it exists.
    pub held: Vec<String>,
    /// Whether the held constraints and dimensions are drawn while the group is closed.
    pub show_held: bool,         // saved only when true
}
// Sketch gains
#[serde(default, skip_serializing_if = "Vec::is_empty")]
pub groups: Vec<SketchGroup>,
```

Why a field and not a constraint kind:

- **Ids survive edits.** Members are kept by id, so they survive index shifts. A group is pruned the
  same way patterns are when members go (`pattern.rs:319-347`, called from `remove_curves`,
  `model.rs:2626`). A constraint that holds a list of indices would be dropped whole by `remap`
  (`model.rs:715-801`) as soon as one member was deleted.
- **Older releases still open the sketch.** An older release reading an unknown `ConstraintKind`
  tag turns the whole sketch feature into a `NewerFileFeature` placeholder
  (`crates/doc/src/newer_file.rs`). An unknown `#[serde(default)]` field is kept and written
  back, so the sketch opens and only the rigidity is missing.
- **Redundancy marks stay where they belong.** The solver groups that come from a sketch group
  are not user constraints, so `group_constraint` maps them to `None`
  (`crates/sketch/src/redundancy.rs:35`). A redundancy mark then never names the group itself.

### The frame: the group's own axis line

The pose (x, y, angle, and scale when free) lives in two ordinary points: the start and end of
one **construction line** that Make Group adds. It is drawn dashed in the group's colour. Its
start is the **group origin**.

- **No new kind of unknown.** The solver's unknowns stay point coordinates and radii
  (`solver.rs:163-239`). The rank and floating-pin code, which assumes width-2 point units, is
  unchanged.
- **Something obvious to constrain.** Coincident on the origin places the group. Parallel or an
  angle on the axis turns it. In Free scale, a length dimension on the axis sizes it.
- **Members can come and go.** The frame never depends on which members remain, so deleting
  members never re-anchors the group.
- **Older releases see a plain construction line.**

Where the axis goes by default:

- **Make Group:** the origin goes at the selection's bounding-box centre and the axis runs along
  sketch +X. L0 is half the box diagonal, rounded to a tidy number. With a point selected, the
  origin goes on that point.
- **Insert as group:** the origin goes at the dialog's "Place by" anchor, and the axis follows the
  Angle field.

## Solving

### Equations

In `build_groups` (`solver.rs:2786`), each sketch group adds its rows right after the curves' own
relations (`Closure`, `Arc`). With O and X the axis ends, d = X − O and n = perp(d):

| Group | Rows | Reads |
|---|---|---|
| `Frame { p, o, x, u, v }`, one per member point | `P − O − u·d − v·n = 0` (2 rows) | P, O, X |
| `FrameLength { o, x, l0 }`, Fixed only | `\|d\| − L0 = 0` (1 row) | O, X |
| `FrameRadius { r, o, x, k }`, per member circle or ellipse radius | Fixed: `r − k·L0 = 0`; Free: `r − k·\|d\| = 0` | r, O, X |

- **Counts.** N member points give 2N + 4 variables (2N + 1 radii) and 2N (+1) rows, so a rigid
  group has 3 degrees of freedom and a free one 4. That is what #4069 asks for, and it comes
  from the ordinary Jacobian rank (`solver.rs:4107-4120`).
- **Floating pin still works.** The rows depend only on point differences, so the `Pin::Floating`
  analysis still holds.
- **Members are covered whatever they are.** Arcs keep `Group::Arc` (|b−c| = |a−c|), which the
  frame rows already satisfy. Spline fit points, control points and handles, and ellipse axis
  points, are all points, so they are covered. Knots, weights and conic `rho` are constants.
- **Seeds stay local.** Keep one row group per member point, not one group for the whole set.
  With per-point groups, `pinned()` (`solver.rs:2035-2146`) fixes each member once O and X are
  known, and redundancy is judged point by point. One monolithic group would have dense rows,
  O(N²) finite differences and nothing to pin.

### Constraints inside a group

A constraint whose every point and curve is a member is **held**: it stays in the sketch, is
listed in `SketchGroup::held`, and `build_groups` skips it while the group exists. Held
constraints are released by Ungroup, by Group Properties when a member goes, and by a copy of
part of a group:

- A Free group's held dimensions that are plain numbers (no parameter) are first scaled by how
  much the group grew, |d| / L0.
- Each held constraint that holds where the geometry is now drives again.
- Each one that doesn't is removed and reported as `dropped`. These are the ones that depend on
  the old orientation after a turn (horizontal, vertical, a line angle, a distance along X or Y),
  and the parameter-driven dimensions after a resize.

So Ungroup always leaves a solved sketch. A held constraint can't be changed while it is
held: Toggle Driven refuses it, and so does a parameter change when the parameter drives only
held dimensions.

Without this, every coincident, horizontal or dimension inside an imported or hand-drawn
profile would turn redundant the moment the group exists, and the sketch would fill with
redundancy marks.

Held constraints are hidden by default, and drawn faded when the group shows them
(`show_held`). Either way they can't be selected and can't be edited until the group is opened
with Edit Group Contents or ungrouped.

There is one exception. In **Free** scale, a driving length dimension between members is
allowed after Make Group. It sets the size and takes the fourth freedom, which is the "a separate
single linear dimension" case in #4069. A second such dimension is refused through the existing
over-constraint check (`crates/engine/src/cmd/sketch.rs:3272-3296`), because it changes no DOF and
its residual is not zero.

Constraints between a member and outside geometry stay driving: they are what places the group.

Any other constraint wholly inside a closed group is refused, whichever command adds it (or makes
a driven dimension driving): "`k12` would lie wholly inside group Dovetail, which keeps its shape:
open the group with Edit Group Contents to change its shape". The check is one place, after the edit in
`edit_solved` (`cmd/sketch_group.rs`, `refuse_inside_closed`), and looks only at the constraints
the edit added or made driving. A Fix, a driven (reference) dimension and a free group's length
dimension are not refused.

### Over-constraint and the refusals that come for free

- **A rigid group.** A length or distance between two members is refused, as above: one that
  disagrees with the shape would also over-constrain the sketch. A dimension added with
  `if_redundant: "driven"` is placed as a driven (reference) dimension instead, measuring the
  group.
- **A free group collapsed.** A free group has no length row, so a constraint that brings its
  axis ends together would stack its members on the origin. Such a constraint is refused, as any
  edit that shrinks a curve to a point is, and the message names the group.
- **Make Group on geometry the outside already pins.** Two fixed members can't both move, but the
  group holds them where they are, so nothing changes and the group reports the DOF that is left.
  Make Group never moves geometry. It captures (u, v) from the current solved positions.
- **`Sketch::has_size`** (`model.rs:1758`) counts a Fixed group as a size, so the first-dimension
  auto-scale doesn't scale the sketch around a rigid group.

### Dragging

Dragging uses the held solve (`crates/engine/src/cmd/sketch_drag.rs`). The frame rows are exact,
so grabbing any member moves the group rigidly with no extra code. `Sketch::coupled`
(`model.rs:2030`) and the cursor fallback's component union have to include the group's points,
so the whole group is treated as one component.

The cursor fallback refuses components over 400 variables (`cursor.rs:15`). Large groups (a DXF
profile of a few hundred points) then rely on the held solve alone, which is acceptable.

### Constructive seeding (phase 4)

The seed reader (`loci.rs:816-1080`) ignores unknown kinds, so phase 1 leaves group rows to
Levenberg–Marquardt. That is cheap: the shape already holds at the start, and LM only has to find
the pose. Exact placement comes later:

- **Propagation.** A `Tie::Frame { p, o, x, u, v }` places P as soon as O and X are placed, in the
  same way `Tie::Midpoint` works (`loci.rs:1279`). Like a midpoint it also works backwards: P and
  one end of the axis place the other end, unless P is within 1 % of the axis length of that end.
- **Radii.** A Fixed group's member circles and ellipses are seeded at k·L0 with the dimensioned
  radii; a Free group's at k·|d| once the seed has placed O and X.
- **Rigid clusters.** A Fixed group adds `Rel::Dist(O, X, L0)`, so O–X starts as a pair cluster in
  `Graph::build` (`decompose.rs:557-634`) and the frame ties grow it. `pair()` (`decompose.rs:845`)
  then lands it exactly on two shared ground points.
- **Free groups** would need a `Frame::Similar` cluster. Until then they stay with LM unless a
  length on the axis makes them rigid, or the seed places two of their points (O and a member,
  or X and a member).

The seed is checked automatically, because in tests every solve also runs without the seed and
must give the same status and DOF (`solver.rs:2839-2857`).

### Size: members left out of the solve (phase 4b)

With every member point in the solve, an unplaced group is one connected group of 2N + 4
unknowns. The solver takes at most `MAX_COMPONENT_VARS` (4000) in one group, so a group of more
than about 2000 points could not be solved unless both axis ends were fixed, and the Full
analysis of an unpinned group ran a dense RREF on about 2N columns (1 ms at 300 points, 9.5 ms
at 1000).

`crates/sketch/src/carried.rs` leaves out of the solve every member that only its own group's
rows read:

- **Which.** A member point is left out when the only rows that read it are its own two frame
  rows: no driving constraint names it, no other group lists it, it is no axis end, and it is not
  held (a dragged point is a constant, so its frame rows stay in and the drag moves the axis). A
  member radius is left out when only its `FrameRadius` row reads it. An `Arc` or `Closure` row
  whose points are all left out of one group goes with them: a group keeps its shape up to a
  similarity, which keeps both, so the row is a combination of their frame rows. Leaving one out
  can make another row read nothing left in, so the choice runs to a fixpoint (each unknown is
  closed once).
- **Placed after the solve.** The left-out points and radii are put where the solved axis puts
  them, `P = O + u·d + v·perp(d)` and `r = k·L0` or `k·|d|`, and the left-out arc rows are
  checked there. The constructive seed leaves their frame ties out too
  (`loci::read_leaving_out`): it would only place them where the solve puts them anyway.
- **The analysis, on the smaller group.** A left-out point's two rows are the only ones that
  read its columns, with the identity there, so the rank rises by exactly two for it (one for a
  radius): it adds no freedom. It is determined when every null vector of the rows left in moves
  it by nothing, read on the axis ends' columns (`linalg::Reduced::null_on`, on the reduction the
  rank analysis made), and, as for other unknowns, a short step along the freedoms (`Nearby`) is
  checked too: a member at the point a group turns about is determined. A redundant constraint is
  redundant with or without the left-out rows (rows that alone read their columns never take part
  in a combination of other rows), but the checks that are capped at `MAX_REDUNDANCY_VARS` (400)
  unknowns per group, the redundancy check and `Nearby`, now run on the group the members leave
  behind: a group of 200 to 1000 points that kept in was past the cap is now checked, so a
  constraint on it can be reported redundant where it was not before. `determined_by`, which
  explains a redundant constraint, reads the same reduced rows (`carried::carry`), so it names
  what the solve found.
- **Least motion kept.** LM damps a step by how far it moves the unknowns. Left out, the members
  would no longer weigh on a move of the axis, and an unplaced group dragged by one member would
  swing about its axis. Each group adds a row-less `Group::Carried` on its axis ends that adds to
  LM's damped matrix the quadratic form of its members' moves, `Σ|(1 − w)·δO + w·δX|²` with
  `w = u + iv` (plus `Σk²·(d̂·δd)²` for a free group's radii), at `λ/(1 + λ)`, the weight a member
  kept in the solve took. Determined results agree with the solve that keeps the members to its
  tolerance; where freedoms are left the two iterations take slightly different paths (a group
  moved 11 mm onto the origin turns by 2° either way, and the turns differ by 3e-5 rad).
- **Precision.** An axis end off by ε puts a member off by up to `reach`·ε, `reach` being the
  largest `|1 − w| + |w|` of the group's left-out points. A component that places left-out
  members is iterated up to three more times (`polish`), until its residual is a hundredth of the
  usual tolerance divided by `reach`, but not below 64 units in the last place of its largest
  coordinate, and within the solve's numeric budget.

A group whose members other constraints also hold keeps those members in its group, so more than
about 2000 of them can still make a group too large to solve; `SolveReport::oversized_group`
then says so. In this crate's tests every solve of a sketch with groups (up to 1000 points) is
repeated with the members kept in, and must give the same status, conflicts and turned-over
constraints; when solved, the same freedoms and positions where fully determined; and the same
determined and redundant flags where the kept-in solve ran its capped checks
(`assert_same_as_whole`).

## Commands

These are ordinary engine commands with I/O schemas, so MCP, scripting and undo come with them
(`crates/engine/src/cmd/mod.rs:629`, `schema/unconverted.txt` only shrinks).

| Command | Params | Reply |
|---|---|---|
| `sketch.group.make` | `sketch`, `curves: [id]` (or from the selection), `scale?: "fixed" \| "free"` (default fixed), `origin?: point id`, `name?`, `show_constraints?: bool` (default false) | `group` id, `axis` line id, `origin` point id, `held: [constraint id]`, `dof` |
| `sketch.group.ungroup` | `sketch`, `group` | `curves`, `restored: [constraint id]` |
| `sketch.group.properties` | `sketch`, `group`, `scale?`, `name?`, `add?: [curve id]`, `remove?: [curve id]`, `show_constraints?: bool` | as `sketch.group.make` |
| `sketch.group.open` ("Edit Group Contents") | `sketch`, `group` | `group`, `restored`, `dropped`, `closed?` (the group that was open before) |
| `sketch.group.close` ("Close Group") | `sketch`, `group?` (default the open one) | `group`, `held`, `added`, `left_out?`, `removed?`, `dof` |

`sketch.group.properties` re-captures (u, v) from the current shape. In the UI it is reached by
**Group Properties**; it is refused while the group is open. `show_constraints` given alone changes
nothing else, so it is allowed on an open group too; it only matters once the group is closed.

How each existing command treats a group member:

- **`sketch.delete`** (`sketch.rs:5124`):
  - Deleting a member removes it from the group.
  - Deleting the axis line, or giving the group's id, ungroups it first.
  - Deleting the last member deletes the group and its axis.
- **Trim, Extend, Break, Fillet, Chamfer, Offset** refuse a member of a closed group. They go
  through `curve_by_id` (`sketch_modify.rs:206-229`), which already refuses links and offset
  outputs. The message is: "`l12` is part of group Dovetail, which keeps its shape: open it with
  Edit Group Contents to change it." While the group is open they take its members.
- **Move/Copy, Transform, Scale** (`sketch_modify.rs:4836`, `:5130`):
  - Picking any member moves the whole group once, the way text does (`sketch_modify.rs:4904-4917`).
    A member of the open group moves on its own.
  - The move goes to O and X, and the solve carries the members.
  - Scale on a Fixed group changes L0. That is the only way to resize a rigid group, and it is
    undoable.
- **Clipboard** (`cmd/sketch_clipboard.rs:272`, `:487`):
  - Copying a whole group pastes a new, independent group.
  - Copying only part of a group pastes plain geometry.
- **AutoConstrain** (`sketch_constraints.rs:217-309`) skips constraints whose entities are all
  members. Left alone, a horizontal on a group line would lock the group's turn and a DistanceX
  would pin its position.
- **Pattern** of a whole group: `sketch.pattern.rectangular` and `sketch.pattern.circular` copy closed
  groups into one copy group per instance, driven only through the two endpoints of each copy
  group's axis so every member stays eligible for `carried::carry`, and editing the seed group
  updates every copy. A group can also carry sketch patterns inside it (`SketchGroup::patterns`):
  naming any curve of a pattern brings the whole pattern into the group, holding its relations
  while the group is closed and rotating or scaling them with the group (#38115).

## Editing a group in place (Edit Group Contents)

A group can be opened to change its curves without ungrouping it. Opening and closing are commands
of their own (`sketch.group.open`, `sketch.group.close`), so each is one undo step, and every edit
made while the group is open is its own step.

### Opening

`Sketch::open_group` (`crates/sketch/src/group.rs`):

- **Held constraints drive again** where they hold: a free group's plain dimensions are first scaled
  to its size. A held direction of a member line in the sketch (Horizontal, Vertical, a line angle
  with a plain value) that no longer holds because the group turned becomes the same direction
  relative to the axis, as the line lies now: Parallel or Perpendicular to the axis, or an angle to
  it. It keeps its id, and is held in that form when the group closes. The others that no longer
  hold (a resized group's parameter-driven dimensions, a turned group's distances along X or Y) are
  removed and reported as `dropped`; the UI says so in the status line. The group keeps no `held`
  list while it is open.
- **The frame leaves the solve.** `frame_rows` skips an open group, so its members move freely.
- **Everything outside stays still.** `Sketch::open_contents` says which points and curves are the
  group's contents: its members, its own points, and every curve and point made since it opened.
  `locked_points` locks every other point, the axis ends included, and the solver's layout keeps
  every other radius, so a constraint from outside onto the axis or a member cannot move the group,
  and an edit inside it cannot move anything outside it. A point shared by a member and an outside
  curve is locked too: an ellipse member whose axis lines (which share its centre and major point)
  are not members cannot move while the group is open, nor a member line joined end to end with an
  outside one at a shared point.
- **Nothing outside changes either.** Every sketch edit runs through one guard
  (`sketch_group::GroupGuard`, in `edit_solved` and in a sheet sketch's `edit_sheet`). While a group
  is open it refuses an edit that changes, moves, removes or puts in a group any curve or point
  outside the contents, the axis included, or that adds, changes or removes a constraint naming
  nothing inside the group or naming its axis (`Sketch::outside_change`): "`l6` is outside group
  Dovetail, which is open for editing its contents: close the group first". Deleting the axis is
  refused the same way. Commands that only read outside geometry as a reference are taken: a
  dimension or a coincident from a member onto outside geometry, a mirror of members across an
  outside line, a copy of an outside curve (the copy is new, and joins the group).
- **What it remembers** (`SketchGroup::open: GroupOpen`): the constraints wholly inside it that
  drove when it opened (`driving`, a free group's size), the curves and points outside it
  (`outside`, `points`), and its own points (`own`).
- **One group is open at a time.** Opening another one closes the open one first.

While a group is open every sketch tool works on its members: trim, fillet, dimensions, dragging a
single point, new curves, deleting members. `group_refusal` and the held-constraint refusals pass
an open group, Move/Copy moves its members on their own, AutoConstrain adds only relations among
its contents, and an open group that loses every member stays until it closes.

### Closing

`Sketch::close_group` captures the new shape into the same group:

- **Members:** the members still there, then every curve not in `outside` (and not the axis), in
  sketch order. A curve that can't be a member (a projection, an offset output, a pattern spanning
  outside the group, text on a path outside the group) stays in the sketch outside the group and is
  reported as `left_out`, and the UI says so;
  the curves of a group made while it was open stay that group's and are not reported. Splines
  bring their guide lines. A point on no curve made while it was open joins as a member on its own
  (`SketchGroup::loose`). A group left with no curve goes with its axis.
- **The frame:** (u, v) and radii are captured from where the curves are now, relative to the axis,
  which did not move. A fixed group's L0 stays the axis length.
- **Held again:** every constraint wholly inside the group, except those in `driving`. Inside means
  every point and curve it names is a member, a member's point or the axis, and one of them a
  member: a relation between a member and the axis is held too, while one on the axis alone (a
  placing horizontal) is not.
- **Outside constraints** onto the axis or member points are left as they are; they held while the
  group was open, so the closed group is placed as before.

### Open state: saved, and closed on leaving

The open state lives in the sketch (`SketchGroup::open`), so undo and redo restore it with the rest
of the design, and it is saved with the design when the design is saved while the sketch is edited.
That keeps every file consistent: an open group holds nothing and its contents are where they were
drawn. It never outlives the sketch's edit:

- **Leaving the sketch** closes it. The one place that makes sure, whatever ended the edit (Finish,
  Finish with AutoConstrain, a sheet sketch's Finish, an undo or a redo that left the sketch), is
  `Session::execute`: after every outermost command, `sketch_group::close_unedited` closes the
  groups open in any model or drawing sketch not being edited, in that command's step.
  `finish_model_edit` also closes the group first, so a folded edit's step holds the closed group,
  and the history steps a finished edit leaves (`complete_edit_step`, and the redo steps of
  `finish_edit_history`) are closed too.
- **Opening a design** closes it (`format.rs` `decode`, beside the other load-time repairs), in the
  model's sketches and in drawings' sketches: no sketch is edited in a design just opened. There it
  closes with the members the file lists (`close_open_groups_as_saved`), so stale or hostile `open`
  data cannot pull other curves into the group.

A session-only state was the alternative. It would need a capture on every save, autosave and crash
report; a design written without it would reopen with its open group's old shape and empty `held`
list, and lose the edits. The last release ignores groups entirely and makes every held constraint
drive, which is what an open group already does, so saving the state costs older releases nothing.

### Members are locked outside Edit Group Contents

- **Picking:** a click on a member curve or a member point of a closed group selects all its
  members, as the glyph and the Browser row do (`sketch_group_tree::whole_groups`, applied in
  `viewport::select`, which also serves Select Other). Dragging a member moves the whole group, as
  the solver's frame rows always did.
- **References:** a running tool (Coincident, Dimension, a drawing tool) and a dialog's inputs pick
  a member's point or curve on its own, as a reference to geometry outside the group. A constraint
  made that way wholly inside the group, or between a member and the group's axis, is refused (see
  "Constraints inside a group").
- **Copy and Paste** of an open group's curves paste a group that holds what the open group will
  hold when it closes.
- **Box selection:** a closed group is taken whole or not at all. A window or a lasso takes it when
  it takes every one of its shown curves; a crossing box takes it when it touches any of its curves
  or points (`sketch_group_tree::box_groups`). An open group's curves are boxed one by one.
- **Held constraints and dimensions** can't be picked, boxed or edited in place outside Edit
  Contents; a double-click on a held dimension says which group holds it.

### UI

- **Edit Group Contents** sits in the group's menus (a member's right-click, the glyph's and the Browser
  row's), and a double-click on a member of a closed group opens it. A double-click on the glyph or
  the row opens Group Properties on a closed group and nothing on an open one. While the group is open
  the item is **Close Group**, and Group Properties is off.
- `sketch.inspect` reports a point as `fixed` only when it is fixed in the sketch, not when an open
  group holds it still.
- **While open:** the Sketch Palette starts with "Editing group *name*" and a **Close Group**
  button; the group's contents are drawn in the group colour and the rest of the sketch in the
  colour of a sketch not being edited.

## Insert as group (#22102)

- **Param.** `sketch.insert_dxf` and `sketch.insert_svg` (`insert()` in
  `crates/engine/src/cmd/sketch_import.rs`) get `group?: bool`. With it, the inserted curves go
  through the same code as `sketch.group.make` (`Sketch::make_group_at`, which `make_group` shares),
  with Fixed scale, the origin at the placement anchor (where `at` puts the file's origin, or the
  drawing's middle with `align: "center"`; with `size_from: "viewbox"` as well, the sheet's
  middle, not the drawing's) and the axis along the insert angle, half the drawing's diagonal
  long (rounded), however far the file origin is from the drawing. The reply's `group` gives the
  group's id, axis and origin. Making the group looks every curve up once, so a 20,000-curve
  drawing takes no per-curve search of the sketch.
- **Text.** The drawing's text joins the group with its curves (a drawing with only text also makes
  a group).
- **With `fixed`.** `group: true, fixed: true` fixes only the axis: two Fix constraints on its
  ends, plus one on any point the drawing adds outside every curve (a DXF `POINT`). With the
  axis length row the two Fixes are one row more than a rigid group's 3 degrees of freedom, but
  no Fix is wholly redundant, so none is reported; a group later made Free is held exactly.
  Ungrouping such a group leaves its curves free and only the leftover axis line fixed.
- **Size.** A drawing of any size comes in as an unfixed group: its members follow the axis
  outside the solver (see "Size: members left out of the solve").
- **Dialog.** `crates/ui-egui/src/dialogs_insert_drawing.rs` gets an **Insert as group** row after
  Angle, held on `Place` while the window is open and sent by `commands()`. The live preview is
  the drawing alone (`preview_placement` leaves `group` out): the axis takes its length from the
  placed size, which the scale-1 preview import does not have.
- **Phase 5:** one group per DXF `BLOCK`. The DXF reader flattens blocks today
  (`crates/io/src/dxf.rs:3`, `:1334`), so `io` would first have to say which DXF block each piece
  came from.

## UI

- **Ribbon:** Make Group in `SKETCH › CONSTRAIN` (`crates/ui-egui/src/workspace.rs:750-764`) and
  Modify, with a `c_group` icon (an original master in `crates/look/icons/design/svg/model/`, with
  an attribution row).
- **Right-click on a member:** Group Properties, Edit Group Contents (Close Group while open), Select Group
  (selects every member), Show Constraints and Dimensions (Hide … while they show: it sends
  `sketch.group.properties {group, show_constraints}`) and Ungroup.
  They sit in `sketch_entity_items` (`context_menu.rs:1805`) beside Edit Sketch Pattern and
  Explode Text. Two or more curves in no group offer Make Group instead, just before Merge Lines.
- **Browser:** each group is a row under its sketch, the way patterns and projections are listed
  (`sketch_pattern_tree.rs`, `sketch_link_tree.rs`, hooked in at `browser.rs:3035`).
  - Click selects the members.
  - Double-click opens Group Properties.
  - Right-click opens the group's menu: Group Properties, Edit Group Contents, Select Group, Show (or Hide)
    Constraints and Dimensions, Ungroup and Delete Group.
  - Delete after a click deletes the group with its members and its axis, as Delete Group does,
    in one undoable step. Ungroup is only the menu item. Delete Group on a group open for
    Edit Group Contents closes it first, so the curves drawn in it are deleted with it.
- **Canvas:**
  - One group glyph near the origin. `glyph_constraints` already collapses a pattern to one glyph
    (`sketch_tools.rs:2514`).
  - The glyph is picked like a constraint glyph (`viewport.rs`, `sketch_group_glyph_at`): dimension
    text, constraint glyphs and midpoints win over it, and it follows the pick filter for
    constraints. A click selects the members, as the Browser row does, so Delete then deletes the
    group; a right-click opens the row's menu; a double-click opens Group Properties. A click on the
    glyph never falls through to the geometry under it.
  - Members and the axis drawn in the group colour (theme token `sketch_group`) while they are not
    fully constrained; once fully constrained they take the fully constrained colour like any
    other geometry. A light outline shows while the pointer is over a member or the glyph.
  - Held constraints and dimensions hidden by default: a closed group shows its curves, axis and
    glyph only, and a hidden constraint is not drawn, hovered or picked and takes no glyph slot.
    With the group's Show Constraints and Dimensions on, they are drawn faded, and not picked.
    An open group's constraints drive and always show. Show Dimensions on a finished sketch
    leaves the hidden ones out too.
- **Make Group and Group Properties windows:** Name, Scale, and a **Show constraints and dimensions**
  checkbox (off on a new group; Insert as group makes its groups with it off).
  - A click on a member selects the whole group; a double-click opens Edit Group Contents.
- **Strings:** new keys in `assets/locales/pending/sketch-groups.json` (the required locales) and a
  glossary entry for *group*.

## Design format

`crates/doc/src/format/v78/sketch-groups.rs` holds a `//!` note only, with no `step`. It
records what each side of the change sees:

- **What is saved:** `groups` on the sketch, plus one construction line per group, and `open` on
  a group saved while it was open for Edit Group Contents (closed again when the design opens).
  `show_held` is saved only when true; older releases ignore it.
- **Older designs:** they have no groups, so nothing changes for them.
- **The last release opening a new design:** it keeps `groups` and writes it back, but doesn't
  solve it. There every held constraint drives. A group that was turned or resized conflicts with
  its held constraints, so that sketch fails to solve until they are fixed.

## Tests (in existing area files)

| What | File |
|---|---|
| Frame rows, DOF 3/4, held constraints, Free + one length, refusal of a second length | `crates/sketch/src/tests.rs` (beside the pattern tests at 2565-2744), `crates/sketch/tests/analysis_levels.rs` |
| Redundancy never names the group; held constraints restored on ungroup | `crates/sketch/src/redundancy_tests.rs`, `crates/engine/tests/unit/cmd/sketch_redundant_tests.rs` |
| Drag one member, the group moves rigidly; cursor fallback component | `crates/sketch/src/least_motion_tests.rs`, `crates/engine/src/cmd/sketch_drag_live_tests.rs` |
| Commands, refusals, delete/prune, move as a unit, clipboard | `crates/engine/src/cmd/sketch_constraints_tests.rs`, `sketch_pattern_tests.rs` (as the model for the prune tests) |
| Insert as group | the existing insert tests beside `sketch_import.rs` |
| A 300-point group solves within the existing budget | `crates/engine/tests/unit/cmd/sketch_perf_tests.rs` |
| Hostile params (empty lists, unknown ids, an axis as a member, NaN origin) never panic | the existing `hostile_params_never_panic` coverage |
| Seed: frame ties, rigid pair cluster | `crates/sketch/src/construct_tests.rs`, `decompose_tests.rs` |
| Edit Group Contents: open, edit, close; curves joining and leaving; a free group; undo and redo; leaving the sketch and opening a design with a group open; refusals | `crates/sketch/src/tests.rs`, `crates/engine/src/cmd/sketch_constraints_tests.rs` |
| A group picked whole by a click and a box; member points picked by a constraint tool; Edit Group Contents from each menu, a double-click and the palette's Close Group | `crates/ui-egui/src/sketch_modify_ui_tests.rs` |

## Phases (one PR each, one topic each)

1. **Model and commands.** `SketchGroup`, the frame rows, held constraints, `sketch.group.make` and
   `sketch.group.ungroup`, the delete, prune, refuse and move rules, the format note, tests. This
   is the PR that sets the format and API shape, so it gets the design review. It is usable over
   MCP before any UI exists.
2. **UI.** Ribbon, right-click, Browser rows, the glyph, member colour, held-constraint fading,
   `sketch.group.properties`, strings, the icon. Wait for, or coordinate with, the glyph refactor in
   #18276, which moves `sketch_tools.rs` glyph code into `constraint_glyphs/`.
3. **Insert as group** for DXF and SVG, with the dialog row. This closes #22102.
4. **Exact seeding** and the large-group performance budget.
   - **4b.** Members nothing else reads are left out of the solve, so a group of any size solves
     and drags without being fixed.
   - **4c.** Editing a group in place (Edit Group Contents and Close Group), and members locked outside
     it (see "Editing a group in place").
5. **Later:**
   - one group per DXF `BLOCK`
   - shared definitions with linked instances, if wanted, as a separate proposal

## Decisions

1. **Name:** *group*. *Group* collides with the glossary's Browser and timeline folders and with
   the Rigid Group joint.
2. **Default scale:** **Fixed**, with Free one click away. #4069 asks for free scale and #22102
   for a fixed shape.
3. **Constraints inside a group:** kept while the group exists, hidden or, per group, faded, and restored by Ungroup
   Group where they still hold (see "Constraints inside a group"). Removing them at Make Group
   would lose dimensions inside the group that parameters drive.
4. **The axis line:** always shown and pickable, because it is the most direct way to place the
   group.
