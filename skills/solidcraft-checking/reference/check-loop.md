# Build, check, fix: the checks and the commands that run them

The loop is in `solidcraft-checking` (SKILL.md, "The check loop"). This file maps each kind of check to the command that answers it with a number, then works two designs through the loop. Every command here runs through `call_command` or as a `batch` step; `describe_command {"id":...}` (or `find_commands` in the core listing) gives its full parameters.

## Write the checks first

Before the first build call, write a table: what must be true, the command that measures it, the number you expect, and the tolerance. Work the expected numbers out by hand from the request, not from what SolidCraft builds. A check whose expected value came from the model checks nothing.

| Check | Expected | Tolerance |
|---|---|---|
| Crank stroke | 2 × 25 = 50 mm | 0.01 mm |

## Which command answers which check

**Size and shape**
- `batch` with `report: true`, or `call_command` with `delta: true`: which bodies each step added, removed or changed and which features newly fail. Compare with what you said the step would do; a cut that changed no body has missed.
- `expect {bodies, bbox}` on `batch` (a one-step `batch` for a single command; `call_command` does not take it): the server checks the body count and bounding box after the call and answers `expectation.ok` with a `mismatch` list.
- `measure {}` per body: bbox, face count, `closed`. `inspect.measure {"within":{...}}` measures only what lies in a box.
- `body_topology {"body":...,"faces":"cylinders"}`: each round hole or boss with `radius`, `origin` and `axis`. `inspect.holes {"body":...}` lists every hole with `center`, `axis`, `diameter`, `depth`, `through` and its thread.
- `inspect.check_body {"bodies":[...], "tiny_mm":0.05}`: is the body sound? `verdict` is `sound`, `usable` (notes only) or `errors`; each finding has a `kind` (`invalid`, `crossing`, `open_edge`, `crowded_edge`, `short_edge`), `why` and, where one is known, the `edge` or `face` and a point `at` (`invalid` has none). `complete: false` with `verdict: null` means something was not checked (`not_checked` says what, a mesh body for one): that is no pass.
- `inspect.parameter_sweep {"parameter":..., "from":..., "to":..., "steps":...}`: rebuilds a copy at each value and answers `ok`, `failed`, `sketches_flipped` and `joints_lost` per value. `inspect.parameter_variants` compares named sets of values, and of features switched on or off (`suppress`).

**Degrees of freedom and motion**
- `joint.list`: `dof` per occurrence (6 free, 0 fixed), `conflicts` (a loop that cannot close), `floating` (a chain joined to nothing grounded). Each moving part must report the count you wrote down; `conflicts` and `floating` must be empty.
- `joint.drive {"joint":..., "value":...}`: read `moved`, `held` and `stopped_by_loop`, then `occurrence.properties {"occurrence":...}` for the part's world bbox and centre of mass at that pose.
- `joint.find_limits {"joint":...}`: per value `min`, `max` and what stops it (`min_by`/`max_by`: a pair of parts, `"loop"`, `"limit"`, or `"turn"` when it turns a full turn and meets nothing). Set the limits from it with `joint.limits {"joint":..., "min":..., "max":...}`.
- `joint.reach {"occurrence":..., "point":[x,y,z]}`: solves the chain toward a world point; read `reached` and `error_mm`, and `stopped_by_limit` when it falls short.
- `motion.trace {"occurrence":..., "point":..., "joint":..., "from":..., "to":...}` and `motion.plot` give a point's path, speed and acceleration without changing the design.

