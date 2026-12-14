# Build, check, fix: the checks and the commands that run them

The loop is in `solidcraft-checking` (SKILL.md, "The check loop"). This file maps each kind of check to the command that answers it with a number, then works two designs through the loop. Every command here runs through `execute` or as a `batch` step; `describe_command {"id":...}` (or `find_commands` in the core listing) gives its full parameters.

## Write the checks first

Before the first build call, write a table: what must be true, the command that measures it, the number you expect, and the tolerance. Work the expected numbers out by hand from the request, not from what SolidCraft builds. A check whose expected value came from the model checks nothing.

| Check | Expected | Tolerance |
|---|---|---|
| Crank stroke | 2 × 25 = 50 mm | 0.01 mm |

## Which command answers which check

**Size and shape**
- `batch` with `report: true`, or `execute` with `delta: true`: which bodies each step added, removed or changed and which features newly fail. Compare with what you said the step would do; a cut that changed no body has missed.
- `expect {bodies, bbox}` on `batch` or `execute`: the server checks the body count and bounding box after the call and answers `expectation.ok` with a `mismatch` list.
- `measure {}` per body: bbox, face count, `closed`. `inspect.measure {"within":{...}}` measures only what lies in a box.
- `body_topology {"body":...,"faces":"cylinders"}`: each round hole or boss with `radius`, `origin` and `axis`. `inspect.holes {"body":...}` lists every hole with `center`, `axis`, `diameter`, `depth`, `through` and its thread.
- `inspect.parameter_sweep {"parameter":..., "from":..., "to":..., "steps":...}`: rebuilds a copy at each value and answers `ok`, `failed`, `sketches_flipped` and `joints_lost` per value. `inspect.parameter_variants` compares named sets of values.

**Degrees of freedom and motion**
- `joint.list`: `dof` per occurrence (6 free, 0 fixed), `conflicts` (a loop that cannot close), `floating` (a chain joined to nothing grounded). Each moving part must report the count you wrote down; `conflicts` and `floating` must be empty.
- `joint.drive {"joint":..., "value":...}`: read `moved`, `held` and `stopped_by_loop`, then `occurrence.properties {"occurrence":...}` for the part's world bbox and centre of mass at that pose.
- `joint.find_limits {"joint":...}`: per value `min`, `max` and what stops it (`min_by`/`max_by`: a pair of parts, `"loop"`, `"limit"`, or `"turn"` when it turns a full turn and meets nothing). Set the limits from it with `joint.limits {"joint":..., "min":..., "max":...}`.
- `joint.reach {"occurrence":..., "point":[x,y,z]}`: solves the chain toward a world point; read `reached` and `error_mm`, and `stopped_by_limit` when it falls short.
- `motion.trace {"occurrence":..., "point":..., "joint":..., "from":..., "to":...}` and `motion.plot` give a point's path, speed and acceleration without changing the design.

**Interference and clearance**
- `inspect.interference {}`: overlapping bodies at the pose now, `count` and `interferences`. `inspect.clearance {"clearance":2}` lists `overlaps` and the pairs closer than 2 mm (`near`, nearest first).
- `motion.interference {"study":..., "occurrences":[...], "against":[...], "exclude_pairs":[[a,b]]}`: plays a motion study on a copy and answers `clear: true` only when every sample was checked and nothing collides. `truncated: true` means it stopped early: give it more `budget_s` and run it again.
- `inspect.sweep_clearance {"occurrence":..., "joint":..., "from":..., "to":..., "step":..., "against":[...], "clearance":...}`: per pair the `min_clearance`, where it is (`at`) and `first_contact`.
- `joint.sweep` answers how far a joint can go before two parts touch (`stopped_at`, `stopped_by`, `min_gap_mm`).

**Mass and stability**
- `assembly.mass_properties {}`: mass, centre of mass and inertia per occurrence and per rigid group.
- `assembly.stability {"contacts":[{"point":[x,y,z]}, ...], "study":..., "payload":{"mass_kg":..., "point":[x,y,z]}}`: `stable`, `margin_mm` (negative outside the support polygon) and, with a study, the margin at every sample.

**Manufacturability**
- `inspect.machinability {"bodies":[...], "machine":"3plus2", "min_internal_radius_mm":3, "tool_diameters_mm":[6,10]}`: `summary.errors`, `summary.machinable_in_setups`, and each `issues` entry with its `location`.
- `inspect.thickness {"min":"2 mm"}`: `thinnest` (`body`, `thickness`, `point`) of all the bodies measured; `left_out` and `measuring` name bodies it has no number for yet.
- `inspect.minimum_radius {"faces":[[x,y,z]]}`: `min_radius` and `at`; with no picks, every face of every shown body; a pick finds only shown bodies.
- `inspect.overhang.report {"angle":45}` for 3D printing; `body.print_faces` before an STL or 3MF export.
- `inspect.draft {"pull":[0,0,1],"angle":1}` shades the view only and answers no numbers: use it to look, and check moulded faces' draft from the feature's own angle.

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
| Walls | `inspect.thickness {"min":"3 mm"}` | `thinnest.thickness` at least 3 |
| Bearing bores | `inspect.holes {"body":"UpperArm"}` | diameters and centres from your plan |
| Doesn't tip | `assembly.stability` with the base's feet as `contacts`, the study, `"payload": {"mass_kg":2, ...}` | `stable` at every sample, `margin_mm` above your margin |

## Report

List every check with its expected value, the measured one and pass or fail. When one still fails after you tried, say so first and say what you tried; never call the design done while a check fails.
