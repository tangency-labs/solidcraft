---
name: solidcraft-checking
description: Use alongside solidcraft-modeling and solidcraft-editing whenever you build, change or port a SolidCraft design. The build, check, fix loop (checks written before building, the analysis command for each), checks for errors SolidCraft does not report (parameter ranges, every allowed value, exact STEP comparison), regression tests, designs kept in git, porting from build123d, CadQuery, OpenSCAD or STEP.
---

# SolidCraft checking

`solidcraft-modeling` and `solidcraft-editing` cover the commands, plane axes, ids, edge picks and the MCP workflow: load the one that fits first. This skill adds checks for errors SolidCraft does not report, and the work around a design kept in a repo.

## The check loop

Work like coding with tests, but for CAD. One build that reports `ok` proves nothing.
1. **Write the checks first,** before the first build call: each thing the result must satisfy, the command that measures it, the number you expect (worked out by hand) and the tolerance. Critical dimensions and fits (an M6 clearance hole 6.4 to 6.6 mm), hole count and positions, walls and minimum thickness, clearance and interference through the whole motion, joint travel and degrees of freedom, mass only against a weight budget and capacity only for a container, manufacturability (inside radius, cutter reach), and that it still rebuilds after a parameter change. Never plan or check by volume.
2. **Build** a stage. Before each command, say what it should change; read what it did (`report: true` on `batch`, `delta: true` on `call_command`, or step mode) and compare. Judge each step: a refusal, a failing feature, or a wrong result that succeeded. Give the cause in one line and fix the cause.
3. **Run the checks** with analysis commands and read the numbers. A screenshot is for the user to look at, never a check.
4. **Fix** what failed, then run every check again, not only the one that failed. Repeat until all pass.
5. **Report** each check: expected, measured, pass or fail. Say plainly what still fails. Never say done without a passing check.

Which command answers each check, with a single-cylinder engine and a robot arm worked through: in SolidCraft's own chat or any MCP client, `skill_reference {"skill":"solidcraft-checking","file":"reference/check-loop.md"}`; elsewhere, `$SKILL/reference/check-loop.md`.

`$SKILL` below is the folder this file is in (`~/.claude/skills/solidcraft-checking` for a user install). The count, circumscribed-polygon and sign facts were checked against SolidCraft 0.46.2; the remaining facts were last recorded against 0.21.0. `scripts/tests/test_facts.py` checks every trap and convention below, and the facts behind the corrections in `solidcraft-modeling`. After a SolidCraft upgrade, run the tests and fix the text where they fail:
`PYTHONDONTWRITEBYTECODE=1 uv run --no-project --with pytest --with build123d pytest -p no:cacheprovider $SKILL/scripts/tests`

## Scripts

An MCP `batch` and a command script (`{"commands": [...]}`, run by `solidcraft-cli run`) take the same command list. Build with a script when the design goes into a repo or must be rebuilt later: a script rebuilds the design from scratch on every run. Subagents share the session's one MCP design, so agents that run in parallel use `solidcraft-cli` only.

In `$SKILL/scripts/`:
- `python3 $SKILL/scripts/run.py script.json [--in <design>] [--save <name>.json]` runs a script and prints `FAIL`, a `WARN` line per feature warning, a `SKETCH` line per sketch above dof 0 and a `BODY` line per body, for the end state and for each `document.inspect` inside the script.
- `scb.py` gives a generator a `Script` with sketch helpers that come out at dof 0 (`hexagon`, `circle`, `rounded_rectangle`, `place`) and `cmd` for any other command. It rejects repeated sketch, feature and body names. Import it with `sys.path.insert(0, "<$SKILL>/scripts")`.
- `uv run --no-project --with build123d python $SKILL/scripts/compare_step.py actual.step expected.step` gives the exact volume of the difference between two STEP files and where it sits. It and the tests run OpenCASCADE through build123d as a separate tool, the way `tools/freecad-oracle` runs FreeCAD: SolidCraft does not use, link, vendor or ship any of it.
- `solidcraft-cli snapshot <design or script> --out shot.png --view iso` renders a PNG to look at.

## Checks in Python

When you can run Python, a check that walks values or compares many numbers is shorter as a script with the `solidcraft` package from PyPI (`pip install solidcraft`) than as MCP tool calls, and its asserts can go straight into a test. Use the MCP tools directly without Python or for a single look. It runs an installed SolidCraft app (`SolidCraft --cli`) or `solidcraft-cli` on `PATH`, the same minor version or newer, and downloads its own version's CLI once without one ([docs/python-api.md](https://github.com/tangency-labs/solidcraft/blob/main/docs/python-api.md)):

