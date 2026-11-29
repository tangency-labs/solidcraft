# A sweep's section reaching past the centre of an arc of its path

Issue: tangency-labs/solidcore#3294 (the same cause as tangency-labs/solidcraft#23824).

![Plan view of a path with a corner of radius 3 and a section reaching 3.6 in from it.](sweep.segments--3294-section-past-corner/section-past-corner.svg)

*Look at the inner edge of the section: 0.6 past the corner's centre it turns back along the path
while the path turns forwards, and the two inner walls cross in a 0.6 x 0.6 loop.*

**What happens.** A profile swept along a path of lines and arcs, turning with it, moves each of
its points at `1 - kappa d` times the path's speed, `d` the point's distance in from the path
toward the centre of curvature and `kappa` the curvature (the Jacobian of the tube map
`(s, u, v) -> c(s) + u N(s) + v B(s)`). Round an arc of radius `R` that factor is
`1 - d / R`: a point more than `R` in moves backwards. The part of the section past the arc's
axis then sweeps back through the walls the section sweeps either side of the arc, so the
walls cross and no sweep of that section bounds a solid. This is the regularity condition of
pipe surfaces, `r kappa < 1` for a pipe of radius `r` (T. Maekawa, N. M. Patrikalakis,
T. Sakkalis and G. Yu, *Analysis and applications of pipe surfaces*, Computer Aided Geometric
Design 15, 1998, 437-458), taken for each point of a general section with its own `d` in place
of `r`; with the rotation-minimizing frame of `docs/procedural-sweep.md` §3.2 an arc turns the
section rigidly about its axis, so `d < R` is the same as the point staying on the path's side
of the axis. Before the fix the curve sweep built
the walls and stitched them, the body passed `check(CheckLevel::All)`, and its volume was the
plain Pappus value that counts the overlap twice.

**The test.** For a section square to the path where it starts (a tilted section can pass the
axis and still not fold), `sweep::segments::section_past_corner` carries points of the section
(each line's ends, and on an arc piece its ends and its point furthest in toward the arc's
axis) along the path one segment at a time as the exact sweep carries the profile, each with
its rounding bound, and measures each one's
offset along the arc's unit radial at the arc's start. A point proved to pass the axis by more
than the arc's omitted-corner band (the reach the closed path's sweep still takes as on the
axis) makes the sweep a refusal. A section reaching the axis exactly (its inner wall closing to
an edge) is not past and builds as before.

**The old bodies, measured.** At `main` f9b6d73f25, with `SweepFrame::Follow` and `cap`, the
curve sweep built each case below with `check(CheckLevel::All)` valid: round a closed path
`sweep_placed` (route `Curve(Follow)`) and `curve_sweep` gave the same body; along an open path
`curve_sweep` built it and `sweep_placed` took the exact route, which refused with status 1025,
as `sweep_round_closed_path` did round every closed path here. The union is taken from the geometry, not from a sweep: each slice `z` of
the section is one interval `[a, b]` in from the path with `a < R`; round a quarter corner the
straight walls overlap in a `(b - R)^2` square that Pappus counts twice, and the part past the
axis sweeps a quarter disc of radius `b - R` that Pappus counts negatively, so the union is
Pappus less `(1 - pi/4) (b - R)^2` per corner and slice. For the #23824 frame that is the
offset rounded rectangle less the sharp-cornered inner rectangle.

| Case (path) | Old body | Faces | Pappus | Union |
|---|---|---|---|---|
| #3294 lip (R3, closed) | 2104.934593 | 56 | 2104.934593 | 2104.563761 |
| #23824 w = 2.1 (R2, closed) | 489.578757 | 36 | 489.578757 | 489.570173 |
| #23824 w = 3 (R2, closed) | 699.398224 | 36 | 699.398224 | 698.539816 |
| pipe r = 2.5 (R2, closed) | 2288.775335 | 9 | 2288.775335 | 2288.421266 |
| w = 2.1 (R2, open) | 130.794689 | 14 | 130.794689 | 130.792543 |
| R3 then R1.5, w = 2 (open) | 162.274334 | 22 | 162.274334 | 162.220683 |

Every old body is the Pappus value, overlap counted twice, so these routes are refused. In
SolidCraft a profile past a bend never reaches them: `crates/kernel/src/smlib_sweeps.rs`
(`swept_run`, `bends_reached`) cuts the profile along each bend's axis it crosses, turns each
side on its own and joins them with the runs between (solidcraft#12126), which builds the union.

**Not covered.** A section that overlaps a far part of the path (a hairpin, or one wider than
the loop), paths with spline pieces (where the same bound is `1 / kappa` at the curvature's
largest), upright sweeps (`SweepFrame::Upright`), paths of arcs about one axis (a revolve,
whose section may lie wholly past the axis), sections not square to the path, and section
pieces other than lines and arcs (a spline piece gives no point to test). The threshold does
not count the arc's turn: a section past the axis of a very short arc is refused though its
overlap is below the tolerance.