**Interference and clearance**
- `inspect.interference {}`: overlapping bodies at the pose now, `count` and `interferences`. `inspect.clearance {"clearance":2}` lists `overlaps` and the pairs closer than 2 mm (`near`, nearest first). A part that rubs or will not fit with real tolerances often overlaps nothing: run `inspect.clearance` with the smallest gap you accept, not only `inspect.interference`.
- Each overlap has an `intent`: `unintended`, or `intended:` and why (a Combine takes both bodies, a screw in its own tapped hole, or a pair you declared). Declare the joins that are meant to be there once, with a reason: `inspect.interference {"exclude_pairs":[["Wire:1","Board:1","soldered to its pad"]]}`. Each side is a body or an occurrence; an occurrence covers every body under it. That call leaves the pair out; later checks in the same session list it as `intended: declared (soldered to its pad)`, so only the real clashes are `unintended`. Opening the design again forgets the declarations, so keep the list in your script. `skip_within: "occurrence"` leaves out pairs inside one part, such as the bodies of an imported connector.
- To check one part against the rest, name it in `bodies` and the others in `against` (`inspect.interference {"bodies":[...], "against":"*"}`: against every other body). This is much faster on a big assembly than every pair. `"against": "*"` without `bodies` checks every pair, as leaving `against` out does. A list in `against` without `bodies` checks only the listed bodies against everything else, not the other bodies against each other.
- `motion.interference {"study":..., "occurrences":[...], "against":[...], "exclude_pairs":[[a,b]]}`: plays a motion study on a copy and answers `clear: true` only when every sample was checked and nothing collides. `truncated: true` means it stopped early: give it more `budget_s` and run it again.
- `inspect.sweep_clearance {"occurrence":..., "joint":..., "from":..., "to":..., "step":..., "against":[...], "clearance":...}`: `bodies` limits the moving side to a few bodies of the occurrence (the rest moves with them and is not checked); per pair the `min_clearance`, where it is (`at`), the two nearest points there (`from`, `to`) and `first_contact`; `sampling` says that only the positions tried were measured.
- `joint.sweep` answers how far a joint can go before two parts touch (`stopped_at`, `stopped_by`, `min_gap_mm`).

**Placing parts and checking how they go in**
- Place a part by its faces, not by a rotation matrix you compose: `occurrence.align {"occurrence":..., "from_face":[x,y,z], "to_face":[x,y,z]}` turns and moves it so the picked planar face lies on the target face's plane. `coaxial: true` with two `{"at":[x,y,z],"snap":"circle_center"}` sides puts a pin or plug on a hole's axis and keeps its place along it.
- Seat a part until it touches, in one call: `occurrence.move {"occurrence":..., "translate":[0,0,-20], "until_contact":{}}` moves it along `translate` (the direction and the longest travel; the parent's axes unless `"space":"world"`) only until one of its bodies touches another, found on the exact swept volume, so nothing thin is passed through. Read the reply's `until_contact`: `travel_mm` (how far it moved), `stopped_by` (`{a, b}`, or `null` when it met nothing and moved the whole way), `touching_at_start` and `overlapping_at_start`, and `unchecked`: pairs it could not measure (a mesh or open body). Those did not stop it, so a move with any there is not proven clear: `stopped_by` is `null` even if the part went through one. A part touching another where it starts may slide along it but is not pushed into it; one already overlapping another (a plug partly in its socket) is pushed on. Its options go inside `until_contact`: `"until_contact":{"clearance":0.2, "against":[...]}` stops 0.2 mm short of the parts named in `against` (default: every other solid body). A part inside a component placed twice needs its `path`. For an estimate without moving anything, `inspect.sweep_clearance {"occurrence":..., "direction":[x,y,z], "from":0, "to":20, "step":0.5, "contact_tolerance":0.01}` answers each pair's `first_contact` on a copy. It is not the stop `until_contact` makes: its `direction` is in world coordinates (give the move `"space":"world"` to compare), it checks only the positions `step` apart, so a part thinner than `step` can fall between them, and a pair already overlapping where it starts reports contact there, which does not stop `until_contact`. With a slider joint and a contact set (`contact.create`), `joint.drive` past the contact stops at it instead (`stopped_by_contact`).
- An insertion or removal path (a plug into its socket, a battery sliding out): the same `inspect.sweep_clearance` call along the path, with `against` the parts it must miss and `clearance` the gap it needs. Read `overlap_intervals` and `unchecked_steps`: any run of positions means it does not go in, and the path is clear only when there is none and `unchecked_steps` is 0 (a position that could not be measured is not a clear one). It checks only the positions `step` apart, so choose a `step` smaller than the thinnest part in the way. `ignore_after_contact` leaves out the pair that is meant to meet at the end.
- Tool access: `inspect.socket_reach {"edge":[x,y,z], "diameter":..., "length":...}` checks a cylinder of the tool's diameter out from a circular edge (a screw head, a hole's rim) and answers `clear` and what `blocked` it. A soldering iron at a round pad, or at a pin's rim, is the same check with the iron's diameter. It needs a circular edge: a rectangular pad has none, and the call refuses it.

