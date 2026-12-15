# Solid sweep: the swept volume of a tool carried by a motion

Status: design note and spike (owner ask 2026-12-15, "solid sweep"). Kernel work, decided in
solidcore. A loose plan: the spike decides what survives.

## What it is

A *solid sweep* carries a solid tool `T` through a rigid motion `M(t)`, `t ∈ [0, 1]`, and makes
`S = ⋃ M(t) T`: everything the tool passes through. A CAM cutter along a tool path, a thread or
screw cut by a form tool, a gear hobbed or shaped by its mate, a box screwed through a rod. The
usual use is `stock − S`.

It is not the profile sweep (`sweep`, `curve_sweep`): there a planar profile is carried and its
walls are the result. Here the tool is a solid, and only part of its boundary reaches the result.

## The math

At an instant, a boundary point `p` with outward normal `n` moves with velocity `v(p, t)`. Where
`n · v > 0` the point is leaving the tool (*front*), where `n · v < 0` entering it (*back*); the
two meet along the **characteristic** `n · v = 0`. The boundary of `S` lies in:

1. the tool at its start and end poses (`M(0) T`, `M(1) T`), the parts not swallowed;
2. the **envelope**: the characteristic curves `C(t)` swept by the motion, `⋃ M(t) C(t)`;
3. the **walls** of sharp edges: an edge whose two faces lie on either side of the
   characteristic sweeps its own path (a ruled, revolved or screw surface), as a vertex sweeps a
   curve.

For a motion with **constant twist** (a slide, a turn about a fixed axis, a screw) the velocity
field is fixed in the moving tool, so `C` is one fixed curve on `T` and the envelope is `C`
carried by the motion. solidcore has this today
(`solidcore::sweep::swept_volume`, `solidcore_ops::swept_volume`, since 2026-12-03): it splits
the faces at `C`, keeps the back faces, moves the front faces to the end, adds the edge walls,
and certifies the shell embedded (a convex tool slid, a solid of revolution turned about a
parallel axis), else unites the tool with each front face's prism.

For a **general motion** (a frame along a spline, a variable lead, a tumble, a gear pair's
relative motion) `C(t)` moves on the tool, and the envelope is a surface traced through the
family `{ (u, v, t) : n(u, v) · v(u, v, t) = 0 }`.

## Exact cases (no approximation)

| Tool face | Motion | Characteristic | Envelope |
| --- | --- | --- | --- |
| plane, any edge | slide, turn, screw | none, or the whole face | the face moved; edge walls ruled, revolved or screw |
| sphere | any path of its centre | a great circle square to the path | the **canal (pipe)** of the centre path; for a line a cylinder, an arc a torus, a helix a helical pipe |
| cylinder, cone | slide; turn or screw about its own axis or a parallel one | lines | planes, cylinders, helicoids |
| plane face | screw | the face | a helicoidal sheet (the walls of a square thread) |
| torus | slide along or square to its axis; turn about a meeting axis | circles | tori, cylinders |

Everything else is not closed form: a torus slid aslant (degree 8 silhouette), a cylinder or cone
turned about a skew axis or screwed about a crossing one, every free-form face, every
general motion. These need the fallback.

## The fallback: a certified envelope

