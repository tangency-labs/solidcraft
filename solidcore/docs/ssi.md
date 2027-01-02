<!-- SPDX-License-Identifier: Apache-2.0 -->

# Surface/surface intersection

This page describes how solidcore intersects two surfaces: the theory the code rests on, the
invariants a change must keep, where each step lives, what is measured and what is open. It is
written for a reader who knows surface intersection and is new to this code, and for anyone stuck on
an intersection bug. Numbers in brackets are references (end of page). Every statement about the code
names the file it was checked in; paths are relative to `crates/`.

There are two implementations today, and [layers.md](layers.md) §2 says one must go:
- **the port**, `solidcore/src/intersect` and the analytic special cases in `solidcore/src/surface`:
  SMLib's intersector carried over unit by unit, with the fork's fixes behind `Kernel::fixes` flags.
  This is what the boolean, the blend and every other caller run today;
- **`ssi`**, `ssi/` with its bridge `solidcore-ssi/`: a method of its own, written without reading
  SMLib, measured against the port on the SSI corpus. Nothing in `crates/solidcore` calls it yet.

Which copy survives is decided from the SSI corpus and the rig, and recorded on the job's issue.

The theory starts from a measurement: [#17](https://github.com/tangency-labs/solidcore/issues/17)
scored the upstream intersector on 119 pairs with exact answers and found that every miss sits where
the two normals are parallel. §3 is that measurement; the rest of the page is how the code handles,
or still fails, those places.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [Scope](#2-scope)
3. [The corpus and the measured gaps](#3-the-corpus-and-the-measured-gaps)
4. [The pipeline](#4-the-pipeline)
5. [The exact classes](#5-the-exact-classes)
6. [Certification and tolerances](#6-certification-and-tolerances)
7. [Failure modes](#7-failure-modes)
8. [Invariants](#8-invariants)
9. [Status](#9-status)
10. [If you're stuck](#10-if-youre-stuck)
11. [References](#11-references)

---

## 1. Purpose and the one rule

**An intersection curve is exact where its class allows, and a certified exact B-spline otherwise.**
A plane and a quadric, and the quadric pairs with a closed form (§5), meet in a line, a circle or an
ellipse, and that is what is stored. Every other curve is a B-spline whose distance from the true
intersection is bounded by a proof, never by a sample. Nothing is a fit through sampled points that is
then hoped to be close enough. The pcurves (the curve's UV image on each surface) obey the same rule:
an exact rational curve in the surface's parameters where one exists, a certified B-spline otherwise,
built together with the 3D curve rather than projected onto the surface afterwards.

The rule is the target. §6 and §9 say where the code meets it today and where it does not: the exact
classes do; the general curves of both implementations are cubic Hermite interpolants through Newton
points, checked at interior samples, not yet certified.

The other rules follow from that one:
- **Points come from roots.** Every point on a curve is a Newton root of the intersection system, or
  a bracketed root of a field. No point is chosen by thresholding distances at sample points
  (`ssi/README.md`).
- **Regions are dropped only by proof.** A piece pair leaves the search when boxes, slabs or a
  field's coefficients prove it apart, never because a sample missed.
- **A contact that cannot be proved is refused by name**, never approximated (`ssi::Error::Tangent`,
  code `BOOLEAN_TANGENT`).
- **The topology is part of the answer.** A curve ends where two branches cross; a touch point is a
  point; a coincident region is its boundary. A complete point set with the wrong topology is a wrong
  answer (the corpus grades it so, §9).

## 2. Scope

**In.**
- Surface/surface intersection: `Surface::global_surface_intersect` and its analytic special cases;
  the general intersector (`intersect/surface_intersector`, `intersect/adv_surface_intersector`);
  the `ssi` crate and `solidcore-ssi`.
- Curve/surface intersection, as far as SSI uses it: the start points on the natural boundaries are
  boundary curves intersected with the other surface (§4.2). The API entry is
  `intersect::api_intersectors::intersect_curve_surface`, a global solve over the cache trees.
- What the boolean takes from SSI: `topology::face::p3::face_intersect` (classification of each curve
  against both faces) and the topology intersector (`boolean/topology_intersector`), which imprints the
  kept intervals as edges (§4.6).

**Out**, each with its own page:
- The blend's spine and rails, which are an offset/offset intersection traced with the blend's own
  events: [generic-blend.md](generic-blend.md).
- What a stored definition is, how a net is certified against it, and the certificate machinery
  (interval enclosures, the Krawczyk test) that §6 points to:
  [definitions-and-certificates.md](definitions-and-certificates.md).
- Sweeps stored as their definition: [procedural-sweep.md](procedural-sweep.md).
- Ray/body picking (`intersect/ray_tracer`), silhouettes (`intersect/surface_silhouette`) and point
  classification (`intersect/point_class`), which share the solver framework but not the curve
  problem.

## 3. The corpus and the measured gaps

This section is
[tangency-labs/solidcore#17](https://github.com/tangency-labs/solidcore/issues/17), condensed. Before
the `intersect.*` units were ported, the upstream C++ (SMLib at `c9c5979`) was measured on 119
surface pairs whose exact intersection is known by construction. The measurement is the ground the
rest of this page stands on: it shows which parts of the problem the marcher solves and which it does
not, and the corpus it produced is how every SSI change is graded since.

### 3.1 Setup

- **Build.** `source/SMLib` and `source/SM_API` only, at `-O3` with the upstream release defines, no
  TBB.
- **Entry points.** `SmSurface::GlobalSurfaceIntersect` (what `SmApiIntersectSurfaces` calls) is the
  primary one. Also measured: `SmAdvSurfaceIntersector`, `SmSurfaceIntersector`, `SmFace::FaceIntersect`
  (20°) and `SmApiIntersectSurfaces`.
- **Tolerances.** Approximation tolerances 1e-6 (primary), 1e-4 and the default; global tolerances at
  their defaults (zone 1e-5).
- **Failure sweep.** Every failure re-run in 26 configurations: 4 intersectors × 3 tolerances × both
  surface orders, plus the API in both orders. A trace build (`SM_DEBUG_CODE=1`) reported no
  invalid-input errors.
- **Ground truth.** Closed form for 116 cases. Three groups are traced numerically: the torus pairs,
  the tube arms and the appendix patch pair. Every stored point lies on both exact surfaces to 1e-9
  or better.
- **Scoring.** Coverage both ways (one-sided Hausdorff); exact distance to both surfaces; connected
  components and free ends; duplicated curves; whether every singular point is a curve end or an
  output point.

### 3.2 Results

**81 of 119 pass** in the primary run: 25 are incomplete, 11 have wrong topology, 2 return an error,
none crash. Every returned curve lies within 1.9e-6 of both exact surfaces, except two tangent curves
at 3.4e-5 (`y23_t2_ex4`, `y23_t6_ex1`).

| class | cases | pass |
|---|---|---|
| transversal (branches, loops, nested loops) | 14 | 14 |
| tangent along a curve | 10 | 7 |
| isolated tangent points | 7 | 3 |
| singular crossing points | 6 | 3 |
| patch boundaries, corners, shared borders | 8 | 8 |
| coincident regions | 7 | 7 |
| near-degenerate | 24 | 11 (9 failures are below the 1e-5 zone tolerance) |
| seams, poles, closed surfaces | 12 | 12 |
| high degree, many spans, rational | 6 | 6 |
| Yang, Jia and Yan [16], published data | 6 | 5 |
| Yang, Jia and Yan [16], reconstructions | 19 | 5 |

Below the 1e-5 zone tolerance, angles of 1e-6 to 1e-8, offsets of 1e-7 and loops of 2e-6 or less are
reported as such and not counted as defects.

**What the table says.** Every class in which the surfaces cross transversally passes: branches,
loops, boundaries, coincident regions, seams and poles, high degree. Boundary start points, one seed
per intersecting leaf pair and a Newton-corrected march (§4) are complete and accurate wherever
n1 × n2 is bounded away from zero. Every miss is at a contact where n1 × n2 = 0, or nearly: touch
points, tangent curves, branch points, tiny loops between nearly tangent surfaces. That is the
theory of this page in one line: **the hard part of SSI is the zero set of n1 × n2**, and each of
#17's four gaps is one way the marcher meets it (§4.4).

### 3.3 The four gaps

None of the 26 configurations closes them (unless a count says otherwise). The renders are #17's,
from `GlobalSurfaceIntersect` at 1e-6. In each, the top row is three 3D views with the exact
intersection drawn under SMLib's output and the missed parts marked; the bottom row is each surface's
parameter space and a close-up of the defect.

**Gap 1: isolated tangent points inside a patch are mostly missed.** The general path returns touch
points reliably only on patch boundaries; the sphere/plane and sphere/sphere special cases return
interior contacts. Missed: `c3n_parab_apex`, `c3n_parab_parab_apex`, `c3n_four_points`,
`c3_sphere_torus_outer`, `y23_fig1g` (both tangent contacts; the shared cone point at the apex is
found), `y23_t2_ex6`, `y23_t6_ex4`. Found: `y23_fig1b` (a contact between two transversal branches).
Why, in the code: `find_interior_curves` drops a leaf pair whose normals are within 5° at the seed or
2° at the solution (§4.2), which is every seed near a touch point.

![c3n_four_points: a quartic touching a plane at four interior points, none returned.](ssi/smlib-c3n_four_points.png)

*Look at the four interior contacts in the parameter-space panels: none is in the output. From #17.*

![y23_t6_ex4: an isolated tangential point, missed.](ssi/smlib-y23_t6_ex4_tangential_point.png)

*Look at the close-up: the single tangential point has no output point. From #17.*

**Gap 2: tiny loops above the zone tolerance are missed.** Loops of diameter 2e-4 and 2e-5 on a model
of size 2. On a NURBS paraboloid nothing is returned (2 of 26 configurations find the 2e-4 loop); on
the analytic sphere a single point is returned (`adv`/`basic` at 1e-6 find the 2e-4 loop, 4 of 26).
Why: every seed of a small loop between nearly tangent surfaces is below the same 5°/2° thresholds,
and the sphere's closed form took a small circle for a touch point.

![c7_tiny_loop_parab_1e-4: a loop of diameter 2e-4 on a NURBS paraboloid, missed.](ssi/smlib-c7_tiny_loop_parab_1e-4.png)

*Look at the close-up: the 2e-4 loop is there in the truth and absent from the output. From #17.*

**Gap 3: curves are not split at singular crossing points.** The point set is complete, but curves run
through the crossing without ending there: `c4_steinmetz` (1 of 2 crossings), `c4_viviani_figure8`,
`c4n_viviani_nurbs`, `y23_fig1a`, `y23_t6_ex3`, and the published `y23_t3_ex4` torus/ellipsoid pair.
Why: `compute_singularity_point` runs on start points, not on points the march passes, so the marcher
steps straight through a branch point (§4.4).

![c4_viviani_figure8: a sphere and a cylinder through its centre meet in a figure eight; the crossing is not a curve end.](ssi/smlib-c4_viviani_figure8.png)

*Look at the marked crossing: an output curve runs through it without ending. From #17.*

![y23_fig1a: two loops crossing at two points, not split.](ssi/smlib-y23_fig1a_two_loops_cross.png)

*Look at the two crossings of the loops: neither ends a curve. From #17.*

**Gap 4: tangent and high-order contact curves.**
- Open tangent curves come back twice, once in each direction: `c2n_cylN_on_planeN`, `y23_t6_ex1`
  (also 3.4e-5 off the surfaces), `y23_t2_ex4` (an inflected tangent curve, 58% overlap, 3.4e-5 off;
  7 of 26 configurations pass).
- Tangent curves collapse to their two end points: `y23_t2_ex1` (straight second-order contact) and
  `y23_fig1f` (second-order contact where the sheets cross).
- A closed tangent circle on a quartic is missed: `c2n_quartic_circle`.
- Partial tangent curves: `y23_t2_ex2` covered at 23% (6 of 26 pass, all at 1e-4); `y23_t2_ex3`, a loop
  and two curves meeting at four tangent nodes, covered at 8%; the tangential middle edge of
  `y23_fig1d` covered at 1%; one boundary curve of `y23_t6_ex6` covered at 88%, another returned seven
  times.
- `SM_ERR_NULL_POINTER` from `ReverseCurveDirection()`, called by `DoIntersection`:
  `c2n_quartic_contact_parabola` (fourth-order contact) and `y23_t2_ex5` (two loops, one tangential
  along its whole length) at 1e-6; at 1e-4 and the default tolerance `y23_t2_ex5` returns without
  error but incomplete.

Why: the predictor steps along n1 × n2, which is zero along a tangent curve, and the corrector
breaks down there; a tangent point is accepted as a tangent curve only when the principal curvatures
match (§4.4); each cluster of tangent boundary start points starts its own trace; and a trace that
comes back empty is reversed.

![c2n_cylN_on_planeN: a NURBS cylinder lying on a NURBS plane; the open tangent line comes back twice.](ssi/smlib-c2n_cylN_on_planeN.png)

*Look at the output list: the one tangent line is returned once in each direction. From #17.*

![y23_t6_ex1: a tangent line returned twice and 3.4e-5 off the surfaces.](ssi/smlib-y23_t6_ex1_tangent_line.png)

*Look at the close-up: the duplicated tangent line sits off the exact curve. From #17.*

![y23_t2_ex1: a straight second-order contact; the tangent curve collapses to its end points.](ssi/smlib-y23_t2_ex1_tangent_line.png)

*Look at the output: two end points where a whole tangent line should be. From #17.*

![y23_fig1f: a second-order contact where the sheets cross; the tangent curve collapses to its end points.](ssi/smlib-y23_fig1f_high_order_contact.png)

*Look at the contact curve: only its two ends are returned. From #17.*

![y23_t2_ex2: a tangential curve covered at 23%.](ssi/smlib-y23_t2_ex2_tangential_curve.png)

*Look at the coverage: the output follows under a quarter of the tangent curve. From #17.*

![c2n_quartic_contact_parabola: a fourth-order contact; the call fails with SM_ERR_NULL_POINTER.](ssi/smlib-c2n_quartic_contact_parabola.png)

*Look at the status line: the intersection fails instead of returning the contact parabola. From #17.*

![y23_t2_ex5: two loops, one tangential along its whole length; the call fails with SM_ERR_NULL_POINTER.](ssi/smlib-y23_t2_ex5_two_loops.png)

*Look at the tangential loop: nothing of it comes back at 1e-6. From #17.*

### 3.4 Reconstructions against the paper

Yang, Jia and Yan [16] publish no geometry for their Fig. 1, Table 2 and Table 6 examples, so #17
rebuilt them: each was fitted to the paper's figure through a camera recovered from the figure itself,
keeping the stated degrees, topology and contact type, with the exact intersection known in closed
form. An independent audit against the paper found 15 of 19 faithful in shape and topology and 4
matching in topology with a documented shape difference. The published-data cases are the Table 3/4
torus/ellipsoid pairs and appendix Example 2. Each image has three columns: the paper's figure, the
case rendered from the fitted camera, and the two overlaid; the top row is the paper's surfaces panel
and the bottom row its result panel.

![Reconstruction of Yang, Jia and Yan's Fig. 1a, two loops crossing.](ssi/fit-y23_fig1a_two_loops_cross.png)

*Look at the overlay column: the rebuilt surfaces and loops sit on the paper's figure. From #17.*

![Reconstruction of Fig. 1f, a high-order contact.](ssi/fit-y23_fig1f_high_order_contact.png)

*Look at the result panel: the rebuilt contact curve matches the paper's. From #17.*

![Reconstruction of Table 2, example 5, two loops.](ssi/fit-y23_t2_ex5_two_loops.png)

*Look at the overlay: both loops, the tangential one included, match the paper's. From #17.*

![Reconstruction of Table 6, example 6, four boundary curves.](ssi/fit-y23_t6_ex6_four_boundary_curves.png)

*Look at the four boundary curves in the result panel against the paper's. From #17.*

### 3.5 The proposal, and what came of it

#17 proposed three steps:
1. **The corpus becomes fixtures for the `intersect.*` units**: per case, the two surfaces, the exact
   truth (implicit or parametric) and the expected branches, isolated points, singular points and
   coincident regions with a coverage tolerance. The unit runners use only the surfaces, and
   their goldens record the results.
2. **A separate ground-truth acceptance test** that scores the port's output against the exact truth
   per case, and does not gate a unit's green status (a green unit must reproduce the gaps).
3. **Fixes after parity**: each gap its own change, gated by the acceptance test going from fail to
   pass with no regression elsewhere in the corpus.

What came of it, from #17's thread:
- The corpus is public at [jyviko/ssi-corpus](https://github.com/jyviko/ssi-corpus) (MIT OR
  Apache-2.0): the 119 case files with exact truth, the generators, the scorer, and the SMLib runner
  as the runner contract's example.
- `goldens --ssi-corpus` is step 2. It scored the C++ at 81/119, matching #17, and its scorer
  agrees with the corpus's `score.py` on 119/119 verdicts (§9). The 38 C++ misses are logged as
  WR-74 to WR-80, the fixes of §4.4.
- #17 also recommends the method of Yang, Jia and Yan [16] for completeness, since neither SMLib nor
  SolidCraft's earlier kernel completed the cases reported in the literature.
- Step 3's policy has since been replaced: fixes change the default result, with no compatibility
  flag, and the existing `UpstreamFixes` flags are to be retired (AGENTS.md §4b, 2026-11-04). The
  WR-80 fix and the fork's fixes in §4.4's table run by default.

## 4. The pipeline

The problem: given S1(u, v) and S2(s, t), find the set S1(u, v) = S2(s, t) inside both domains, as
curves and isolated points, each curve with both pcurves. In four unknowns with three equations the
generic solution is a curve; where the normals n1 and n2 are parallel, the system loses rank and the
curve may stop, branch, or widen into a region [11].

Every method has the same three parts [11, 1]: find at least one point on every component (start
points), follow each component (marching), and handle the points where following fails (tangency,
branch points, coincidence). Subdivision alone is complete but slow and fragments curves; marching
alone is fast and accurate but can miss closed loops [2]. Methods that find the topology first, from
the critical points of the problem, are the other family [7, 5]. Both implementations here subdivide
for completeness and march for accuracy.

![Two surface patches meeting in a curve: subdivision boxes, start points on the boundary and in the interior, and the march with its predictor and corrector.](ssi/march.svg)

*Figure 1. Look at the start points: one on S1's boundary for C, one inside a leaf pair for the
closed loop L; from each, the march predicts along n1 × n2 and corrects onto both surfaces.*

### 4.1 Dispatch: special cases first

`Surface::global_surface_intersect` (`solidcore/src/surface/surface/p2.rs`) matches on the first
surface's kind. A plane, cone (cylinders are cones of zero semi-angle), sphere or torus tries its
closed form against the other surface's kind first (§5). Each special case returns its curves and a
flag saying whether the general intersector is still needed; when it is, `do_intersection`
(`intersect/surface_intersector/p5.rs`) runs on an `AdvSurfaceIntersector` and resets the output
first. Any other pair, and every B-spline, procedural blend, offset or curve-bounded surface, goes
straight to the general intersector. A sphere takes a cylinder as it takes a cone, and a sphere,
cone, cylinder or surface of revolution first runs the torus's cases against a torus second, with
the UV curves swapped, so these pairs take the same closed form in either order. Two tori about
one axis meet in their circles too, except where they share a stretch of their tubes or where one
of them reaches the axis (its tube then meets the other's across the axis too). Their circles keep
the order and the direction of the general intersector's curves, which it still traces for that: the
edges of a cut follow both, and a saved design names an edge by its place among them. A surface of
revolution or an extrusion first still sends a cylinder to the general intersector, though the
cylinder first takes the closed form.

`ssi` orders its own paths the same way (`ssi/src/intersect.rs`, `intersect_bodies`): closed forms for
a plane against a sphere or a degree-2 form (`quadric`), then the field path where one side has an
implicit equation (`trace2d`), then subdivision and marching, then local Taylor fields near
tangencies (`taylor`).

### 4.2 Start points

In the port (`do_intersection_with_caches`, `intersect/surface_intersector/p5.rs`):
1. **Boxes.** If the root boxes of the two surface caches' Bézier decomposition trees are apart by
   more than the tolerance, there is no intersection. Otherwise a global solve
   (`SM_SO_INTERSECTION_TEST`) collects the leaf pairs whose patches may meet.
2. **A thin box.** One leaf pair whose box is thinner than twice the tolerance in some dimension goes
   to `grazing_box_process`: a corner pair of the two domains closer than the tolerance, with
   tangents that do not point into each other, is a touching point and ends the search.
3. **Boundary planes.** `do_boundary_plane_test` (`p2.rs`) compares the planar boundaries of the two
   control nets: every sample of each boundary beyond the other's plane, and no point of the box the
   surfaces can meet in behind both planes, proves the surfaces apart;
   a pair just touching is a graze, answered by intersecting the two boundary curves. The box counts
   because planes that pass for parallel can lean by 0.81°: two halves of a round wall, one turned a
   hair, are apart at one seam and overlap at the other. A stretch
   the two boundaries share is returned as a curve, typed (coincident, tangent or crossing) from
   its two end points; an end where the normals are parallel and no direction can be read from
   the curvatures counts as a point of a tangent curve, because the curve through it is already
   known.
4. **Boundary start points.** `find_boundary_start_points` (`p3.rs`) intersects each surface's
   natural boundary curves with the other surface. Each start point is traced (§4.3), backwards too
   when the curve is open and starts along a boundary. A solution on the seam of a closed
   direction whose two surface points are apart, and from which the seam's gap to the other
   surface grows on both sides, is the seam's closest approach to that surface and not a point of
   the intersection: it is no start point (`BoundaryPointClass::beside_seam`, `p2.rs`). The trace
   passes through a start point on a boundary it runs along, so the point put the curve's UV image
   on the seam where the intersection, a wall 7e-8 beside the seam's plane, never is.
   A start point where the surfaces cross at less than 6e-4 rad is a touch when the gap grows
   along straight steps into both domains. That says nothing at an end of a domain that passes
   through the other surface, from more than the tolerance on one side of it to more on the other
   (`end_passes_through`, `p2.rs`): the surface's two sides there are on opposite sides of the
   other one, so a curve ends between them. Two round walls whose axes lean apart by 3e-4 cross so
   at a rim, in a curve that bends away from the straight steps; read as touches, both its ends
   were lost, and the curve with them.
   A boundary curve of an offset surface is fitted, and at a parameter it can be further along the
   side than the surface is. A ring traced from such a start point ends beside it, on the
   intersection; that start point is moved along its side to where the surfaces meet when this closes
   the ring (`close_ring_at_its_side`, `p3.rs`, #39719). Every other trace keeps its start point.
   For two cylinder surfaces, the marcher first uses start points whose surface positions agree
   to rounding and whose tangent grazes at least two domain sides and crosses another
   (`prioritize_grazing_cylinder_starts`, `p5.rs`). The sides can belong to different domains.
   Marching from a known boundary point follows the initialization described in [11, §5.8.2.3].
   At the rim of a round groove, the intersection grazes the groove and the cutter cap. The
   gap to the cap closes in fourth order. Starting at the rim keeps the known endpoint.
   Approaching it from the other end can leave the trace short of the rim, so a later trace
   from the rim finds its first step on an already traced piece and stops.
5. **Interior start points.** `find_interior_curves` (`adv_surface_intersector.rs`) takes one
   candidate per intersecting leaf pair from the global solve and traces it when the normals are at
   least 5 degrees apart at the guess and 2 degrees at the solution, and the point is not on a curve
   found already. This is the loop detector of the port: a closed loop is found when some leaf pair
   seeds it.

The 5 and 2 degree thresholds are where interior loops go missing: a small loop between nearly
tangent surfaces has every seed below them. The port (WR-79) traces such
seeds on probation and keeps the trace only as a closed crossing loop larger than twice the tolerance,
or as an arc a domain side cuts such a loop into. A ring in a ball that touches it all round, but for
the ball's centre a hair off the ring's axis, crosses it in a loop round a sliver half the ring long,
along the ring's seam, which cuts it into two arcs. The traces of both were dropped as open, and the cut
came out as if the centres were one. Between two exact surfaces the trace is now proved to be a crossing
(going out across it, the two sides come to lie clear of the other surface on opposite sides of it) and
the arc is found over the seam, one root per point, with its ends where the seam itself crosses the
other surface, so both arcs end at the same points (`adv_surface_intersector/side_arcs.rs`).
A trace that starts where a boundary crosses the other surface can be such an arc too. At its far tip it
runs on through the band the surfaces lie within the tolerance in, and two of them ended 0.001 mm apart
(#39711). A boolean leaves them so at first, and what it gives then is its result where that keeps the
crossing: a valid body that is neither empty nor an operand given back whole (as many faces of each kind,
and the same volume). Else, where the user combines two bodies (`session::combining`), it runs again with
the pieces joined (`Kernel::with_side_pieces`, `with_pieces_joined`), and takes that body only if it is
valid and has every piece of the operands. Every other caller leaves the pieces as they are: the booleans
inside a round, an offset or a split, and `union_all`, `union_copies` and `intersect_copies`. In the second
run the arc takes the trace's place where it is proved and has the same ends. An arc too low to be proved, cut off the tip of a loop that is clear
elsewhere, keeps its trace, with its ends moved to the tips (`side_arcs::end_at_the_tips`). Where its
last span would then cross the seam by more than the tolerance, which the crossing never does, the
crossing is lost. An end that is an exact root on a boundary stays: the next curve ends in it too.
Where a trace from inside proves a crossing and no curve follows it, as round a tip that turns in under
twenty tolerances, it is lost too. Two faces that both hold a point of a lost crossing are refused: a
body cut without that curve is wrong and nothing would say so. One that runs where either face is cut away
refuses nothing. Two losses are still silent: a sliver under twenty tolerances high proves nothing, and a
trace from a boundary that runs on past such a tip keeps its end there, which leaves the loop open.

"Not on a curve found already" is a distance, ten tolerances at most, and a trace keeps within the
tolerance `t` of the two surfaces, not of their crossing: where they meet at the angle `a` it can run
`t / a` beside it. A rod and a hole that overlap by 1.5e-5 cross in a loop 0.028 long and 0.004 wide.
Its first trace passed a later start point 27 tolerances away, that start was traced too, and the loop
was kept twice, the copies crossing each other (tangency-labs/solidcraft#38726). In the mirror image
the later trace ran the other way round the loop, came within the tolerance of the first at its first
step and was dropped. No distance tells such a copy from another crossing as near, but the number of
crossings does: two cylinders with askew axes, their distance `D` between the larger radius and the
sum of both, cross in exactly one closed curve. Once a curve found goes all the way round it, no other
start point is traced, and such a curve replaces the parts of it traced before
(`adv_surface_intersector/one_crossing.rs`, with the proof). Nor is a trace of such a pair closed across
the loop: the tolerance a trace closes on its start with grows as the angle shrinks, there to 0.019, so
from about one start in ten a span on the far side, running the other way, closed it and left a part of
the loop out (`is_point_across_tsect_loop`). Every other pair is left to the distance.

In `ssi` (`ssi/src/intersect.rs`, `piece.rs`) completeness is proved instead of seeded:
1. each B-spline is cut into rational Bézier pieces by knot insertion [12];
2. piece pairs are halved until each is **apart** (boxes, or slabs across a normal cone) or
   **loop-free**: their normal cones hold no parallel pair, so no curve closes inside the pair and
   every curve has both ends on the pair's boundary (Sederberg and Meyers's loop test [13]);
3. in a loop-free pair, the boundary curves of each piece are intersected with the other piece:
   those points are the seeds, and they reach every arc.

A pair still neither apart nor loop-free when both pieces are smaller than `Options::resolution`
(1e-5) is a tangency, a coincidence or a degenerate piece at the crossing, and is refused by name
unless the field or Taylor path resolves it (§4.4).

### 4.3 Marching

Port (`intersect/surface_intersector/p3.rs`, `compute_next_point`; `p4.rs`, `trace_curve`):
- **Predictor.** A step along the point's UV tangents, the pullbacks of n1 × n2, clipped to both
  domains. The first step is `100 × approx_tol_3d` (`compute_step_size`, `p1.rs`).
- **Corrector.** `refine_point` (`p1.rs`) solves back onto both surfaces, at the approximation
  tolerance for crossing points and ten times that at tangent and singular points
  (`Surface::local_surface_intersect`, `surface/surface/p11.rs`, with a plane through the guess).
- **Span test.** `test_span_accuracy` (`p1.rs`) accepts the step when the tangent turns by less than
  the angle tolerance and, at five interior parameters, the 3D Hermite span and both UV Hermite spans
  mapped onto their surfaces agree within `approx_tol_3d`. A rejected span halves the step; a span
  well inside both limits (an eighth of the tolerance, a quarter of the angle) grows it by 1.5.
- **End.** The trace stops at a domain boundary, at a through, start or end point it snaps to
  (`test_point`), on reaching a curve already found, or after 5000 points (an error).
  A trace that runs on past the last point it was asked through (a blend's, past its edge) can also
  come to where the curve itself ends. There its steps shrink without end: it breaks off at 1e-10 or
  stalls. It then ends at its last point farther than the tolerance from there, with every point it
  was asked through traced (`end_short_of_break`, `p4.rs`).
- **A corner on a knot line.** Across a `C0` knot line where a first derivative jumps (a
  degree-1 profile's corner, a degree-1 surface's crease) the curve's direction in that surface's
  parameters jumps, and every step past the line is solved from the wrong side: the trace stalls a
  rounding error before the line. Where it stalls within the parameter zero of such a line and
  heads for it, its last point is put on the line, and the trace goes on from the same point
  evaluated from the other side, at the same curve parameter (`corner_at_stall`, `p3.rs`): one
  curve with a corner instead of two curves. The first step after the corner gets the "already
  traced" tests of a trace's first step: where an earlier trace came from the other side and
  ended at the line, the trace ends at the corner instead of tracing that curve again. A trace
  that stops right after the turn, for this or any other reason, ends on the line without the
  corner. The stall path uses the lines `KnotLines::of_trace`
  gives: a B-spline surface's own, and an extrusion's or a revolution's profile's (only the
  profile's: a revolution's base also has the knots of its circle's arcs, which are not lines of
  the surface); other surfaces have none yet, and their traces still stop there.

  ![The extrusion's domain near a profile knot line. Before: curve 1 steps toward the line with shrinking steps and stops just before it; curve 2, from another start point, ends just past it. After: the last point of the trace is moved onto the line, the same point is evaluated from the other side, and the trace continues as one curve with a corner.](ssi/knot-corner.svg)

  *A trace stalls before a profile's knot line; after the change it turns the corner there.*
- **A step across a smooth knot line.** On a B-spline patch, a step can cross a `C0` line where
  the surface stays smooth and its parameter derivatives jump. The curve in space can stay
  smooth while its UV tangent changes abruptly. A Hermite span fitted across that line can
  give the UV trim a small radius of curvature. `compute_next_point` (`p3.rs`) intersects the
  line's iso-curve with the other surface. When the one-sided unit normals on each surface
  agree to the kernel's numerical zero, the trace tests the arriving span at that point.
  The next span starts at the same point with the derivatives from the departing side.
  Where the surface itself turns at the line, so that the curve in space would turn by more than
  the 1 degree the curve check allows at a knot, no corner is made there (`curve_kinks_at`): it
  would be a kink the check refuses. The trace crosses such a crease in short spans held to the
  tolerance.
- **Beside a seam.** The corrector accepts a guess within the tolerance and clamps it to the
  domains, so a step clipped onto a seam can come back as the seam's own point. Where the curve
  runs along the seam there, the solve is run again to rounding, and a root inside the domain is
  the trace's point (`root_beside_seam`, `p3.rs`): the curve reaches a seam only where the
  intersection does, and does not end at one it runs beside.
- **At a cylinder's tangent rim.** A cylinder of radius `r` and a ring torus of minor radius
  `r` and major radius `R`, with perpendicular axes `R` apart, meet along the rim `z = 0`
  and the crossing arch `z² = -4Rx`. Here `z` is height along the cylinder and `x` points
  away from the torus axis. The normals are parallel along the whole rim, not just at the
  two junctions `x = z = 0`, `y = ±r`. On the arch the corrector solves the arch factor
  using the predicted height near the rim and `y` near the apex, where height is stationary.
  It inverts the point on each surface separately, within the trace's domains, and tests the span as usual
  (`step_on_tangent_rim_arch`, `p3.rs`). This keeps a shallow crossing from
  turning onto the rim and overlapping the rim edge.
- **At a torus-cylinder tacnode.** When a perpendicular-axis cylinder of radius `r_c ≠ r_t`
  meets a ring torus's flat top or bottom circle at a single internal tangency `P*` (axes `R`
  apart, extreme generator tangent to the flat circle with both bodies on the same side of the
  common tangent plane), both surfaces have zero normal curvature along the cylinder axis, so
  two smooth crossing branches meet tangentially at `P*`. Near `P*`, the surface gap between
  the branches drops well below the approximation tolerance while the branches are still
  separated, causing a generic local solve to drift across branches or stall short of `P*`.
  In local coordinates centred at `P*` with `z = s²`, `step_on_torus_cylinder_tacnode` (`p3.rs`)
  checks the bracket `[0, s_max]` for the branch equation `(a_t + a_c)(2R + a_t - a_c) = x²`
  (locally increasing in `s` near `s = 0`), solves for `s` with safeguarded Newton-bisection,
  computes the exact 3D tangent all the way to `x = 0` (`P*`), inverts onto each surface
  separately, and ends the half-branch cleanly once `P*` is reached (`terminal_contact`).
- **At a corner with parallel derivatives.** Where a ruling is tangent to one of a ruled patch's
  curves (the ends of an oloid's patches), `S_u` and `S_v` are parallel. A
  curve that crosses them there leaves along the one direction in the parameters that holds the
  point to first order, at a speed without bound: a length `s` takes `sqrt(s)`. The point takes
  its normal from the second derivatives along that direction, and its UV derivative from the
  first step's length (`surface_intersector/folded_corner.rs`).
- **Grazing a domain boundary.** When a curve approaches a domain edge at a higher-order
  tangency (for example, a plane cutting a torus along a boundary tangent to its top circle,
  approaching the edge quartically), `Extent2d::clip_line` can clip the step to zero as soon as
  the current point enters `are_same` of the edge while its UV derivative still has a tiny
  outward component. When `clip_line` returns zero only because the UV derivative is within
  `EFF_ZERO_SQRT` of parallel to that side and the predicted endpoint still lies inside the
  domain's boundary slack, `tangent_boundary_step` (`p3.rs`) runs `refine_point` with boundary
  testing disabled (leaving `refine_point`'s domain clamping and the subsequent
  `check_in_domains` check on the refined endpoint in place).
- **Output.** `flush_curve` (`p2.rs`) writes the points as a piecewise cubic C0 B-spline in 3D and
  in each UV domain, one knot vector for all three, with the curve type and the largest deviation
  seen.

`ssi` marches each arc of a loop-free pair from its seed to its exit with a predictor along
nA × nB and a Newton corrector held to a plane across the curve; Newton stops at a residual of
`Options::tolerance` (1e-11) scaled by the sine of the angle between the surfaces, with steps of at
most `max_step` (0.02) and turns of at most `max_turn` (0.06 rad). Arcs are oriented along nA × nB
and joined end to start when their ends are within `link` (1e-7). Orientation: with both bodies'
normals pointing out, the part of A inside B is to the left of the curve seen from outside A.
`solidcore-ssi/src/curves.rs` turns the points into one 3D and two UV cubic Hermite curves on one
knot vector, the 3D tangent along n1 × n2 and each UV tangent its pullback through that surface's
Jacobian, and adds points on every knot line crossed and in spans whose measured deviation is over
the tolerance (up to six rounds). Near a domain edge or a pole the UV tangents are limited so each
coordinate stays monotone where its points are (Fritsch and Carlson's condition [4]).

### 4.4 Turning points and singularities

Where n1 ∥ n2 the marching direction n1 × n2 vanishes. The local picture is the difference of the two
surfaces' second fundamental forms in the common tangent plane, read through the two Dupin
indicatrices [11]: if the difference is definite the contact is an isolated **touch point**;
if it is indefinite, two branches cross at a **branch point** (both surfaces cross along two curves);
if it is semidefinite, the surfaces may be tangent along a **tangent curve**; if it vanishes
identically, the contact is of higher order or the surfaces **coincide** there.

![Left: two surfaces touching along a tangent curve, normals equal along it. Right: a branch point where two intersection branches cross, with the four directions leaving it.](ssi/branch-point.svg)

*Figure 2. Look at where the normals are parallel: along the whole tangent curve (left) there is no
marching direction; at the branch point B (right) there are four, and both branches end there.*

**Port.** `AdvSurfaceIntersector::compute_singularity_point` (`adv_surface_intersector.rs`) classifies
a point with parallel normals from the two Dupin indicatrices: no common direction is a tangent
point, two a tangent curve, more a singularity whose directions are the indicatrices' intersections
(preferring one into both domains at a start, else the one closest to the previous direction).
Directions count as one only when they are the same one, to about 0.08°: upstream's 25.8° window read
two close branches as a tangent curve (#2695).
Equal umbilical curvatures are a coincidence. It runs on start points and on points the corrector
lands on, not on every point the marcher passes, so the base marcher steps straight through a branch
point. The fork's fixes, all always on:

| fix (record, issue) | what it adds | file |
|---|---|---|
| singular-point splits (WR-77, #393) | samples \|n1 × n2\| along each crossing curve, refines each sharp minimum by golden section, and splits the curve where the sine is below 1e-6 and rises above 1e-3 on both sides, more than ten approximation tolerances from its ends. Not the fork's: the split is at the singular point itself, the contact (the surfaces meeting with parallel normals) the tangent tracer solves from the minimum, and both pieces are moved onto it by the move's blend along each piece (each control point by its Greville abscissa's share, times its weight on a rational curve with positive weights), which moves no point further than the move; a UV curve's move takes none of its control points out of its domain or further out than it was, and each moved UV curve is proved inside its domain as the trace takes it (enlarged by the trace's `uv_tol`, `EFF_ZERO (1 + max_dimension)`, within which `trace_curve_with` takes a traced point to be in it) by its control points, refined into Bézier pieces and halved where one stands outside, in rounded intervals, or the curve is put back unsplit (§8, item 6; traced curves touching a side can have a control point past it by rounding, 5e-18 to 1.1e-16 in `tests/issue_2110_tangent_cylinders_union.rs`); the deviation recorded is the 3D curve's, grown by its move, and does not cover how far each surface's image of a moved UV curve is from the 3D curve, which on a surface that is not affine is not the 3D move (open, §8 item 4); a minimum with no contact within the tracer's node reach is not split. The minimum is only where the traced approximation passes closest to the point: two branches crossing there, each split at its own minimum, ended apart by more than the tolerance and met at no vertex. Where the trace turns there from one branch onto the other (the two pieces' branches differ), each piece then leaves the point along its own branch (#25966): the branches are the null lines of the difference of the two surfaces' second fundamental forms in the common tangent plane, the piece's the one nearest its chord to its first knot at least the node reach away (within 30°), and its 3D end tangent is turned onto it by moving the control point next to its end onto that ray at its old distance, a move added to the piece's deviation; the control point next to the end of each UV curve moves by the drop of that move into the surface's parameters at the point, so the surface's image of the UV curve follows the 3D turn to first order (exactly on an affine surface). The turns come after every piece is moved onto its singular points, since a later move of a piece's start reaches the control point next to its end, and a piece is turned in all three curves or in none (none where a UV curve's moved control point would leave its domain). A trace that turns there from one branch onto the other (a branch point on a side of the domain, the far half of the X outside it) keeps one tangent, n1 × n2's limit along neither branch; both pieces hooked onto the branches' bisector over their last span, their edges read as tangent at the vertex, and a boolean joined them across it into one edge with a corner (a crown arc touching a flat top between two rounds). A trace that passes through the point along one branch already leaves it along that branch and is not turned: turning its pieces bent crossings at their ends, and joins through such points were refused | `surface_intersector/singular_splits.rs` |
| crossing curves cut at a near node (#41755) | where two surfaces miss touching by no more than the trace's tolerance (the wall of a rod 1.3e-6 mm outside a ball), the crossing's arms pass that point a few hundredths of a millimetre apart, and two traces can turn different ways there: one runs across, two turn back, and part of the crossing is covered twice, or two curves cross with no end where they do. The point is solved as a contact that may lie the tolerance apart. It counts only where its two branches part at a sine above 0.1: two walls that touch along a curve (a screw wall on a bore) are that close all the way, and nothing is cut there. A curve that runs through it is split there as above; one that passes beside it is cut at its nearest point, and both pieces run into it on one cubic span each, from a station ten times as far from it as the curve passes, arriving along the branch (`branch_lines`). The spans are measured on both surfaces and checked, and all curves that pass one such point are cut or none is. Of two pieces that are one branch (they leave the point as one, end at one point, and the surfaces stay within the tolerance from one to the other) one is kept, so the crossing is the four arms two touching surfaces have. A trace beside a further near pass, where the surfaces are more than the tolerance apart, can stop there in the open, over a part of a branch another curve covers whole. It would be an edge with a loose end, so after a cut it is dropped, at whichever corner it starts | `surface_intersector/singular_splits.rs`, `surface_intersector/node_ends.rs` |
| tangent curve tracer (WR-75, #395) | traces tangent curves the marcher cannot follow: Levenberg-Marquardt on S1 − S2 = 0 with n1 ∥ n2, directions probed on a small circle in the tangent plane; traces crossing branches through tangent contact nodes and reports the nodes. Not the fork's (`a_march_goes_over_a_meeting_of_branches_and_not_across_a_neck`): on a crossing branch, a step after which n1 × n2 runs the other way against the direction travelled has left its branch for the one beside it and is halved; from the first such step the march goes on along n1 × n2, before it as the fork's (`crossing_way`). Where a contact lies on the step (`branches_meet_between`), two branches meet there and the direction turns about on each. The step is halved there too, so the march comes to the point in ever smaller steps, and that is noted (`kernel::Meetings`). Neither way builds every shell of a loft, so only a shell that was refused after such a point was noted is made a second time with the step standing (`session::stepping_over_meetings`; the contact is not added to the nodes), and the second result is taken only where it passes. No other operation is made again so. Two cylinders of nearly equal radius that touch from inside on one side pass each other on the other side in two branches a neck apart (0.079 mm for radii 7.006 and 5.5e-5 less); a step of 0.18 mm crossed the neck, and the extra curve parted the cut's result, which lost a piece. Not in a self intersection whose two domains overlap or touch, where every point solves these equations at equal parameters | `surface_intersector/tangent_curves.rs`, `tangent_tracer.rs` |
| tangential contact points (WR-74, #394) | Newton on a 4 × 4 system (the gap along S2's tangents, S1's tangents against n2) from the leaf pairs the interior search skips, plus the poles; a root is a touch point when the gap is below 1e-7 of the tolerance and the normals agree to 1e-4 rad | `adv_surface_intersector/tangent_contacts.rs` |
| tangent curves traced once (WR-76, #392) | one start point per cluster of tangent boundary start points, so an open tangent curve is traced once | `surface_intersector/p5.rs` |
| pole point keeps its tangent (WR-550) | a point at a pole keeps its exact limit tangent when stepping back | `surface_intersector/p1.rs` |

**`ssi`, the field path** (`ssi/src/trace2d.rs`, `field.rs`). Where one patch lies on a surface with
an implicit equation f (an analytic surface, or a B-spline patch whose exact implicit form
`algebraic.rs` finds, §6.1), the intersection is the zero set of g = f(P(s, t)) on the other patch's
own parameters. On a rational piece, g is a tensor Bernstein polynomial, W^k f(X / W), with the sign
of f, and its Bernstein coefficients bound it there [3, 14]. Each piece's square is cut into cells:
- g of one sign: no intersection there, proved by the coefficients;
- ∂g/∂t of one sign: the zero set is a graph t(s), each point a bracketed root, so a trace cannot
  jump branches (and alike with s and t swapped);
- neither: the cell may hold a critical point of g. When the Hessian's determinant has one sign over
  the cell and ∇g winds once round its boundary, the cell holds exactly one nondegenerate critical
  point: an extremum at zero is a touch point, a saddle at zero is a branch point;
- where g is convex along one parameter's lines, or its third or fourth derivative along them has
  one sign, the curve of its extrema is a tangent curve, two branches, or none, proved on its chords;
- otherwise the cell is halved, down to the resolution, where nothing proved is refused.

Where neither patch has an implicit form, `taylor.rs` builds a local field: the separation λ(s, t) of
A from B along a fixed direction, a Taylor polynomial with proved bounds on its value's, gradient's
and Hessian's errors, read by the same cell tests. The polynomial proves; every point is still solved
on the surfaces themselves.

`ssi` joins branches straight through their crossings and reports the crossings as vertices beside
the curves (`Intersection::vertices` in `solidcore-ssi`); a B-rep builder splits its edges there.

### 4.5 Closed loops and coincident regions

A closed loop has no boundary start point. The port finds it from a leaf pair's seed (§4.2, step 5)
and closes the trace when it returns to its own start. `ssi` cannot miss it: in a loop-free pair a
loop cannot close, so subdivision halves until every loop crosses some pair's boundary and is seeded
there.

Coincident patches share a region, and the region's boundary is the intersection
(`TsectCurveType::RegionBoundary`). The port answers parallel coincident planes, coaxial surfaces of
revolution and parallel cylinders in their closed forms (§5); a general coincident pair leaves the
marcher with parallel normals everywhere. `ssi/src/coincide.rs` reads coincidence off the composed
field (every coefficient zero), then builds the boundary from each patch's edges inside the other,
deciding inside by inverting each edge point onto the other patch and comparing parameters, never
distances. In the boolean, faces known coincident are handled before SSI: `face_intersect` runs the
coincidence check first and returns the faces' own edge curves trimmed to each other.

### 4.6 What the boolean takes from SSI

`face_intersect` (`topology/face/p3.rs`) calls `global_surface_intersect_with_context` over the two
faces' UV domains with the curve angle tolerance, then for each curve:
- a crossing curve that bounds a cap within the tolerance is a touch at the B-rep's tolerance
  (WR-79, #2412). For plane/sphere (and `BallPatch`), sphere/sphere, and plane/B-spline (and
  `ProceduralBlend`) pairs, `cap_enclosure::enclose_cap` (`topology/face/cap_enclosure.rs`) decides
  collapse or crossing with outward-rounded interval arithmetic, division-free Bernstein residual
  enclosure over a seeded sign-component outer moat (never trusting a fitted UV pcurve alone to
  clip the cap), certified 2D rational ray-casting, and certified global Bézier trim-boundary
  clearance (keeping the curve if undecided). All other pair kinds (such as B-spline/B-spline), and
  caps across the seam of a closed B-spline and on blends without a certified bound, still use the eight-sample centre-of-curvature check `cap_centre_within_tolerance` until after the SSI
  switchover (Phase A1). When collapsed, the curve becomes a touch point once per cap. An edge there
  would join faces within tolerance of each other across a band tol / θ wide, wider than the cap,
  which the merge pairs as coincident. Where the sampled check decides, a piece of a longer closed loop
  stays a curve in a boolean's second try (`keep_pieces_of_longer_loops`, #39711): a seam can cut a cap's
  worth off the tip of a loop of any length, and a point there leaves the rest of the loop open;
- a degenerate curve (a touch point) is classified at its point on both faces and kept as a point when
  it is on or inside both;
- every other curve is classified on each face (`curve_on_classify_mut`), with its UV curve when SSI
  gave one, and the intervals inside or on both faces are kept.

The topology intersector (`boolean/topology_intersector/p1.rs`, `face_face_intersect`) imprints each
kept interval as an edge in each face and glues the two. The boolean consumes the 3D curves, the UV
curves (which become the imprinted edges' trims, #489), the curve types and the points. It does not
read `deviations`. A curve from a closed form has no UV curves (`surface/cone/p3.rs`, `add`: `None`
on both sides, deviation 0); its trims are made later by dropping the 3D curve onto each surface
(`Surface::drop_curve`, `intersect/surface_drop_lib`), which traces and fits a cubic within the drop
tolerance. So an exact edge can carry fitted trims; §5 lists the exact pcurves that replace them.

## 5. The exact classes

A pair of natural quadrics (plane, sphere, circular cylinder and cone) meets in a curve of degree at
most 4, and in conics and lines for the configurations that are classically degenerate: a plane with
any quadric, coaxial quadrics, parallel cylinders, and equal cylinders with meeting axes [9, 8].
These are the pairs solved in closed form; every other pair is traced.

| pair | configuration | result | code |
|---|---|---|---|
| plane/plane | not parallel | a line, or its segment in both domains | `surface/plane/p2.rs`, `Plane::intersect_with_plane` |
| plane/plane | parallel apart; coincident | nothing; the general intersector (coincident) | same |
| plane/cylinder | parallel to the axis | two lines, one tangent line, or nothing, from \|d\| against R | `surface/cone/p3.rs`, `Cone::intersect_with_plane` |
| plane/cylinder or cone | square to the axis | a circle | same, `Plane::make_new_plane_ellipse` |
| plane/cylinder | oblique | an ellipse | same |
| plane/cone | oblique, steeper than the semi-angle | an ellipse | same |
| plane/cone | through the apex, along the axis | two lines | same |
| plane/cone | parabola or hyperbola section, or parallel off-axis | the general intersector | same |
| plane/sphere | \|d\| < R | a circle; a touch point at \|d\| = R | `surface/sphere.rs`, `Sphere::intersect_with_plane` |
| sphere/sphere | not concentric | a circle, or a touch point | `Sphere::intersect_with_sphere` |
| sphere/cone or cylinder | centre on the axis | circles of the cone or cylinder | `Sphere::intersect_with_cone` |
| cylinder/cylinder | parallel axes | lines from the circle/circle section | `Cone::intersect_with_cone` |
| cylinder/cylinder | equal radii, axes meeting, each to the tolerance | two ellipses, on the first wall; the second can be off them by both differences, so a trim asks its nearest point | same |
| plane/surface of revolution | plane through the axis; square to it | the generator rotated in; circles | `surface/surf_of_revolution/p1.rs` |
| revolution/revolution | same axis, planar generators | circles at the generators' intersections | `surf_of_revolution/p3.rs` |
| torus/sphere, cone, cylinder, torus or revolution | same axis, planar generators | circles at the generators' intersections, in either order; two tori sharing a stretch of their tubes: the general intersector | `surface/surface/p2.rs`, `torus_special_cases_into` |
| plane/extrusion, extrusion/extrusion or cylinder | extrusion parallel to the plane or to the other | lines along the extrusion | `surface/surf_of_extrusion/p2.rs` |
| plane/torus | square to the axis; through it | circles; meridian circles | `surface/torus.rs` (plane side: `surface/plane/p2.rs`, WR-721) |

How each is made exactly: the curve's defining data (a centre, axes and radii, or a line's points)
are computed from the two surfaces' frames, and the curve is stored as its rational form (an
`Ellipse`, a circle or a line), then trimmed to the domains. Nothing is sampled.

![A plane cutting a cylinder obliquely in an ellipse; the plane's normal, the cylinder's axis and the angle between them; the ellipse's centre and semi-axes.](ssi/plane-cylinder.svg)

*Figure 3. Look at the angle θ between the axis and the plane's normal: it alone decides whether the
exact section is a circle, an ellipse with semi-axes R and R / cos θ, or lines along the axis.*

**Plane/cylinder in detail** (`Cone::intersect_with_plane`). With a the axis, n the plane's normal and
θ their angle:
- θ within `100 · EFF_ZERO · 360` of 90° (plane parallel to the axis): d is the distance from the
  axis to the plane. |d| > R + tol gives nothing; |d| ≥ R, or two lines closer than the tolerance,
  is one `Tangent` line; otherwise two `Crossing` lines at ±√(R² − d²) across the axis, each kept if
  its angle lies in the cylinder's sweep. |d| > R − zone tolerance of either face is also tangent
  (WR-510), so a plane a hair off a wall does not cut it in two lines microns apart; when that
  tangent line is outside the sweep, the crossings are tested instead.
- θ near 0 (plane square to the axis): the circle of radius R about the axis point on the plane.
- otherwise: the ellipse, centre where the axis meets the plane, built from the two generator lines
  in the plane spanned by a and n.

**`ssi`'s closed forms** (`ssi/src/quadric.rs`). A plane and a sphere meet in the circle about the
foot of the centre of radius √((R − |d|)(R + |d|)), d a compensated dot product, so the difference
R − |d| is exact where they are close [15] and a loop of radius 1e-7 keeps its radius
(`c7_tiny_loop_sphere_1e-7`). A plane and a patch whose exact implicit form has degree 2 meet in the
conic of the form restricted to the plane; where that conic's quadratic part is definite it is an
ellipse, sized from one evaluation of the form at its centre, told from rounding by the form's own
bound (`c7_tiny_loop_parab_1e-7`). Other conics take the field path.

**Exact pcurves.** A plane section on a cylinder has an exact UV curve: on one rational quadratic
segment of the cylinder's circle, s / (1 − s) is a ratio of affine functions of the point, so a
rational curve of degree p on the cylinder has a rational parameter s(t) of degree p and an axial
height that is a polynomial over its weight. `surface_drop_lib/cylinder_section.rs` builds it in the
curve's own parameter with twice its degree (WR-680); a curve it does not apply to is traced. On a
plane every curve's UV image is the same curve in the plane's frame.
Other exact pcurves (sphere, cone, torus sections) are open work.

## 6. Certification and tolerances

### 6.1 What is certified today

| object | port | `ssi` |
|---|---|---|
| a closed-form curve (§5) | exact by construction, deviation 0 | exact by construction |
| a point on a traced curve | a Newton root within `approx_tol_3d` | a Newton root within 1e-11 × sine of the angle, or a bracketed root of the field |
| "no intersection here" | box and boundary-plane tests | boxes, slabs, normal cones, field coefficients of one sign |
| "this cell has one touch or crossing" | not proved | Hessian sign plus gradient winding (degree theory) |
| a tangent curve | not proved | the field's valley proved on its chords |
| an implicit form for a B-spline | none | composed with every piece, every coefficient within 1e-11 of the terms' scale (`algebraic::PROOF`) |
| the curve between its points | five interior samples per span (`test_span_accuracy`) | `solidcore-ssi` measures the deviation at its points and three interior points a span; "not yet a proved bound" (its README) |

So both implementations prove where the curve is (the points) and `ssi` proves the topology, but
neither proves the B-spline between its points. The certificate the one rule asks for is the one the
blend's net carries ([generic-blend.md](generic-blend.md) §2.4,
[definitions-and-certificates.md](definitions-and-certificates.md)): the curve's error against the
intersection, known at the span's grid points to machine precision and bounded between them by the
interpolation remainder with derivatives enclosed over the span box, with the root's existence and
uniqueness in the box proved by the Krawczyk test [10]. The intersection curve is a definition in
Hoffmann's sense [6]: the system S1(u, v) − S2(s, t) = 0 with a normalizing equation, evaluated on
demand. A sampled check is not a certificate; where interval bounds over-estimate, the remedy is a
tighter enclosure, never a sample.

### 6.2 Tolerances

| name | value | where | used for |
|---|---|---|---|
| `zone_tol_3d` | 1e-5 | `Kernel::tolerances` (`kernel.rs`), `geom/tol.rs` | points closer than this are one point; the B-rep's base tolerance |
| `xsect_tol_3d` | 2e-5 | same | default gap and intersection tolerance |
| `approx_tol_3d` | 5e-6 | same | default curve approximation tolerance; the corrector's and the span test's tolerance |
| `ang_tol_deg` | 0.5° | same | the span test's turn limit by default |
| `EFF_ZERO`, `EFF_ZERO_SQRT` | 1e-12, 1e-6 | `math.rs` | zero tests; the closed forms' tolerance when none is given |
| a face's tolerance | per face | the B-rep | plane boxes in the closed forms are expanded by it (`PlaneOwner`) |
| interior seed angles | 5°, 2° | `adv_surface_intersector.rs` | below them a leaf pair's seed is skipped |
| corpus approximation tolerance | 1e-6 | `goldens --ssi-corpus` | the tolerance passed to each engine |
| corpus accuracy tolerance | 1e-5 (10 × tol) | `goldens/src/ssi/score.rs` | a curve farther than this from an exact surface is `INACCURATE` |
| `ssi` Newton | 1e-11 | `ssi::Options::tolerance` | residual, scaled by the sine of the angle |
| `ssi` link, resolution | 1e-7, 1e-5 | `ssi::Options` | arc ends joined; pieces below this unresolved are refused |
| `ssi` field band | 1e-14 of the field's scale | `trace2d.rs`, `CLEAR` | a value within it is zero to rounding |
| `ssi` implicit form | 1e-13, 1e-11 | `algebraic.rs`, `EXACT`, `PROOF` | least singular value at rounding; proof by composition |

The zone tolerance is the B-rep's: two points, edges or faces within it are one. An intersection
curve must lie within the tolerance of both faces it joins, and its edge's tolerance grows to its
largest deviation; a curve whose own error is a large fraction of the zone tolerance leaves no margin
for the edges and vertices built on it (the gaps of #2537 and #2538 are 7e-6 to 1e-5 against
tolerances of 7.5e-6). That is why the general curve's bound should sit far below the zone tolerance,
and why the approximation tolerance is half of it.

## 7. Failure modes

| mode | what goes wrong | port today | `ssi` | open |
|---|---|---|---|---|
| tangent curve (#17 gap 4) | n1 × n2 = 0 along it; the marcher has no direction | collapses to its end points (#395); fixed by the tangent curve tracer, except a surface touching itself within one domain | a proved valley of the field, or of a Taylor field | always on |
| touch point inside both faces (#17 gap 1) | no boundary start, normals within 5° at every seed | missed (#394); found by the tangential contact search (WR-74) | a proved extremum of g at zero | always on |
| branch point (#17 gap 3) | the marcher steps straight through; one curve where two end | wrong topology (#393); fixed by the singular-point split | a proved saddle; branches joined through it, vertex reported | #393 |
| small loop, nearly tangent (#17 gap 2) | every seed below the 5°/2° thresholds | missed (#396); found by the start points on probation (WR-79) | loop-free pairs cannot hide it; closed form for plane/sphere and degree-2 | always on |
| small circle taken as a point | gap to tangency within tolerance though the circle is not | fixed (WR-79, #2412): the sphere's closed forms collapse a circle only when its radius is within the tolerance; `FaceIntersect` takes a circle whose cap is proved within tolerance as a touch for plane/sphere, sphere/sphere and plane/B-spline pairs (`cap_enclosure`), and falls back to the sampled check for other pairs (§4.6) | the radius from √((R − \|d\|)(R + \|d\|)) | |
| coincident faces | normals parallel everywhere | closed forms for planes, coaxial revolutions, parallel cylinders; else the boolean's coincidence check before SSI | region boundary from the field's zero coefficients | |
| near-coincident strip | two planes within tolerance across a strip; the crossing is fixed only to tol / sin θ | the crossing is no event, decided before the faces are intersected (by default) | patches 1e-8 apart, separating only at second order: refused (`y23_fig1d_two_quads`) | |
| grazing | boxes just touch; a boundary meets the other surface tangentially | `grazing_box_process`, `do_boundary_plane_test` | the pair is apart or refused | |
| plane a hair off a cylinder wall | two lines microns apart instead of one tangent line | fixed (WR-510): within either face's zone tolerance it is one tangent line when that line lies in the face's sweep, else the crossings are tested | | |
| an eccentric ellipse | a point's angle read with the affine `atan2(rx/ry y, x)` lies along the curve from its foot by about e (rx/ry) \|sin t cos t\| for a point e off it: micrometres to millimetres on the section of a plane a hair off a long cylinder's axis, so trims stop short | fixed: a point's angle on an ellipse (`STEPInversion`, an open arc's own end angles, a plane section's trim ends, a record's parameter) is its nearest point's (`foot_angle`, a bracketed solve after Eberly); a circle keeps its affine angle. A conic form's turn (`conic_turn`) is still read in the affine frame | | the plane/cylinder parallel band, an angle with no length, is still open: its lines along the axis leave a tilted plane by the height times the angle |
| near-miss seam | an intersection runs within tolerance of a closed surface's seam | the curve and its trims end near but not on the seam: `SmFace::Test #36` "Face Near missing Seam", or `make_faceuse` 1001 | curves split at the seam by `solidcore-ssi` | #2538, #2537, cause not traced |
| curve across a pole | the UV coordinate along a collapsed edge names no point | the pole point keeps its tangent (WR-550); a trace point on the degenerate boundary is the pole, with the pole's foot on the other surface (`place_at_pole`), and its singular parameter is the limit along the curve's tangent (`pole_singular_parameter`), also where the pole lies only within the tolerance of the curve | split at the pole; placed by its approach; the pole divided out of the field | |
| empty trace reversed (#17 gap 4) | `SM_ERR_NULL_POINTER` | not traced back: a trace that produced no points is not reversed (WR-80, `surface_intersector/p4.rs`, `p5.rs`, `adv_surface_intersector.rs`) | | |
| trace that never ends | 5000 points, or a creeping boundary trace | an error at 5000; `ssi_start_loop_trace_budget` bounds all start points | `Error::Unfinished` at 100,000 steps; pair budget 2,000,000 | |

**Refusals.** `ssi` refuses by name: `BOOLEAN_TANGENT` (a contact it cannot prove), `BAD_PATCH`,
`MARCHING_STALLED`, `EXIT_DIVERGED`, `ARC_UNFINISHED` (`ssi/src/lib.rs`). A refusal names where. The
port returns `SolidError` statuses; a refusal there is an error code, and an unported callee is
`SolidError::Unported`, which the corpus report scores as `DEFERRED`, never as a result.

**Near-miss seams (#2538, #2537).** A box cut by a cylinder tilted 4° whose axis lies in a box face, or
whose end cap is bisected by a face, fails the B-rep check with `SmFace::Test #36` or a 1001 in
`make_faceuse`; turning the cylinder's seam away from the material, the mirror image, or a cylinder
1 µm longer builds. The intersection curves pass within the zone tolerance of the cylinder's seam
line and of the cap's edge. The cause has not been traced; the place to look is where the
intersection's curve meets the seam (§4.6: the curve's trims and the seam split) rather than the
check. Whatever the fix, an intersection curve crossing a closed surface's seam must be split on the
seam with both pieces' trims in the domain, which `solidcore-ssi` does and the port leaves to the
drop.

## 8. Invariants

A reviewer can check each of these on a change to SSI.

1. A pair of §5 is answered in closed form: the 3D curve is a line, circle or ellipse stored as
   such, with deviation 0.
2. No point of an output curve is chosen by thresholding distances at sample points; every point is a
   root of the intersection system or a bracketed root of a field.
3. No region is dropped except by a proof: disjoint boxes or slabs, a field of one sign, a boundary
   plane test.
4. Every output curve lies within its reported deviation of both surfaces, and its UV curves map onto
   its 3D curve within that deviation.
5. The 3D curve and its UV curves share one parameter and one knot vector.
6. Every UV curve stays inside its surface's domain; a curve crossing a closed surface's seam is split
   there.
7. A curve ends at every branch point it reaches, and the branch point is reported as a point.
8. A touch point is a degenerate curve of type `Touching` (or an isolated point), never dropped and
   never a short curve.
9. Every closed component is found: a loop inside both domains has a seed, or its absence is proved.
10. Coincident regions come back as their boundary, typed `RegionBoundary` or `Coincident`.
11. No curve is reported twice, and no degenerate curve lies on another curve.
12. A contact that cannot be resolved is refused by name with where; nothing is approximated to get
    past it.
13. The same input gives bit-identical output, independent of thread count.
14. A change's tests check values a wrong result changes: corpus verdicts, distances to the exact
    curve, counts of curves and points, exact volumes in the boolean. Never timings.
15. A change to ported code that is not a fix keeps the goldens of its `intersect.*` units bit
    for bit; a fix changes the default result, blesses the goldens it moves and lists what changed
    (AGENTS.md §1, §4b).

## 9. Status

**The SSI corpus.** `goldens --ssi-corpus` scores the engines on jyviko's corpus
([ssi-corpus](https://github.com/jyviko/ssi-corpus), commit `b04c8a6`): 119 cases (planes,
quadrics, tori, B-spline and NURBS pairs, 25 from Yang, Jia and Yan [16]), each with the dense exact
intersection and its topology, at approximation tolerance 1e-6 (`crates/goldens/README.md`).

| engine | pass (of 119) | not passing | source |
|---|---|---|---|
| C++ reference (the pinned SMLib) | 81 | 25 incomplete, 11 wrong topology, 2 error | the corpus run of 2026-10-22 (its report: tag `port-history`) |
| the port, default flags | 78 | 21 incomplete, 10 wrong topology, 1 error, 9 deferred | same; parity with the C++ 110 of 110 compared |
| `ssi`, points as marched | 118 | 1 refused (`y23_fig1d_two_quads`) | `crates/solidcore-ssi/src/patches/README.md` |
| `solidcore-ssi`, B-spline curves | 118 | the same refusal | `crates/solidcore-ssi/README.md` |

The C++ row reproduces #17's primary run (§3.2). The port's column is the pinned behaviour:
 its fixes (§4.4, §7) are off in the corpus run. The one
case no engine passes, `y23_fig1d_two_quads`, is two patches 1e-8 apart that separate only at second
order in places, below the 4.4e-13 their degree-9 form is exact to.

**Port units.** The goldens units are `intersect.surface_intersector_p1` to `_p5`,
`intersect.adv_surface_intersector`, `intersect.surface_tracer`, `intersect.surface_drop_lib_p1` to
`_p3`, `intersect.surface_drop_curve`, `intersect.curve_class_p1` to `_p9`, `intersect.point_class`,
`intersect.topology_solver_p1` and `_p2`, `intersect.api_intersectors`, `intersect.ray_tracer`,
`intersect.surface_silhouette`, and `boolean.topology_intersector_p1` to `_p3` for the
boolean's side.

**Open issues.**

| issue | topic |
|---|---|
| [#17](https://github.com/tangency-labs/solidcore/issues/17) | the corpus and the measured gaps of the upstream intersector |
| [#391](https://github.com/tangency-labs/solidcore/issues/391) | an empty trace reversed (`SM_ERR_NULL_POINTER`); fixed on the default path |
| [#393](https://github.com/tangency-labs/solidcore/issues/393) | curves not split at singular crossing points; fixed on the default path |
| [#395](https://github.com/tangency-labs/solidcore/issues/395) | tangent and high-order contact curves missed or collapsed; fixed on the default path |
| [#1552](https://github.com/tangency-labs/solidcore/issues/1552) | how `solidcore-ssi` is wired into the kernel |
| [#2479](https://github.com/tangency-labs/solidcore/issues/2479) | pcurves end one ulp past their face's domain |
| [#2537](https://github.com/tangency-labs/solidcore/issues/2537) | a tilted cylinder whose cap is bisected by a box face is refused (#36) |
| [#2538](https://github.com/tangency-labs/solidcore/issues/2538) | a notch cylinder along a slanted box edge fails (1001, #36) |

**Work that has no issue yet**, to be filed before it is claimed: a certified bound for general
intersection curves (§6.1); exact pcurves for sphere, cone and torus sections; the merge of the two
implementations ([layers.md](layers.md) §2, step 4 of its order).

## 10. If you're stuck

- **Reproduce at the surface level first.** Pull the two faces' surfaces and domains out of the
  failing operation and call `Surface::global_surface_intersect` on them alone. A boolean failure
  whose intersection is right is a classification or imprint bug (§4.6), not an SSI bug.
- **Run the same pair through `ssi`.** `solidcore_ssi::intersect` takes the same inputs
  (`Engine::Ssi`, `Engine::Port`). If `ssi` gets it and the port does not, compare curve counts,
  types and end points; if both disagree with your expectation, check the expectation.
- **Find the case's class in #17's table** (§3.2) and its gap (§3.3). A transversal pair that
  fails is rare and worth a corpus case; a contact pair is one of the four gaps.
- **Check the class.** Is the pair in §5? Then a traced curve is the wrong path: find why dispatch
  missed the closed form (a NURB that lost its analytic identity, a cone that is really a cylinder,
  a frame off by rounding).
- **Look at n1 × n2 along the curve.** Near zero anywhere means §4.4: a tangency, a branch point, a
  coincident patch. Most wrong-topology results are here.
- **Look at the seam and poles.** A curve within the zone tolerance of a closed surface's seam, or
  through a pole, is §7's near-miss seam or pole row.
- **Check the flags.** The port's fixes are off by default; SolidCraft runs with most of them on. A
  result that differs between the two is usually a flag (`UpstreamFixes::flags` lists them).
- **Use the corpus.** `goldens --ssi-corpus 'c3_*'` runs a class; the per-case JSON in
  `reports/` has each verdict's distances and topology signature. Add a corpus-style case for your
  pair when none exists.
- **Read the literature before designing.** The survey chapters of [11] and the papers below cover
  nearly every failure here.
- **Fix the cause.** No retry with a smaller step, no second method tried after the first fails, no
  loosened tolerance. A failure that several cases share has one cause.

## 11. References

Each entry was checked against its publisher's record; the DOI is given.

1. R. E. Barnhill, G. Farin, M. Jordan, B. R. Piper. Surface/surface intersection. *Computer Aided
   Geometric Design* 4(1–2) (1987) 3–16. doi:10.1016/0167-8396(87)90020-3
2. R. E. Barnhill, S. N. Kersey. A marching method for parametric surface/surface intersection.
   *Computer Aided Geometric Design* 7(1–4) (1990) 257–280. doi:10.1016/0167-8396(90)90035-P
3. R. T. Farouki. The characterization of parametric surface sections. *Computer Vision, Graphics,
   and Image Processing* 33(2) (1986) 209–236. doi:10.1016/0734-189X(86)90115-5
4. F. N. Fritsch, R. E. Carlson. Monotone piecewise cubic interpolation. *SIAM Journal on Numerical
   Analysis* 17(2) (1980) 238–246. doi:10.1137/0717021
5. T. A. Grandine, F. W. Klein. A new approach to the surface intersection problem. *Computer Aided
   Geometric Design* 14(2) (1997) 111–134. doi:10.1016/S0167-8396(96)00024-6
6. C. M. Hoffmann. A dimensionality paradigm for surface interrogations. *Computer Aided Geometric
   Design* 7(6) (1990) 517–532. doi:10.1016/0167-8396(90)90013-H
7. G. A. Kriezis, N. M. Patrikalakis, F.-E. Wolter. Topological and differential-equation methods
   for surface intersections. *Computer-Aided Design* 24(1) (1992) 41–55.
   doi:10.1016/0010-4485(92)90090-W
8. J. Levin. A parametric algorithm for drawing pictures of solid objects composed of quadric
   surfaces. *Communications of the ACM* 19(10) (1976) 555–563. doi:10.1145/360349.360355
9. J. R. Miller, R. N. Goldman. Geometric algorithms for detecting and calculating all conic sections
   in the intersection of any two natural quadric surfaces. *Graphical Models and Image Processing*
   57(1) (1995) 55–66. doi:10.1006/gmip.1995.1006
10. R. E. Moore. A test for existence of solutions to nonlinear systems. *SIAM Journal on Numerical
    Analysis* 14(4) (1977) 611–615. doi:10.1137/0714040
11. N. M. Patrikalakis, T. Maekawa. *Shape Interrogation for Computer Aided Design and
    Manufacturing*. Springer (2002). doi:10.1007/978-3-642-04074-0
12. L. Piegl, W. Tiller. *The NURBS Book*, 2nd ed. Springer (1997). doi:10.1007/978-3-642-59223-2
13. T. W. Sederberg, R. J. Meyers. Loop detection in surface patch intersections. *Computer Aided
    Geometric Design* 5(2) (1988) 161–171. doi:10.1016/0167-8396(88)90029-5
14. T. W. Sederberg, T. Nishita. Curve intersection using Bézier clipping. *Computer-Aided Design*
    22(9) (1990) 538–549. doi:10.1016/0010-4485(90)90039-F
15. P. H. Sterbenz. *Floating-Point Computation*. Prentice-Hall (1974); reviewed in *SIAM Review*
    18(1) (1976), doi:10.1137/1018026.
16. J. Yang, X. Jia, D.-M. Yan. Topology guaranteed B-spline surface/surface intersection. *ACM
    Transactions on Graphics* 42(6), 211 (2023). doi:10.1145/3618349 (cited by #17)