**Holes and free space on bought parts**
- Fasteners: compare the screw count you were asked for with `inspect.fastener_rationalize {}`. It counts only library fasteners, by SKU, and a subassembly placed twice counts its screws once, so expand the placements and count screws you drew yourself separately before treating a number as missing hardware. Check with `inspect.hole_stacks {}` that holes line up through every part a screw clamps; the empty call leaves out standard-part bodies (washers, nuts), so list them in `bodies` together with the plates they clamp. Closed bodies, no interference and a running motion study do not show that a screw holds anything.
- An imported STEP part is exact geometry: read it with commands, not by parsing the file. `inspect.holes {"body":...}` lists each hole with `center`, `axis`, `diameter` and `depth`; `inspect.hole_stacks {}` finds holes that line up through several parts, such as a board stack's mounting holes.
- Insert a bought part with `file.insert_step {"path":...}`. It keeps a link to the STEP file by default, but a new design still saves a copy of the linked bodies. Save it once with `file.save {"linked_bodies": false}` to keep only the link (see "Kept in a repo" in SKILL.md, which lists when the bodies are kept all the same). `component.insert_design` is for SolidCraft designs and files an importer plugin reads; it does not read STEP files.
- Free space: `view.pick {"rays":[{"origin":[x,y,z],"dir":[dx,dy,dz]}]}` answers where each ray first meets a body, with its `point`, `normal`, `face` and `depth` (the distance), on the exact faces and with no app needed. `all: true` lists every body the ray passes, nearest first. A few rays give a bay's floor height and wall positions without a mesh export. Rays meet only shown bodies (`bodies` narrows them to some of the shown ones): show a hidden part first for a ray to hit it. A ray that misses a body does not prove the body is hidden: read `visible` instead (next line).
- Hidden bodies: `inspect_design {"measure":false,"sketches":false,"timeline":false}` gives each body's `visible`, one entry per placed copy. It is `false` whether the body itself, a placement above it, its Browser folder or an Isolate hides it.

**Cables and wires**
- Save a run as a route: `route.create {"anchors":[{"occurrence":..., "point":[x,y,z]}, ...], "od":...}`. Each anchor is kept on its part, so the route follows the part when it moves; `route.list` names any anchor whose part was deleted or replaced.
- `route.check {"route":..., "joint":..., "from":..., "to":..., "radius":...}` walks a motion. `lengths_mm` is the straight line through the anchors at every pose, and `length.min_mm`, `max_mm` and `swing_mm` sum it up: the anchors' reach, not the cable along its bends. `routed_mm` is the cable's length along the path the route lays, bends included. It also answers each bend (`turns`) and with `cut_length` the spare length and the deepest `slack_loop`. Give the cable's outside diameter as `od` (or save it on the route): a turn whose anchor radius is less than half of it has `folds: true`, because the cable cannot bend that tight without folding its inner side, and in `rounded.samples` a corner marked `round` that tight is `result: "folds"`, with no length, where it would otherwise be `fits`. A pose whose arcs do not fit at all (`short_span` and the others) keeps that result, so read `turns[].folds` for the fold itself. `od` alone asks for this check and no clearance. With the cable's `lengths`, `shape` solves the curve the cable takes: `tightest` is its smallest bend radius, `poses_below_radius` counts the poses that bend it tighter than the `radius` you give, and with `od` it reports `self_contact`, a bend so tight the cable runs into itself. `against` checks the tube around the route for clearance to the parts you name.
- `route.body {"route":..., "body_name":...}` adds the cable as a body, rebuilt as the parts move, for interference checks and exports. A route without `lengths` is swept along its anchors, and a corner it turns at must be rounded (`"round": true, "radius":...` on the anchor); `"corner_radius":...` rounds every corner the route leaves sharp for the body only, smaller where a corner's neighbours are too close (the reply's `warning` names those).
- A flat cable (a ribbon, such as a flat flexible cable): `route.create {"section":{"kind":"ribbon","width":...,"thickness":...}, "anchors":[{..., "normal":[x,y,z]}, ...]}` instead of `od`. An anchor's `normal` is the way the ribbon's face looks there; a rounded corner without one lies flat round its bend. Between the anchors that hold its face it twists evenly. `route.check` then answers `ribbon`: each corner's `edgewise_deg` (0 bends it over its face; above 1° it is `edgewise`, a bend in its own plane that creases it) and each twist's `deg_per_mm`. `route.body` sweeps its rectangle. A ribbon of set `lengths` is not solved yet.
- A harness that splits: save the trunk as one route, then each branch with `route.create {"from":{"route":"Trunk","anchor":1}, "anchors":[...]}`, where `anchors` are only the ones after the split. The branch's anchor 0 is the trunk's anchor, so it moves with it, and it stays with that place when you edit the trunk's anchors. Split at an end or a plain anchor, not one that is `round` or `slides`. `route.check` on the trunk answers `branch.harness`: `total_segment_mm` is the cable to buy, the shared trunk counted once, and each segment's `conductor_mm` is the length of a wire from the start to that branch's end. A `null` there means a cable cannot be laid at that pose. `inspect.interference` and `inspect.clearance` take the branch bodies' overlap at the split as intended, and still report the two meeting anywhere else; `motion.interference` does not know the split and reports it: leave the pair out with `exclude_pairs` there, and check the poses that matter with `inspect.interference`.