```python
import solidcraft as sc

with sc.headless("bracket.sc") as d:
    d.mark()
    d.call("parameters.change", name="L", expression="80")
    print(d.changes())  # ~ Plate: vol 19200 -> 25600  bbox [0, 0, 0]..[80, 40, 8]  faces 6
```

## Steps to add

1. **Parameters and features.** Each parameter comment states the allowed range ("whole number, 4 or more"): the user reads it in the Parameters table, and SolidCraft enforces no range. Derive sizes from measured values, so that a count parameter changes how many features there are, not how big they are. An expression that more than one sketch or feature uses becomes a named parameter. Add the derived numbers the user needs (parts to print) and mark the driving parameters favourite (`parameters.favorite`). Give each thing the user thinks of (a port, a row of standoffs) its own feature, named after it, so it can be found and changed on its own. Choose the origin so that no sketch dimension reaches 0 for any allowed value (trap 1).
2. **Every sketch at dof 0.** A sketch with dof left can solve to a different shape after a parameter change, without an error. `run.py` lists them.
3. **Every allowed value.** One script of `parameters.change` commands walks each driving parameter to both ends of its range, one change after another, and back to the default, as edits in the app do: trap 1 shows only on the change after the one that reaches 0. Put a `document.inspect {measure: true}` after each end of a range and run the walk with `run.py walk.json --in <design>`. Every state must be clean: no `FAIL`, no `SKETCH`, and `BODY` bounding boxes, hole positions and walls that match the values you compute for that state. A boolean retry can leave the geometry wrong with only a `WARN` line (trap 4), and a sketch can come back mirrored (trap 1): compare positions, not only sizes.
4. **Exact check** when a port has a reference, or a volume gap leaves doubt: export STEP (`file.export {path, bodies}`) and run `compare_step.py`. Before porting, in SolidCraft's own chat or any MCP client, call `skill_reference {"skill":"solidcraft-checking","file":"reference/porting.md"}`. Elsewhere, read `$SKILL/reference/porting.md`.
5. **Parts to print.** Before an STL or 3MF export, run `body.print_faces` (in a script, or through `call_command`): every body to print must be `set`, and `all_set` true. Export with `lay_on_print_faces: true` (see Finish in `solidcraft-modeling`), and compare the export's `print_faces` with the bodies you meant to lay.
6. **Kept in a repo.** The CLI and MCP save tool keep the evaluated model locally by default. To keep `.sc` files small for everyone, set `document.metadata.set {"key":"cache_location","value":"local"}` before saving. This keeps the evaluated model on each computer. To send the model with a file, use `solidcraft-cli run build.json --save part.sc --embed-cache`. For a text diff, save as `<name>.json` with `run.py build.json --save <name>.json`: a `.json` design stays plain JSON when it is saved again, so git diffs stay readable. Saving over a file leaves `<name>.json.bak`, so ignore `*.bak`. An assembly of linked designs (`component.insert_design`) or linked STEP files (`file.insert_step`) keeps a copy of each part's bodies, which is most of its file and changes with every part: save it once with `file.save {linked_bodies: false}` and its file keeps the links only, reads the bodies from the part files when it opens, and stays that way on later saves. A link keeps its bodies in the file all the same when its file is missing, has changed since the design read it, or has no record of what it read (run Update Links, then save again; the save's `warnings` name each such link), and so does a STEP file inserted with `reader: "cadmpeg"`. From then on the design file is the source, and changes go into it with `--in <design> --save <design>`. Copy `$SKILL/templates/test_design.py` next to the design, fill in its cases, set its tolerance as its comment says, and run it until it passes. Expected values come from an exact reference when porting, from hand calculation for simple shapes, or from a build the user has reviewed. After a change, update frozen values only where the change is meant to change them.

## Traps

