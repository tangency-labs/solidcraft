# Drawing-owned sheet sketches: records, solving and command lifecycle

W38a [#7082][issue] stores and edits sheet-owned sketches through the existing
embedded-drawing receiver and shared sketch store. R1 adds records, R2 read-only
solving and atomic edits, R3 composes the shared store, and R4 connects a bounded
command lifecycle. Later increments extend that same receiver and solver.

Saved solid fills and hatch-pattern snapshots extend this receiver in
[Fills and hatch patterns on a sheet](drawing-sketch-fills.md).

## Current integration source — 2 November 2026

The local integration starts from `drawings` at `d5fd14135f0e220b45171010722a0064683c63f1`,
with the actual delivered K receiver and shared store, current drawing views,
dimensions, balloons and revisions, and merged font/text records retained. It
reconciles published R17 and its paper-input/compound-history corrections with
those current sources. The native/browser workspace scaffold is present;
sheet-sketch canvas painting, picking, pointer routing and editor acceptance
remain unfinished. No second sketcher, command registry or UI host is introduced.

The integration keeps one canonical model/sheet `sketch.cancel`, including the
current model-entry/history checks. Sheet deletion now counts authored sketches
among the sheet's contents and requires finishing or cancelling an active sketch
before deleting its owner. Sketch ids come from the session's seeded id source
and avoid every drawing object held in current or retained undo/redo records.

This is integration source, not a new validation or completion claim. Current
source tests, full repository CI and native/browser acceptance must be reported
separately from the historical R1–R17 results. References below to pending
K/store/locale imports describe those earlier increment checkpoints, not missing
prerequisites in this current receiver.

## Stored meaning

`Drawing.sketches` contains `Arc<SheetSketch>` records. A record has `id`, `sheet`,
`name` and the existing `solidcraft_sketch::Sketch` payload. Its id belongs to the
same drawing-wide namespace as drawing, source, sheet, view, dimension, balloon
and revision ids. Its `sheet`
reference must resolve inside that drawing. Local ids such as `origin`, `p1`
and `l1` remain local to the payload and may repeat in a different sketch.
`Drawing::sheet_sketch(id)` searches only that drawing; it does not inspect the
active model or search other drawings.

Positions and length dimensions are paper XY millimetres, angles are radians.
The origin is the physical sheet's lower-left corner, x right and y up, exactly
as in the paper scene. It is not the drawing-border corner; no margin translation
or view scale is applied.
Changing `Drawing.units` is not a geometry conversion. For example the authored
rectangle (15,10) to (55,30) remains 40 by 20 paper mm when units are `in`.
There is no view scale or source path in this sheet-owned record.

Point expression strings and dimension parameter names are retained verbatim.
Record loading neither evaluates them nor creates a model parameter. A successful
read does not establish that a name resolves in the design, that expressions
have compatible units, or that constraints solve. The explicit R2 solve/edit
interface below performs those checks on a candidate before adopting it. No
model evaluation or geometry repair occurs during record loading.

## Current supported payload

The first slice admits the shared 2D point/curve/constraint payload: finite
bounded points, valid local identities and point/curve references, bounded
splines, radii and conic weights, and constraints checked by the existing
`Sketch::validate`. Periodic splines use the existing validator. The fixed
local origin must remain point zero. Input is not snapped or solved.

**Explicitly not connected yet:** links (including generated text), but for a view
sketch's links to its view's model edges ([below](#project-in-a-views-sketch)),
patterns, offsets/freeform offsets and 3D wires, and the model-only slice/3D
palette state. They are refused, not dropped. Linked points/curves are also
refused. Enabling these auxiliary record families requires their bounded
validation and Drawing receiver paths; it is later W38a work. Record admission
alone does not enable a tool. R4's explicit rectangle/line/point command subset
is described below; it supports source expressions, not a separate numeric-only
sketcher, and does not enable these auxiliary payloads.

## Identity, ordering and compatibility

An absent/empty `sketches` list is omitted on write, retaining the previous
record shape. One `drawing/format/pending/sheet-sketches.rs` entry versions the
optional addition; there is no new design-format step or manually edited
version number. Builds that do not know the pending change refuse the file.

Records are serialized by numeric drawing object id, independently of their
insertion order, without mutating the live vector. Reading adopts that order.
Sheet order and all local sketch geometry/ids remain unchanged. Duplicate or
zero drawing ids, duplicate local ids and unknown owners are errors. There is
no nearest-sheet fallback. New ids allocated by `Drawing::allocate_id` also
avoid existing sketch records.

## Bounded admission

The encoded drawing still uses the existing 16 MiB limit. `from_value`, used
by embedded plain-JSON designs, applies the same new raw record checks before
typed sketch decoding. The new admission limits are explicit implementation
bounds, not a claim about geometric precision:

- At most 1,000 sheet-sketch records per drawing.
- Each payload uses the shared `MAX_POINTS`, `MAX_CURVES`, `MAX_CONSTRAINTS`
  and `MAX_SPLINE_POINTS` caps. Their point/curve/constraint and spline-index
  entries together cannot exceed 80,000 across the drawing.
- Stored string values are at most 4,096 bytes; local ids/field names at most
  512 bytes, and sketch names follow the drawing's 256-byte name rule. Counter
  maps have at most 64 prefixes. Expressions cannot be blank or contain controls.
- Raw payload depth is at most 32 and all sketch records together at most
  1,280,000 JSON nodes and 16 MiB of string/key bytes. These do not replace the
  encoded-file cap or make a pre-existing JSON Value allocation bounded.
- Constraint checks have a cumulative 2,000,000 work allowance. Slot-length
  validation is charged conservatively for its nested constraint searches.

The typed edit boundary repeats array, identity, range, owner and constraint
checks. Nonfinite positions/dimensions are errors before a drawing with sketches
can be written by `Drawing::to_json`; NaN is not silently stored as JSON null.
The shared Sketch type and model-sketch reader are unchanged. No new solver,
cache, active-sketch store, external font, dependency or CI setting is added.

## Read-only solving and staged edits (R2, revised after review)

`Document::solve_sheet_sketch(drawing_id, sketch_id)` still resolves the exact
stored sketch against the current containing design, without publishing its
solution. This public document read validates the complete drawing. Repeated
calls read the current source values, not a model-evaluation cache.

`Drawing::solve_sheet_sketch(design, sketch_id)` is the staging counterpart:
owner/header identities, cumulative sketch budgets and the selected payload are
checked, without deeply validating every unrelated payload. It is used only
inside a drawing editing boundary, or after the full document-read check.

`Drawing::edit_sheet_sketch(design, sketch_id, change)` stages an edit on this
Drawing. The callback receives a private `&mut Sketch`. The original payload is
checked before the callback, the candidate before solving and its solved result
afterwards. Cumulative entity and validation-work limits include the unchanged
sketches as well, before the solver runs. Errors leave the Drawing unchanged;
a no-op retains its selected record Arc. The operation reads source parameters
and uses `Document::solve_sketch`; it cannot write into the source Document.

The previous `Document::edit_sheet_sketch` publication API has been removed.
The engine captures the immutable source and calls the staged operation inside
`Session::edit_drawing`. That existing Session boundary validates the **whole**
result once and adopts only the open Drawing. Its command's history therefore
belongs to that same Drawing. The shared store never publishes a Document copy
itself for sheet geometry. A library caller adopting a staged Drawing likewise
must validate the complete record at its publication boundary.

Unchanged Arcs are not a validation certificate: the complete check still rejects
an invalid unrelated sketch, even if it was not edited and its Arc is unchanged.
No implicit trusted-record cache has been added. Full reading and saving retain
complete validation; `Drawing::to_json` now applies that rule regardless of
whether the drawing contains sketches. An invalid empty-sketch drawing is no
longer serialised as a successful file.

The current embedded G3 Source means the containing design. `Sheet.documents`
is only the title block's component selector. Source values keep their units;
bare point-expression values keep paper-mm/degree defaults. For example,
`Inset = 1 in` plus bare `5` produces 30.4 paper mm. Names, expressions and their
error states remain authored data, not baked values. Only named references need
a declared Source; unrelated source errors do not retarget the sketch.

This is not a drawing-local parameter-definition syntax, another solver, an
incremental validation certificate or a whole-process latency/memory guarantee.
The original unsupported auxiliary payloads remain refused. Resource limits and
error expectations are unchanged; timing evidence and executed checks are in the
PR rather than being asserted as performance thresholds in correctness tests.

## Acceptance and remaining work

The pure engine adapter is `drawing_scene::sketch::paper_group`. It
accepts an already solved `SolvedSheetSketch` and an explicit paper line width;
it does not read a Session, resolve expressions, solve, publish or evaluate a
model. One `Sketch` group on `SKETCH` retains the stored sketch id and authored
curve order, in physical paper millimetres. No view scale or border translation
is applied. Lines, circles and arcs retain their analytic forms; ellipses and
conics use rational quadratics, and fit and admitted control splines retain exact
Bézier pieces. Clockwise travel is retained. Conversion cannot silently fall back
to sampled lines or omit an unconvertible curve.

Construction geometry, including infinite construction lines, is omitted.
Centre lines and equation curves are refused by the sheet record boundary before
solving, saving or publishing an edit. Model sketches retain their existing behaviour.
The adapter keeps those refusals as a second check, and also refuses near-one conic
weights that the shared conversion would clamp.
Analytic arcs must retain their authored endpoints within the existing paper
endpoint tolerance, which is stricter than solver acceptance. Tiny positive arc
sweeps that the shared converter would widen into a full turn are refused by
name; exact coincident endpoints still represent a full circle.
Input sizes and predicted output records are bounded before exact conversion;
each curve and the complete group must pass the existing paper-scene checks.
Errors name the owning drawing, sheet, sketch and, where applicable, local curve.
Endpoint join tolerance validates continuity; it does not close an authored open
curve merely because its endpoints are close.

Exact scene data does not imply support in every writer. The current Drawing
base includes A3b: SVG and PNG admit ellipses, hyperbolas and higher-degree Béziers
through the shared export grid's bounded cubic conversion. The adapter retains
the original exact primitives; consumers use that shared conversion and propagate
its refusals without dropping authored curves. The current PNG command uses the same
canonical sheet scene, including these sketch groups.

`drawing.scene`, `drawing.export` and the cached provider now share that adapter.
Sheet sketches paint after views alongside sheet annotations, in stored id order,
before the title block. Their `sketches` status list is separate from `views`; a valid exact group
is `drawn` even when a later writer cannot represent it. The sheet output schema
admits exact cubic, conic and higher-degree Bézier records; projected-view schemas
keep their existing line/arc contract. Export refuses failed sketches by id before
preparing or writing the scene, and writer refusals leave an existing file intact.

Provider extraction neither solves nor evaluates expressions or a model. Each
step performs one stale view projection or one read-only sketch solve/conversion;
its return value says whether further work remains after that step.
`stale` remains view-only; `stale_sketches` names pending sketches. The last strokes
remain visible until replaced. Source freshness compares document units and all
unevaluated parameter definitions, including named feature inputs; unchanged
metadata reuses its key across unrelated document edits. Sketch ownership and
declared sources and complete drawing admission inputs also participate. Because
solve admission checks cumulative budgets and drawing structure, changing a stored
sketch record or other admission metadata conservatively invalidates sketch solves;
a valid numeric view move does not. Failed solves are cached until their inputs change.
Deleted entries and a closed drawing are retired, and unchanged entries can be
reused when switching sheets.

Each sketch drawn is also one of the scene's objects, beside the scene: its box
is round its strokes where the sheet draws them, a view's through its view, and it
is listed in its owner's paint band. So `drawing.scene` lists it and `drawing.check` says
when it lies off the paper. `drawing.scene.hit` passes it over until the sheet page acts on
a sketch, so a click on one still finds the view under it. Nathan's
canvas/pointer host remains the integration seam that acts on a hit. This provider
work does not accept a native or browser paper editor.

The record tests live in the existing `crates/doc/src/drawing_tests.rs`. Original
fixtures cover a paper rectangle and stored expressions; deterministic ordering;
drawing/local identity separation; unknown owners; absent/empty sketches; size
limits before typed allocation; finite/index/constraint rejection; unsupported
auxiliary data; inline-design round trips without model changes; and bounded
JSON mutations. The existing `crates/io/src/design/drawing_tests.rs` also exercises
these records through real design-container and plain-JSON writers/readers:
round trips retain the paper-mm geometry, expressions and drawing-local ownership;
changing one sketch changes only its drawing entry, not the model/container metadata
or a second drawing; damaged sketch records refuse the whole input without falling
back to another drawing's sheet. These checks do not run an editor or evaluate a model.
The additional R2 tests in `drawing_tests.rs` check source resolution without
mutation, paper-mm defaults under inch display units, fresh source values, atomic
success/refusal, conflict and malformed-expression handling, exact ownership,
source cycles, unrelated errors and no-op Arc identity. They exercise the actual
shared evaluator and solver. Actual executed results belong in the PR, not this
design note.

R3/R4 compose the actual W38.0 #6336 store with the embedded K session and route
a first set of sheet commands through R2, including entry, finish/cancel and
history. Drawing-owned dimension definitions, the remaining tools, cached live
presentation and native/browser UI parity still need implementation and acceptance.
The record-only container checks above do not qualify all those editing paths. W38d's later
saved-fill integration must retain outer-plus-holes identity after edits. W38b/c/e
and source-edge projection remain with their existing owners.

[issue]: https://github.com/tangency-labs/solidcraft/issues/7082
[storage]: https://github.com/tangency-labs/solidcraft/pull/3891

## Shared command-store receiver (R3)

R3 originally composed CamWight's W38.0 #6336 store at `07984653` with the
embedded K receiver. The current integration instead extends the store already
delivered in `drawings`; its existing model routes, null/exact-number tests,
link refresh and later model operations remain. The sheet adapter uses the same
`target`, `active`, `read`, `write`, `update` and `checked` boundary, with explicit
drawing/sheet/sketch ownership. Original author/source references remain in the
commit and PR.

At the R3 checkpoint this was **model-store routing**, not the sheet receiver.
R4 below changes the part gate only for its admitted tools; no drawing id is put into
`Session::active_sketch`. Two receiver-specific engine tests exercise model/sheet
id collisions, refusal of model sketch commands with a drawing open, successful
model editing after closing it, and callback failure without publishing a clone.
Their executed results, if available, belong in the PR.

The R4 command slice below now supplies explicit sheet ownership and R2 routing.
Drawing-owned dimensions, remaining tools, live presentation and UI acceptance
remain incomplete. Integrating this port is not evidence that #6336 landed on
main or that its independent full gate qualifies the combined receiver.

## R4: exact-owner command lifecycle

`drawing.sketch.create {owner, name?}` creates and enters a sketch on the exact
encoded sheet id of the open drawing. `drawing.sketch.edit {sketch}` enters an
existing exact encoded id; repeating it on the same sketch preserves the first
cancel boundary. `drawing.sketch.inspect {sketch?}` reports the resolved paper-mm
points, local entity ids and solver state without adopting that solution.

The existing `sketch.rectangle.two_point`, `sketch.line` and `sketch.point` tools
use the same geometry implementations through the shared store's sheet adapter.
There is no parallel sketcher or alternate model-feature lookup. A separate
session entry names drawing, sheet and sketch explicitly; the model's
`active_sketch` is never assigned a sheet id. An explicit tool target can confirm
that entry, not silently switch to another drawing or a same-numbered feature.
The ordinary model paths of these tools remain available with no drawing open.

Point and line expressions read the containing design's parameter values, under
R2's declared-source checks. Bare expression values are paper millimetres even
when the model displays inches. The legacy tool callback may read a copy of the
source document, but any attempted mutation of that source is refused before
publication. R2 validates and solves the changed sketch before storing it.

`sketch.finish` ends sheet editing. `sketch.cancel` restores only that sketch's
entry record, or removes a sketch created in that entry, then leaves editing.
The cancellation is itself one drawing undo step when data changed; Undo restores
the edited record and its active entry, and Redo returns to the cancelled state.
Other sketches, drawing properties, other drawings and model history are not
rolled back. Session checkpoints, scratch previews and restored drawing history
carry the explicit sheet entry. Switching or deleting drawings while it is active
requires Finish or Cancel. These commands must not evaluate a stale model merely
because a model-only operation was attempted from the drawing.

This first command slice deliberately does **not** enable dimensions that define
parameters, the other sketch geometry/modify/constraint tools, text, patterns,
offsets, clipboard or model projection paths in Drawing. They remain
explicitly unavailable, not silently redirected to model geometry. New source
bindings, auxiliary payload validation, all-tools parity, cached solved-state
presentation and actual native/browser editor UI acceptance remain subsequent
work. W38d saved-fill association is not enabled by these commands.

The lifecycle acceptance cases are in the existing engine `cmd/drawing_tests.rs`:
paper rectangle size, source-read-only point/line expressions, failed calls,
finish/cancel and history, checkpoint/scratch/reopen, colliding identifiers across
two drawings and a model sketch, schemas/hostile input, and no stale-model
re-evaluation. Executed results and any remaining failures belong in the PR.

The three new command messages use a pending locale delta, per current project
rules, with underscore-normalised keys. The current receiver already includes
the pending-catalog loader; this feature does not edit that loader or shared
catalogs. The existing model Cancel label/icon are reused by the canonical
command. Native/browser translation and editor acceptance remain runtime checks.

## Sheet ownership and deletion

The shared sheet-deletion rule belongs to the sheet commands (#3875): refuse a
sheet that contains objects and list its views/sketches; only an explicit
"delete everything" choice removes that sheet and its contents as one drawing
undo step. W38a does not add a competing deletion command or silently detach a
sketch. A missing owning sheet remains invalid. The current sheet command refuses
deletion of an active sketch's owner before Finish or Cancel, including an
explicit contents deletion. The existing sheet-deletion policy and drawing-local
undo apply; tests cover refusal, deletion and undo/redo. This does not establish
native/browser sheet-deletion UI acceptance.

Sheet sketches use the shared scene's lower-left frame and paint after views,
before future tables/title blocks. The shared object-sidecar contract remains
with its owner; this change adds neither a second scene nor an exporter.


## R6: more shared geometry tools and sheet-safe snap input

The sheet command receiver additionally admits the existing centre/two-point/
three-point circles, centre-point/three-point arcs, and centre/three-point
rectangles. Only their command part is extended; their model constructors,
constraint rules and solver implementation are reused unchanged. The same R5
Session publication boundary validates the drawing and owns its undo step.
This is command coverage, not interactive GUI or all-tools acceptance.

Numeric positions and radii remain paper millimetres. Centre and arc point
arguments retain the existing exact local-point-id and source-expression forms;
numeric-only parameters keep the existing command contracts. This increment
does not add radius expressions, drawing dimension definitions or source-edge
projection. Ordinary modelling commands retain their existing behaviour.

A design may retain an active model sketch while a drawing is open. Shared point
preprocessing must not turn a snap into a newly allocated model-local point id and
then interpret that id on the sheet. In a sheet or view sketch, `mid:<line>`,
`on:<curve>:x,y` and `x:<a>+<b>:x,y` name that sketch's own curves. They make the same
point and the same constraints as in a model sketch, in the same undo step as the
geometry drawn from them. `vertex:`, `vertex` and `on_edge` name model geometry and
are refused before a model sketch is read or changed. This includes malformed
marker objects that also contain an `at` fallback. In a view's sketch, model
edges come in with [Project](#project-in-a-views-sketch), or by
[drawing on them](#draw-on-a-views-edges).

Original synthetic tests use a deliberate model/sheet local-id collision,
independently calculated circle centres/radii and signed arc endpoints,
rectangular corners and construction diagonals, undo/cancel/reopen, invalid
geometry and exact targeting. A separate acceptance test calls
`Session::accept_computed` from a scratch session that opens a different drawing;
it checks the adopted owner and entry, cancellation and undo, closing, the
original checkpoint and host file state. Results are recorded against the exact
source in the PR, not inferred from compiling these tests.

The pending locale file uses the existing underscore-normalised command keys
(`cmd.drawing_sketch_create`, `cmd.drawing_sketch_edit`,
`cmd.drawing_sketch_inspect`). It no longer duplicates main's
`cmd.sketch_cancel`. At the historical R6 checkpoint, #6448 loader/catalog sync
was still required by that receiver. Likewise, when main's #3938 reached it, the
integration requirement was to retain **one**
`sketch.cancel` specification/label/icon and dispatch to the sheet cancel path
when a drawing is open, keeping main's complete model-cancel branch. This
R6 increment did not copy that model-entry implementation partially. The current
integration described above composes the actual delivered implementation.


## R7: bounded polygon and slot tool admission

The existing inscribed, circumscribed and edge-defined polygon commands, together
with centre-to-centre and overall-length slot commands, use the same drawing-owned
sketch receiver and drawing-local undo as R4/R6. There is no new polygon, tangent,
arc, construction-circle or constraint algorithm. The built-in polygon side cap
(3–200) and the commands' positive-length/width checks remain unchanged. Invalid
or cross-owner requests publish neither the sketch nor a model mutation.

The tools use their existing numeric point and radius/width contracts; values are
physical paper millimetres, not model display units or a view's scale. An
inscribed/circumscribed polygon retains its construction support circle and local
constraints. Slots retain their tangent semicircular caps. Neither tool creates
a model parameter. The retained R5 validation and Session publication paths
remain the only commit boundary.

The existing engine Drawing test module checks original analytic square vertices,
centres and radii, exact cap radii and positions, construction status, owner and
model isolation, undo/redo, a polygon save/reopen cycle, and atomic refusals of
invalid geometry and a model sketch as target. These are tests, not a claim that
the native or browser editor is connected. Text/geometry sheet-scene tools and
view-aware sketching still require the owners' shared-scene and UI integration.


### R8: six shared geometric constraints

The same paper receiver now admits the existing horizontal/vertical, equal,
parallel, perpendicular, concentric and midpoint constraint commands.
They use the model sketcher's constraint builder and solver on an exact
drawing/sheet/sketch target, but publish the solved geometry only through
`Session::edit_drawing`, with drawing-local undo/redo. A constraint cannot
select another sheet or a model sketch. These are geometric constraints on
authored sheet sketches, **not** sheet annotation dimensions or model-linked
projected geometry. The original model source and its parameters are read-only.

Six remaining expression-parser sites for circle/arc point arguments have
independent inch-design acceptance cases: circle through-point, all three
three-point arc inputs, and centre-point arc centre/end. Source expressions
remain authored while bare literals use paper millimetres. `mid:`, `on:` and `x:`
read the sheet sketch's own curves (see R6); model `vertex`/`on_edge` projections
refuse rather than implicitly reading the model's active sketch.

Coincident, symmetry, dimensions and advanced constraints remain
model-only pending dedicated qualification. Canonical Cancel and the shared
receiver/locale merge are still prerequisites for a GUI-ready editor.

### R9: tangent and collinear constraints on paper

The existing `sketch.constraint.tangent` and
`sketch.constraint.collinear` commands now also use the same sheet-local
sketch receiver. No constraint formulation, solver, model handler or saved
schema changes. Tangency remains the existing line/circle/arc geometry
constraint; collinearity uses the existing straight-line relation. Both
retain explicit sheet ownership and single-session publication, and refuse
cross-owner targets without recording a command or changing model state.

The expanded shared-constraint engine acceptance checks analytic
line-to-circle tangency, two lines sharing one infinite supporting line,
drawing-only undo/redo and file reopening, and atomic refusal of a model
target. This does not qualify other constraint commands, interactive
snap/picking, drawing-owned dimensions, the native/browser editor or the
full workspace CI suite.


### R10: fixing sheet geometry and point/axis symmetry

The existing sketch.constraint.fix and sketch.constraint.symmetry commands
now use the same exact sheet target, shared sketch implementation and solver as
the admitted constraints above. Fix/unfix changes only the selected sheet
sketch's point constraints or curve fixed state. Symmetry uses the sketcher's
existing point/axis and curve mirroring logic; it does not construct a second
geometry engine or a model feature.

Both commands publish only through Session::edit_drawing, with one drawing
undo step per changed command. Incorrect sketch ids, unknown local entities or
an absent editing boundary fail without changing the source design or drawing
history. Analytic point/line symmetry and fix/unfix, undo/redo, isolation and
JSON save/reopen cases live in the existing engine Drawing tests.

This is not shared annotation dimension support, pointer-driven UI integration,
canonical sketch.cancel composition or full native/browser acceptance.
Those remain separate dependencies and deliverables.


### W38a R11: sheet-local construction and deletion

The existing `sketch.construction` and `sketch.delete` commands now accept the active,
exactly owned sheet sketch through the common sketch command receiver. Construction state
and entity deletion publish only through `Session::edit_drawing`, with one per-drawing
undo/redo step; the model and its parameters are read-only. In particular, deleting a
sheet entity cannot invoke model-parameter pruning. Invalid local entity ids, a foreign
sketch selector and malformed edits fail without a partial publication.

These commands extend the **command-driven** subset, not an independently accepted
native/browser interactive editor. Dimension constraints and annotations attached to
drawing views are separate responsibilities; the latter belong to W19 (#4896).

### W38a R12: reference-only dimensions on paper

The existing `sketch.dimension` command now accepts **reference (driven) dimensions**
on the active, exactly owned sheet sketch. Call it with `driven: true` and a
sheet-local line, circle, arc or point pair in `entities`. It uses the same
sketch constraint builder and solver, reports the stored solved measurement in
physical paper millimetres or degrees, and publishes through the one
`Session::edit_drawing` boundary. The existing `sketch.dimension_text`
command places or resets the reference dimension label in paper coordinates,
using the same drawing-local undo/redo history.

The containing model is **read-only**: reference dimensions have no model
parameter binding, never create named or generated source parameters, and
cannot evaluate or edit model features. A sheet request that supplies a driving
dimension, a dimension `value`, a parameter definition, or `scale_sketch: true`
is refused explicitly instead of passing through the model-only parameter path.
An incorrect drawing/sketch owner or unknown local entity is refused atomically.

Original engine cases cover the 40 mm paper-length measurement when the source
design displays inches, label placement, drawing-only undo/redo and JSON reopen,
source-model identity, and wrong-owner/unsupported-value refusals. A reference
constraint is not a driving sheet-sketch dimension definition, and it is not a
drawing-view annotation (W19/#4896). No new solver, schema, locale, scene,
desktop/browser interactive tool, or full-CI qualification is claimed here.

### W38a R13: shared Coincident constraint on a sheet

The existing `sketch.constraint.coincident` command now admits an active sheet
sketch, without adding another sketcher or constraint algorithm. Its initial
duplicate/endpoint preflight reads a solved candidate through
`sketch_store::read_for_command`, resolving the exact drawing, sheet and sketch
instead of looking up a model feature by the same local id. The same helper
continues to resolve and read model sketches by their existing rules when no
drawing is open.

Point-to-point coincidence, a point on a curve (in either pick order) and the
closest endpoints of two distinct straight lines retain the existing command
semantics. A coincident point pair already constrained together returns its
existing constraint id without a document write or undo step. A new relation
continues through the shared constraint builder and solver, with one
`Session::edit_drawing` publication, one drawing-local history step and no
source-model mutation. There is no implicit switch to a second sheet.

Original engine cases check local point coincidence and idempotence, point-on-
curve selection, two-line endpoint selection, undo/redo, JSON reopening,
model/parameter isolation and atomic refusal of foreign sketch ids or missing
local entities. Their executed results and the exact tested commit belong in
the PR. This does **not** complete sheet sketch driving dimensions, model
projection, sheet editor UI, all-tool parity, canonical model/sheet Cancel
composition or the full repository CI gate.

### W38a R14: read-only chain selection and solve reports

The existing `sketch.chain` and `sketch.solve` commands now accept the active
sheet-sketch receiver, without adding command ids or changing model-sketch
behavior. Both use the same sketch-part gate as the geometry tools: with a
drawing open, an exact active drawing/sheet/sketch entry is required. Explicit
`sketch` inputs may only confirm that entry; an absent, invalid or foreign
owner is never resolved as a model feature.

`sketch.chain` reads a solved paper sketch through the shared command store and
uses the original connected-curve selection algorithm. `sketch.solve` reads the
same drawing-owned record through its existing read-only solve boundary and
reports status, degrees of freedom, failed constraints and a bounded profile
count from the shared drawn-profile finder. Neither query publishes the solved
geometry, changes a source parameter, triggers model evaluation or creates a
drawing undo step. Invalid local curves and wrong owners fail without mutation.

Existing engine regressions and two new sheet-specific cases distinguish the
model receiver from paper-owned queries, including profile counts, no-op
history, source-model state and cross-owner refusals. This only enables
**command-level inspection**. The native/browser pointer-driven Drawing
workspace, canvas selection, ownership-aware event routing and visual
acceptance remain with the agreed UI integration work; these two commands
alone do not make a sheet sketch editable through the GUI.
### W38a R15: point repositioning and sheet palette settings

The existing sketch.move_point command now uses the same point-drag geometry on
the exact active drawing/sheet/sketch, with destination coordinates in paper
millimetres (not the displayed source-design units). Its solved candidate is
published through the shared sheet receiver as a single drawing-local undo step.
It is not the live pointer gesture or the desktop/browser canvas hookup.

sketch.options now supports read-only inspection and changes to the existing
2D sketch visibility, grid and snap toggles on the same sheet receiver. A read
never creates history; changes use Session::edit_drawing, retain the source
model unchanged, and persist with the drawing. The model-only slice and
sketch_3d modes are refused when enabling them on a paper sketch. The model
version of both existing commands retains its original route. Native/browser
palette wiring and pointer-frame interactions remain with the shared UI owner.

### W38a R16: sheet-sketch driving dimensions and authored expressions

The existing `sketch.dimension` command now admits a **driving sheet-sketch
constraint** in addition to its earlier value-less `driven: true` reference
measurement. The shared constraint builder and solver are unchanged. A driving
value is authored on that *sheet*, in paper millimetres (or degrees for angle
input, stored in radians), regardless of the containing design's display units.
For example, `value: 50` means 50 paper mm in an inch-based design.
The dimension's authored expression lives in the existing sketch constraint's
`param` slot; it is *not* a newly created source-model parameter.

An expression can read declared design-source parameters without modifying
them: `Inset + 5` with `Inset = 1 in` resolves to 30.4 paper mm and is kept
verbatim through save/reopen for read-only re-resolution. The single Drawing
source and exact sketch owner are required for any external references.
The receiver extends its parameter-value map with resolved expression values
under those authored keys before invoking the existing solver. Source parameter
keys are never overwritten. An identical expression key cannot be used to
drive both a length and an angle in one sketch, since that would be ambiguous.
Invalid expressions, unknown names, unit mismatches, solver conflicts and
foreign owners fail without publication.

Successful commands still publish **once** via `Session::edit_drawing` and
produce one drawing-local undo step. The source model parameters, features,
evaluated geometry and model history remain unchanged. Sheet dimensions refuse
`name = expression` definitions, `scale_sketch: true` and automatic
`if_redundant` reference fallback; those require a separate, agreed sheet
parameter and constraint workflow. The existing model sketch dimension path,
reference dimensions and W19 drawing-view annotation ownership are unchanged.

`sketch.dimension_value {dimension, value}` gives such a dimension another value,
in one drawing-local undo step. `value` is an expression with the rules above, and
it is kept as given. A reference dimension is refused, and so is one that a closed
group holds. A model sketch's dimension takes its value from a parameter, so there
the command is refused and names `parameters.change`. In a view's sketch the
millimetres are the model's.

Original R16 engine acceptance checks cover paper-mm driving values with inch
display, stored source expressions with changed-source read-only resolution,
saving/reopening, drawing-local undo/redo, and atomic invalid/foreign
refusals. This is a command/store increment; it does **not** claim an
interactive desktop/browser sheet editor or full repository CI.


### W38a R17: shared 2D command coverage on a paper-owned sketch

The same Drawing receiver now admits the remaining **bounded, self-contained 2D
geometry commands** that can already be represented by the stored sheet
`Sketch` payload. These are not new geometry implementations or command ids:

- Creation: midpoint line, tangent arc, two- and three-tangent circles,
  center-point and arc slots, ellipse, cubic fit/control splines, degree-five
  control spline, conic, G1/G2 blend, and rounded rectangle.
- Editing: fillet, three chamfers, trim, path trim, extend, break,
  scale, move/copy, mirror, infinite line and drag (`sketch.drag`,
  completed or live).
- Compound `sketch.draw.dimensioned` creates its supported geometry and paper
  driving dimensions together in **one** drawing edit; it never uses model
  parameters or the model-only automatic reference-dimension fallback.

All of these retain the original shared sketcher, solver and constraint builders.
Every edit uses the exact active drawing, sheet and sketch and is published
only through `Session::edit_drawing`; the original model remains read-only.
The model-only parameter-pruning calls after trim and break have been gated to
model sketches. Fillet and tangent-circle radius expressions belong to the
sheet constraint itself, are evaluated with the paper-mm default and can refer
to existing source parameters without creating model parameters.

The bounded sheet format currently accepts splines only through degree five.
Consequently G3/G4 blend requests are refused rather than stored in a format
that cannot validate. Text links, arbitrary projected/reference links,
pattern records, offset associations and 3D wires are still explicitly
unavailable: admitting them requires their own bounded ownership/validation,
resolution and persistence paths. They must not be silently discarded.

A `sketch.drag` without `live` is **one completed gesture per call**: it saves the
drawing and makes one undo step. A drag with the mouse sends `live: true` frames:

- The first frame takes a working copy of the sketch. Each frame solves only that
  copy, with the model sketch's drag solving. The saved drawing, its fills and the
  undo history stay as they are.
- `sketch.drag_end` saves the copy as one edit and one undo step, with the
  constraint the drag let go on, if any. `{"cancel": true}` drops the copy instead.
- A frame whose sketch cannot be solved is refused, and the copy stays as the frame
  before it left it.
- `edit.undo` before the end drops the copy and takes nothing else back: the edit made
  before the drag stays.
- The copy is dropped when the design changes in any way before the end (a redo,
  another edit, a parameter), and when the sketch is finished or cancelled. The
  drawing then keeps what it held before the drag. A command that changes nothing
  leaves the drag open.
- With no drag open, `sketch.drag_end` only adds the constraint it is given.
- `Session::sheet_sketch_drag` gives the window the solved copy to draw.

The existing model command implementations and parameter semantics remain
unchanged; `sketch.fillet` adds an `expression` output only in the sheet
case. Model-only APIs and replies do not gain sheet-specific fields.
W19 view-attached annotation dimensions, W38b view sketches, W38c
projection, W38d saved fills and W38e images retain their separate owners.
This slice does **not** certify complete W38a, native/browser editing,
canonical model+sheet Cancel composition, K/store imports or full CI.


R17 review corrections keep the shared point parser's unit context explicit for
midpoint lines, conics and all three spline creators, as well as endpoint
references used by tangent arcs and blends. Numeric paper positions and bare
coordinate strings therefore use the same paper-mm frame even when the source
design displays inches. Named source expressions retain their authored units
and resolve again without baking values into the stored drawing. The model
route still supplies its original design-unit context.

Rounded rectangles and dimensioned creators use a scratch Session for atomic
publication. Adopting that changed, history-free scratch replaces only its
current owner's redo branch, leaving the model and other drawings' redo steps
available. Scratch-only owner provenance watches only redo owners relevant to
its parent, with fixed keys rather than an edit log that grows with each new
drawing. It survives bounded undo eviction and nested compound history clearing;
adoption replaces every touched owner's branch even if another tab is open.
An ordinary Session has no such watch map. A checkpoint restores matching
provenance with its document and history, including across file.new. Failed
commands restore precommand provenance; read-only resolution or tab switching
leaves every redo branch available. A new compound edit ends the current
drawing's redo branch, and failed creation or
driving constraints publish no geometry or history. Original regression cases
in the existing Drawing test module cover literal/expression unit context,
foreign redo branches, one-step compound history and refusal after a nested
line creator. Their execution status belongs to the exact-source validation
receipt; these cases alone do not establish the full CI or editor acceptance.

### Start a sketch on the sheet or on a view

**Drawing Layout > Insert > Sheet Sketch**, or Sheet Sketch in the sheet's right-click menu.

- With a view selected, the sketch is that view's. Its sizes are the model's, and it is drawn
  at the view's scale.
- On a sheet with no views, the sketch is the sheet's. Its sizes are the printed ones.
- Otherwise the next click says which. A view lights up under the pointer and takes the click;
  beside it, the sheet does. With Ctrl held (Cmd on a Mac) the sheet takes the click over a
  view too. Esc, a right-click or Finish leaves without a sketch.

### Pick a finished sketch on the sheet

A finished sketch is an object of its sheet, like a note.

- A click on one of its lines selects it. Inside it, off its lines, a click takes what is
  there: the view it is drawn over, or nothing. Text and tables over a line come first.
- A double-click opens it to edit. So do **Edit Sketch** in the right-click menu and a
  double-click on its row in the Browser. A sketch with nothing to print, such as one with
  only construction lines, has only its Browser row.
- Delete takes it away with its fills. Undo brings them back.
- It is not dragged on the sheet. A sketch on a view moves with the view.
- The line work of a sheet's format is not selected: another template changes it.

To fill a closed shape of it, see [Fills and hatch patterns on a sheet](drawing-sketch-fills.md#with-the-mouse).

### Sketches and view breaks

A view takes a sketch or breaks, not both. `drawing.sketch.create` refuses a view with breaks,
and `drawing.view.break` refuses a view that has a sketch. Each refusal says what to remove.
A drawing file that has both keeps them, and both can still be edited.

### Project in a view's sketch

`sketch.project` in a view's sketch takes edges that the view draws:
`{"refs": [{"edge": [x, y, z], "path"?: [...]}]}`, picked as `drawing.dimension.add`
picks an edge. Each one comes in as a linked curve, where the view sees the edge.
With the mouse, start **Project** and click an edge; the edge under the pointer lights up.
The outline of a curved face is not an edge, so it is not taken. A reference can also be
an edge's name, `"edge/<path>/<index>/<body>"`: the edge's index in its body, and the
occurrence ids of the path joined by dots.

- The link saves the edge by name. When the model, the view or a drawing's position,
  configuration or exploded view changes, the curve moves with it, in the same undo
  step. A renamed body keeps its links.
- When the edge is gone, hidden, split in two or seen end on, the link is lost. The
  curve stays where it last was, and the sketch still works. `drawing.sketch.inspect`
  and `drawing.check` give the reason. When the edge is back, the link follows again.
- A link is judged against the finished model only. While the timeline is rolled back,
  or an earlier sketch is open, links stay as they are. They follow when it is back.
- An edge that changes shape can take a constraint with it, and a sketch can be
  impossible to solve where its edges are now. The model command's reply says so in
  `view_sketch_notes`: `[{"sketch": name, "kind": "constraints_removed"|"not_solved",
  "why": detail}]`. A sketch that can't be solved stays as it last solved, and its
  links read `unmeasurable` with the reason. Undo brings a constraint back.
- A linked curve lies on the view's own line, so it is never printed.
- These are refused, with the reason: a reference that is not an edge, an edge the
  view does not draw or sees end on, a section view, a flat pattern view, a view of
  another design file, and a sheet's own sketch.

### Draw on a view's edges

In a view's sketch the drawing tools snap to the edges that the view draws: to an end,
to the middle of a straight edge, to the centre of a round one, or along the edge. The
edge lights up under the pointer. After the pointer leaves a round edge, its centre stays
marked so that it can be reached.

- The click links the edge as Project does, in the same undo step as what is drawn, and
  the point is held on it. The point follows the edge when the model changes.
- An edge is linked once, however many points are drawn on it.
- Hold the key that turns off snapping to draw next to an edge without linking it.
- A script names the edge where a snap names a curve: `mid:<edge>`, `on:<edge>:x,y`, and
  `vertex:<edge>:x,y` for the end or centre nearest x,y.
