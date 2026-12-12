---
name: solidcraft-modeling
description: Use when building a new part, enclosure, bracket, plate, flange or any other 3D solid in SolidCraft through its MCP server (tools such as batch, execute, measure, screenshot).
---

# SolidCraft modeling

## Overview
Work the part out as numbers first. Then build it in small steps and check each step against values you computed yourself before you build the next one. A correct part matters far more than the number of calls it takes. Command shapes, plane axes, ids, reply sizes and known traps are in `reference.md` next to this file, so you do not need to explore the command catalog.

**Build, check, fix.** Before you build, write down the checks the part must pass with the numbers you expect: critical dimensions and fits (an M6 clearance hole 6.4 to 6.6 mm), hole count and positions, walls and minimum thickness, manufacturability, and that it still rebuilds after a parameter change. Mass only against a weight budget, capacity only for a container: never plan or check by volume. Build, run them, fix what fails and run them again until every one passes; report the results and say plainly what still fails. Never say done without a passing check. Before each command, say what it should change and compare with what it did (`report: true` on `batch`, `delta: true` on `execute`); after each step judge it (a refusal, a failing feature, or a wrong result that succeeded), give the cause in one line and fix that. The loop and the command for each check: "The check loop" in `solidcraft-checking`.

## Small, checked steps
1. **Numbers first:** your first output, before any modelling call, is the check list: each thing the finished part must pass, with the number you expect and the tolerance. Add the datums, the key dimensions and the hole coordinates (see "Before the first call").
2. **Size each step by what you can check, not by how big it is:** one call is one thing whose outcome you can predict as numbers. A sketch and its extrude give a known bounding box; a hole pattern gives a known count and known centres. Send a single command through `execute` with `delta: true`, a group as a `batch` with `report: true`.
3. **Predict, run, compare, every step:** before the step, write down its result as numbers (body count, bounding box, a hole's diameter and centre). After it, read the report or delta and compare; `expect {bodies, bbox}` on the call checks it for you. No error is not a pass: the dangerous case is a step that succeeded but is wrong, such as a fillet that ate an edge or a cut that went through the wrong face.
4. **Stop on any surprise:** a refusal, a failing feature, a cut that changed no body, a number that is off, a failed expectation anywhere, including the final re-check. Reconcile it before you build anything on top of it or tell the user anything passed: fix the model, or recompute and show why your prediction was wrong. Never report a pass over a mismatch. A step built on a wrong result hides the error and every later step inherits it. Take `edit.checkpoint` before a risky operation.
5. **Look at milestones:** take a screenshot after the base shape, after a shell and at the end. Some errors only show in a picture. It does not replace a numeric check.
6. **Prove it at the end:** run the full check list, then change the key parameters, rebuild, run the checks again, and set them back. A mismatch here is a surprise like any other (step 4).
7. **Batches and scripts** are only for replaying a design that is already proven, or for edits that are truly independent and trivially predictable, such as several parameter changes at once. Check their result before you go on, and split them when it misses.

## Python
The `solidcraft` package from PyPI (`pip install solidcraft`) drives every command and MCP tool as a typed method. Use a script to rebuild a design you have already built and checked step by step: other sizes of it, a design kept in a repo, a proven layout repeated with loops or NumPy. Do not write a first build as one script; build it in checked steps first. A script follows the same plan and checks as below:

```python
import numpy as np
import solidcraft as sc

with sc.session() as d:
    d.cmd.solid.box(length=60, width=40, height=8, body_name="Plate")
    a = np.linspace(0, 2 * np.pi, 6, endpoint=False)
    for p in np.column_stack([30 + 15 * np.cos(a), 20 + 15 * np.sin(a), np.full(6, 8.0)]):
        d.cmd.solid.hole(position=p, diameter=4)
    print(d.changes())  # + Plate: vol 18596.8142  bbox [0, 0, 0]..[60, 40, 8]  faces 12
```

It runs SolidCraft's CLI: an installed SolidCraft app (`SolidCraft --cli`) or `solidcraft-cli` on `PATH`, the same minor version or newer; without one it downloads its own version's CLI once. `sc.find("fillet")` lists command ids with their parameters. More: [docs/python-api.md](https://github.com/tangency-labs/solidcraft/blob/main/docs/python-api.md).

## Before the first call
1. In SolidCraft's own chat or any MCP client, call `skill_reference {"skill":"solidcraft-modeling"}`. From a shell with no MCP session, run `solidcraft-cli skill solidcraft-modeling reference.md` and read its "Command scripts" section. Elsewhere, read `reference.md`.
2. Run `inspect_design {"measure":false,"sketches":false}`, even when you think the session is empty.
   - The SolidCraft server's instructions end with `Backend: connected to the SolidCraft app` when it drives the user's open app, and with `Backend: headless` otherwise.
   - If the design has timeline features, ask before calling `new_design` or `open`, because both discard unsaved work. You can also build into the open design.
3. The user's current selection comes with every reply; when they say 'this', 'these' or 'the selected', use it. It is a text block at the end of a reply (`[Selected in SolidCraft right now: ...]`), left out when nothing is selected; faces and edges come with the names and indices the tools take.
4. Write a plan:
   - the parameters and datums
   - the placement: centre the part on the origin so patterns and mirrors can work from the planes
   - every feature, with the world point you will use for each edge or face pick
   - the checks the result must pass, with the numbers you expect (bounding box, hole sizes and positions, walls)

## Build
- **Order:** parameters, then the first sketch and its feature, then fillets and shell, then holes, cuts and patterns. Each feature is its own checked step.
- **Failures:** a batch is all-or-nothing. On failure, read `failed.index` and `failed.error`, fix that step only, and send it again.
- **Kept, but failing:** an error with `failing` and no `failed` means every step went through and is kept, but a feature now fails (a parameter change made a wall too thick, for example). Do not send the step again: fix the feature (`timeline.edit`) or undo. A dry run (`dry_run: true`, `rolled_back: true`) kept nothing: do not undo, change the steps instead.
- **Risky steps:** never group a risky step with others. This covers booleans between curved faces that touch, and anything you have not done before.
- **Reply size:** in large designs, pass `"verbose": false` to `batch` and `execute`.
- **Sketch ids are predictable,** so the dimensions in a sketch's group can use them:
  - Each sketch counts each kind from 1 (`l1`, `c1`, `a1`, `p1`).
  - Count what the earlier steps of that sketch created. For example, `rectangle.center` makes `l1`-`l6` and `p1`-`p5`.
  - Compare the reply's `created` ids with your count, and `sketch.solve` dof with 0, before the feature built from the sketch.
- **Positions that must follow a parameter** come from:
  - sketch dimensions to `"origin"` with expression values (`"w/2 - wall - 6"`)
  - expression fields such as `solid.cylinder base:["w/2-6","d/2-6","wall"]`

  A plain number never follows a parameter.
- **Repeats:** `solid.pattern.rectangular` takes expression spacing; `solid.mirror` takes `XY`/`XZ`/`YZ`, a construction plane or `{origin, normal}` (origin coordinates may be length expressions such as `["half", 0, 0]`). A mirror or pattern feature cannot be mirrored or patterned again.
- **Cell grids:** `solid.cell_grid` cuts (or with `mode: raised` adds) a field of cells. `shape: sketch` repeats the one closed profile of another sketch (`cell_sketch`) on a lattice from `pitch_x`, `pitch_y`, `stagger` (0 to 1; 0.5 for brick and hexagonal layouts), `cell_angle`, `flip` and `cell_origin`; `clip` is `whole` by default for it and `snap` is refused. A pitch whose cells overlap or come nearer than `web` is refused.
- **Edge and face picks** snap to the nearest edge or face. An edge pick farther than 5% of the body's size from every edge is refused (`the nearest edge is 15.000 mm away`). On a large body that limit is wide (about 48 mm on a 949 mm board), so compute the exact midpoint from your geometry (the vertical corner edge of a centred box is `[w/2, d/2, h/2]`).
  - Picks must be plain numbers.
  - A pick is resolved once and then follows its edge when parameters change.
  - A face can be given by name instead of a point (`faces:["F1:+z"]`, the `face` of `sheet.convert`). `body_topology` lists each face's `name`, a `point` that lies on it (the centroid of a face with a hole is in the hole) and, for a cylinder, `{origin, axis, radius}`.
- **Profiles:** extrude takes every region by default, and a region inside another is a hole in it: two concentric circles give a ring. A third circle inside the ring gives a separate disc body. Pass `profiles` to choose regions.
- **Order:** fillet the outside edges before you shell, so the shell follows the fillets. There are two exceptions:
  - An edge of the face the shell removes, such as the rim of an open box: round it after the shell, because the shell can fail on it.
  - A fillet between two curved faces, such as a sphere joined to a cylinder: the shell then fails with `offset: only bodies with planes, cylinders, cones, spheres and tori`. Shell first. The inside corner then stays sharp, so the wall there is thinner than `thickness`.

## Verify
- **Each step:** read its `report` (`report: true` on `batch`) or `delta` (`delta: true` on `execute`): which bodies it added, removed or changed, and which features newly fail. A cut or hole that changed no body has missed, even though it reported success. Then run the step's checks: `measure {}` (about 0.9 KB per body; `{"summary":true}` keeps name, bbox, face count and `closed`) for extents, and the commands of "The check loop" in `solidcraft-checking` for the rest.
- **Timeline health:** `inspect_design {"measure":false,"sketches":false}` shows each feature's `error` and `warning`.
- **Parameter test:** run `set_parameter`. Expect `errors: []`, then `measure` again; the COM and bbox should move by the amounts you computed. To try values without keeping them, `check_parameters {"set": {"L": "140 mm"}}` reports the errors and cylinder axes and puts the design back.
- **Compare proposals:** call `inspect.parameter_variants` through `execute` with named sets of values when several parameters change together. Compare the baseline and each result's regressions (and mass, against a weight budget) before applying a choice. Every variant starts from the open design and leaves it unchanged.
- **Positions:** `measure` does not say where a feature sits.
  - On an asymmetric part, check the COM shift you computed.
  - On a symmetric part (a mirrored or patterned layout) the COM does not move, so take a top-view screenshot and compare distances in pixels against a known size.
  - For round holes and bosses, `body_topology {"body":"Body1","faces":"cylinders"}`: one entry per cylinder (`radius`, `origin`, `axis`, `extent` along the axis, the merged faces' `names`), a few lines.
    - Holes of one radius on one axis line, such as blind holes from both sides, merge into one entry whose `extent` spans the material between them. Check their depths with `inspect.holes`.
    - Features that are not round, such as a square hole or a rectangular boss, have no cylinder entry. Check them with the top-view screenshot.
  - The full `body_topology` is a last resort: it is 25-45 KB, splits cylinders into half faces, and buries the numbers you are checking.
- **Final look:** one `screenshot {"source":"model","view":"iso","width":480,"height":320}`. Use `"view":"top"` for features inside walls, which the iso view hides.
  - `width` and `height` apply only to model renders.
  - When the server is bridged, `source` defaults to the whole app window and `view` also turns the user's camera, so pass `"source":"model"` and leave out `view` unless the user wants the camera moved.

## Finish
`export {path}` writes `.step` for CAD, `.3mf`/`.stl` for printing, or `.urdf` (an assembly with joints, for robot simulators). `save {path}` writes `.sc` (`.solidcraft` files from earlier releases still open).

**3D printing.** A body is exported as it lies in the model, so a part modelled standing up reaches the slicer standing up. For each body to print:
1. Mark the flat face it prints on: `body.print_face {"body":"Body1","point":[x,y,z]}`, a point on that face.
2. Check the marks: `body.print_faces` returns `all_set: true` when every body has one, and `lost` for a mark whose face a change removed.
3. Export through `execute`, since the `export` tool does not pass the option: `execute {"command":"file.export","params":{"path":"part.3mf","lay_on_print_faces":true}}` (STL and 3MF only). `file.send_to_slicer` lays the bodies on their print faces without it.

Each body is then written lying on its print face at Z = 0, also after later design changes. The export's `print_faces` lists the bodies it laid, and its `warnings` name each body that was written as it lies.

## Red flags

| Thought | Do instead |
|---|---|
| "List all commands first" | `reference.md`, or `list_commands {"filter":"<distinctive word>"}`. The unfiltered list is over 100 KB. |
| "Inspect the sketch" | `sketch.solve` returns dof and the profile count. Run `sketch.inspect` in a call of its own. |
| "Send the whole part in one batch" | A step that does the wrong thing can still succeed, and every later step builds on it unseen. One step, one check. |
| "new_design for a clean start" | When the server is bridged, ask first. |
| "It reported ok, so it worked" | Only checks that pass against the numbers you wrote down count. |