**Mass and stability**
- `assembly.mass_properties {}`: mass, centre of mass and inertia per occurrence and per rigid group. Hidden bodies count, here and in `measure`: to leave them out, add up the `mass_g` that `measure` gives for the bodies whose `visible` in `inspect_design` is `true` (a body has the same `name` in both replies).
- `assembly.stability {"contacts":[{"point":[x,y,z]}, ...], "study":..., "payload":{"mass_kg":..., "point":[x,y,z]}}`: `stable`, `margin_mm` (negative outside the support polygon) and, with a study, the margin at every sample.

**Manufacturability**
- `inspect.machinability {"bodies":[...], "machine":"3plus2", "min_internal_radius_mm":3, "tool_diameters_mm":[6,10]}`: `summary.errors`, `summary.machinable_in_setups`, and each `issues` entry with its `location`. Only planes and cylinders are judged for undercuts: read `unjudged_faces` (cone, sphere, torus and spline faces) and `warnings` before trusting `machinable_in_setups`.
- `inspect.undercuts {"body":"Case","pull":[0,0,1]}` for a part pulled out of a mold: read `clear`. If it is false, read `complete`, `undercuts`, `possible_undercuts`, `sealed` and `unchecked`. When `complete` is false the check did not finish or could not judge everything, even if all four lists are empty: `limit_reached` says whether the work limit ended it. A part that is clear can still lock in a mold split at a flat plane.
- `inspect.thickness {"min":"2 mm"}`: `thinnest` (`body`, `thickness`, `point`) of all the bodies measured; `left_out` and `measuring` name bodies it has no number for yet. `complete: false` means some points or bodies were not checked (`incomplete` says which), so `below_min: 0` is no pass: check a piece of the body at a time when the check ran out of work, and give `edge_margin` (such as 0.5 mm) when the points are on sharp edges.
- `inspect.minimum_radius {"faces":[[x,y,z]]}`: `min_radius` and `at`; with no picks, every face of every shown body; a pick finds only shown bodies.
- `inspect.overhang.report {"angle":45}` for 3D printing; `body.print_faces` before an STL or 3MF export.
- `inspect.draft {"pull":[0,0,1],"angle":1}` shades the view only and answers no numbers: use it to look, and read a face's draft with `inspect.value_at`.
- `inspect.value_at {"body":..., "at":[x,y,z], "values":["draft","curvature"], "pull":[0,0,1]}`: the exact `draft_deg` and `curvature` (`min_radius_mm`) of the face at that point.
- `inspect.value_at {"body":"Plate","at":[5,5,0],"values":["thickness","overhang"],"method":"ray","direction":"Z"}` reads `thickness_mm` and signed `overhang_deg` at the same point. An underside reads +90°. Check `overhang` for the limit test and `on_build_plate` for plate contact. Read `note` when a requested number is absent. A measured zero is valid.
- Omitted options use the matching active analysis settings. To make a check independent of them, also set `edge_margin`, `angle` and `angle_tolerance_deg`.

