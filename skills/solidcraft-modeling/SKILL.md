---
name: solidcraft-modeling
description: Use when building a new part, enclosure, bracket, plate, flange or any other 3D solid in SolidCraft through its MCP server (tools such as find_commands, call_command, batch, measure, screenshot), or when a SolidCraft session is using many tool calls or tokens.
---

# SolidCraft modeling

## Overview
Work the part out as numbers first. Then build it and check each stage against values you computed yourself. Pick the tool by the work: **`run_script`** (one TypeScript program, see "Code mode" below) when the part has loops, a pattern of computed positions (bolt circles, fin or rib arrays, grids), or many features or parts in one go; **`batch`** for a short fixed list of steps and quick edits; `call_command` for one change. A clean build takes 3-4 build batches, about 10-13 calls with the checks. Command shapes, plane axes, ids, reply sizes and known traps are in `reference.md` next to this file, so you do not need to explore the command catalog.

**Build, check, fix.** Before you build, write down the checks the part must pass with the numbers you expect: critical dimensions and fits (an M6 clearance hole 6.4 to 6.6 mm), hole count and positions, walls and minimum thickness, manufacturability, and that it still rebuilds after a parameter change. Mass only against a weight budget, capacity only for a container: never plan or check by volume. Build, run them, fix what fails and run them again until every one passes; report the results and say plainly what still fails. Never say done without a passing check. Before each command, say what it should change and compare with what it did (`report: true` on `batch`, `delta: true` on `call_command`); after each step judge it (a refusal, a failing feature, or a wrong result that succeeded), give the cause in one line and fix that. The loop and the command for each check: "The check loop" in `solidcraft-checking`.

## Python or tool calls
When you can run Python and the part needs loops, computed positions or NumPy, script it with the `solidcraft` package from PyPI (`pip install solidcraft`): every command and MCP tool is a typed method, and a script costs fewer tokens than the same work as separate tool calls. Call the MCP tools directly when you have no Python, for a few quick changes, or to work in the user's open app. The script follows the same plan and checks as below:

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

## Code mode: one script over MCP
With only the MCP tools, a part with many steps, computed positions or loops goes in one `run_script` call, not a `batch` you write out by hand: a loop of 12 holes or 9 fins is three lines, each step is checked as it runs, and a wrong step stops the run before anything is built on it. It is a TypeScript program whose commands are functions (`solid.box({...})`), with an expectation on any step (`{expect: {bodies: 1, volume_mm3: ...}}`) and `check(ok, "what")` for your own numbers. The run stops at the first wrong step, names its line, and puts the design back. `dry_run: true` tries a change without keeping it. Guide and tested examples: `skill_reference {"skill":"solidcraft-modeling","file":"code-mode.md"}`.

## Before the first call
1. In SolidCraft's own chat or any MCP client, call `skill_reference {"skill":"solidcraft-modeling"}`. From a shell with no MCP session, run `solidcraft-cli skill solidcraft-modeling reference.md` and read its "Command scripts" section. Elsewhere, read `reference.md`.
2. Run `inspect_design {"measure":false,"sketches":false}`, even when you think the session is empty.
   - The SolidCraft server's instructions end with `Backend: connected to the SolidCraft app` when it drives the user's open app, and with `Backend: headless` otherwise.
   - In the app, `file.new` and `doc.open` leave a design with unsaved changes open: the new one opens in a tab beside it, and your next calls go there. Headless there is one design, so both discard unsaved work: if it has timeline features, ask first or save it. You can also build into the open design.
3. The user's current selection comes with every reply; when they say 'this', 'these' or 'the selected', use it. It is a text block at the end of a reply (`[Selected in SolidCraft right now: ...]`), left out when nothing is selected; faces and edges come with the names and indices the tools take.
4. Write a plan:
   - the parameters
   - the placement: centre the part on the origin so patterns and mirrors can work from the planes
   - every feature, with the world point you will use for each edge or face pick
   - the checks the result must pass, with the numbers you expect (bounding box, hole sizes and positions, walls)

## Build
- **Stages:** use one batch per stage:
  1. parameters, sketch, dimensions, finish and the first feature
  2. fillets and shell
  3. holes, cuts and patterns
