# Contextual environments

Forms works more like a workspace than like Sketch or Assemble mode. This note surveys how the
three work today and describes one abstraction for all of them: an environment you enter, that
adds its own tools to the header, and that you leave with Finish or Cancel.

## Survey (main at d1fa49d525)

| | Sketch | Assemble | Forms (before this work) |
|---|---|---|---|
| Entry | `sketch.create`, `sketch.create3d`, `sketch.edit`; a double-click on a sketch feature (`edit_feature_at` → `edit_sketch`) | `assemble.begin` (ASSEMBLE › ASSEMBLE MODE); New Assembly | `form.prototype.create` (MODEL › CREATE, SURFACE › FORMS), `form.pipe`, `form.surface` (SURFACE › FORMS); a double-click on a Form feature (`form.edit`) |
| Header | Contextual tab SKETCH (accent Sketch), selected on entry; the tab it was started from comes back on exit (#3250) | Contextual tab ASSEMBLE MODE, same rules | No ribbon at all: `cad_ui` hands the whole window below the app bar to `forms_prototype::show` |
| Finish / Cancel | FINISH SKETCH group pinned at the tab's right, captioned Exit (`toolbar::exit_panel`) | FINISH ASSEMBLE group, same | Finish and Cancel buttons at the top of the Form panel |
| Tools | SKETCH sections in `workspace::SECTIONS` | ASSEMBLE MODE sections | The Form panel's own rows (primitive, pick filter, transform, tools) |
| Undo | Steps are separate while open and stay so after Finish, each with the whole design (`finish_model_edit`, `keep_edit_history`) | Steps are separate while open; Finish folds them into one, through the mode table's `Entry` and `mode::fold` | The Form keeps its own undo (`form.prototype.undo`); Finish adds one design step |
| Cancel restores | The design as the sketch was entered (`sketch_entry`), refused if the history no longer leads back | The design and pending placements as the mode was entered (`mode::cancel`) | Drops the Form (`form.prototype.close`); the design was never changed |
| Other commands | Engine mode table row with no verdicts (an adapter): the sketch's own rules | Geometry and timeline edits are refused ("Finish Assemble first"); other modes finish it first | Adapter row; the ribbon is gone, so nothing else is offered |
| Design shown | Whole design, browser and timeline | Whole design, browser and timeline | The Form's own viewport, panel at the right; no browser or timeline |
| Selection | Shared selection with sketch filters | Shared selection; drag moves parts | The Form's own picking (vertex, edge, face) |

The engine half already existed: `crates/engine/src/cmd/mode.rs` is a table with one row per mode
(Begin, Finish, Cancel, when it is open, and each command's verdict), and Assemble keeps its entry
there for Cancel and the undo fold. The UI half did not: SKETCH and ASSEMBLE MODE were named
one by one in the tab row, the context switch, the contextual tab look, the Exit caption and the
double-click path, and Forms had none of it.

## The abstraction

`crates/ui-egui/src/environment.rs` defines `ContextualEnvironment`, the UI half, beside the
engine's mode row:

- `mode()`: its engine row (`mode::row`), which owns the entry commands, Finish, Cancel, the undo
  group and what other commands do while it is open.
- `tab()`, `finish_panel()`: the contextual tab and the Finish/Cancel group pinned at its right.
- `context_key()`, `context(app)`, `open(app)`, `entry_tab(app)`, `tab_kept(app)`: when its tab is
  up, which tab is selected on entry, and whether the tab stays shown while closed.
- `edits(kind)`, `enter_feature(app, id)`: which features a double-click or Edit opens in it.

`ENVIRONMENTS` lists them in precedence order. The tab row, `sync_context`, `contextual_tab`, the
tab underline, `exit_panel` and `edit_feature_at` all read the list, so a new environment is one
trait impl plus one engine row and gets the header, the Exit group and the return-to-tab rules.

## Forms

`environment::Form` makes Form an environment. Creating a Form (MODEL › CREATE or SURFACE › FORMS)
or a double-click on a Form feature opens the FORM contextual tab: the cage tools (Insert Edge, Insert Points, Weld,
Unweld, Make Symmetric) and FINISH FORM (Finish, Cancel) pinned at its right. Form edits in the
main view: the design is drawn around the cage, the browser, the timeline and the other tabs stay
as they are in a sketch, and the Form panel sits at the right below the ribbon, repeating Finish
and Cancel as the sketch panel does. Finish fits the cage:
a closed cage becomes a solid and an open one a surface. Cancel drops the Form and leaves the
design as it was. Leaving goes back to the tab Form was started from.

**One mode, two entries (owner, 2026-12-19).** Create Form on the Model tab starts a solid Form;
on the Surface tab, a surface Form. Same environment, tools and card; the entry only sets the
Form's result (`result: solid | surface` in its definition), shown on the card as a Result row
that switches it. A solid Form with openings is refused at Finish, naming the switch; a surface
Form with a closed cage makes a closed surface body (`kernel::as_surface`). A Form saved before
the choice has no `result` and keeps the old rule above.

The old way in, a `FORMS_PROTOTYPE` environment variable that started the app inside a Form, is
gone; Form features saved before still open and edit through the same double-click.

## Goal: no limbo

An environment is a place to do one kind of work on the design, not a separate world. Form mode
in particular has to mix with ordinary modelling:

1. **The design stays in view and in reach.** Form edits in the main view with the rest of the
   model, the browser and the timeline shown and the other tabs usable, as in a sketch.
2. **A Form references the design,** the way a sketch projects edges. Boundary edges of existing
   faces become constraints with G0, G1 or G2 continuity; Match Form Boundary and Form Surface
   (from a face) already do this inside a Form. The trait takes nothing away here: an environment
   is entered with a feature id, reads the whole session, and its engine row lets every reading
   command work inside it.
3. **A finished Form is an ordinary feature.** Booleans, fillets and shells use its result, and it
   can replace a face of an existing solid, matching the boundary continuity. Re-entering edits
   it in place, and Finish rebuilds what follows it; a later feature that fails shows its error
   at that feature, and the Form edit is kept.
4. **Downstream faces lead back.** Double-clicking a face that came from a Form, even one trimmed
   by a later boolean, opens Form mode on the original Form feature (the face is traced to the
   feature that made it, as for any feature), with what later features made of the Form drawn as
   ghost edges that are never picked and never hide the cage.
5. **Form results are ordinary bodies.** An open Form is a normal surface body and a closed one a
   normal solid: stitch, extend, trim, thicken and booleans take them like any other, with no
   Form-only body kind or special cases.

## Editing spline faces (planned)

The same tools edit any spline face of any body (imported NURBS, lofts, G2 blends):

- **Edit here.** The face's control net, as it is now, becomes a temporary cage. Points near
  trims, joins and blends are locked to hold G1 or G2 with the neighbours, so you shape the
  interior. Finish saves an **Edit Face** feature at the current point in history; nothing
  upstream rebuilds. For a face that came from a Form, the default is to edit the original cage
  instead, and dragging locked points offers "rebuild from the original" (Form faces) or a local
  re-intersection (other faces).
- **Storage.** A Form stores its whole spline. Edit Face stores a diff as an offset field over the
  face's (u, v), not per-control-point deltas, so it follows upstream changes to the net. The diff
  is always live: there is no bake and no snapshot. When the upstream face changes too much to map
  (split, merged, reversed or gone), the feature shows a clear error, like a lost sketch reference,
  and never applies a wrong edit.
- **Understandable breaks.** The error says what changed and why ("Edit Face 3 can't follow: the
  loft's face was split by your edit to Section 2"). Follow-up: while you edit upstream, a warning
  on the downstream freeform edits that will break, before Finish.
- **Shared maths.** Control-point editing reuses Rebuild Surface's CV edits (#32569); loading a
  NURBS face as a regular T-mesh uses the T-spline maths in `solidcore-nurbs::tspline` (#32744).
  Neither is copied.
- **Convert to freeform (owner, 2026-12-19).** An analytic or blend face (a plane, cylinder,
  cone, sphere or torus, a fillet or blend) enters Edit Face only through an explicit "Convert to
  freeform" step the user picks: the face goes onto its exact NURBS form where the kernel has one,
  or a certified refit within tolerance (Rebuild Surface's bound, #32569) otherwise, and the
  edited face keeps it. It is never done behind your back: without the step, Edit Face refuses an
  analytic face and names the step.
- **Out of scope:** blend radius edits, which have their own handles.

## T-spline surfaces (later, with their author)

JesperWe's T-spline Surface feature and cage editor (#32745) could join Form mode rather than be a
separate editor: its tools become sections on the FORM tab, and its surface becomes another kind
the Form environment edits (`edits` returns true for its feature kind, `enter_feature` opens it).
Finish and Cancel, the undo group and the header come from the same trait, so it needs no mode
code of its own. That move is his call: once #32745 lands it is proposed to him, and this work
changes none of its files.

## Not in scope

Annotate mode has an engine row and a FINISH ANNOTATE group on the ordinary ANNOTATE tab; it is
not a contextual tab, so it is left as it is. Drawing and Render are workspaces, not environments:
they never block a command of another workspace.
