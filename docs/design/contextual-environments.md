# Contextual environments

Forms works more like a workspace than like Sketch or Assemble mode. This note surveys how the
three work today and describes one abstraction for all of them: an environment you enter, that
adds its own tools to the header, and that you leave with Finish or Cancel.

## Survey (main at d1fa49d525)

| | Sketch | Assemble | Forms (before this work) |
|---|---|---|---|
| Entry | `sketch.create`, `sketch.create3d`, `sketch.edit`; a double-click on a sketch feature (`edit_feature_at` → `edit_sketch`) | `assemble.begin` (ASSEMBLE › ASSEMBLE MODE); New Assembly | `form.prototype.create`, `form.pipe`, `form.surface` (SURFACE › FORMS); a double-click on a Form feature (`form.edit`) |
| Header | Contextual tab SKETCH (accent Sketch), selected on entry; the tab it was started from comes back on exit (#3250) | Contextual tab ASSEMBLE MODE, same rules | No ribbon at all: `cad_ui` hands the whole window below the app bar to `forms_prototype::show` |
| Finish / Cancel | FINISH SKETCH group pinned at the tab's right, captioned Exit (`toolbar::exit_panel`) | FINISH ASSEMBLE group, same | Finish and Cancel buttons at the top of the Form panel |
| Tools | SKETCH sections in `workspace::SECTIONS` | ASSEMBLE MODE sections | The Form panel's own rows (primitive, pick filter, transform, tools) |
| Undo | Steps are separate while open; Finish folds them into one (`finish_model_edit`, `fold`) | Same, through the mode table's `Entry` and `mode::fold` | The Form keeps its own undo (`form.prototype.undo`); Finish adds one design step |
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
- `document_shown()`: how much of the design stays drawn (`Whole` for Sketch and Assemble; `Own`
  for an environment that draws its own view, which then shows only its own tab).

`ENVIRONMENTS` lists them in precedence order. The tab row, `sync_context`, `contextual_tab`, the
tab underline, `exit_panel` and `edit_feature_at` all read the list, so a new environment is one
trait impl plus one engine row and gets the header, the Exit group and the return-to-tab rules.

## Forms

`environment::Form` makes Form an environment. Creating a Form (SURFACE › FORMS) or a double-click
on a Form feature opens the FORM contextual tab: the cage tools (Insert Edge, Insert Points, Weld,
Unweld, Make Symmetric) and FINISH FORM (Finish, Cancel) pinned at its right. Form draws its own
view of the cage (`DocumentShown::Own`), so while it is open the header shows only the FORM tab,
and the Form panel stays at the right, repeating Finish and Cancel as the sketch panel does. Finish fits the cage:
a closed cage becomes a solid and an open one a surface. Cancel drops the Form and leaves the
design as it was. Leaving goes back to the tab Form was started from.

The old way in, a `FORMS_PROTOTYPE` environment variable that started the app inside a Form, is
gone; Form features saved before still open and edit through the same double-click.

## T-splines (later)

JesperWe's T-spline surface work (#32745) folds into Form mode rather than a new environment: its
tools become sections on the FORM tab, and its surface becomes another kind the Form environment
edits (`edits` returns true for its feature kind, `enter_feature` opens it). Finish and Cancel,
the undo group and the header come from the same trait, so it needs no mode code of its own.

## Not in scope

Annotate mode has an engine row and a FINISH ANNOTATE group on the ordinary ANNOTATE tab; it is
not a contextual tab, so it is left as it is. Drawing and Render are workspaces, not environments:
they never block a command of another workspace.