1. **Zero distance.** A horizontal or vertical dimension driven to 0 keeps the side its point was drawn on: the next value puts the point back there. So does a distance between two points (`type="distance"`) that a horizontal or vertical constraint holds level or plumb; a distance whose direction other constraints fix has no side to lose. Still check every distance expression against the whole allowed range of each parameter in it, counts included: only the positions catch a point that ended up on the other side (the bounding box, or the geometry against a reference); the volume never changes, and the centre of mass can stay the same. For a point on an axis, pass `x=None` or `y=None` to `place`: it aligns the point instead of dimensioning it.
2. **Counts.** Solid patterns take whole-number counts 1..10000, and the product of a rectangular pattern's two direction counts may be at most 10000 (more is refused with "too many pattern instances"); a count that reaches 0 fails the rebuild. A fractional count is refused with "a count must be a whole number". Nothing in SolidCraft enforces a parameter range during a parameter change (configuration rules apply only when a configuration row is activated): choose whole-number values in range and write "whole number" and the range in the comment. If rounding is intended, pass `round(n)` as the count (6.4 gives 6 copies, 6.5 gives 7) and use the same rounded value wherever the count positions something, so a centred row stays centred.
3. **Circumscribed polygons.** `sketch.polygon.circumscribed` already keeps the polygon regular. With its centre fixed at the origin, a size dimension and one vertical side give dof 0 without an extra `sketch.constraint.polygon`. `scb.hexagon` still records that explicit constraint.
4. **Boolean retries.** A `Boolean retry: ...` warning means the result may be wrong (see "Boolean warning" in the `solidcraft-modeling` reference), so check the volume of that state. `temporary coincident-face separation` comes from faces that coincide. A tapered tool whose start or end lies on a face of a plain block, or a straight cylinder joined onto the floor of a filleted, shelled box, does not log it. A `tool displacement` warning can show when a join and a cut share one location; a standoff built as a joined cylinder with a cut pilot hole, patterned together, no longer reports it (0.67.1) and its volume agrees with the analytic growth, as a single ring profile's does. Starting cutters about 1 mm past the faces they pierce and sinking joins about 1 mm into the body remain good practice on a single feature. Check the volume of every state either way.
5. **Measurement accuracy.** The `solidcraft-modeling` reference gives how far measured volumes stray from computed ones. Centre of mass and bounding box come out up to about 5e-5 of the part size off. Set test tolerances as the template says.
6. **Expressions.** They have `+ - * / ^ %`, `sin cos tan asin acos atan atan2 sinh cosh tanh asinh acosh atanh sqrt abs min max floor ceil round mod trunc exp ln log log10 pow sign hypot if lt le gt ge eq ne` (`log` is base 10; the hyperbolic ones take and give unit-less numbers), `pi` and units. There are no comparison operators (`<`, `==`): `lt le gt ge eq ne` give 1 or 0 and `if(condition, then, else)` takes `then` when the condition is not 0 (both branches are evaluated). Build steps from `floor`, `mod`, `min`, `max` and `sign`, which gives -1 for negative values, 0 at 0 and 1 for positive values. `asin acos atan atan2` return angles, so a unitless parameter cannot hold them.
7. **Snapping.** A point created exactly on an existing point or the origin becomes coincident with it (`connect` defaults to true).
8. **Repeated body names.** A repeated `body_name` is renamed (`Body1`) without an error, so `targets` reach only the first body.
9. **Drawings.** `drawing.open {"drawing": "<id or name>", "reply": "short"}` returns `{id, name, sheets: [{id, name, views}]}` instead of the full drawing, and `drawing.create` takes the same `reply`. Run `drawing.check` before `drawing.export`: it is read-only, lists what is wrong in a closed set of kinds (`lost`, `outside_sheet`, `overlapping_views`, `empty_field`, ...) and gives every feature a `coverage` state: `covered` (a dimension or note points at a face it made, not that it is fully dimensioned), `not_covered`, `unknown` (its faces aren't named from exact history, so review it; an all-`unknown` list is not complete coverage) or `not_applicable`. A finding of kind `out_of_date` means a deferred drawing still shows that view, dimension, balloon or note as it last was; `drawing.update` brings it up to date. Pass `sheet` to check one sheet. Command parameters: `find_commands {"query":"drawing.check"}`.

## Conventions

- `taper` positive widens along the extrude direction, negative narrows it, also with `direction: negative`.
- `sketch.polygon.circumscribed` with 6 sides and `angle: 0` puts vertices up and down and flat sides facing ±x.
- A pattern of a join or cut feature repeats that join or cut. Put every join before the cuts that must stay open: a later join fills them.
- When a timeline feature fails, `solidcraft-cli run` writes nothing and the error names the feature. `run --in` and `snapshot` also accept a command script in place of a design.
- To build in the user's open app, see the bridged mode in [docs/mcp.md](https://github.com/bherbruck/solidcraft/blob/main/docs/mcp.md): the app and the server both start with extra flags, so ask the user.