- **Failures:** a batch is all-or-nothing. On failure, read `failed.index` and `failed.error`, fix that step only, and send the batch again. With `rolled_back: false` the steps in `applied` are still in the design, or it is not known whether it went back (`rollback_refused` or `restore_error` gives the reason): inspect the design and undo or delete what they made first.
- **Kept, but failing:** an error with `failing` and no `failed` means every step went through and is kept, but a feature now fails (a parameter change made a wall too thick, for example). Do not send the batch again: fix the feature (`timeline.edit`) or undo. A dry run (`dry_run: true`, `rolled_back: true`) kept nothing: do not undo, change the steps instead. A dry run with `rolled_back: false` left its steps in the design.
- **Risky steps:** put a risky step in a batch of its own, so a failure does not roll back the work around it. This covers booleans between curved faces that touch, and anything you have not done before.
- **Reply size:** in large designs, pass `"verbose": false` to `batch` (`call_command` already replies compactly and rejects `verbose`).
- **Sketch ids** start at 1 for each kind in each sketch (`l1`, `c1`, `a1`, `p1`).
  - Count what the earlier steps of that sketch created. For example, `rectangle.center` makes `l1`-`l6` and `p1`-`p5`.
  - If either coordinate names a parameter, the point can take the next `p` id. For example, draw `sketch.arc.three_point` from `p1` to `p2` with parameter `W` set to `40 mm`. With `through:["W/2","35"]`, the arc uses `p3` for the through point and the next `sketch.point` creates `p4`. With `through:[20,35]`, the next `sketch.point` creates `p3`.
  - Use known ids in the same batch. If unsure, end the batch at the step that creates the points and read `created.points` before using them. In a compact reply (`call_command`, or a batch with `verbose: false`), `created.points` can become `created.point_count`; read the ids from `sketch.inspect` instead.
- **Positions that must follow a parameter** come from:
  - sketch dimensions to `"origin"` with expression values (`"w/2 - wall - 6"`)
  - expression fields such as `solid.cylinder base:["w/2-6","d/2-6","wall"]`

  A plain number never follows a parameter.
- **Repeats:** `solid.pattern.rectangular` takes expression spacing; `solid.mirror` takes `XY`/`XZ`/`YZ`, a construction plane or `{origin, normal}` (origin coordinates may be length expressions such as `["half", 0, 0]`). A mirror or pattern feature can be mirrored or patterned again, up to 8 deep. For one made from `features`, list the feature it repeats too, or only its copies are copied. The `solid.mirror` row in `reference.md` has the exceptions (`bodies`, `faces`, `components`).
- **Standard hardware:** model screws, bolts and nuts with `parts.insert` (`family`, `size`, `length`) and the holes that receive them with `solid.hole` (a clearance bore through the clamped layers, a `thread` such as `"M6"` in the part that is tapped). A cylinder stood in a pocket as a "screw" has no shank, so it clamps nothing, yet it is closed and moves in a motion study. Use a head-only stand-in only when the user asks for one, and say so in the report.
- **Freeform shapes** (a mouse, a bottle, a car body) are Forms: sculpt a cage, then Finish. See "Forms: freeform shapes" in `reference.md`.
- **Cell grids:** `solid.cell_grid` cuts (or with `mode: raised` adds) a field of cells. `shape: sketch` repeats the one closed profile of another sketch (`cell_sketch`) on a lattice from `pitch_x`, `pitch_y`, `stagger` (0 to 1; 0.5 for brick and hexagonal layouts), `cell_angle`, `flip` and `cell_origin`; `clip` is `whole` by default for it and `snap` is refused. A pitch whose cells overlap or come nearer than `web` is refused.
- **Edge and face picks** snap to the nearest edge or face. An edge pick farther than 5% of the body's size from every edge is refused (`the nearest edge is 15.000 mm away`). On a large body that limit is wide (about 48 mm on a 949 mm board), so compute the exact midpoint from your geometry (the vertical corner edge of a centred box is `[w/2, d/2, h/2]`). A new fillet's or chamfer's reply lists in `picks` the edge each pick took and how far off the pick was, and its `warning` names a pick that is not on its edge.
  - Picks must be plain numbers.
  - A pick is resolved once and then follows its edge when parameters change.
  - A face can be given by name instead of a point (`faces:["F1:+z"]`, the `face` of `sheet.convert`). `body_topology` lists each face's `name`, a `point` that lies on it (the centroid of a face with a hole is in the hole) and, for a cylinder, `{origin, axis, radius}`.
- **Profiles:** extrude takes every region by default, and a region inside another is a hole in it: two concentric circles give a ring. A third circle inside the ring gives a separate disc body. Pass `profiles` to choose regions.
- **Order:** fillet the outside edges before you shell, so the shell follows the fillets. There are two exceptions:
  - An edge of the face the shell removes, such as the rim of an open box: round it after the shell, because the shell can fail on it.
  - A fillet between two curved faces, such as a sphere joined to a cylinder: older builds failed the shell on it with `offset: only bodies with planes, cylinders, cones, spheres and tori`, a message no build gives now (0.67.1 builds the shell after the fillet). Shell first, if you still want to. The inside corner then stays sharp, so the wall there is thinner than `thickness`.