Screenshots are for the user to look at. They are not checks: a part can look right and be 0.5 mm off, or collide at one step of 72.

## Worked example: a single-cylinder engine

Block grounded; crank on a revolute about Y through the origin; rod pinned to the crank at the crank pin and to the piston at the wrist pin; piston on a slider along Z in the block. Crank radius r = 25 mm, rod length L = 90 mm, so at 0° the wrist pin is at z = r + L = 115.

Checks, written before building:

| Check | Command | Expected |
|---|---|---|
| One degree of freedom | `joint.list` | crank, rod and piston `dof` 1 each; `conflicts` and `floating` empty |
| Crank turns a full turn | `joint.find_limits {"joint":"Crank"}` | `min_by` and `max_by` both `"turn"` |
| Stroke = 2r | `joint.drive` Crank to 0, then 180; `occurrence.properties {"occurrence":"Piston:1"}` | centre of mass z falls by 50.00 mm (±0.01) |
| Mid-stroke follows the rod | drive to 90 | piston z falls by 115 − √(L² − r²) = 28.54 mm, not 25 |
| No collision through the turn | `motion.study {"name":"Turn","steps":72,"keys":[{"joint":"Crank","points":[[0,0],[72,360]]}]}`, then `motion.interference {"study":"Turn"}` | `clear: true`, `truncated: false` |
| Rod clears the bore | `inspect.sweep_clearance {"occurrence":"Rod:1","joint":"Crank","from":0,"to":360,"step":5,"against":["Block:1"],"clearance":1}` | no pair under 1 mm |

Run them after the joints are in. A failure points at the fix: a stroke of 49.6 mm means the crank pin is not at 25 mm; a collision at step 18 (90°) between rod and block is the rod's sweep against the bore wall, so widen the slot or slim the rod, then run every check again, not only the one that failed. Exclude a pin-in-hole pair from `motion.interference` (`exclude_pairs`) only when it overlaps by design, and say so in the report.

## Worked example: a robot arm

Base grounded; J1 revolute about Z (±170°), J2 shoulder and J3 elbow revolute about Y (−90° to 90°, −135° to 135°), upper arm 300 mm, forearm 250 mm, gripper at the wrist. Parts milled from aluminium with 6 and 10 mm cutters. It must reach 500 mm out with a 2 kg payload and not tip.

| Check | Command | Expected |
|---|---|---|
| Joints and DOF | `joint.list` | one more `dof` per joint down the chain, as you counted; no `conflicts` |
| Limits | `joint.find_limits` per joint | each range at least the one asked for, stopped where you expect (`"limit"` or a named pair), never by the link next door at a pose you need |
| Reach | `joint.reach {"occurrence":"Gripper:1","point":[500,0,150]}` (shoulder at z = 150) | `reached: true`, `error_mm` under 0.1 |
| Out of reach is refused | `joint.reach` to a point 560 mm from the shoulder (past 300 + 250) | `reached: false` |
| No self-collision | a study through each joint's range, then `motion.interference {"study":...}` | `clear: true` |
| Machinable | `inspect.machinability {"bodies":["UpperArm","Forearm"],"machine":"3plus2","tool_diameters_mm":[6,10]}` | `summary.errors` 0, `machinable_in_setups` true |
| Walls | `inspect.thickness {"min":"3 mm"}` | `complete` is true and `thinnest.thickness` at least 3 |
| Bearing bores | `inspect.holes {"body":"UpperArm"}` | diameters and centres from your plan |
| Doesn't tip | `assembly.stability` with the base's feet as `contacts`, the study, `"payload": {"mass_kg":2, ...}` | `stable` at every sample, `margin_mm` above your margin |

## Report

List every check with its expected value, the measured one and pass or fail. When one still fails after you tried, say so first and say what you tried; never call the design done while a check fails.