For a face with no exact characteristic, solidcore traces it: solve `n · v = 0` at stations of
`t` on the face (a curve on its parameter plane), carry each station by `M(t)`, and fit a NURBS
net through them. The net carries a **certificate**: its distance from the true envelope,
bounded on a refined grid by the residual of `n · v` and the motion's speed
(the `ProceduralSweep` definition + bound already used for general-path pipes, #2572). Per
[check once](../../solidcore/docs/definitions-and-certificates.md), the bound travels with the
face in the held body, the record and the design cache; nothing re-proves it. The definition is
kept (`Surface::Sweep`, [screw-surface-record.md](screw-surface-record.md) extended with a
general motion), so a later kernel or a tighter tolerance can rebuild it.

Analytic tool faces are never turned into splines where they survive unmoved (back faces, end
poses keep their plane, cylinder, cone, sphere, torus); only the envelope of a face with no exact
characteristic is a spline, and it says so.

## Assembly

1. Split each tool face at its characteristic (exact or traced).
2. Constant twist: the envelope shell (back faces, moved front faces, edge walls), certified
   embedded, else the tool ∪ each front face's prism (as today). General motion: the start pose,
   the end pose, each envelope band and edge wall, put together as one shell per front region,
   then united.
3. The result is trimmed by the booleans we have (`union_all`), never by a mesh.
4. The caller cuts it from the stock.

Booleans of a swept volume against the stock fail most where faces touch tangentially (a ball's
end cap on its tube). The swept volume is therefore built as one shell where the pieces share
edges by construction (the cap is the half ball on the tube's end disc), not by uniting whole
tools.

## Self-intersection

The envelope can pass through itself:

- **Local fold**: a ball along a path that bends tighter than its radius (the tight helix), a
  torus slid past `tan² β = (R − r)/r` (ring pushed in past its fold). Detected by the sign of the
  envelope's Jacobian (for a canal: curvature radius < r; the pipe already refuses it,
  `bend_found_within`, sampled, refusal only).
- **Global**: the tool comes back over itself (a looping spline, two helix turns overlapping, a
  ball swung across its own centre line). Detected by a bounding-volume pass over the envelope
  bands plus the booleans' own intersection.

Stage 1 refuses a local fold (the kernel pipe's bend check: sampled, so refusal only, not a
certificate; the certified bound on the curvature is #15038). It does not yet look for a path
that comes back within twice the radius of itself: that check is the first item of stage 2,
before any looping path is offered. Stage 3 handles both: cut the
envelope at its self-intersection curves (surface-surface intersection on the bands) and keep
the parts on the outside, classified by a point test against the union of poses. A swept volume
that is wrong is worse than a refusal (brep-bench ranks a refusal above a wrong answer).

## Layering

- **solidcore-sweep** (`sweep::swept_volume`): the math: motions, characteristics, walls,
  certificates, fold tests. Pure geometry.
- **solidcore-ops** (`swept_volume`, `swept_volume_along`, `swept_volume_along_curve`): the
  workflow, sequencing kernel calls; it computes nothing of its own.
- **kernel-api** `SolidMotion` and `crates/kernel` `swept_volume` (exists for slide, turn, screw):
  grows a path variant. The interface stays (kernel-layer.md).
- **engine**: a `Solid Sweep` feature (tool body, motion: slide, turn, screw, path with frame;
  operation: new body or cut). Commands first, so scripts and MCP can drive it; the UI is out of
  scope here and goes to Nate when it comes.

## Staged plan against brep-bench

brep-bench (bmander/brep-bench, `cases/swept/`, 98 cases at 9ea87614) has 57 swept cases that
SolidCraft's runner does not pass (54 refused on the 11-28 board, one built but unmeasured, two
newer). By what they need:

| Group | Cases | Needs |
| --- | ---: | --- |
| A. polyhedral tool, constant twist (box, bars, threads) | 6 | today's `swept_volume` |
| B. ball along a curve (canal) | 5 | stage 1, 3 |
| C. analytic tool, off-axis / skew / aslant / whole turn | 17 | stage 2 |
| D. tool on a frame along a spline (key, bull nose, ring) | 4 | stage 2 |
| E. free-form tool (B-spline bar, coil spring, Benchy) | 3 | stage 2 |
| F. other general motions (variable lead, planet carrier) | 2 | stage 2 |
| G. tumbles (cube, torus ×11) | 12 | stage 2, 3 |
| H. generating gears (rack, shaper, bevel, hypoid, worms) | 8 | stage 2, 4 |

- **Stage 0, wire the runner** to today's `swept_volume` / `swept_volume_along` (no kernel
  change). Measured on main (0ac954702ad8, goldens profile): box-screwed-inside-a-rod,
  short-bar-screwed-through-rod, square-thread-with-a-run-out, fine-thread-with-sharp-crests and
  square-bar-screwed-through-rod pass to 1e-6 (3–4 s each; the fine thread's 21 turns take 27 s);
  box-screwed-inside-a-tilted-rod is the same solid turned. **6 cases.** One bug found:
  drum-screwed-across-ring-sector (a cylinder screwed about a parallel axis, exact by the table
  above) comes back "not a solid", to fix in stage 0.
- **Stage 1, canal** (this spike): `swept_volume_along_curve`, a ball carried along any chain of
  lines, arcs and NURBS: the pipe in the path's rotation-minimising frame plus a half ball on each
  cap, refused where the path bends tighter than the ball. ball-along-spline-groove passes
  (volume 2.8e-10, area 3.1e-10 from the bench, 0.44 s); a ball round a quarter arc matches its
  closed form to 2e-16. **1 case now**; ball-turned-while-slid follows once stage 2 builds its
  trochoid path from the motion; the two tight helices and the ball across its centre line are
  refused honestly until stage 3.
- **Stage 2, the certified envelope** for general motions and faces with no exact characteristic:
  group C, D, E, F and the tumbles without folds. The largest stage (~35 cases).
- **Stage 3, self-intersection**: the tight helices, the ball across its centre line, the looping
  spline, the folded ring, the full-turn tumbles.
- **Stage 4, generating gears**: relative motion of two turning bodies (`M = R_tool(t) ∘ R_blank(−k t)`),
  stage 2's envelope with many teeth; mostly speed.

## Speed

A swept volume is one envelope per front face, not a union of sampled poses, so it is linear in
the tool's faces. Stage 2's tracing is per face and runs in parallel. Target: a CAM groove under
100 ms, a thread under 1 s.