## Verify
- **Each stage:** read the batch's `report` (`report: true`): which bodies each step added, removed or changed, and which features newly fail. A cut or hole that changed no body has missed, even though it reported success. Then run the stage's checks: `measure {}` (about 0.9 KB per body; `{"summary":true}` keeps name, bbox, face count and `closed`) for extents, and the commands of "The check loop" in `solidcraft-checking` for the rest.
- **Fit:** you cannot judge fit from pictures. After building a part of two or more bodies, and before a screenshot or `save`, run the full `inspect.interference {}`. Between steps, `{"bodies": [...], "against": "*"}` checks the bodies a step added or moved against the rest (a call made with `delta: true` names them in its `hint`), but never two other bodies against each other, so it does not replace the full check. A result with a non-empty `unchecked: [...]`, `budget_exceeded: true` or `truncated: true` is incomplete: `count: 0` does not clear those bodies, so check them another way or say which were not checked. Fix or declare every overlap: `intent: "unintended"` is a mistake to fix (move, resize or combine the bodies); an overlap that is meant to be there is declared with its reason, `exclude_pairs: [["Bush", "Housing", "press fit"]]`, and is then `intended` for the rest of the session.
- **Timeline health:** `inspect_design {"measure":false,"sketches":false}` shows each feature's `error` and `warning`.
- **Parameter test:** run `set_parameter`. Expect `errors: []`, then `measure` again; the COM and bbox should move by the amounts you computed. To try values without keeping them, `check_parameters {"set": {"L": "140 mm"}}` reports the errors and cylinder axes and puts the design back.
- **Compare proposals:** call `inspect.parameter_variants` through `call_command` with named sets of values when several parameters change together, or with `suppress: {feature: true|false}` to try a feature off or on. Compare the baseline and each result's regressions (and mass, against a weight budget) before applying a choice. Every variant starts from the open design and leaves it unchanged. To keep a choice as a print file, add `"export": {"variant": name, "paths": [one .stl, one .3mf, or both]}`: it is written from that variant's rebuilt copy, and the design is still left unchanged.
- **Positions:** `measure` does not say where a feature sits.
  - On an asymmetric part, check the COM shift you computed.
  - On a symmetric part (a mirrored or patterned layout) the COM does not move, so take a top-view screenshot and compare distances in pixels against a known size.
  - For round holes and bosses, `body_topology {"body":"Body1","faces":"cylinders"}`: one entry per cylinder (`radius`, `origin`, `axis`, `extent` along the axis, the merged faces' `names`), a few lines.
    - Holes of one radius on one axis line, such as blind holes from both sides, merge into one entry whose `extent` spans the material between them. Check their depths with `inspect.holes`.
    - Features that are not round, such as a square hole or a rectangular boss, have no cylinder entry. Check them with the top-view screenshot.
  - The full `body_topology` is a last resort: it costs 25-45 KB and splits cylinders into half faces.
- **Final look:** one `screenshot {"source":"model","view":"iso","width":480,"height":320}`. Use `"view":"top"` for features inside walls, which the iso view hides. For parts inside others, `"hide": ["Housing"]` or `"opacity": [{"percent": 25, "bodies": ["Housing"]}]` changes that one picture only; never make a material see-through for it.
  - For a design with several bodies, add `"labels":"bodies"` to match their names to the picture. The reply also lists visible bodies without a callout and bodies the camera cannot see.
  - `width` and `height` apply only to model renders.
  - Model renders and `solidcraft-cli snapshot` leave out canvases and decals (the plain body shows), and the reply does not say so (#33846). `browser.find {"kinds": ["canvas"]}` lists the canvases in the design. To see them, take a window screenshot from a bridged server (`"source":"window"`).
  - When the server is bridged, `source` defaults to the whole app window and `view` also turns the user's camera, so pass `"source":"model"` and leave out `view` unless the user wants the camera moved.

## Finish
`call_command file.export {"path":...}` writes `.step` for CAD, `.3mf`/`.stl` for printing, or `.urdf` (an assembly with joints, for robot simulators). `call_command file.save {"path":...}` writes `.sc` (`.solidcraft` files from earlier releases still open).

**3D printing.** A body is exported as it lies in the model, so a part modelled standing up reaches the slicer standing up. For each body to print:
1. Mark the flat face it prints on: `body.print_face {"body":"Body1","point":[x,y,z]}`, a point on that face.
2. Check the marks: `body.print_faces` returns `all_set: true` when every body has one, and `lost` for a mark whose face a change removed.
3. Export with `call_command {"id":"file.export","params":{"path":"part.3mf","lay_on_print_faces":true}}` (STL and 3MF only); the `export` tool (listed only with `--all-tools`) takes `lay_on_print_faces` too. `file.send_to_slicer` lays the bodies on their print faces without it. For several bodies in one file add `"side_by_side":true`: each is laid on its print face and they stand in rows, 5 mm apart; without it every laid body lies over the origin, one on another.

Each body is then written lying on its print face at Z = 0, also after later design changes. The export's `print_faces` lists the bodies it laid, and its `warnings` name each body that was written as it lies.

## Red flags

| Thought | Do instead |
|---|---|
| "List all commands first" | `reference.md`, or `find_commands {"query":"<distinctive word>"}`. The unfiltered list is over 100 KB. |
| "Inspect the sketch" | `sketch.solve` returns dof and the profile count in under 100 bytes. Run `sketch.inspect` on its own, never inside a big batch. |
| "new_design for a clean start" | In the app an unsaved design stays open in its own tab. Headless its unsaved changes are lost: save it or ask first. |
| "It reported ok, so it worked" | Only checks that pass against the numbers you wrote down count. |
