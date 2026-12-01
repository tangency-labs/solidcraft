# Part load cases from a simulated motion

`motion.load_case` runs the simulation of `motion.simulate` and reports what one part carries:
the wrench at each of its interfaces, its weight and inertial loads, the worst instants and the
envelope of each, and optionally how an interface wrench splits over a bolt group. It is
read-only; the design does not move.

```json
{"command":"motion.load_case","params":{
  "occurrence":"Bracket",
  "simulation":{"duration":2,"output_interval":0.01,
                "drives":[{"joint":"Hinge","profile":{"type":"harmonic","amplitude":30,"frequency":1}}]},
  "bolts":[{"interface":"Bracket weld","positions":[[10,10,0],[-10,10,0],[-10,-10,0],[10,-10,0]]}],
  "output_path":"bracket-load-case.csv"}}
```

`simulation` takes the inputs of `motion.simulate` (`output_path`, `summary_only` and
`include_reactions` are refused there: the load case has its own `output_path`). With an
`output_path` the command asks like any other file writer. The file is JSON (the whole reply with
every instant) or CSV (below); `format` overrides the extension.

## Units and frames

mm, N, N·m, mm/s², rad/s, rad/s², s. Every vector is in the part's own axes (the axes of its
occurrence frame, which turn with it) and every point is in the part's own coordinates. A force
or a moment is what the neighbour, the weight or an applied load puts **on the part**. Moments
are about the interface's origin (its `frame.origin`), the joint's frame at the start; `frame.z`
is the joint's axis, the normal of the interface.

## Interfaces

- `moving_joint`: a joint between the part's rigid group and another body or the ground. The
  wrench is the joint's constraint wrench from the solve, plus what motors, joint springs and
  drives apply along the joint's values (a pair of equal and opposite loads on its two sides).
- `rigid_cut`: a rigid joint inside the part's rigid group. The group is one body of the solve,
  so the joint has no reaction there; the cut is found afterwards (below).
- `applied_load`: a spring or load of the run's `forces` that acts on the part.

What the stops of the joints' limits hold, and the compliant end-stops and dampers of the run's
`end_stops` and `dampers`, is not reported: when one acts in the run (a value sits at a limit, or
an impact is recorded), the result has a warning and `balance.complete` is false, since the
interface loads may be incomplete at the instants a value sits at a stop.

By default every rigid joint that ties the part to a neighbour is cut; `rigid_joints` chooses
among them (each must touch the part: another is refused, and a repeat is cut once), or `[]`
none. A joint on a closed loop of rigid joints is statically indeterminate and is left out with a
warning. A part tied to its group by nesting, with no joint, has that interface unreported:
`balance.complete` is false, with a warning.

## The cut by Newton-Euler equilibrium

For a rigid joint J of the group, the group falls into two sides once J is removed. Take the side
`S` that does not hold the part. With `m`, the centre of mass `c` and the inertia `I` about it
of `S` (from `assembly.mass_properties`, moved with the group), the acceleration `a`, angular
velocity `ω` and angular acceleration `α` the solver returns for the group (rigid-body
kinematics give those of `c`), and `g` gravity:

```
F_cut = m (a − g) − Σ F_other
M_cut = I α + ω × (I ω) − Σ M_other        (about c)
```

`F_other` and `M_other` are the loads on `S` other than the cut and gravity: joint reactions at
the occurrences of `S`, what motors, joint springs and drives apply, springs and loads, each
with its moment about `c`. `(F_cut, M_cut)` is what the rest of the world puts on `S`; moved to
the joint's origin `P` it is `M_P = M_cut + (c − P) × F_cut`. The wrench on the part is its
negative. The cuts at all of a part's interfaces, its moving joints, its applied loads, its weight
`m g` and its inertial loads `−m a` and `−(I α + ω × (I ω))` balance; `balance` reports the
largest residual. `balance.complete` is false when an interface is left out (a cut left out, or
loads of motion links, which the solver does not report).

## Peaks and envelope

Per interface: `max_force` (largest `|F|`), `max_moment` (largest `|M|`) and `combined` (largest
`|F| / max|F| + |M| / max|M|`, between 0 and 2), each with the instant, its `score` and the wrench
there; `envelope` has the minimum and maximum of each of `fx fy fz mx my mz` with the instants.
The first of equal instants wins. Instants are the output instants of the run.

## Bolt groups

`bolts: [{interface, positions? | occurrences?, seat_tolerance?}]` splits the wrench of an interface
over bolts in the interface's plane (`positions` are world mm at the start, projected onto the
plane; `occurrences` are bolt parts seated at the interface, their frame origins taken as the
positions, with a warning when one is farther than `seat_tolerance` from the plane).

Assumptions: the plates are rigid and plane, the bolts have the same stiffness, there is no preload
and no prying, friction is not counted. With `n` bolts, the centroid `c`, the bolts' (x, y) taken
from the centroid, `M_c = M − c × F` the moment about it, in the interface's axes:

- axial (along z): `N_i = F_z / n + a y_i + b x_i`, with `[a, b]` from
  `[[Σy², Σxy], [Σxy, Σx²]] [a, b] = [M_cx, −M_cy]` (so `a = M_cx / Σy²` and `b = −M_cy / Σx²` on
  principal axes: `M·y / Σy²`); a direction the group cannot resist (one bolt, a line of bolts about
  the line) carries nothing and `bending_carried` says so;
- shear (x, y): `(F_x, F_y) / n + T / Σr² (−y_i, x_i)`, `T = M_cz`, `Σr² = Σ(x² + y²)`;
  `torsion_carried` is false for one bolt.

The bolt's axial force is the force it puts on the part, positive along the interface's z.

## CSV

One row per output instant and source, the instants of one source together:

```
time_s,source,name,fx_n,fy_n,fz_n,mx_nm,my_nm,mz_nm
```

`source` is `moving_joint`, `rigid_cut` or `applied_load` (force and moment of the interface),
`weight` (m·g, no moment), `inertial` (−m·a and its moment about the centre of mass) or `bolt`
(`name` is "group #index"; shear along x and y and axial force along z in the force columns,
the moment columns empty). Names with a comma or a quote are quoted; a name that starts with `=`,
`+`, `-`, `@`, a tab or a carriage return gets a `'` in front, so that a spreadsheet does not read it
as a formula (the numbers keep their sign).

## JSON

The reply's fields (`interfaces`, `inertial`, `bolt_groups`, `balance`, …) with every `samples`
array filled: `interfaces[].samples[] = {time, force, moment}`; `inertial.samples[] = {time,
gravity, acceleration, angular_velocity, angular_acceleration, weight, inertial_force,
inertial_moment}`; `bolt_groups[].bolts[].samples[] = {time, axial, shear}`. The schema is the
command's output schema (`engine.describe`).
