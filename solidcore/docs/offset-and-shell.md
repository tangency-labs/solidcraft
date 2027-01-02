<!-- SPDX-License-Identifier: Apache-2.0 -->

# Offset and shell

This page describes how solidcore offsets a face, a sheet or a solid, and how it shells and
thickens: the theory the code rests on, what each surface kind's offset is, when an offset
folds and what is refused, the stages of the construction and which of them exist, and the
local operations (moving faces, drafts). It is written for a reader who knows offset surfaces
and is new to this code, and for anyone stuck on an offset that fails or builds a bad body.
Numbers in brackets are references (end of page). Every statement about the code names the
file it was checked in; a path without a crate is relative to `crates/solidcore/src`.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [Scope](#2-scope)
3. [The offset of each kind](#3-the-offset-of-each-kind)
4. [Folds, collapses and the largest wall](#4-folds-collapses-and-the-largest-wall)
5. [The construction](#5-the-construction)
6. [Local operations: moved faces and drafts](#6-local-operations-moved-faces-and-drafts)
7. [Shell and thicken](#7-shell-and-thicken)
8. [Invariants](#8-invariants)
9. [Status](#9-status)
10. [If you're stuck](#10-if-youre-stuck)
11. [References](#11-references)

---

## 1. Purpose and the one rule

**The offset of a face is the offset of its definition S, never of its net B.** For a face on
S(u, v) with unit normal n, the offset by d is O = S + d n [2, 3, 12]. Where S is an analytic surface
or a stored definition, O is built from S: a plane moves, a cylinder's radius changes, a round's
ball grows. Where S is a B-spline, S and B are the same surface and O is the offset of that
surface, approximated by a net certified against O at every parameter. The contract is
[definitions-and-certificates.md](definitions-and-certificates.md): a result is exact, certified
within a stored ε, or a typed refusal that names the size that builds.

The other rules follow from that one:
- an offset that would fold or collapse is refused before anything is built, naming the radius
  that bounds the wall; it is never built folded and repaired afterwards (§4);
- the neighbours' offsets meet on surfaces extended by a reach derived from the geometry, never by
  a fixed multiple of the distance (§5.2);
- shell and thicken are an offset followed by a boolean or a stitch, carried at the input body's
  tolerance (§7).

§3 and §9 say where the code meets the rule today and where it does not: a round whose offset is
taken from its net, and a revolved B-spline generator offset by a fit.

## 2. Scope

**In.** The offset of each surface kind (`Surface::create_offset_surface` and the kinds'
overrides; `surface/procedural_blend/offset.rs` for blends); the construction's first stage
(`offset/construction/`); the executive (`offset/offset_executive/`,
`offset/offset_geometry_creation.rs`); the room test (`offset/wall_room.rs`); moving faces, drafts
and the local operation (`offset/offset_faces.rs`, `offset/draft.rs`,
`topology/brep/local_operation.rs`); the refusals (`error/offset.rs`); and the workflows of
`crates/solidcore-ops/src/offset.rs` (shell, offset faces, thicken, offset sheet, draft).

**Out**, each with its own page:
- What a definition is, how a net is certified, the exact extension and its reach in full:
  [definitions-and-certificates.md](definitions-and-certificates.md) §6.
- Rounds and their overflow, whose spine is an offset/offset intersection:
  [generic-blend.md](generic-blend.md).
- The intersections the mitres and the boolean run on: [ssi.md](ssi.md).
- Which layer owns the recipes: [layers.md](layers.md) (the offset and shell recipes are ops',
  the geometry is the kernel's).

## 3. The offset of each kind

`Surface::create_offset_surface` (`surface/surface/p1.rs`) dispatches on the definition first,
then on the kind. A signed distance is along the surface normal; a face use opposite its surface
negates it (`OffsetGeometryCreation::faceuse_offset_with_backend`, `offset/offset_geometry_creation.rs`).

| kind | what the code builds | class | file |
|---|---|---|---|
| plane | the plane moved by d along its normal | exact | `surface/plane/p2.rs` |
| cylinder, cone | radii changed by d cos(semi-angle), origin moved by −d sin(semi-angle) along the axis, each net row moved by its generator's offset; a cone whose one radius passes zero is cut at its new apex, over its own sweep (a face that is part of a turn takes its own cone moved along the axis instead, which holds the edge past the apex, where its neighbours' offsets cut it at every arc, and is refused where an arc past the apex borders a face that does not: `part_cone_past_its_apex`, `offset/offset_executive/p2.rs`; between two plane faces it is tangent to, where its new apex does not reach the floor's offset, it ends there and the two planes meet in a straight mitre below: `cone_mitre`, `offset/offset_executive/step_gaps.rs`); both radii below the tolerance: no surface | exact | `surface/cone/p2.rs` |
| sphere | radius r ± d, the net scaled about the centre; below the tolerance: no surface | exact | `surface/sphere.rs` |
| torus | minor radius ± d, the net scaled and moved back to keep the major radius; below the tolerance: no surface | exact | `surface/torus.rs` |
| ball patch | the net scaled about the sphere's centre | exact | `surface/ball_patch.rs` |
| surface of revolution | the generator offset in its plane and swept again: a line or circle stays a line or circle; a B-spline or conic generator is offset by `create_simple_offset` within the approximation tolerance | exact for lines and arcs; **fitted, not certified**, otherwise | `surface/surf_of_revolution/p2.rs` |
| extrusion, B-spline, curve-bounded, STEP | an `OffsetSurface`: S + d n of a copy of the surface, evaluated on demand (`base_create_offset_surface`); the extrusion's own override is not ported (commented out upstream) | exact as a definition; its net is §3.2's | `surface/surface/p1.rs`, `surface/offset_surface.rs` |
| offset sheet: a net that keeps its definition S + d₁ n (a shell's wall, a face moved before) | the offset of S by d₁ + d, on the net's parameters: S turned by the definition's map, d₁ changing sign with each reversal and swap; S itself where the distances cancel. S is the surface the face was offset from, not cut to what the net covers, so a move that makes the face grow follows S as far as S runs: two walls tangent along an edge, each cut at its own height, stay tangent where they grow. An offset surface remembers its B-spline base from before its first cut (that base as the face had it, and as much of its extension as the face covers), the definition is put on it, its knots lined up with the cut's, and the net's bound is proved again there; where that proof fails the definition stays on the cut base. A mirror image keeps its definition: the image of S by −d₁, a reflection turning the normal over. Never an offset of the net, whose patches meet at small angles that an offset opens | as the offset of S | `surface/offset_definition.rs`, `OffsetDefinition::offset_by`, `sheet_on_whole_base`, `mirrored`; `surface/offset_surface.rs`, `OffsetSurface::whole_base` |
| round of the ball's circle, one radius | the round of radius r + τd on the supports offset by σᵢd, the same spine, leader and seeds; its net built on the stations and certified; r + τd ≤ 0: collapsed | certified | `surface/procedural_blend/offset.rs` |
| round of an exact class whose kind offsets as itself (line, circle, point: a cylinder, torus or sphere) | its kind's exact offset (a cylinder of r to a cylinder of r ± d) carrying the definition of the new radius, re-certified by identity | exact | same |
| round of a rational exact class (a conic, a conic pair or a nodal quartic spine) | the canal surface of radius r + τd about the same centre line [15]: each point of the net moved along its radius, `c + ((r + τd) / r)(S − c)`, a rational net over the round's own spans (its degree along the spine raised by the spine's), carrying the definition of the new radius on the offset supports, re-certified by identity; r + τd ≤ 0: collapsed. A net not paired with its centre line span by span (no centre line kept, or a net cut across the line's joints), and an offset at which one of the round's supports collapses (no supports to define the new round on), keep the kind's offset, the offset surface of the net (S + d n, the net being S), with no definition; its net is §3.2's | exact | `surface/procedural_blend/offset.rs`; `surface/implicit.rs`, `canal_of_radius` |
| chamfer between planes | the plane offset as a plane; no definition kept | exact | `surface/surface/p1.rs` |
| Gⁿ round (order ≥ 2), radius law, round on a B-spline support | the offset surface of the face, as an extrusion's | see §3.2 | `surface/procedural_blend/offset.rs` |
| corner face, drafted face | the offset of the face's own surface kind; a drafted face's surface is its plane or cone, so the offset is exact; a corner keeps no definition | as its kind | `surface/surface/p1.rs` |

τ is +1 where the round's normal points away from the ball's centre and −1 where it points at
it; it is read off the round's principal curvature −τ/r across its section (`ball_side`). For a
cylinder, sphere or torus the offset in the code is the parallel surface of the closed form; the
classical result that the offsets of natural quadrics and tori are again of their kind is what
makes this class exact [2, 3].

### 3.1 The certified offset of a B-spline

S1 of the construction (`offset/construction/sheets.rs`, `certified_offset`) approximates
O = S + d n of a rational B-spline S by a bicubic B-spline G. G interpolates exact points of O at
the Greville abscissae of its knots [11]: S's breakpoints, each interior one taken as many times
as keeps G as smooth as n (a joint at multiplicity p is a crease unless `joint_meets` proves it
tangent continuous), plus knots inserted where the bound is too large. A seam is a joint too:
where S closes on itself (its last row of control points is its first, as a closed outline's
sweep is) and `seam_meets` proves the joint between its last patches and its first tangent
continuous, O is closed and tangent continuous across it, and G is made so (`close_seam`: its
two ends take their mean point and their mean end derivative). Fitted independently, the two
ends of G part by their interpolation errors; on a drafted closed outline (a seam kink of
6.5e-7 rad) a shell's offset then left its seam open by about a micrometre, an open surface
whose boundaries coincide, which a valid body may not hold. With S = P / w and the
homogeneous tangents A_u = P_u w − P w_u, A_v, and D′ = G w − P, all exact Bernstein polynomials
(`bernstein.rs`), the module bounds on every Bézier patch of the common refinement:
- e = |G − S|² − d², from the coefficients of D′·D′ − d²w² over w²;
- the tangential part τ of G − S, |τ|² = T / (|A_u × A_v|² w²);
- that G − S lies on the side d names, sign(d) D′·(A_u × A_v) > 0.

Then |G − O| ≤ |τ| + (|e| + |τ|²) / |d| at every parameter, Elber and Cohen's bound [4]. A patch
over the tolerance is halved where that helps most and G is interpolated again: at most
`MAX_ROUNDS` (14) rounds and `MAX_SPANS` (2048) spans a direction, the cancel token polled each
round. A bound not reached is `SolidError::NotConverged`.

### 3.2 Where the implicit offset becomes a net

An `OffsetSurface` face stays implicit through the plain offset (`offset_brep`,
`offset_executive/p2.rs`). The shell replaces it with a net before its boolean
(`OffsetExecutive::replace_implicit_offsets`, `offset_executive/p1.rs`): `certified_offset`
within the shell's tolerance, in the base's parametrisation. The local operation does the same,
only where the body it built has such a face (the replacement shrinks every surface to what its
face uses, which a body without one does not need),
to a face it was given an implicit offset for (a B-spline or extruded face moved along its
normal, §6), within the input's tolerance, once the faces around it are mitred on the implicit
offset and before its final gate (`local_operation_on`, `topology/brep/local_operation.rs`):
the gate proves the sign of the body's volume on the faces' NURBS forms, and an implicit
offset has none. The replacement takes the base through
`with_nurb(..).gw_nurb()`, the base's net. For a B-spline face that is
S. For a Gⁿ round, a radius law or a round on a B-spline support, it is B, so the shell's offset of
such a round is the offset of its net. That breaks the one rule, and the ledger
`crates/solidcore/tests/data/blend_definition_ledger/offset.md` lists it, and it is open (§9).
The face keeps what was proved: its surface is the net with the definition "the base's net
offset by the distance" and the bound proved against it (`certified_offset_surface`, `p1.rs`;
`surface/offset_definition.rs`). For such a round that bound is against the offset of B, not of
S.

The face's edges were built on the implicit offset and stay within their tolerances of the net,
but a seam edge must lie on the net's own seam line: the check's seam test flags a vertex more
than 1e-9 beside it, and a later cut across the seam puts its vertex on the edge. So each seam
edge of a face given its net (its UV trim curve an iso line) gets the net's iso curve along the
seam, exactly, where that curve runs between the edge's own vertices within its tolerance
(`seams_onto_iso_curves`, `p1.rs`). The seam lifted from the implicit offset lay up to 8.5e-7 off
the net's seam line on a thickened closed loft. Where such a seam ends at a closed planar rim
(the shelled box with a lofted tunnel), the rim's vertex lies that far beside the net's seam too,
so it moves onto the seam first, when certified bounds keep it within τ_v / 2 of its old point,
of the rim curve's ends and of the cap plane, and the new seam within the edge's tolerance of the
old one (`closed_rims_on_seam`, #17608).

The face's UV trims are kept across the swap where they are trims on the net too
(`net_onto_face`, `p1.rs`). A pair of edge uses holds its one trim at the use that runs with the
edge, so a use of the face that runs against its edge has its trim in its mate's slot, and the
swap empties that slot as well. For a grown solid's faces below, each trim is read as its use
reads it and put back into the slot it lay in (`held_uv_trims`): read from the face's own slots
alone, the trims of the uses running against their edges were dropped onto the net again (on a
grown spheroid's seam a fit of 301 points where an exact iso line of two points stood). A shell's,
a thicken's and a moved face's swap keeps the own slots' trims alone: it raises a kept trim's edge
by the net's bound, and saved designs keep their numbers.

A solid grown or shrunk as a whole (`offset_solid`, `solidcore-ops/src/offset.rs`) keeps its
implicit offsets. A body has two writers. SolidCraft's writer of its flat arrays
(`flat_from_brep`, `crates/smlib/src/core/convert.rs`, the way a body leaves every operation
there) writes each implicit offset as a net, the certified one within half the tolerance stated
for the face, or a fit where that net has a joint not proved smooth (`written_face_surface`,
`solidcore-offset/src/offset/offset_executive/written_net.rs`), and the body read back holds that
net. A seam edge of such a face lay on the implicit offset's seam, beside the written net's
(2.4e-7 on a loft through three ellipses grown by 3), and the body read back was refused by the
seam test. So where a face that stayed implicit has a seam edge, `offset_solid` puts that same net
in the body, plain, without the offset as its definition, and the seam edge on the net's seam as
above (`seamed_faces_onto_nets`, `p1.rs`). The definition is dropped because the flat arrays carry
none: the body read back holds the plain net, and a face that `Body::to_record` writes with a
definition is refused by Edit Face, which takes plain nets only. The net is the one that writer would have written, made
by the same function at the same tolerances, so the flat arrays hold the same surface as before;
`Body::to_record`, the kernel's own writer, which wrote such a face as a net with the offset as
its definition, now writes it as the plain net the body holds. What changes on such a face is what
the swap and the seam bring: the seam edge's curve, a rim vertex moved onto the seam, the face's
domain (the net's own), the UV trims made again on the net, and the tolerance of an edge whose new
trim or curve needs it, raised to the gap measured there. A trim kept across the swap raises no
edge: the net was written with that trim under the same tolerance before. A vertex of the face is
raised where it states less than twice the gap measured between it and the start of a use there,
kept or new (`CreateUVTrimCurves`, `face/p3.rs`). The face's and the body's tolerances stay, and
nothing is shrunk. A net that cannot be made within the face's tolerance fails the offset, where
it failed the writing of the flat arrays before. A face with no seam edge stays implicit and is
written as before.

A face stays implicit too, with the seam edge it has, where the body's check would refuse the
curve its seam edge would be given on the net (`seam_passes_on_net`, `p1.rs`). A net is only `C0`
in its parameter across a joint of full multiplicity of its base, and its two sides are fitted
apart, so its iso curves turn there by the difference of the two fits, where the exact offset's
do not turn. A loft's wall has such a joint at each end section, where the wall is carried on
past it, and the seam edge of the grown loft crosses both: on a loft through four circles grown
by 0.6 the net's seam turns by 0.45° at the first section and 1.17° at the last, and the check
refuses a curve that turns by more than 1° at a knot of full multiplicity ("Kink at interior
knot"). So before a face is given its net, each of its seam edges is asked for the curve it
would get: the net's iso curve along the trim the edge's curve is read from after the swap too
(`seam_trim`), or, where that trim lies on a seam of the net, along the seam's own line as the
rims' move draws it (`seam_line`, `iso_along`). That curve is put to the check of an edge's
curve itself, with the edge's ends (`edge_curve_assert_valid`,
`solidcore-kernel/src/topology/brep/validation/assert_valid.rs`): its whole verdict, not the
kink alone. The curve is known before the swap only where the seam's trim is kept across it
(`keeps_trim_on_net`); a face with a seam edge whose trim is missing or is no iso line is left
as it is as well. A trim that would be made again is put to the same check as it is held, on
the surface the face has: where it passes, the body is good as it is and the face is left;
where it is refused, leaving the face would keep the refused trim, so the face goes on its net
(a loft through four circles grown by 22, whose seam's trim kinks). Each face is judged alone,
before the body is changed, and nothing is tried and taken back. A face left so is written as
before this construction, its seam edge smooth and beside the written net's seam.

## 4. Folds, collapses and the largest wall

![Left: a parabolic face whose least radius of curvature is 10 at its apex, its offset by 10 towards the centre of curvature with a cusp on the focal curve, and the wall between them. Right: the same face offset by 14, a curve that crosses itself between two cusps.](offset-and-shell/fold.svg)

*Figure 1. Look at the cusp: at d = 10 the offset touches the focal curve at the apex's centre of
curvature, and every larger distance crosses it and folds. The case is the test
`parabola_fold_is_refused_naming_its_apex_radius`.*

### 4.1 The theory

The offset is a regular surface where det(I − d W) ≠ 0, W the shape operator of S: with principal
curvatures k₁, k₂ along n, where (1 − k₁d)(1 − k₂d) ≠ 0 [1, 3, 13]. Where it is positive the offset
keeps S's orientation; where it is negative the offset is regular but turned inside out, its normal
reversed. The certificate checks positivity, the condition for a wall that keeps its side. Where it vanishes, d is a
principal radius of curvature and the offset point is on the focal surface (the evolute of a curve
in the plane) [8, 9]. Past it the offset runs back over itself: the parallel of a curve develops
cusps and a swallowtail where it crosses the evolute, and the surface's offset folds the same way
[8, 10]. Two cases are told apart:
- **collapse**: |d| equals a radius of curvature the face attains over a region, as a round inset
  by its radius, whose offset is its spine (a line or a point);
- **fold**: |d| passes the least radius of curvature on the displaced side. Where the curvature
  varies across the face, the offset meets the focal surface inside the face and crosses itself
  (Figure 1). Where it is constant (a cylinder inset past its radius), the offset is a regular
  cylinder turned inside out, which bounds no wall on the side it should.

Either way the largest wall that builds is bounded by the least radius of curvature on the side
the offset moves to. A wall on the other side (away from the centre of curvature) never folds
from curvature alone; its offsets can still meet each other globally, which is the arrangement's
job (§5.1).

### 4.2 What the code refuses

| refusal | when | what it names | checked | file |
|---|---|---|---|---|
| `OffsetFailure::Collapses` | a NURB-based face's least radius on the displaced side is within the input's tolerance of \|d\| | the face, the distance and the radius | always, before the face's offset is built | `offset_executive/p2.rs`, `refuse_singular_or_folding_offset`; `sheets.rs`, `proved_singular` (`least_wall`) |
| `OffsetFailure::Collapses` | a face of a thickened sheet whose offset is no surface (an analytic face or a round moved to its spine or past it, `Surface::offset_collapses`: a bend thickened to its axis, a half sphere to its centre) and that has an open edge: that edge has no offset to rule its side wall to, and the sheet would be left open along it (solidcraft#13704). Such a face without an open edge is taken out and its neighbours mated across it (§5.1) | the face, the distance and the radius (a sphere's from its definition, else sampled) | in the extended inset that makes the offset solid, as the face's offset is asked for | `offset_executive/p2.rs`, `offset_face_prefix` |
| `OffsetFailure::Folds`, `NotCertified` | the offset of a NURB-based face is not certified regular over its parameter box; `NotCertified` when neither regularity nor a fold is proved within the patch budget (a fold counts only once proved on the face's own partials, in interval arithmetic), or no radius on the displaced side bounds the wall | the face, the distance and, for `Folds`, `largest`, the least radius on the displaced side | always but in the local operation, after the collapse test, naming the radius the collapse test found | `p2.rs`, `refuse_singular_or_folding_offset`; `sheets.rs`, `certify_regular_knowing` |
| `OffsetFailure::TubeFolds`, `TubeNotCertified` | a rounded offset's cap is the tube of radius \|d\| about a convex edge, `c + d u` with `u` on the arc between the faces' normals turned to the offset's side; it folds where `d (u · k) ≥ 1` (`k` the edge's curvature vector); `TubeNotCertified` when that is neither proved nor ruled out (#13685) | the edge, the distance and, for `TubeFolds`, `largest`, the largest distance at which the edge's tube is proved not to fold (none if none is; only the tube is proved there, so other defects can still appear at or near it) | on the first cap built for each edge, in every offset but the local operation (not a closing wall) | `offset_executive/p1.rs`, `refuse_folding_tube`; `query/tangent_edge.rs`, `tube_regularity` |
| `DistanceUnresolved`, `ToleranceUnresolved` | \|d\| below the input's tolerance; an approximation tolerance in (0, 1e-12] | the distance and the tolerance | always | `p2.rs`, `check_resolvable` |
| `OffsetFailure::WallsMeetAcross` | an inset's two opposite planar walls meet: their faces are exactly twice the distance apart across material, capped by a protrusion (a square boss inset by half its width), while the body keeps a cavity; or, in an unmerged inset (the merge alone changes topology, keeping the cavity's regions), a point of an offset face is closer than the distance to an opposite planar face, so the two insets crossed (a floor under a blind hole thinner than two walls); the points tested, both ways round, are each face's interior point, its vertices and the middles of its edges cut where, seen along the normal, they meet the other face's boundary, classified on the exact trims, within a budget past which nothing is refused | the face, the distance and `largest`, half the narrowest such gap | in the extended inset but the local operation: the meeting before the faces are offset, the crossing on the built faces before the stitch | `offset_executive/p2.rs`, `refuse_meeting_planar_insets`, `refuse_crossing_planar_insets` |
| `OffsetFailure::WallsTouch`, `LoopsCross` | an offset face's loops touch or cross | the face | per their flags | `error/offset.rs` |
| `OffsetFailure::EdgeVanishes` | a vertex moves to or past its edge's end and the edge cannot be squeezed out | the original edge, or the face when available | during loop-gap closure | `offset_executive/step_gaps.rs` |
| `OffsetFailure::FacesApart` | a sharp outward offset loses its closed boundary, and a plane and shrinking cylinder beside an unmated edge are proved disjoint around the whole edge, including the offset distance and extension margin; or, in a local operation, the new surfaces of an edge's faces meet only along curves they cross the other way in than the faces did, or such a curve lies between the old edge and the curve left to choose (nearer the old edge than the curve left to choose is, and nearer that curve than the old edge is) while the intersection gave a piece without length nearer the old edge than the curve left to choose (the wall of a turned part moved out by less than the groove beside its flat end is deep: the next meeting lies past the crest, which would be cut away); the curves are measured by one rule, from the middle of the old edge to the middle of the curve's trimmed interval, or, for a closed edge that shares its vertex with no other edge and a closed trim, to the trimmed curve's nearest point, and the piece without length by its point's distance from the nearest point of the old edge | the original planar face, or the edge's face | the disjoint plane and cylinder: after the manifold check refuses the result; the local-operation cases: while the edges are mated or trimmed, before the merge and the manifold check | `offset_executive/p2.rs`, `separated_mitre_face`; `offset_geometry_creation.rs`, `mate_edges`, `meets_elsewhere` |
| `OffsetFailure::FaceCloses` | in a local operation, a band bounded by two faces (a ring, or a cone between a ring and a hole) whose surface and its two neighbours' are planes, cylinders and cones about one axis would close: its two sides, where the meridians of the new surfaces cross, pass over each other; a band that does not move is left out instead (§5.1), so this is a moved face that closes itself, a band whose sides do not split into matching arcs, or a second event once a band is gone | the face, its two neighbours and the largest move, the fraction of the move at which the edges meet times the move | before the executive, decided in closed form | `topology/brep/local_operation.rs`, `closing_band` |
| `OffsetFailure::LoopGapUncertified` | the loop-gap solve could not establish a boundary within tolerance: neither the straight segment across the gap nor the face's section by a plane offset face (or a planar cap of an edge at the vertex) holding both ends was proved to lie on the face (the section is not sought where the gap's input vertex is not known; a failed intersection is kept as the cause) | the original input face, when available | always | `offset_executive/step_gaps.rs` |
| `OffsetFailure::Unsound` (`FaceWithoutArea`, `EdgeWithoutInterval`) | a shell's result, after its difference and the edge clean-up, has a face whose parameter domain has no area (a point, or no width in u or v) or an edge whose parameter interval is empty: closed and manifold, yet no record of it validates (solidcraft#35746: a quarter ring rounded r 3 on its open end, wall 0.5, whose difference left the outer round a domain of a point until the cavity's merge splits were joined away, #35926) | the face's surface kind; nothing for an edge | at the shell's final gate, one pass over the faces' domains and the edges' intervals, no geometry evaluated | `offset_executive/p2.rs`; `topology/brep/validation/soundness.rs`, `empty_parameters` |

The loop-gap search's own failures are defects, not refusals (class `stage_failed`, status `SM_ERR`): the gaps are in the offset loops the kernel built, so the input is not what fails (#21059).

| defect | when | what it names | checked | file |
|---|---|---|---|---|
| `OffsetFailure::LoopGapPassLimit` | the gap search, one gap closed per pass, reaches its 64 passes on a face | the original input face, when available, and the limit | during loop-gap closure | `offset_executive/step_gaps.rs` |
| `OffsetFailure::LoopGapEndsAmbiguous` | both ends of a gap longer than its tolerance are at the shared vertex, or neither is | the face, both ends' distances and the tolerance | during loop-gap closure | `offset_executive/step_gaps.rs` |
| `OffsetFailure::SplitAtEdgeEnd` | the edge a gap's bridge or a step corner splits takes the point for one of its ends | the face, when available, and the end vertices' larger tolerance | during loop-gap closure and step corners | `offset_executive/step_gaps.rs` |

The static `offset_brep` entry point reports an ordinary failure of `do_solid_offset` with
status `SM_ERR` and retains the stage's original error as its cause
(`collapse_offset_status`, `offset_executive/p2.rs`). Callers can inspect
`SolidError::cause` or `root_cause` for a typed reason when the stage supplies one; not every
earlier failure has an `OffsetFailure`. The post-construction manifold gate instead reports
`OffsetFailure::Unsound` directly. A refusal before that gate does not assert that the
unbuilt result was non-manifold.

**The regularity test** (`certify_regular`) multiplies det(I − d W) out in homogeneous forms:
Q = X⁴ − d w² X H + d² w⁴ K, with X² = |A_u × A_v|² and H, K built from the first and second
fundamental forms' homogeneous coefficients. Since A_u × A_v carries a factor w, the bracket
X′⁴ − d X′ H′ + d² w² K′ of the same sign is what is bounded, four times deg w lower in each
parameter: q0 − X′ q1 with q0 = X′⁴ + d² w² K′, q1 = d H′ and x2 = X′² (the code and Figure 2
write X′ as X). The forms are built with the patch moved to its own frame, which leaves them
unchanged, and carry a running error bound through their construction and every quartering
(`bernstein::Bounded`), so their rounding follows the patch's size, not its distance from the
origin. The bound starts from each patch's net as the Bezier decomposition computed it; the
decomposition's own rounding is not counted. A patch is certified when the coefficients' ranges,
widened by that bound, keep it above 0, or, where q1 ≥ 0, when its lower bound with X′ under its
tangent, X′ ≤ (x2 + c²) / (2c) for any c > 0, has its Bernstein coefficients above their rounding
(Figure 2); a form that is not finite certifies nothing. The ranges bound the two terms apart and
close linearly as a patch shrinks; the tangent bound is one polynomial and closes quadratically,
so a wall close to a round's radius is certified without subdividing. Where q1 changes sign or is
negative, only the ranges apply. Each patch's bound is subdivided into quarters on an explicit
stack, at most `MAX_REGULARITY_PATCHES` (20,000); a patch whose middle value is negative is a
fold once the face's own partials prove it in interval arithmetic (otherwise it is subdivided),
and a
budget run out is refused too, since a face not proved regular is not built. A pole (a normal that
vanishes) never certifies, so it is refused the same way.

![Left: across one patch, q0 rises from 1 to 1.3 and X q1 from 0.86 to 1.12, always below q0; the least value of q0 lies below the largest of X q1, a shaded overlap. Right: the curve X = √x2 and its tangent line at c², which lies above the curve and touches it at c.](offset-and-shell/regularity-bound.svg)

*Figure 2. Look at the shaded overlap: Q is positive at every point of the patch, yet the two
ranges overlap, so the ranges certify nothing; under the tangent Q is bounded by one polynomial.*

**The size named.** `largest` (`largest_wall`) and the collapse radius (`least_radius`) are the
least radius of curvature on the displaced side, found on a 9 × 9 grid of each patch and refined by
a pattern search. The radius is one the surface attains, so it is at least the true least radius;
it is not an enclosure, and a wall at exactly `largest` is not proved to build. That makes the
named size an estimate in the sense of definitions-and-certificates.md §7, invariant 3, and
certifying it is open.

**The analytic kinds** never reach these tests: a closed-form radius moved to zero or past it gives
no surface (§3; `Surface::offset_collapses`), an `SM_ERR`, not
a refusal by name. `SheetClass` (`Regular`, `Inverted`, `Spine`, `sheets.rs`) names the three cases
but nothing outside its tests calls it yet.

**A fold that is not refused.** The local operation runs neither test: a folding B-spline face is
built there, its offset face comes out inside out and the executive's lamina-edge test takes it
away, as upstream does (`offset_face_prefix`, `p2.rs`).

**In ops**, `Folds` becomes `Error::WallFolds { largest }` (`solidcore-ops/src/offset.rs`,
`offset_refused`), the touching walls and the vanishing edge their own errors, and every other
named reason a named `OffsetRefusal` with the face it names: `Collapses` passes on the distance
and the radius, and `Unsound` becomes ops' own `Unsoundness`, the input's entity its check
names given by its index in the call's record `Order` (`RecordEntity`; a call without an order
names a face by its place among the body's faces, and no edge or vertex). `OffsetFailure` is
`#[non_exhaustive]`, so ops matches it with a wildcard: a reason ops does not name yet takes the
error of its class where that has one (walls that touch, a fold, a vanishing edge); it and the routines' phrase causes (`OffsetFailure::is_phrase`)
otherwise arrive as the transitional `OffsetRefusal::Phrase`, with the kernel's class, whether it
is a defect (`OffsetFailure::is_defect`) and the kernel's words. A face's surface the kernel
refuses to extend as far as the faces beside it need (`SolidError::ExtendRefused`, no
`OffsetFailure`) becomes `OffsetRefusal::NotExtended`, with the extension's refusal and the
extension the kernel names as working, where it reaches the operation unwrapped (`status`). In the sheet offset and the
symmetric thicken, a refusal `offset_brep` returns before its executive runs (such as
`DistanceUnresolved`) and the
merge check's `Unsound` reach ops with their reasons; what the executive itself fails with is
wrapped in a failure of its own (`collapse_offset_status`); ops types it by the first offset
reason in that failure's chain of causes (`typed`), so a whole-body offset that moves a vertex past
an edge's end is refused as `EdgeVanishes`, not as a bare `SM_ERR` (solidcraft#27107). A wrapped
failure with no offset reason in its causes still passes the kernel's status.

### 4.3 Room for an inward wall

Before an inward shell or faces moved inward, ops asks `offset/wall_room.rs` for a witness:
a point inside the solid certified farther from every offset face than the wall plus half the
required cavity width. For a sealed shell the width is the body's zone tolerance, the separation
used for distinct vertices. The meeting-wall check uses the same width for a closed shell.
The constructed cavity is still checked by the shell operation.
A cavity two zone tolerances thick has side faces that thin. When the implicit offsets are
replaced, `shrink_geometry` (`topology/brep/p4.rs`) tries to trim each surface to its face.
A plane trimmed that thin would have its two opposite boundary lines within their intersection
tolerance, which `SmSurface` test #6 refuses as a closure without a seam. Where the untrimmed
plane passes that test, it keeps its own bounds in the short direction and the cavity survives
even where the trimmed width rounds below the tolerance. A cylinder or cone can have the same
problem along its straight generator. Test #15 of `SmSurfOfRevolution` compares the generator's
length with the intersection tolerance. When trimming would make a valid generator degenerate
by that rule, `keep_shrink_bounds` keeps the original generator interval. The face's trims still
bound the cavity between its caps.
An open shell, face offset, or inward thickening of a closed sheet uses ten zone tolerances.
The search starts from 5 × 5 samples per face. It first steps inward by the wall plus the
required width. Then it climbs away from the nearest offset face, halving a step that fails to
gain depth, so it closes in on the middle of a slab or the centre of a ball. A witness is
certified by lower bounds on the face distances: the exact distance from the whole plane or
sphere for a face on one (`plane_distance_lower_bound`, `sphere_distance_lower_bound`), else
the NURBS patches' (`face_distance_lower_bound`), which closes in on a cylinder, cone or torus
only to about a thousandth of its size. No witness (`WallRoom::NotShown`, with the depth asked,
the deepest point the search reached and whether a point that deep went unproved) is
`Error::WallLeavesNoRoom` for a shell and the bare `Error::NoRoom` for faces moved in and a
closed sheet thickened inward; a body with room that no sample finds is refused. The search is
no proof that there is none. Whether a feature is one the wall fills (`thin_features`, taken off
before the shell) keeps the old margin, `feature_wall_room`.

For one planar face moved inward, if the climbs from the grid show no room, the kernel searches
again from the middles of the intervals in which isoparameter lines across the certified trim box
cross the face, classified on a copy. A split can leave a small cap on a plane with a much larger
UV domain, of which the grid finds no point, or one beside an edge from which no climb gets away.
Line intervals can also reach the narrow arms of a cap. The second search is skipped where no
sampled edge point lies deeper behind the plane than the move and its margin (`reaches_past`):
a body that ends before the move does has no room, and refusing it stays as fast.
The first ball of the climb can also be halved down to the room test's resolution. A plate
can be too thin for the usual ball across its thickness and still have room along its length.
In a curved wall, such as a cut across an annulus, the inward normal can lead out through
the bore. The climb uses the closest boundary point and direction away from it to estimate
where a straight move would meet the boundary. If the estimate falls short of the target,
the climb can follow the bisector of the inward normal and the direction away from that
point. In exact arithmetic, the bisector has a positive component along both directions
when their angle is below 180°. Rounding can erase the depth gain near 180°.
The search estimates clearance for its trial steps. Certification checks the segments
between ball centres and the requested inward depth at the last centre.

## 5. The construction

![Two rows of five boxes. Row 1, the one construction: S1 face offsets (built), then S2 mitres, then S3 arrangement, then S4 cavity rule by winding numbers, then S5 extraction, each open. Row 2, today's executive: face offsets, then mitres by extension and intersection, then the merge, then implicit offsets replaced, then the shell's boolean difference or the thicken's merge and stitch.](offset-and-shell/stages.svg)

*Figure 3. Read each row left to right: row 1 is the design in `offset/construction.rs`, of which
only S1 exists; row 2 is what runs, with S1 called from inside it.*

### 5.1 The five stages

`offset/construction.rs` states the construction that is to replace the executive for shell,
offset and thicken:

| stage | what it does | today |
|---|---|---|
| S1 | each face's offset sheet, exact (§3) or certified (§3.1), with its regularity proved (§4) | built: `construction/sheets.rs`; run inside the executive |
| S2 | mitres: each sheet extended by the reach and cut against its neighbours' | open as a stage; the executive's mitre (§5.2) does this job today |
| S3 | the arrangement of all the sheets: their intersections cut space into cells | open |
| S4 | the cavity rule: a cell is kept by its winding number with respect to the offset sheets | open |
| S5 | extraction: the kept cells' boundary as the result's faces | open |

S3 and S4 follow offsetting by winding numbers [7] and solid offsetting as a set operation [5, 6]:
the sheets cut space into cells, each cell has a winding number with respect to the oriented
sheets, and the result is the cells whose number passes the rule. Local folds and global
self-intersections [10] are then one case, with no loop test. The rule, its ties at coincident
sheets and its certificate are not designed in the code yet.

The executive implements one exact empty-cell event before mating its sheets
(`offset_executive/extinct_branches.rs`). A component attached through exactly one
inner loop of an exterior planar support qualifies when all its straight-edged planar faces,
together with the attachment polygon, bound a convex protrusion. Topology supplies incidence
only: homogeneous exact expansion arithmetic reconstructs the vertices from triples of
supporting planes. The first scope requires
simple vertices and strict convex facet cycles, distinct vertices and independent edge planes.
Every reconstructed vertex must lie on the support's outward side and in every exposed face's
material halfspace. Toleranced stored vertices and trims do not decide this certificate.
Two exposed planes whose normals are opposite within the angular tolerance pair; their actual offset
definitions (each sheet's stored origin and axes, its normal the exact cross product of the axes)
certify that their material halfspaces have no common interior point in the cell: the sum of the
two sheets' exact plane functions is non-negative at every reconstructed vertex (a Farkas
certificate with unit multipliers), hence on their convex hull. Where it is zero the two sheets
coincide (a branch inset by exactly half its width): their common part is a piece of one plane, of
zero volume, which the regularized offset does not keep, so the tie at coincident opposite sheets
is decided as no cavity, exactly as a crossing is. For exactly opposite normals that sum is the
constant crossing of the two planes; a branch turned by a rotation, whose normals are opposite only
up to rounding, is decided the same way (#22784). The branch contributes no cavity, so both its offset sheets and the support's
attachment loop are removed, and the walls meeting across it are not refused as meeting. The attachment is an artificial cut, not an exposed face: it
supplies no additional offset halfspace. Thus a short, wide boss can still contain cavity.

A branch that is not convex qualifies the same way when it is made of columns along one direction
n: every face of it, and the support, either faces along ±n or runs along n (its normal square to
n), within the angular tolerance, and it stands on the support's outward side (every vertex on or
above the support's plane), so it is a protrusion and not a recess, whose faces bound void. A
stepped pad (two pads side by side, one taller) is such a branch. The line along n through any of
its points leaves it through a face facing +n and one facing −n, each at the point's distance from
that face's plane, and the mitred inset lies inside the ball erosion, so a point of the inset lies
in both those faces' material halfspaces. Every pair of a face facing +n and one facing −n must pass
the same Farkas test, on the convex hull of the branch's stored vertices; only those pairs are
taken, since other opposite pairs (a step against a front face) do not bound every column.

This is an empty-cell certificate within the mitred construction, using exact expansion
inequalities on the cell's vertices, without a distance tolerance or an alternate
construction. The source body remains intact for the shell difference. Curved branches, nonconvex
branches that are not columns along one direction, multiple attachments, cavity-shell
branches, and infeasibility without an opposite plane pair still require the general arrangement and cavity rule. This event does not complete
S3–S5 or change the existing refusal for exactly meeting planes.

A protrusion whose foot is no inner loop, because it is level with a side of the body, is not such
a component: the body's bottom and the bottom of a tab level with it are one face, and the tab's
foot breaks the outer loop of the side it stands on. A shell takes it off the inset's source before
the offset is made (`offset_executive/consumed.rs`), as it does a rib that runs from side to side:
two opposing planar walls at most twice the wall apart, every face between them, and a cut at the
shoulder certified by control hulls (`offset_executive/clip.rs`). An end of the rib may be its own
face or one of the body's that is square to the walls and the shoulder and runs on past the root,
open or not (solidcraft#38443). A post with both ends its own is left to the certificate above.

A modelled thread that the wall uses up is another such event, taken before any face is offset
(`screw_reach/thread_core.rs`, #29672). As a rod is inset, a thread's two flanks move towards each
other through its ridge while the root and crest lands sink. The flanks' exact sections in the
meridian plane, enclosed in interval arithmetic over the whole move, order the ridge's gap by
radius, so once it is negative at the sunk root it is negative at every radius of the thread
(`section_order.rs`, `Band::closed_at_inner_land`). The mitred cavity is then the inset of the
rod's core, the cylinder of the root radius between the same caps, and the offset is made from that
core; the shell's outer operand keeps the thread. The scope is a rod of one single-start thread on
a coordinate direction that runs from one flat cap to the other.

A thread that stands on a flat face of a larger body, or whose free end has a chamfer, is taken off
the same way (`screw_reach/thread_off.rs`): the body is closed over its foot, the core is put there,
cut by the chamfer where that reaches into the root, and the offset is made from the result. That
nothing of the ridge is left is read off its width there. With `g` the width at the root's radius
and `m1`, `m2` the slopes at which its two flanks close in outwards, a wall `t` leaves nothing once
`g < t (sqrt(1 + m1^2) - m1 + sqrt(1 + m2^2) - m2)`, for an axis in any direction and for a wall
that nearly fills the root. A thread that ends in a shank or lines a hole, or a wall that leaves some
of the ridge, takes the ordinary offset.

A round pocket that breaks out through the rim of a curved face, such as a notch down the side of a
dome, can break through further on in the inset than on the body: the inset then has edges the body
has not. Where the offset is refused for that, the shell fills the pocket, hollows what is left, and
cuts the pocket, grown by the wall, out of that hollow (`broken_pocket.rs`). The filled body less
the pocket must have the body's volume again, and no wall of the result may be thinner than asked;
otherwise the refusal stands.

The rod may hold other faces, such as a socket, slots or a bore in an end. None of them may lie
beside a flank, and each must lie inside the root land's cylinder, which is proved on the face's
control hulls (`consumed.rs`, `within_cylinder`). The ridge then stands on the core's side only.
Its inset is empty whatever the core holds, since only its own flanks bound it. So the core is the
body cut by the root land's cylinder, which keeps those faces as they are (`thread_core.rs`,
`cut_core`; `a_threaded_rod_bored_in_its_end_gets_its_cores_cavity`,
`solidcore-ops/src/offset/tests.rs`). A face that reaches the root, or a cut that leaves no
manifold solid, leaves the body to the ordinary offset.

The executive also takes out a face whose offset is empty because its neighbours' offsets
overtake it (a face eliminated by the offset, one of the changes of topology a shell meets
[6]), for the shapes below.
The first (`offset_executive/empty_lens.rs`) is a face of one loop of two edges (a lens, such as a notch's
ceiling where it breaks out through a curved wall), each edge shared with one other face, its
two vertices of those three faces only. Its offset is bounded by the two curves its neighbours'
offsets cut on it, which meet at the offsets of its two vertices; where neither curve's trim
found a neighbour's offset at either end (both ends are drops of their vertices,
`TrimmedEdge::unreached`, `offset_geometry_creation.rs`), the two curves do not meet within the
faces' extensions and the region between them is empty. The lens's offset faces are deleted
and its two edges' offsets on the neighbours mated across it, as a collapsed round's are: the
neighbours' offsets meet directly where the lens was, the edges between them at its two
vertices running on into each other along one curve.

The second shape is a plane strip between two plane faces, a chamfer
(`offset_executive/eliminated_strip.rs`): a plane face of one loop with two edges (its rails)
convex and on two plane faces N1 and N2 that both move and are not
parallel, the three planes parallel to one direction. Its inset is the part of its plane between
the lines its neighbours' insets cut on it, which move towards each other at a constant rate:
the edge event of a straight skeleton's wavefront [14]. With unit outward normals
n = a n1 + b n2, a and b both positive (n between n1 and n2: the ridge of N1 and N2 is outside
the strip, as for a chamfer, not on the far side of the body, as for a base between two flanks
leaning together), the ridge N1' ∩ N2' stands
h(d) = a n1 · (o1 − o) + b n2 · (o2 − o) − d (a + b − 1) outside the strip's inset (o, o1, o2
points of the three planes), and the strip is eliminated where h(d) is at most the body's
tolerance, so that the cavity passes the strip's inset by no more than that: for a chamfer of c
between faces at a right angle, from d = c / (2 − √2). It runs in an inset that extends its
convex edges (a shell, an inward solid offset), not in a local operation or a rounded offset.
This is decided from the three planes before any face is offset. The strip
then joins the collapsed faces: it gets no offset face, its rails are mated across it as a
collapsed round's tangent edges are, and its end edges are squeezed out, so N1' and N2' meet in
the edge they would have had without the chamfer
(`a_shell_thicker_than_a_chamfer_drops_the_chamfer_from_its_cavity`,
`solidcore-ops/src/offset/tests.rs`). Between parallel faces (a rib's top) there is no such
edge, and that event is the walls meeting across the rib.

A four-edge strip has opposite rails. A strip with a clipped end can have more edges. For a merged
inset of a solid, a single pair of straight rail edges must enclose all its trimmed boundary
segments. An interval bound on the normal component along the ridge proves that the inset wedge
stays inside the strip's inset over the body's box. Where a surviving planar face ends against
one or more eliminated strips, its end run can still have length. Its endpoints must lie apart on
the inset of a common surviving rail face, with the provisional trims and intermediate vertices on
or outside that plane. The merge clips the run to the intersection line of the surviving faces,
leaving their new edge (`a_shell_drops_chamfer_strips_where_their_ends_meet_another_bevel`).

The third shape is a band a local operation closes, a face between two faces whose three
surfaces are planes, cylinders and cones about one axis (a ring between a countersink's cone and
the well below it): in the half-plane through the axis each is a line, a moved face's line moves
parallel to itself, and the band's length is linear in the move, so it closes at the fraction of
the move found in closed form before the executive runs (`closing_band`,
`topology/brep/local_operation.rs`, the same event as [14] in that section). A band that does
not move itself is handed to the executive (`set_eliminated_bands`). Its edges on each
neighbour are arcs of circles about the axis; each side is first split where the other has a
vertex (each neighbour's seam meets the band at its own angle), so the arcs come in opposite
pairs over the same angles (`band_pairs`). The band joins the collapsed faces with those arcs as
its rails (across a rail is the opposite rail's use on the same face use, `other_band_rail`),
none of its edges is kept, and a neighbour is extended as far as the other neighbour's new
surface meets it across the band (`local_extension_reach_across`, `reach.rs`). The neighbours
then meet directly, as if the band had never been there
(`a_ring_beside_a_countersinks_cone_that_the_move_closes_is_left_out`). A moved face that closes
itself, sides that do not come out in matching arcs, and a second event once a band is gone are
still refused as `FaceCloses`.

An inset closes the same band where all three faces move in by the wall (a cylinder's rim
chamfer: a cone between the top and the side; the side left between two rim chamfers; the flat
ring left between a tube's outer and inner chamfers). The three meridian lines are the section
of the second shape at every angle round the axis, each inset moving its line by d as long as
the line stays off the axis, so the event is decided as the strip's is, on those lines
(`eliminated_strip::band`): the band's two circles convex, n = a n1 + b n2 with a and b
positive, and the ridge circle N1' ∩ N2' at most the tolerance outside the band's inset, with
the band's circles and the ridge (before the inset and after it) more than the tolerance off the
axis. For a cone through (r, z) = (17, 30) and (20, 26) between the top z = 30 and the side
r = 20 that is from d = 6, where the circles at r = 17 − d / 2 and r = 20 − d are one. Such a
band is found before any face is offset (`eliminate_closed_bands`, `offset_executive/p2.rs`),
its sides are paired by `band_pairs` and it is handed to `set_eliminated_bands`, so the top's
and the side's insets meet in one circle and the cavity is the unchamfered body's
(`a_shell_thicker_than_a_rim_chamfer_drops_the_cone_from_its_cavity`). No neighbour needs a
longer reach for it: the ridge lies on each neighbour's own side of the circle its inset cut on
the band. A band whose sides do not come out in matching arcs, or beside another band that
closes at the same wall, is offset as any other face, and refused as before where its inset
turns inside out.

A band that runs on smoothly into a ball or a ring round (the straight side of a tank under a
dome or a rounded edge, solidcraft#43217) has no ridge there: the two faces have one normal n at
that rail q, so the band's inset always ends in q − d n. Its other rail, on the floor, moves along
the band, and the band is used up once it reaches that point. The floor's inset then cuts the
ball's, and the two are mated across the band in the same way (`smooth_section`,
`a_shell_past_the_straight_side_under_a_dome_or_a_round_keeps_its_hollow`). Where the floor's
inset passes the round's as well, nothing is decided here and the shell is refused.

The corner of a boss's foot round goes past its own axis in an inset thicker than the round of the
boss's upright edge (`offset_executive/foot_corner.rs`). The corner is a piece of the torus of
radii R = r + f and f about the upright's axis, r the upright's radius and f the foot's. Its inset
is the tube of radius T = f + d about the same arc, which reaches the axis at the depth
h = √(T² − R²) under the arc's plane once d is past r. Above that depth the insets of the two foot
cylinders beside it meet over the axis, in a mitre from the end of the sharp upright edge. Below it
the tube is still nearer than that mitre, and a mitre alone would leave the wall thinner than d. So
the corner is taken out for the inset, the two cylinders mated across it, and the piece of the tube
from its apex on the axis down to the floor's inset is put back into the result
(`tube_pinch/corners.rs`, as at a rounded outset's pinched rims). It is done only where no other
face's inset can reach that piece, and the result is kept only where no wall measured in it is
under d. With no face open the hollow is a cavity of its own: the pieces are put back into the
cavity's region (`topology/brep/p3.rs`, `opening_region`), and the mitres, nearer than d until they
are cut off at the apex, are not taken for excess faces (`a_boss_with_a_rounded_foot_shells_past_its_upright_rounds`,
`solidcore-ops/src/offset/tests.rs`).

A chamfer that runs round a rounded corner has a sector of such a band there: one loop of four
edges, two opposite arcs on the corner's cylinder and on the bottom, two ends on the strips
beside it. Its section is the band's, so it closes at the strips' distance; `rails` decides it on
the meridian lines (`closed_section`) and it is mated and its ends squeezed out as a strip's are
(`a_shell_thicker_than_a_chamfer_round_rounded_corners_drops_it_from_its_cavity`). From a wall of
the corner's radius on the cylinder has no inset either: the sector is left out with it, the two
sides meet in a sharp corner and the bottom's arc is squeezed into it.

A chamfer beside curved faces that are not turned about one axis (round a slanted corner, along a
curved top) closes by the same event, but not everywhere at one distance. It is decided along its
edge (`curved_strip::closes`): across the chamfer the depth below N1 grows from one rail to the
other and the depth below N2 falls, so at the inset P' the lesser of the two is greatest where
they are equal, and no point of P' is left there where that depth is d or less. Each station's
place of equal depth is found on the faces' own surfaces. Stations from end to end are asked, some
in every span of the rails and of the three faces, and from each one nearer to staying open than
the two beside it the widest place is searched for between them: a bulge in a wall leaves the
chamfer wider there (`a_chamfer_wider_at_a_bulge_stays_in_the_hollow_there`, the engine's tests).
That is a sampled check, not a certificate. All must have closed. Then the strip is
mated as above and the cavity is the unchamfered body's
(`a_wall_that_uses_up_a_chamfer_on_a_curved_rim_leaves_the_plain_hollow`, the engine's tests).
Of a chain of chamfers one can have closed and the next not yet. The two do not close up then, so a
strip is taken out only where all it runs on into have closed too (`closes_on_both_ways`). Only a
shell asks for this shape (`Kernel::curved_strips`): an inward solid offset leaves these strips in. A
shell refused with strips taken out, or that then fails the validity check or whose wall is thinner
than asked somewhere, is made again with them left in, as it was made before. The wall is measured
at places a sixteenth of it apart along the hollow's edges (`wall_kept_closely`). That matters where a
neighbour of the strip is the wall of a hole: it grows in the inset while every other face moves in,
and can swallow the inset of the strip's other neighbour too. The two then share no edge, and the
hollow ran on into the wall round the hole, in one plate by 0.05 mm between two quarters of an edge
(solidcraft#46038).

The last shape is a convex face of a ball between four planes, such as what a ball about a
block's middle leaves of its upright edges (`eliminated_strip::spherical_strip_rails`). Two
opposite planes N1 and N2 are its rails and the other two cap its ends. Inset by d, the ball has
the radius R − d, and N1' and N2' meet in a ridge between the two inset caps. A ball is convex, so
once both ends of that ridge lie in it, the whole ridge does: nothing of the face's inset is left,
and N1' and N2' are mated across it. For a 60 × 40 × 25 block and a ball of radius 35.75 about its
middle that is from d = 3.89888, where the inset block's corner at (30 − d, 20 − d, 12.5 − d) from
the middle is 35.75 − d away; past it the cavity is the plain box
(`issue_34026_deep_inward_offset_of_ball_trimmed_block`, `solidcore-ops/src/offset/tests.rs`).
The ball's seam may cross a rail, whose pieces are then mated one after the other. Where it
crosses one of the two ends, or the face itself, the face is offset as any other and the offset is
refused as before: whether that happens depends on how the block is turned about the ball's axis.

The end of a variable round is left out for another reason: it is not used up, the end's wall
holds all of it (`offset_executive/round_end.rs`). A corner in the radius parts the round, and at
a dip the ball's own zone lies between the pieces. With the corner nearer to the end plane E than
the wall is thick, E' passes the whole last piece and the zone. A point at depth h under E with
the outward normal n lies beyond E' where h < d (1 − n·e). A point on the outward side of E
has h below zero, and that inequality would hold for every wall, so a piece with such a point
is kept. The rule is linear in n·e between the zone's edges and the depth is greatest at the
piece's inner edge, so it is read along the edges of both faces, with a margin of ten
tolerances. The faces get no offset, the piece before them is
mated to E across them, and the walls' edges along the piece are squeezed out as a strip's ends
are (`a_shell_whose_end_wall_holds_the_last_piece_of_a_round_builds`). A piece whose
corners touch a further face is refused. So is a corner that stands on E' itself where the merge
closes only the sliver of the zone that E' cuts off
(`a_shell_with_a_dip_on_the_hollows_end_wall_is_not_left_solid`); where it closes the whole hollow,
the sliver stays on it, as follows.
The piece before must run smoothly into the same two walls (`smooth_at`). The rounded side of a tube
that ends flat just outside another tube leaves a strip with all the other marks, and a frame of
lofted tubes was refused for it (`a_frame_of_lofted_tubes_is_hollowed_open_at_its_head`).

Where such a corner stands exactly on E', the hollow keeps a sliver: two faces with the same two
corners, 0.02 µm apart and crossed over each other. A ray that starts on one of them leaves the
hollow where it should enter it, and the difference took the hollow for material and the wall for
empty. So the test for a shell's side (`topology_traverser::is_inner_shell`) asks the rays that
start on a sliver last (`a_hollow_added_by_0_71_0_is_taken_off_when_its_design_is_opened`).

A face that runs through the point where a dip's ball touches the face beside the round, a pocket's
wall cut down there, is not tangent to the ball and can cross its zone once both have moved. Most
such shells build with the two taken as only touching, as the tangent faces there are, and are made
so. One that is refused is made again with the pair cut (`ZoneCrossings`), and kept where no hollow
is lost and the wall is nowhere thinner than asked
(`a_pocket_through_the_point_a_dips_ball_touches_is_cut_in_its_shell`).

A ledge between an open face and an outer side is gone from the hollow once the wall is as thick as
the ledge is wide. The side's inset then lies in the plane of the open face, and of the ledge's
inset two long edges are left that run back along one another, with an end of no length at either
side. Merged so, the two edges are taken for one and the shell is refused. It is then made again
with that part left out (`ClosedLedges`): where two stretches of a face's loops run along one
another in opposite directions and the walls across them stand on opposite sides of the face, one
wall ends where the other starts, and neither stretch bounds anything. Walls on one side of the
face would lie on one another, and stay refused. An end is squeezed to its corner, also where
its own inset got no trim, having no length. The second shell is kept on the terms above, so no
shell that built the first time changes (`a_shell_as_thick_as_the_ledge_beside_its_open_side_builds`,
`a_ledge_that_closes_round_a_corner_is_left_out`).

### 5.2 Mitres and the reach, as they run today

![A convex edge between faces F and G with sector angle α. Each face's offset by d is drawn; F's offset is extended past F's edge until it meets G's offset at M. The reach r from the edge to M's foot is marked, and one more d past it.](offset-and-shell/mitre-reach.svg)

*Figure 4. Look at M: F's offset must reach r past F's side to meet G's, and the extension goes d
further so the meeting crosses the extended surface's side instead of touching it.*

With `extend_convex_edges` (set by every ops call, `offset_options`), the executive extends each
face's surface and intersects neighbouring offsets instead of filling convex edges with rounds
(`do_solid_offset` dispatches to `do_extended_offset`, `offset_executive/p2.rs`):
- **The reach** (`offset_executive/reach.rs`, `extension_reach`): Figure 4's r on the tangent
  planes, with d_G = 0 for a face that does not move, solved for both edges at a corner, sampled
  at 8 intervals an edge; the largest, plus one offset (`record_extension_reach`, `p1.rs`). It is
  a first-order margin, not a certificate.
- **The extension** (`get_create_extended_surface`, `p1.rs`) is the exact extension
  `extended_sides_keeping_parameters` with `Continuity::Ruled` on every side
  (definitions-and-certificates.md §6.5): analytic kinds and ball patches as themselves, a
  procedural blend by its definition, an offset surface as the offset of its extended base. It
  meets its distance at the middle of each side, so where a B-spline's rows narrow along a side
  (`shortest_across`, `reach.rs`: a bound from the two rows' control points, over the side's
  stations on the face's box) it is asked again, scaled by the shortest length. Past the box's
  corners, where the rows go on narrowing, it stays the first-order margin above, not a
  certificate of the reach. A surface that refuses the longer ask keeps the first extension.
- **The mitre** (`OffsetGeometryCreation::mate_edges`, `offset_geometry_creation.rs`) intersects
  the two extended offsets at a quarter of the body's tolerance and 20°, keeps the intersection
  curve whose trimmed midpoint is nearest the original edge's among those the neighbours' offsets
  bound at the most ends, trims it and gives it to both offset edge uses. An end no neighbour's
  offset reaches is the base vertex dropped onto the curve; a curve dropped at an end where
  another is cut there is no offset of the edge (a piece of the intersection that a periodic
  face's chart seam split off past the neighbours' offsets, nearer the edge's middle than the
  whole curve's). A marched piece lying on an exact line or conic of the two surfaces is replaced
  by that curve. The exact arcs of one conic that end where the two surfaces are tangent (two
  equal cylinders cross in two ellipses, which cross there) are then one arc
  (`offset_geometry_creation/whole_conics.rs`), its UV curves dropped anew and their lifts proved
  within the edge's tolerance; an edge that runs past the tangent point lies on it whole. They
  are joined only at a tangent point the edge itself runs through: where it ends there, or
  another edge does (two equal pipes that cross, a tee of two equal bars), the arcs stay apart.
  In a local operation the trace can fail far from the edge, where a surface folds
  over itself: it is then made once more over the part of each surface near the edge
  (`near_edge`): what the edge can get to from its old trim without crossing cells proved farther
  from it than the reach proved for its new curve. Where that is the whole of both surfaces, the
  refusal stands.
- **An edge ending where its two faces touch** (`run_through_contacts`,
  `offset_geometry_creation/contact_branches.rs`; only in a shell's second try, "The rules for a
  touching wall" below): the faces cross along the edge but are tangent
  at an end of it (two walls of a loft at a corner of its rim; a wall and the cylinder on its rim,
  where the rim turns from convex to concave). Their offsets touch at Q = V + d n, their
  intersection crosses itself there, and the edge's offset is the one line through Q, which can
  run on past it to its corner. The intersection's pieces end at Q, but a trace that turned there
  onto another branch leaves both its pieces one end tangent (n1 × n2 vanishes at Q), and joining
  pieces by their end tangents put the turn back into the edge. Where both faces' images of the
  vertex agree within the edge's tolerance, each intersection curve through them is therefore read
  clear of Q: a parabolic span from a station on the curve to Q, the longest, halving from a
  quarter of the curve's half, that is proved within that tolerance of both surfaces, its UV
  curves' images included (`certified_lift`, at equal parameters). A curve
  whose halves do not run straight on through Q along these spans is cut there, one that ends
  there along another tangent takes its span, and the pieces that continue one another are joined.
  Where a span is not proved, the curve stays as it was, and the result is judged as before.
- **Tangent edges** are not mitred: their faces' offsets are tangent too. `extend_trim_edges`
  carries each face's trim onto its offset, and `trim_extended_edge` ends it where a neighbour's
  offset cuts it. A wall's whole surface can run on to where it bends tighter than it is moved,
  and folds, and the two offsets part there or the trace between them stalls: in a local operation
  the trim is then carried on once more, no farther than twice the faces' reach (`within_reach`),
  and held to the same distance. At a vertex where those cuts are tangential it ends at the vertex's image
  V + d n(V) instead, where the curve passes nearest it: at a lamina edge's vertex, between two
  faces on one plane, and at a smooth vertex, where every edge is a tangent sector (a round's
  rail meeting the tangent edge between its support and the next round) or a sheet's free edge
  (a cut of a lofted sheet that ends on the sheet's border) and every face moves by
  the one distance (not in a local operation, nor at a face the shell keeps). There every face's
  offset passes through the one image, and a tangential crossing is found only to about the
  square root of its residual along the curve. A cut within 5° of tangent counts only where
  the curve passes through the neighbour's offset by more than the face's tolerance
  (`passes_through`): the curve's second-order model locates the deepest point, the depth is
  that point's height under the offset where it drops square onto it (the model's own value
  where it falls past the offset's extension), and the contact rule reads it
  (`within_contact_tol`, [booleans.md](booleans.md) §6). Where that point lies over the offset
  by more than the tolerance, the curve is back through the offset before the model's deepest
  point, as an offset edge crossing on a cubic is: the point is in no dip, and the model's depth
  is of no use. The crossing then passes through only where a point of the curve between the
  crossing and that point is measured under the offset by more than the tolerance
  (`dips_past`: eight points in each of pieces that halve towards the crossing, until the
  curve is within the tolerance of it). Without such a point it reads as a touch, as before;
  that is no proof that no dip is there, a dip that falls between the points is not seen. A
  boss overhanging its face's edge by the contact tolerance
  joins with one touching vertex there, and the offsets of its wall and of the side dip into
  each other by that much: they touch, as the input did.
  Where the curve stays within the tolerance of a neighbour's offset over a stretch, comes up to
  it and turns back (`touch_between`), and the edge's two faces carry the old vertex to that
  touch (`carried_onto`), the curve ends there. The two places where such a dip crosses the
  offset are no corner, nor is the place where the extension of another neighbour stops, one on
  the plane of one of the edge's faces (`a_post_barely_proud_of_a_blocks_side_shells`,
  `solidcore-ops/src/offset/tests.rs`). Under a sloping top the faces carry the vertex past the
  touch, by the distance times the sine of the slope. Where they carry it to none, the curve ends
  at the touch nearest the old vertex's drop onto it, which lies the distance times the tangent of
  the slope along the curve from the drop; past 45 degrees the end is found as anywhere else
  (`touch_at_vertex`; `a_post_barely_proud_of_a_side_under_a_sloping_top_shells`, in the same
  tests). Where the neighbour's stretches hold none, it is looked for beside the places the solve
  gives: one crossing of a dip alone, or where the curve comes near the offset without reaching it
  (`touch_beside`). A neighbour
  one of the edge's own faces runs into smoothly at the vertex is not looked at there
  (`runs_on_smoothly`): two lofts tangent at the end of the crease between them have offsets that
  part there too, and the corner is where the three offsets meet
  (`hood_corner_thickened_out_is_a_checked_solid_of_its_volume`,
  `solidcore/tests/issue_1502_thicken_rim_halves.rs`).
  A dip the curve solve gives only as its two crossings holds such a touch too, as deep as the
  tolerance and no deeper. The merge of the offset faces keeps to the same corner: where two
  edges share an end within the tolerance and their bend brings them across each other further
  on, that crossing splits neither (`crosses_beside_a_touch` in the kernel's `edge_touch.rs`, which
  takes ends their vertices hold together for shared too, as fitted curves give them;
  `a_post_that_parts_a_blocks_top_shells_with_one_part_open`, in the same tests).
  Faces tangent only within the tangency angle θ (a Form's patches beside a star point) have
  offsets whose own edges agree where the normals do and lie up to 2 d sin(θ/2) apart between.
  Both faces then take the one curve lifted on the first face's offset: a face keeps its own
  offset edge only where its ends, three points along it and four inside each of its spans lie
  on that curve (`curve_lies_on`; a point off it between the breakpoints is proved off it, or
  only seen off it with "Certify geometry" off). The lifted curve can run past the second
  face's box. Its trim is then made on that face's extension, or the original trim stands in
  until the face is extended, and neither raises the edge by more than upstream's distance.
  Where the two offset edges part at a vertex (`offset_edges_meet`) both raise their edge to their
  own distance, as any trim does, and the edge spans the gap there.
- **Beside a tangent edge already mated** an edge ends where that edge's offset does, at the
  end that stands for the corner the two edges share (`MatchedEnds`, paired in the parameters
  when the offset edges are matched to the input's). The far corner can lie on the curve too,
  where the face between them is a lens whose offset is empty. Where no end stands for the
  shared corner (the offset is a piece of the edge's), it is one that stands for no corner.
- **A collapsed round's end at a tangent edge.** Where a chain of rounds thinner than the wall
  collapses, a curve mated across one round ends past the round's end, across the next
  collapsed round, on the face D beyond it. Where D is tangent to one of the curve's two faces,
  X, along an original edge T (the cylinder and the diagonal round beside an upright round's
  foot), X's and D's offsets are tangent along T's offset: D's offset meets the curve only
  tangentially there, and the three offsets fix no point. The curve ends where T's offset
  crosses the curve's other face's offset (`tangent_seam_end`, `offset_geometry_creation.rs`),
  a transversal crossing, whatever D's grazing cut gave
  (`a_shell_past_a_chain_of_thin_rounds_meets_at_the_corner_of_a_tangent_edge`,
  `solidcore-ops/src/offset/tests.rs`). The cut landed 0.1 short at a wall of 1 and the loop's
  gap closure bridged the rest, which the shell's boolean split off as inside-out slivers.
- **An open face's tangent edge** (a wall running smoothly into a face the shell keeps open) is
  bridged: a cap from the edge to its offset, one wall away, so the wall ends square
  (`edgeuse_offset`'s shell-tangent gap, `reconcile_shell_tangent_rails`). A round is never
  continued past its tangent line, whether its offset turns away from the open face or curls
  back through it. A wall that is straight across the edge is: where its offset is a plane,
  cone or cylinder whose lines across the edge (the plane's trace in the normal section, a
  ruling) are certified to cross the open face's quadric on that face's side, for every point
  of the edge and by more than the body's tolerance (`reach/opening.rs`, `opening_crossing`:
  interval arithmetic over pieces of the edge, never samples), the edge is mated as one whose
  faces meet at an angle, on the open face's side of the old edge, and the open face keeps the
  zone up to the crossing (a capsule open at its dome,
  `a_capsule_shelled_open_at_its_dome_keeps_the_dome_up_to_the_inner_wall`,
  `solidcore-ops/src/offset/tests.rs`). The open face must hold the strip up to the crossing
  (`holds`): its other edges stay farther from the tangent edge than the crossing does, an
  edge that starts on the tangent edge counting as a side of the strip by its other end.
  A dome split below the crossing is made one face first (§7, an open face split into pieces of
  one surface), and one cut off below it by a hole or a cut is bridged, and then made again
  without that cut (`broken_pocket.rs`, §7, a cut beside an open dome). The case is decided before
  any edge is built.
- **The cancellation** (`offset_executive/cancel.rs`, `coincident_opposites`) comes just before
  the merge: where two insets lie on one plane and face opposite ways, they enclose no cavity,
  and their common part is taken off both. The copy of an open face takes no part. It keeps its
  own side, out of the cavity, so it reads as opposite to an inset that closes the cavity on
  the same plane from the same side (the top of a boss as high as the wall is thick); the merge
  keeps one sheet where the two overlap.
- **The merge** joins the offset faces into one body. Two offsets mated along an edge are not
  intersected again, with one exception: an open face and a face beside it on another kind of
  surface whose offset has vertices on both sides of the open face's plane. That offset ends
  on the plane along the mated edge, so it crosses the plane a second time away from it (the
  far side of a cylinder lying through the plane), and the merge finds that cut
  (`opening_cuts_again`, `p1.rs`). When it leaves two or more finite regions,
  an inset solid offset keeps those `cavity::region_sides` finds cavity: a region with a face
  that has the input's face one wall behind it and none with it one wall ahead (a point solve
  along the normal). If all or none are cavity, every region is kept. This is a local test, not
  S4's winding number. The inset of a whole solid (no open face) also drops every region turned
  inside out, a lone one too: past half the body's thickness its two sides' offsets pass through
  each other and close one. A face of such a region has the input's face one wall ahead, so the
  points of the region beside it are nearer the input than the wall, which no point of an inset
  is. With no other region the inset is empty.
- **A wall carried on past its floor** (`crossing_loops.rs`, `extend_walls_across`). Two pockets
  with floors at different heights overlap, and a corner c of the deeper one stands on the higher
  one's floor just short of that pocket's wall W. The insets of the two walls at c meet at a mitre,
  which moves out by more than the wall t, and can pass W's inset W'. The floor's inset is
  then cut there, and W' runs on below it as a strip, to cut the corner off. The strip was t wide,
  so with the deeper floor more than about t lower the cavity stayed open below its end and the
  shell was refused. It is now as wide as the corner needs: down to where the insets of the
  corner's two walls meet that of the face their edge ends on (`reach/deep_corner.rs`, solved
  from the input's planes; only planes are read). The piece cut off lies beyond W', which is
  farther than t from the deeper pocket too, c being on W's open side, so no wall comes out
  thinner than t (`a_deeper_pockets_corner_that_passes_the_wall_beside_it_is_cut_off_to_its_floor`,
  `solidcore-ops/tests/shell_slots_meet.rs`).
- **A corner of four faces** opens in the offset into two corners and an edge between them
  (`corner_split` for four planes with their edges all convex, `curved_corner_split` where a face
  is curved, `step_gaps.rs`). Which two faces that edge joins, the offsets decide: each end is
  where three of them meet, and lies inside the fourth's, by the normals of the offsets' own
  surfaces. In a shell's second try ("The rules for a touching wall" below) each end with a curved
  face lies instead on the side of the fourth's that the corner's convex and concave edges ask for
  (`side_of_other`). Two faces at a convex edge keep what is inside both,
  two at a concave one what is inside either, so with all edges convex both ends lie inside the
  fourth face's offset; with one concave, `(A or B) and C and D`, the end without `A` or `B` lies
  outside it and the other inside; all concave, or all but one, the other way round. With two of
  each the faces' sides do not decide, and the ends the edges' own offsets have are kept. The
  edges are read where the ends are, not at the vertex: a loft wall can lean in at a rectangle's
  corner and flare out of the block a wall's thickness beside it
  (`a_block_lofted_to_a_circle_shells_where_its_walls_turn_out_beside_a_corner`,
  `solidcore-ops/src/offset/tests.rs`). "Inside" is the body's side of the face, not the one its
  surface's normal gives: a loft's walls can stand reversed on their surfaces.
- **A wall whose loop crosses itself** (`offset_executive/crossing_loops.rs`,
  `resolve_crossing_loops`) is rebuilt before the merge, which does not cut a loop against
  itself. Where a blind hole breaks into a through hole, the inset of the blind floor can lie
  below the cavity's floor. The notch it leaves in the through hole's inset then reaches below
  that inset's foot, and the loop crosses itself there. The loop is cut at its crossings, and the
  regions that wind the right way are kept. The seam of a closed wall bounds that wall on both
  sides, so the wall of an inset is rebuilt with its seam
  (`a_plate_whose_blind_hole_breaks_into_a_through_hole_is_hollowed_whole`,
  `solidcore-ops/src/offset/tests.rs`). A face of several loops that cross, or one with an
  inverted edge, is refused if a crossing cuts its seam, and rebuilt beside the seam otherwise.
  Only crossings of two loops are cut there. Where the seam runs through a hole in the wall, the
  hole's rim is part of the seam's loop, which can cross itself at the wall's foot and is not
  cut. The cavity is then tried for a lost pocket (`cavity::solid_where_hollow`, below), and a
  refusal sends the shell on to the try with the seam turned clear of the holes
  (`shell_trying_clearances`). After a rebuild with the seam the merged offset is searched
  for two edges in one place (`merge::leaves_doubled_edge`). They mean that the merge left the
  cavity open, and the offset is refused. After either rebuild the regions kept are tried against
  points that every correct shell hollows (`cavity::solid_where_hollow`). A point inside a wall is
  stepped the wall and a margin into the body along the wall's normal. It is kept where every wall is
  farther than the wall and a margin from it, and no two walls have their nearest points to it
  in one place, as they have in the mitre at a concave edge; the distances are solved on the
  exact trimmed faces. The material of a correct shell lies within the wall of a wall or in such
  a mitre, so a kept point lies in every correct cavity. If one lies in the body and outside the
  regions kept, a pocket of the cavity was lost, and the offset is refused. The margin is ten
  times the largest tolerance at stake (the offsets' approximation tolerance, and the body's and
  the offset's tolerances). A lost pocket that no point reaches still passes.
  Any inward shell can lose its hollow so, not only one with such a rebuild: a wall that the merge
  does not close is dropped, and another closed region hides the loss. A row of bosses whose
  hollows the wall parts leaves the top's inset open, and the inset of a pocket cut up from below
  passes the top's and closes a ring with it (solidcraft#40635). So every inward shell is also
  asked beside each of its walls (`cavity::hollow_lost_beside_a_wall`), by points on which no wall
  has a hold however far it runs on past its edges: each lies the wall and a margin or more behind
  every wall's whole plane, cylinder, cone, sphere or torus, or in front of it. That leaves out
  the mitres, the wall beside a leaning opening and the middle between two parted bosses, all
  farther than the wall from the trimmed faces and still rightly solid, so these points need no
  second look near a sharp corner. A body with a wall on any other surface is not asked this. Two
  losses still pass: one around which every wall has some hollow left elsewhere (each wall's points
  are asked only until one lies in the hollow), and one so narrow beside the wall that some wall
  run on holds every point in it
  (`a_shell_never_comes_out_without_its_main_hollow`, `solidcore-ops/src/offset/tests.rs`).
- **A ledge narrower than the wall, beside an opening** (`offset_executive/narrow_ledge.rs`).
  Where an open face stands on a flat ledge and a side turns down from the
  ledge's other end, nearer than the wall, the side's inset passes the opening, and the piece of the
  ledge's inset between them winds round the other way. It is under the opening, so it was kept
  as a floor of the hollow, and left the hollow nearer to the side than the wall. The hollow
  ends at the ledge's own level there: the piece is moved back to it, and the side's inset is
  carried on up to it. Where two such ledges meet, as at a rib flush with the side, both move,
  with the line they share. Only planes square on the ledge are read, and only where the side's
  wall runs straight on: a rib whose front stands elsewhere than the side makes a corner no
  straight piece closes, and is left as it was. `wall_room::wall_kept` lets the hollow be as near to
  the side as the ledge is wide, at the edge the two share and nowhere else
  (`a_lid_opened_beside_a_window_keeps_its_wall_over_the_ledge_between_them`,
  `solidcore-ops/tests/shell_leg_beside_slot.rs`).
- **The loop gaps** (`offset_executive/step_gaps.rs`, `close_loop_gaps`): where an input vertex's
  faces' offsets do not meet in one point, a face's loop has a gap between its two edges at the
  vertex. Where the gap's end lies on the other edge, that edge is trimmed to it and the vertex
  moved there (not in a local operation, whose moved faces' edges can be left behind). Otherwise
  the gap's edge runs on to the vertex along the face's section by another offset face at the
  vertex that holds both ends, a plane before a curved one (the offsets of a round and its side,
  tangent, cross a third face's offset at two points:
  `a_tube_joined_to_a_flared_loft_shells_open_at_both_ends`, `solidcore-ops/src/offset/tests.rs`),
  or, failing every face of the vertex's faces, by the plane of a cap of an edge at the vertex (the
  step wall of a round tangent to an open face, between a ring's bore and outside: each wall's
  offset ends on an arc of that plane, `a_quarter_ring_with_a_rounded_open_end_shells`).
  At a corner of a thickened sheet's rim, where nothing else closes the gap, it is the section by
  the plane of the corner and the gap's two ends, the plane of the cap made there (`rim_corner_bridge`,
  a curved sheet that runs on past the end of the one it joins).
  It is straight where a proved bound puts the whole segment within the gap's tolerance of the
  face's extended surface and of the holding face's, one tolerance for both, so that the two
  faces close the gap alike. The first try asks only the face itself, and takes the segment that
  lies on it; the second ("The rules for a touching wall" below) asks both, and seeks the section
  otherwise. Where the segment lies on the face and no section
  through both ends is found it is taken as well, and the result is judged with it. A section in
  a segment's place is made to a quarter of the edges' tolerance, not of the gap's, ten times
  wider (to a fortieth where the two are equal, `LoopGaps::PastTolerance` below): its ends are corners of the face, which the merge matches with the other faces'. Lying
  on the face alone is not enough to skip the section: a segment always lies on a plane, and
  where a block's plane meets a loft's curved wall at an opened four-face corner it stood 0.003
  off the section the wall closes its own gap with, two edges for one
  (`a_block_lofted_to_a_cylinder_its_walls_touch_shells_closed_and_open`). The segments no other
  face borders (a curved one only where the border's curve is proved within tolerance of it)
  bound a polygon (`cap_vertex_gaps`),
  filled by its own plane face, or taken into the plane face along whose straight edge it closes
  when that face's plane holds it and the closing stretch runs from an end vertex of that edge to
  a point inside it (with both ends inside the edge, the polygon gets its own face). At a corner of a
  thickened sheet's rim the segments are closed through the corner, where the two side walls end on
  the straight lines to their offset edges' ends. Where one of the two faces' offsets ends short of
  the other along their crease there, its edge was trimmed back and it has no segment: the stretch
  cut off, which the other face's edge still runs along, bounds the same triangle
  (`flat_walls_that_lean_differently_at_a_corner_thicken`, `solidcore-ops/src/offset/tests.rs`).
  A face's segments are oriented by the input's face use, so faces whose surfaces face opposite ways chain into one polygon.
  In a local operation a flat face at most the tolerance wide, to rounding, closes to nothing here
  (`closes_to_nothing`): its short sides are squeezed out and the face is deleted. Where its two long
  sides are straight and do not coincide, the faces next to it are made to meet on its middle line
  (`centre_closed_strip`), so each lies at most half the width off the ridge they share. A strip
  with a curved side is deleted without that.
  A gap within ten times the edges' tolerance is left, and the corner's tolerance grows over it.
  Where a sharp inward shell of a solid is then refused because a merged vertex reaches another
  one (`BooleanFailure::MergedVertexReaches`), it is offset once more with every gap past the
  edges' own tolerance closed (`LoopGaps::PastTolerance`, `run_shell_offset`); where that makes no
  solid, the first refusal stands. The app makes the shell every other way first, with those gaps
  left open (`session::settling_narrow_gaps`, `GapClosing`). Tests: the engine's
  `a_shell_beside_a_slight_turn_builds_at_every_wall` and
  `a_thin_shell_of_an_off_centre_reducer_builds`.

Without `extend_convex_edges` the rounded offset closes convex edges with cylinders and vertices
with spheres (`edgeuse_offset`, `vertex_offset`, `offset_geometry_creation.rs`). A vertex bounded
by three arcs gets the largest of them revolved about that arc's own centre
(`BSplineSurface::create_sphere_from_arcs`), so its form is a sphere to its rounding even where the
arcs' centres are apart by theirs (an edge's round on a slanted side can end a few 1e-12 off the
corner), and the sphere read off the form agrees with it.

## 6. Local operations: moved faces and drafts

**The local operation** (`topology/brep/local_operation.rs`, `local_operation`) gives each named
face a new surface and every other face a copy of its own, then rebuilds the body with the extended
offset (§5.2) as `OffsetOperation::LocalOperation`. Its extension is upstream's 2.5 radii of the
bounding sphere (`set_extension_bound`), not the derived reach: beside faces where nothing moves
the reach is zero and the meetings would touch their surfaces' sides. The executive's offset
distance there is half that radius, unused by the faces, which take their given surfaces
(`face::build_local`, `offset_executive/face.rs`); the fold and collapse checks are skipped for it
(`offset_face_prefix`, `p2.rs`).

Every face is rebuilt, and every edge of a moved face is made again by the mitre. An edge whose
faces, and every face at its vertices, keep their surfaces is kept as it was: its offset edges keep
their face's own curves and are not mated again (`keep_unmoved_edges`, `offset_executive/p1.rs`).
A face whose edges and vertices are all kept and that is not inverted (`is_kept_offset_face`) lies
on its own surface within its own trims: it is not extended (`extend_result_faces_prefix`, `p2.rs`)
and not searched for loop gaps or crossing loops (`close_gaps_of_faces` in `step_gaps.rs`,
`resolve_crossing_loops` in `crossing_loops.rs`), and `restore_kept_edges` puts its edges and trims
back before the merge. The per-face work of those steps therefore does not grow with the unmoved
rest of the body, such as the walls of earlier threads in a plate. Copying the faces, the merge and
the checks before and after the operation still visit every face.

**Round walls beside a moved face.** The extension turns a cylinder, cone, sphere or torus on round
its axis past either side by at most a quarter of the turn the face leaves open, so that it never
laps itself. A plate's side that ends on a disc round the plate's corner leaves a quarter turn open
there and may move by up to the disc's radius, past that share. So each corner of a face in a local
operation gives the run round the axis from where it is to where the new surfaces beside it meet
the face's own (`LocalReach::runs`, `offset_executive/reach/turns.rs`), and the extension holds the
runs (`Surface::extended_sides_to_hold`). Where the quarter share holds them all, the extension is
the same as without them; runs that together take the whole open turn ask nothing. On a torus they
are held only where each end stays within its share of the open turn (`turn_share`, `runs_within`).
A revolved arc that is no torus, or a torus an earlier move carried on, has no runs. An earlier move
leaves a cylinder or cone a B-spline without its label too; it is read off its form again
(`ConeForm`), so it has runs and goes on round its axis, not straight (#41816, #41831). The runs only
say how far to extend, and decide nothing about the result, but for one refusal: a wall whose runs take
the whole open turn has grown until its two ends meet, so it cannot have shrunk to nothing. Where
the result has no face of it (the side touches the disc from inside, along one line), the body is
refused (`closed_wall_lost`, `offset_executive/p1.rs`), as it would be the plate without the disc.

**Tangent edges.** An edge whose faces were tangent in the input is extended and trimmed along its
old line, unless the reach proves that the new surfaces, a plane and a quadric, cross in every
normal section of the edge (`LocalReach::crossing`, `local_extension_reach`). The plane then cuts
the quadric on both sides of the old edge, about √(2rδ) away for a round of radius r moved by δ,
so the nearest midpoint decides nothing: the mitre keeps the cut on the curved face's side, where
the plane is extended past its edge. A sphere and a cylinder tangent along a circle (equal
radii, the centre on the axis line, the axis of unit length exactly) meet, once their radii are
moved apart with the sphere's the larger, on two circles square to the axis, one on each side of
the old one (`quadric::Radical::planes`), crossing at an angle; the reach bounds both, and the
cut is on the sphere's side, where the cylinder runs on along its rulings past its edge, as a
plane does. A sphere moved inside the cylinder, or a pair not proved coaxial, stays refused.
Two cylinders on parallel axes tangent along a ruling (two rounds meeting across an S-bend), one
of them moved so that they cross, meet on two rulings, where their radical plane cuts the
section. Where the old pair is proved to touch within tolerance of the edge's middle and the new
rulings are proved one on each side of the old one by more than the larger of the edge's and
the body's tolerance (`reach::cylinders_cross_apart`, both axes of unit length exactly, as a
cardinal axis is), the cut is on the kept face's side: the kept round is not continued past
its old edge, and the moved one runs on to meet it. Any other pair of curved faces, or a step
of the proof that fails, stays refused (`OffsetFailure::TangentBranchUncertified`). An edge mated next to such a tangent edge, once that one is
mated, ends at its new vertex (a lamina edge still ends at its vertex's image); where that vertex
is not on the edge's curve, the mate is refused (`OffsetFailure::TangentEndOffCurve`), unless
the corner opens there.

**A corner that opens beside a crossing tangent edge.** Four faces meet in one point where a rib
as long as the flat it stands on ends on the line where the flat runs into a round: the flat, the
round, the rib's side and its end. With the flat kept and the round grown they no longer do, and
the vertex opens into two with an edge between them (`opening_corner`,
`offset_geometry_creation.rs`). The crossing edge ends on the rib's side, the new edge is an arc
of the round on that side, and the edges of the rib's end stop where the round meets the side.

Both corners have to go back to the old vertex as the move goes to nothing. The plane and the
round cross at a distance d from the old edge that goes with the root of the move, and the other
faces move with the move itself. A face with normal n through the vertex so cuts the crossing
edge d |n·w| / |n·t| along the old edge from the vertex, with w across the old edge and t along
it. The corner opens this way where that is less for the face beside the flat than for the face
beside the round. The choice depends on the input alone, not on the angle or the hinge.

It opens only where the crossing edge and the edge across the vertex are both convex and the other
two concave, or the other way round (a slot in the wall of a pocket). A groove in the rib's place
has its side facing the other way: it cannot cover the step between the two corners, and the draft
stays refused. The old edge has to be straight. The loops of the two faces along the new edge are
closed on their section, not its chord (`close_loop_gap`, `step_gaps.rs`).

A plane parallel to a cone's axis cuts it along one hyperbola, on both sides of the old edge. A
neighbour's surface cuts that curve once on each side, equally far from the old vertex. Beside a
straight old edge the mate takes the cut on the side the edge lies on (`trim_extended_edge_ends`).

Two B-spline walls tangent along their edge do not cross in its normal sections, so no crossing
bounds the reach there; where their nets do not end on one row along the edge either (a shell's
walls, each the offset of a surface a wall's thickness away), it is proved that they touch
(`section_nets_touch`, `reach/net.rs`). Each net is followed along the path its normal line's foot
takes as the edge's point moves; over a piece of the edge the two points are enclosed within the
tolerance of each other and the two tangent planes within the tangency angle, polynomial piece by
polynomial piece: where a net's curvature jumps at a knot, its offset's partials jump in length and
keep their plane. Walls moved unlike are apart and stay refused. At the edge's end the path, carried
on, is cut by the third face's plane or quadric (`touching_nets_meet`). A B-spline wall tangent to a
plane is not covered.

**Walls moved far.** Newton for the point where the moved surfaces meet starts at the old edge or
vertex. Where a move is large beside the angle the walls meet at (a cleft), the new meeting is too
far for that start. It is then followed from the old meeting as the offset grows from the old
distance to the new one (`followed`, `reach/net.rs`): a choice of start only, the root it ends at
is proved like any other. At a corner this start is the last one tried (`CornerStart::Carried`).
Walls that touch along their edge also cross somewhere far off, and followed first it found that
crossing: 41 away, for a corner that moves 2.

Where a wall may not be built to the meeting found on its net (`walls_not_followed`), a meeting with a
plane found by following can be the wrong one: a wall that dips below the plane and rises again meets
it twice. There the meeting is first looked for near the edge alone. Where that proves nothing, it is
followed only if the wall is proved to pass the plane one way: every line of its net in one parameter
direction rises, or every one falls, wherever it is among the heights the edge moves through
(`passes_one_way`, `reach/net.rs`). What the wall does farther from the plane does not matter, as a
line that has left those heights cannot come back to them. Unproved, the refusal stands.

**What a face does not use of its surface.** A moved wall's surface can fold over itself beyond the
face. The face is sound and the check of its whole net is not, so the body was refused. After such a
refusal the control points that no part of the face depends on are laid out again where the net bends
least, smooth across each joint it is smooth across (`local_operation/unfold.rs`). A bare net is laid
out itself, which moves no point of the face. A wall kept as the offset of a surface is not: its net
would no longer be that offset. The surface it is of is laid out, and offset again by the same
distance, so the wall keeps a definition that is true, and over the face it is within the two nets'
tolerances of where it was. Curves that turn too sharply are made again by the certified heal
(`heal/curve_cusps.rs`), each within its edge's tolerance of its edge, or within the certified gap it
had from it before where that is larger. That holds each trim near its edge; it does not bound how
far a trim moves, as the old and the new one can lie on either side of the edge. The body is then
judged again by the same gate. A body that passes at first is left alone.

**A face that slides along its walls.** A half ball that ends a pin, or the half-round bottom of a
slot, touches its walls along their common edges, so those edges cannot be found again as
crossings. `transform_face` first asks `slide_face` (`topology/brep/slid_face.rs`), for a curved
face moved without a turn. Where every face beside the moved one is a plane or a cylinder that the
move runs along, and one of them at least is met smoothly, each wall's surface is the same after
the move. The face, its edges and its vertices then move as one rigid piece, and the straight
edges that end on it get longer or shorter; nothing is intersected. The body passes the local
operation's own final gate, and no moved face or longer wall may run through another
(`faces_through_others`). Any other move, a wall's straight edge used up, and a hollow or a
separate piece whose box meets the box of the space the face passes through, is left to the local
operation (`a_half_ball_on_a_pin_moves_along_the_pin`,
`a_half_round_slot_bottom_moves_along_the_slots_sides` and
`a_half_ball_does_not_move_through_another_face`, `solidcore-ops/src/offset/tests.rs`).

**A plane crossing a kept rail.** At a three-face corner, a kept spline and a kept
quadric can meet tangentially along an edge. The spline's UV trim identifies the
isoparametric boundary row and its interval on the kept surface. A Bernstein identity
places that row on the quadric to rounding. Opposite signed plane heights enclose a
crossing inside the trim. The control hull of the bracket bounds the distance from
the old vertex (`kept_rail_corner` in `reach.rs`).
For a round that carries an [exact definition](definitions-and-certificates.md#33-exact-rounds),
the reach check verifies that its rational form represents the definition with bound zero.
This lets the check use the round's surface while its definition is still attached.

**Loops that touch at a vertex.** Where two loops of a moved face share a vertex (a hole's rim
touching the outer rim within tolerance, which the boolean merges into one vertex), or one loop
passes a vertex twice, the executive first splits that vertex into one per fan of faces
(`split_moved_face_pinches`, `topology/brep/vertex_fans.rs`), as the shell does for pinched
loops (§7): each fan's walls meet the moved surface in a point of their own. A hole's wall and a
narrowing side through such a vertex meet along a curve tangent to the face there, so the face
moved past it cuts that curve twice: the two loops' offsets cross there, and the walls are cut
along their meeting (`cut_passing_walls`, `offset_executive/crossing_loops.rs`). They cross at a
shallow angle, and the lens between the rims can be no wider than the tolerance: such a crossing
is told from a touch by the loops passing through each other and meeting again away from it,
and a stretch the face's tolerance cannot place is placed by the side it leaves its crossing
to. The meeting leaves the face almost along it there, so its ends are held to the crossings
within the body's tolerance, not the offset's approximation tolerance; and where one wall's seam
crosses the meeting inside the other wall, the cut in that wall runs to a vertex made at the
joint and on from it. Walls tangent to each other through the vertex (a cylinder touching a block's side along a
line) keep the one vertex: their offsets meet in one point. Parallel walls that stop just short of
each other meet the moved face in no point; where their axes differ by a rounding, the reach
proves that within a ball that must hold the extended face (`reach::corner_missed_near`).
What stands on the face past its moved edge keeps an underside on the face's surface, as a boss
over a drafted side does. Not so a round whose rail the face's moved outer edge crosses: it is tangent to the
face there, so over such an underside it would thin to nothing along the rail. The moved face would
have to run on and cut it, which the unmerged operation does not do, and the move is refused
(`LoopCrossing::RoundPastEdge`, `round_at_crossing`; solidcraft#38858). A round on a boss whose
sharp sides the edge crosses stays with the boss, and a hole widened under a round keeps the round
whole.

**Loops that come to touch.** A side drafted until its edge with the top touches a hole's rim
leaves the top with two loops that touch at one point, T. The hole's wall and the drafted side
meet in an ellipse that touches the top's plane at T from beyond it: under the top the two walls
stay apart, and solid remains on both sides of T, so the right body has the top as one loop
through T twice. In the top's plane the edge and the rim are tangent only within rounding, and
the intersection of their trims finds one touch or two crossings far apart for the hair between
them (`2√(2rδ)`, as for a line a hair inside a circle, [booleans.md](booleans.md) §6); the
walls are the same in both. So the walls decide, before the contacts are told
apart (`touches_of_parting_walls`, `offset_executive/crossing_loops.rs`): for a plane face whose
two walls are a plane and a cylinder, each on its own equation, the heights of the walls'
meeting over the face are `A ± ρ|u|` in closed form (`quadric::plane_cylinder_rise`), enclosed
in rounded interval arithmetic, and where the least of them is not proved under the face by
more than the rounding of the walls (`walls_meet_beyond_face`, `reach.rs`: the rounding two
copies of one geometry differ by, read by `within_contact_tol` at a tolerance of zero, times
`|u|`, by which the walls' lean turns a hair between the rims into a dip under the face) and
its enclosure reaches no farther under the face than the contact tolerance, the contacts of the
two edges are one touch at their middle, where the edges pass within the face's tolerance of
each other.
Both loops are cut there, each stretch that ends at the touch goes on along the other loop, and
each wall's edge is split at it (`split_walls_at_crossings`); no wall is cut. A meeting proved
to dip under the face passes through the body, however little, and its walls are cut along it
as above. Walls that are tangent (a plane
along the cylinder's axis, within the angle for parallel directions) meet along a line and stay
refused (`OffsetFailure::WallsTouch`), and so does a touch at a vertex of either loop (a hole's
seam), or between walls of any other kinds. Where the trims' intersection finds no contact at
the face's tolerance, nothing is joined: the loops stay two, or, where they come within the
body's own larger tolerance of each other, the face is refused as before.

**A wall moved through a side.** A bore's wall moved sideways until it breaks through a side of
the block leaves a slot. On the top and on the bottom the moved rim crosses the side's edge twice,
but the two walls do not meet in a curve from one crossing of the top to the other: they meet
along two lines that run from the top's crossings down to the bottom's. The walk along the
meeting (`cut_passing_walls`) then leaves both walls at a crossing of the other face, and the
meeting from the top's second crossing leaves them at that face's other crossing. Each wall is cut
along both lines and its part between them beyond the other wall goes, as for a lens; the lens on
the other face, whose crossings are the two far ends, finds its walls cut already and is only
rebuilt, whichever of the two faces is resolved first.
A rim that only just breaks through crosses the side's edge at a small angle (3.6° for a rim 0.01
past the side), where the crossing found in UV space within the UV tolerance lies up to 1.5e-5
along the edge from the meeting's end. In a local operation each crossing of two loops is
therefore polished to the two edge curves' intersection near it, so that the walk starts within
the body's tolerance.

**A wall the moved face passes** (solidcraft#18252). A notch through a side's rim, the side
drafted: leaning in, the drafted side passes inside the notch's wall near the top (a cone or
cylinder inside its 8.8 from the axis there), leaning out it passes outside it; the vertex where
the side, the top and the wall met has no image, and the right body drops the notch's edges on the
top and cuts the wall back to a curve that closes where the wall touches the drafted side (or
deletes it, or closes it inside the top). That is a change of topology at a vertex that vanishes,
not a crossing of the moved face's loops, so `cut_passing_walls` does not reach it, and the local
operation refuses it before anything changes, naming the moved face and the wall
(`OffsetFailure::SideMissesFace`): from the edge where two parallel cones or cylinders are proved
apart near its end (`quadric::apart_near`), and from the corner where the line of a moved plane
and a kept plane misses a kept cone or cylinder that crossed the old plane there, the moved plane
proved apart from it near the vertex (`quadric::plane_apart_near`, `reach.rs`
`corner_passes_wall`). Building these bodies is open.

**A chamfer the drafted wall passes** (solidcraft#40939). A hole r 5 with a chamfer of 2 at its
mouth, its wall drafted to a radius over 7 there, leaves nothing of the chamfer. `passed_features`
takes such a face off first and drafts the wall after, but only where the face is proved wholly
past the new wall. `reach::beyond_surface` reads the face's box, whose corners lie outside a round
face (at 9.9 from the axis for a rim of radius 7), so it took a chamfer only once the hole was
wider than that box. `reach::coaxial_face_beyond` compares the two radii instead: on a common axis
both are linear along it, so the face is past the wall when it is at both ends of its height. Axes
that differ add their distance over the face to the margin. Taking the face off runs the wall's
surface on well past the wall, and a peg drafted narrower would close to a point out there; the
surface is then cut back to the face before the draft.

**A recess the moved face leaves behind** (`a_cones_top_rises_past_its_rim_notch` in
`solidcore-ops`' `offset/tests.rs`). A round notch down through the rim
between a cone's end and its side, the end raised: the side draws in, and past the height where
the end's circle and the notch's part, the end is a whole disc again and the notch a hole in the side
with one closed edge. The corners of the end, the side and the notch's wall have no image there.
`offset_executive/left_recess.rs` decides this before any reach is taken, from the exact circles in
the old plane and the new one (they cross in the first and lie apart in the second by more than the
tolerance), then rebuilds the side, the end and the notch's wall round the closed curve in which the
side and the wall meet. It is the mirror of a recess the move covers
(`offset_executive/covered_recess.rs`). Anything else at such a corner keeps
the refusal that names how far the face can go (`OffsetRefusal::PastSide`): circles that touch, a
notch whose floor the side cuts through, a side or a wall on another surface, and another face that
ends the rim (a flat down the side) unless it is proved clear of the hole and the raised rim still
reaches it (`a_notched_cones_top_beside_a_flat_rises_or_names_the_room`), or a corner of the end
between a flat and a notch it cuts into that the side cuts off on the way. Two faces the cone's
seam splits its side into count as one side; where the split runs through the notch they are joined
first, on the cone turned clear of both (`join_recessed_sides` in `topology/brep/local_operation.rs`).
A move that takes this path and does not come out sound is made again without it, so the refusal is
the same one.

**A given surface's side.** A face's new surface is turned to face the way its old one did by
comparing the two normals. Upstream reads the new normal at the middle of the new surface's
domain; for a full cylinder given to a round that point is across the axis, where the normal
opposes the old round's though both face out, and the round came back inside out. The new normal
is read where the new surface passes nearest the old face's middle (the domain middle when that
drop fails or there is no normal at the nearest point, as at a cone's apex). An old and a new
cylinder (analytic, or a cone of semi-angle 0) are compared without a shared point, by whether each
normal points away from its own axis: once a bore moves sideways toward the old face's middle by
more than its radius, that middle lies across the new axis and the normal at the nearest point
opposes the old one though both face their axes. Where that sign is not clear (its product with the
radial offset under half the radius) or a point does not evaluate, the nearest-point rule decides.

**A full turn given a coaxial cone or cylinder.** A moved face's UV loops are
copied onto the surface it takes, so they keep the old surface's parameters. A cylinder's sweep
parameter is its arc length, of period `2π r`: a side of radius 1 copied onto a coaxial cylinder
of radius 1.5 runs two thirds of the way round, and its seam's two lines lift to two rulings, so
the seam has no edge (`keeps_seams` refuses it as `OffsetFailure::SeamOpened`). A face that meets
itself across its seam, on a bare cone or cylinder, given a bare coaxial one of its semi-angle
(another radius), takes its own surface offset onto the given one instead
(`coaxial_cone_on_own_parameters`): `Cone::create_offset_surface` keeps the net's knots and
weights, so each parameter lands at its own angle and the loops and the seam lift whole. The
offset is taken only where its net, cut to the face's domain, is proved within the body's
tolerance of the given cone's equation (`implicit::off_surface_bound`), and for a cone on its own
nappe (`implicit::cone_radius_floor`). A cone of another semi-angle is no offset of the face's
surface and stays refused. A face that does not meet itself keeps its given surface: its edges
are made again by the mitre, which gives them UV curves from their mates.

The partial-round case is covered by
`tangent_edges_a_round_given_a_wider_coaxial_cylinder_meets_its_sides_on_the_corner_side`
in `solidcore-offset`'s `topology/brep/local_operation.rs` tests. It gives a 10 mm cube's
r 2 round coaxial cylinders of r 2.3 and r 2.05 through `local_operation`, with both
default and all fix sets, and checks a manifold solid against the closed-form volume
`10 (96 + A)`, where `A` is the area of the corner square inside the new circle.

**Moving faces** (`offset/offset_faces.rs`, `OffsetFacesExecutive`): the tangent blends on the
named faces are taken off, the faces moved by a local operation onto their offset surfaces, and the
blends put back (`take_off`, `move_faces`, `reblend`); refusals are `OffsetFacesRefusal`. A blend goes
back on the edges its removal made. Its two faces can also meet along an edge it was never on (a notch
cuts a rim into two stretches, one of them rounded): that edge, known by its curve from before the
removal, stays sharp (`sharp_edges_of`, solidcraft#38796), and a blend that ends part way along such
an edge is refused. The edge a round hides can also lie past the end of a face's surface: a round
at the foot of a wall that rolls onto the wall's own round, with no flat between them, hides where the
ground, carried on under it, meets that round's cylinder further down. That cylinder is then carried on
round its axis to the edge, as the same cylinder, and the round taken off exactly
(`FilletRemoval::set_continue_cylinders`). Ground that passes the cylinder without meeting it leaves no
such edge, and the move is refused. So is one after which the round, put back, touches that cylinder past
where it ended before (`refuse_past_carried_ends`), whether the cylinder was carried on by
`set_continue_cylinders`, by `FeatureExecutive` defeature on a pocket, or past a partial cylinder's
equator during the move (`CylinderEnd::at_equator`, tested in
`a_pocket_wall_moved_past_touching_rounds_is_refused_without_undercut`): the two rounds no longer
meet there, and the wall between them would have to come back. A named
face that is itself a clean round (a fillet of circular section and constant radius between two
faces that meet at an angle, as `IdentifyFillet` finds it, that can be taken off and put back) is not
moved: it is taken off and put back at a new radius, `r − d` where its outward normals point away
from its section's centre (a round on a convex edge) and `r + d` where they point at it (a fillet in
a concave one), so it stays tangent to the two faces and its axis moves (`picked_rounds`). The face
moves the way it is dragged: moving it out never takes material off. Moved onto its offset surface
instead it would keep its axis and reach neither face moved in, and pass through both moved out. The
rounds that meet it at its ends come off and go back with it at their own sizes, as a mitred group
does (`with_rounds_at_their_ends`). Every other named face moves as a face, a blend that is no clean
round too (of constant chord, a variable radius, a section of higher continuity or no circle, rails
in pieces, too small to put back, or one `IdentifyFillet` cannot read). So does a clean round named
with both faces it rolls on, as an outside shell names every wall: the offsets of the two faces and of
the round are tangent again, the round's on its own axis at the radius `r ± d`.

![Left: a section across a convex edge with the sharp corner C. A round of radius r about its axis is tangent to the top and the side; the round of radius r − d, for a move d out of the body, about an axis nearer C along the bisector is tangent to both too; the offset by d about the old axis, dashed, crosses the top and the side. The middles M and M' of the two rounds lie on the bisector, M' nearer C, moved out of the body. Right: one end of the round seen from above. The edge where the picked round meets the round beside it, a mitre before, is redrawn after the radius changes, the top's edge moves out towards the side, and between the heights where the two rounds leave their sides the side under the picked round meets the round beside it.](offset-and-shell/round-radius.svg)

*Figure 5. Look at the axis: the round of radius r − d is tangent to the top and the side only
because its axis moves along the bisector; and at the end, the edge both rounds share changes,
which is why the round beside it comes off and goes back too.*

On a right-angled edge the round of radius `ρ` has its axis `ρ√2` from the sharp corner along the
bisector and its middle `(√2 − 1) ρ` from it, so the new radius moves the axis by `d√2` and the
middle by `(√2 − 1) d`. For `d > 0` the middle of a convex round (`ρ = r − d`) moves towards the
corner and that of a concave one (`ρ = r + d`) away from it: out of the material both times, with
the direction of the move, as the offset surface would move it, by `(√2 − 1) d` where the offset
surface moves it by `d`. Where the two faces meet at the angle `α` on the round's side, the middle
moves `(1 / sin(α/2) − 1) d`.

A flat face moved straight out or in with a slot or a notch through the fillet in its inside corner
(solidcraft#38382) moves as one with the pieces of fillet beside it (`offset_faces/slide.rs`): the
removal cannot make the cut's walls shrink to the sharp corner, and nothing has to come off. The
topology stays, the edges and vertices of those faces move with them, and the walls between them and
the rest are continued or trimmed. Only planes and cylinders parallel to the move may stand near the
space swept, which is then empty for a move out and all material for a move in; anything else there
leaves the move to the local operation, as before. Near is read off boxes along x, y and z, and
where those overlap off boxes along the move and the flat's longest straight edge, so a part that is
turned takes its cut fillets along as an upright one does.

"Moved no face" is decided face by face against the new surfaces. A new surface is bounded to the
extent of the face it was offset from, and a face the move grew reaches past it. An analytic one is
measured by its implicit equation at nine points of the face, and any other kind but an implicit
offset by dropping those nine points onto it: sampled tests. An implicit offset is decided by a
proof (`lies_on_offset`): the face's surface must be the net of an offset sheet of the same distance
(the definition it keeps), and over the box its domain shares with the offset's base the net must be
within the tolerance of `S + d n` at every parameter, by the certificate the sheet's stored bound is
proved with (§3.1). The net stands on the base's exact extension, which keeps the base's parameters,
so its part over the base's own domain is a net of the new surface itself; past that domain the new
surface does not exist and nothing is compared.
Where every moved face is a plane and a plane face beside one of them, bounded by lines, has each
vertex on the moved plane or on one parallel plane short of the move, its edges on the moved plane
edges of moved faces and its other edges not (a chamfer between a pocket's floor and its wall, the
floor raised past the chamfer's height), that face closes to nothing on the way. Moved in one step it
would be carried past its far edges and turned inside out, so the faces move to where it closes
first, the closed face is squeezed out there (§5.2, the loop gaps), and the faces move the rest of
the way on the body without it: one event at a time, as a straight skeleton's wavefront passes its
events [14]. Before each pass the next event is found again (`first_closing`, `offset_faces.rs`).
A face across one of its far edges that lies in the moved plane at that height (a pocket's top,
the floor raised to it) is not such an event: there the moved face meets a face that stays, and
the move keeps one step. Nor is any closing at or beyond the height where another moved face meets
a face that stays (a step's lower top raised with the floor reaches the upper top as the chamfer
closes): moved there first, the two tops would merge and the next pass would carry the upper top
on.

**A chamfer that ends on the moved face** (`chamfers_ending_on`, `offset_faces.rs`). A chamfer that
holds its setback along an edge whose angle changes (the rim of a hole in a slope) lies on a net
fitted between its two ends. Its definition holds at each station of its edge, and past its end there
is no edge to go by: carried on, the net runs on straight and leaves the size it was made to. So
where a flat face it ends on, and does not roll on, moves away from it, and no other blend follows
the face, the chamfer is taken off, the sharp edge grows with the faces beside it, and the chamfer
is put back at the setback its definition states, not one measured off its face. Its supports are
told by its edges' distance to the definition's supports. Each face put back must hold that setback
again (`held_setback`); where it does not, or the chamfer does not come off or go back, the move is
made with the net carried on, as before. A move towards the chamfer trims it, which needs none of
this, and takes it off only where the trim is refused. Two setbacks that differ, or a distance and
an angle, are not taken off yet.

**A hole the moved face's wall passes through** (#24675). A cone's top raised with a hole in it
or in its round: the narrowing wall reaches inside the hole on the way, so the hole's rim and the
top's outer rim cross (`LoopCrossing::Unmerged`), or the put-back round no longer finds its edge.
The part as modelled, the move made before the hole was drilled, is built instead: the rounds
taken off, the hole filled (its mouth capped with the plane, the cap run into it), the faces
moved and the rounds put back, and the hole drilled again along its own wall from its floor up
past the plane's new place (`offset_faces/holes.rs`). Only a plain hole (one cylinder wall about
an axis along the plane's normal, one flat floor), none of whose own faces moves (drilled again it
would stand as it was, `a_blind_hole_moved_with_its_plate_is_not_drilled_again_as_it_was`), and only
after the move as it stands refuses; that failing too, the first refusal stands.

**A hole the moved faces fill.** Faces moved out by d fill every hole and pocket among them that is
no wider than 2d: the walls meet, and a bore of radius r ≤ d has no offset surface. The local
operation keeps every face, so it refuses. The hole is taken off first and the faces that are left
are moved (`offset/filled_holes.rs`, `fill_narrow_holes`); an outside shell of a plate with a screw
hole narrower than twice its wall is built so. With B the body, H the hole and Bd the body grown by
d, (B ∪ H)d = Bd where every point of H is within d of the hole's sides and H leaves the body only
through its mouths. That is proved, not measured on the result: the hole is the faces reached
across edges that are not convex, it opens only through inner loops of parallel planes and lies on
the body's side of each, and it is either round about their normal with no vertex further than d
from the axis, or between two planes square to them no more than 2d apart. All its faces move, and
so does a face it opens on. A bore through a counterbore's floor goes first, then the counterbore.
Only after the move as it stands refuses; anything not proved leaves that refusal
(`a_hole_narrower_than_twice_the_move_is_filled`).

**A round that a hole cuts through** (tangency-labs/solidcraft#41611). A hole near a rounded corner
can open the round from side to side, or take the whole line where it touches the moved face. No
piece of the round then rolls on two faces, so none is found as a blend that follows, and the move
left the round behind. `offset_faces/cut_rounds.rs` looks for such a round: a face beside the wall of
a hole, on a cylinder that touches the moved plane and another plane near it, on the side where the
two meet. The move is then made on the part with the hole filled, and the hole drilled again where it
was (`offset_faces/through_holes.rs`). To fill it, an edge the hole cut in two is joined by the line
or the arc it lies on. A contact line the hole took is laid again as a ruling of the cylinder, from
one end face to the other. The filled part drilled again must be the part as it was. Where the hole
cannot be filled so (its rim runs into another round, or a leaning hole through a slanted face), the
move is refused and the part stays as it was. Two cases still leave the round where it was: a cut
that is no round hole, and a hole that leaves a strip of the moved side beside the round, which is
then a face of its own.

**A round that rests on an edge** (tangency-labs/solidcraft#42589). At a wall's foot, on a ledge
narrower than the ball, the round is tangent to the wall alone and ends on the ledge's edge
(`generic-blend.md`), so it is no blend that follows, and the move left it as it was, or cut or
carried it on. Where the ball sits hangs on the wall, on the ledge and on the face past the edge.
`offset_faces/edge_rests.rs` finds such a face from its definition (a support that has shrunk to a
curve) or, a straight round being stored as its cylinder, from its shape: a concave cylinder or
torus that is tangent to a wall and ends along its length on a sharp edge, and lies on no floor. An
arc somebody drew there looks the same, so `rounds_left_on_edges` only names the faces, and the
application, which knows that a fillet made one, refuses the move before it starts. A turn about the
edge itself leaves the ball where it is. Test: `offset_side_beside_foot_round.rs`.

**Drafts** (`offset/draft.rs`, `draft_surface`): a plane not square to the pull turns about its
line on the neutral plane until its angle with the pull is its own lean plus the draft angle (a
side parallel to the pull ends at the draft angle); a cone or cylinder about the
pull moves each control point radially, keeping its parameters. The hinge, the lean and a cone's
sense are proved in rounded interval arithmetic or refused (`DraftRefusal`). The result is a plane
or cone with a `DraftDefinition` (bound 0, re-certified by `lies_on`), applied by the local
operation (`solidcore-ops/src/offset.rs`, `draft`). The tangent blends on the drafted faces follow
them as they follow moved faces (`OffsetFacesExecutive::move_onto`): taken off, the faces drafted,
put back at their sizes. A blend rolled on the old surface cannot be extended to meet the drafted
one: a round of a cylinder's rim lies off the cone the side drafts to, and leaning in, the cone
passes inside the round's torus, so there is no meeting to bound. With no blend to follow, the
draft is the local operation alone. A boss or pad standing on a face that stays, across the
contact line of such a round (a boss on a block's rounded top edge, the sides drafted), splits
that contact line in pieces; it comes off first, its footprint capped with the top's plane, and
goes back on where it was once the round has followed the sides (#24990): the body as drafted
first, rounded after and the boss joined on. A moved face's feature (Offset Face, #22810) comes
off the same way, its underside moved with the face. So does a feature standing wholly on the
face that stays that the round, put back beside the drafted face, will reach (#25310: the sides
lean in under a boss near the rim): reached where a point of its foot has the ball of the round's
radius, touching the face there from inside, within that radius of the drafted surface, checked
along the foot's curves with a certified bound on a plane, cylinder or cone (the distance to one
changes no faster than the point moves). Beside a drafted surface of another kind, or another
kind of blend, every such feature comes off. A feature that fails to come off or go back on
leaves the draft as it was without it (the body rolled back), never a new refusal.

**A complete radial wall drafted inward.** Where the one drafted face is a whole cylinder or cone
about the pull (its UV box's four sides its whole boundary, bare planes across both rims, one
material region and no cavity), the draft removes the set W = { r_new(z) ≤ ρ ≤ r_old(z) } over
the wall's slab by the boolean difference B − W [5] (`contract_complete_cone`,
`topology/brep/local_operation.rs`). The drafted cone must be the old one's axis and slab to the
body's tolerance (`coaxial_slab`: the axes' offset and tilt over the slab, the seams' twist, the
drafted net's end rows on the old end planes), both radii positive and r_new nowhere past r_old;
both are affine in height, so their ends decide. An end where r_new is below r_old by more than the
tolerance gets an annular cap drawn on the old end plane, in the old frame; the other end is the
hinge. The boolean cuts every wall W passes through, so holes or pockets the drafted side reaches
break out through it, where the local operation's offset faces would cross loops it cannot
resolve (`LoopCrossing::Unmerged`, `offset_executive/crossing_loops.rs`). Only the static entry
point (`local_operation_simple`) takes this path; a partial wall, a plane, or a draft that moves a
wall outward still goes through the local operation.

**A face the drafted faces close off** (#32349). A shelled box's outer sides drafted to lean in as
far as its inner walls at the top: the top of the walls, trimmed by the drafted planes, shrinks
until its outer loop meets its inner loop (the local operation refuses the walls as touching,
`OffsetFailure::WallsTouch`) and, past the inner walls, crosses to the inside of it (the face comes
out inside out, the check's loop nesting test). The right body has no top there: the walls end
where the drafted sides cut them, below it, a change of topology the local operation, which only
extends and trims the faces around the drafted ones, does not make. The part as modelled, drafted
before the cavity was cut, is built instead: the pocket filled (its faces taken off and the face
it opens on run on across its mouth), the faces drafted, and the pocket cut again by the prism of
its floor's loop along the face's normal, from the floor up past the face's plane
(`offset_faces/pockets.rs`). With O the filled body, P the pocket and W what the draft takes away
or adds (bounded by the drafted faces and their neighbours, which B and O share but for the face
P opens on, whose plane is the same), (O − W) − P = B − W, and (O ∪ W) − P = B ∪ W since W lies
outside O. Only a plain pocket (walls that are planes or cylinders along the face's normal to the
tolerance over the depth, one flat floor parallel to the face, the pocket touching no other face,
not even at a vertex, and no face of the body over its mouth within the prism's reach), and only
after the draft as it stands refuses; the cut must take material and no more than the pocket
holds. That failing too, the first refusal stands. A wall left within twice the tolerance of the
drafted side at the top is still refused: the cut's merge fails there.

**A draft into another shell.** A cone or cylinder drafted about the pull sweeps, at each height h
above its hinge circle, the points whose ψ = atan t − atan((ρ − r0) / h) lies between 0 and the
lean (`largest_clear_angle`, `offset/draft.rs`). A cavity's wall (or another lump) bounded by cones,
cylinders and planes about the same axis, on one side of the neutral plane and within the face's
heights, is first reached at a vertex, so the least |ψ| of its vertices is the largest angle that
keeps a wall. A draft at or past it is refused before the local operation as
`OffsetFailure::DraftClosesWall` naming that angle (ops' `OffsetRefusal::DraftClosesWall`), in
place of a body whose faces cross. "About the same axis" holds to the body's tolerance over the shell's
extent; a shell of another kind, or one holding a face the same call drafts, is left to the local
operation's check.

A bore's wall can be cut into arcs by round holes that stand on its rim, parallel to it. While the
moved wall still crosses the holes, the local operation trims them to it. Moved past them, it meets
them nowhere: the edges between them vanish, and the local operation, which keeps every edge, is
refused. The arcs, all moved together, then move by one ring between the two radii
(`local_operation::cut_cylinder_wall`). The ring is taken away where the move removes material. Where
it adds material, the holes are first cut from the ring, so they go on through what is added. The
same holds for a boss with such holes on its rim. Where the wall's seam stands in an arc, the arc is
two faces, and both have to be picked. The general move is always tried first. Tests:
`offset/tests.rs` `a_wall_cut_by_holes_on_its_rim_moves_past_them` and
`a_wall_cut_by_holes_and_split_by_its_seam_moves_past_the_holes`.

## 7. Shell and thicken

A shell is the solid offset [5] combined with the original by a boolean [6].
`OffsetExecutive::shell_brep` (`offset_executive/p2.rs`) is that offset followed by a boolean or a
stitch:

1. **Guard.** `check_shell_radius` refuses |d| < 2 × the input's tolerance.
2. **Offset.** `run_shell_offset` offsets every face but the open ones (`shell_faces`, copied
   unmoved) into a new body.
3. **Implicit offsets** are replaced by nets (§3.2), certified within the input's tolerance at
   every parameter.
4. **A sheet** (the input is no manifold solid, `create_offset_solid`) is merged with the offset
   and stitched: from a tenth of the input's tolerance, ×10 per pass, at most four passes and never
   past |d| / 2. With `merge_sheet_side_walls` the side walls of a thickened sheet's coplanar edges
   become one face.
   Where a crease ends partway along a straight rim (a wall on a part of a floor's side), the
   triangle that closes the wall's end (`cap_vertex_gaps`) bounds the solid outside the corner.
   Inside it lies in the floor's material and is left with a free edge. If the stitch leaves
   the shell open, `take_out_walls_inside` takes such faces out (a face with a free edge has the
   same region on both its sides) and stitches again.
   Where a face ends lower than its neighbour at a crease and its rim rises away from it, the side
   walls of the two rims and the triangle in the mitre enclose a small space over the crease's end.
   The offset is still open there, so `do_extended_offset` leaves it as it is, and once the sheet is
   on, `spaces_the_sheet_grows_into` names the wall: the regions on the sheet's thickened side and
   such corner spaces. Where any other space is closed (walls that meet over a hollow), the sheet
   is refused.
5. **A solid** goes to `shell_difference`: an inset is the input minus the offset, an outset the
   offset minus the input, by the manifold boolean configured with the input's tolerance and 20°
   (`configure_operands`).

**An inside round below the fillet limit.** In an open inward shell, a convex
round of radius r between two walls inset by t leaves an inside radius r − t. When this
is positive but below the fillet builder's minimum (`is_radius_supported`, eight body
tolerances), `sharpen_inside_rounds` in `offset/offset_faces.rs` can meet the walls at a
sharp edge. This changes the inside shape. The outer round keeps its original radius.
The shell says so: `SimpleShell::sharp_inside` gives each such outer round a point on it (none
where none is found), r − t and the minimum, for the attempt whose body is returned
(`ShellNotes` carries it to the caller). A round with r ≤ t, to the rounding of the two
numbers, is not named: its inside corner is sharp in any shell
(`a_shell_names_the_rounds_whose_inside_corner_it_left_sharp`,
`a_shell_made_on_a_retry_names_its_sharp_inside_corner_once`, `solidcore-ops/src/offset/tests.rs`).

The radius comes from a cylinder or an exact round with a line or circle spine. Both
tangent supports must move and give straight lines in section. A line spine needs
planes. A circle spine can also use coaxial cylinders or cones. For a turn a, the contact on either
wall lies (r − t) tan(a / 2) from the sharp edge. Enclose the cosine of the turn from
the cylinder's angular domain or the circular generator's quadratic Bézier weights.
The bound 2r cos(a) ≥ −tol limits the extension to the residual radius plus the
body's tolerance. The faces
around the selected rounds must admit exact extension (`grows_exactly`). Before the
offset, `delete_fillet_faces` removes adjoining sections together on a private copy
for the cavity. Every selected opening must survive. The ordinary offset collapse
test still handles individual rounds at r ≤ t.

**An edge that ends at a seam, beside a collapsed round.** Where the opening's rim has a notch,
an edge of the notch can end where the side's seam meets the rim, and the inset can move the two
apart. `periodic_boundary_end` decides whether the seam still ends the edge there. It cuts the
candidate for the edge's offset curve with the offsets of the faces beyond the seam and at the
edge's other end. Such a face can be a bottom round of radius r ≤ t. It collapsed, so it has no
offset. The one face behind it has, and the side's inset is mated with that one across the
round (`support_beyond`). Where no single face is found behind it, the shell is refused.

**A collapsed round whole round an axis.** A cup's bottom round of radius r ≤ t has
no inset, and the insets of the side and the bottom are mated across it, rail to rail.
Each rail is a circle, cut where a seam ends on it: the round's own seam cuts both, and the
side's seam cuts only the side's rail. They cut it at one place until the side's seam is
turned clear of a notch. Then one rail has two arcs and the other one, so no arc
has a single opposite. `pair_ring_rounds` (`p2.rs`) then cuts both rails at the same angles
and pairs their arcs, as is done for a chamfer's band (`band_pairs`). It does so for a round
that is a torus, tangent to two planes, cylinders, cones or spheres about its axis
(`eliminated_strip::ring_round`). A round beside the opening's face is not paired, and
with more than one arc on a rail the shell is refused there.

**A collapsed rim on a collapsing round.** A section of a cap's rim can run
along a round that also disappears in the inset. The ordinary collapse mating
then finds no surviving face opposite the cap along that section's rails.
When the rim is the single loop of a plane cap, its four-sided convex circular
sections form a closed chain, and each radius is within the wall, the shell can
remove the chain on its cavity copy. It compares the stored analytic supports
with the current neighbours and proves the full rail contacts. The chain edit
joins the cap and its supports along their sharp intersections. If that
replacement cannot be constructed, the cavity uses the original source.
After a replacement, the offset mates across the collapsed support rounds as
usual.

In the section plane, take the rolling circle's centre as the origin. Its two
support lines have unit outward normals n₀ and n₁ and stand at distance r.
A unit normal n along the arc is a nonnegative combination αn₀ + βn₁, with
α + β ≥ 1. The two inset support lines bound n · x by
(α + β)(r − t) ≤ r − t at t ≥ r, so the inset tangent to the circular
section cannot cut farther into the cavity. A circular spine turns that same
section around the common axis. The shell difference still uses the original
rounded solid as its outer operand.

When a sealed planar inset has a short edge within the combined tolerances of the edge and its
ends, the piecewise merge can identify two corners on opposite sides of the cavity.
`piecewise_merge` stitches the inset directly if it has one planar patch per original face. It
builds any missing UV trims on a private copy of the inset. Lifting the straight UV trims onto
each plane gives a boundary hull.
Each pair is disjoint at the body's tolerance or has one matching mated edge on the intersection
to rounding, with the rest of each loop clear of it. The stitch uses the certified copy and keeps
the established edge ends when their separation exceeds its stitch tolerance.

**A cut beside an open dome** (`offset_executive/reach/opening_sides.rs`). Where a wall's offset
runs straight on into an open face and ends there along a curve C (§5.2), the open face's other
edges may come nearer the tangent edge than C is. A capsule's dome with a flat cut down its side has
the flat's arc, and the rim was cut off flat where the dome begins. Such an edge is no hindrance
where the face N beyond it is a wall: the cavity ends on N's inset N', and the part of C inside N'
lies a wall away from N, so on the open face. The edge is mated where N' cuts C off as N cuts off the
tangent edge. Proved in rounded interval arithmetic: some of C lies inside the insets beyond both
ends; followed from there past each end, over the pieces a seam splits the edge into and on round its
circle, C leaves that end's inset first; the open face's seam does not run across C there, and its
pole lies inside; and every other wall beside the open face is clear of both insets. An open face's
tangent edges are all mated or all bridged
(`a_capsule_with_a_flat_side_keeps_the_dome_up_to_the_inner_wall`, `solidcore-ops/src/offset/tests.rs`).
Where a cut keeps the proof from holding (a dome cut off below C, one only nicked at its foot, one
whose flat's inset has passed the pole, a hole down through the dome beside C), the bridge is noted
(`FlatRims`) and the shell made again without the cut (`broken_pocket.rs`,
`shell_keeping_the_dome`): the cut is filled, the filled body shelled, and the cut, grown by the
wall, taken out of that hollow. It stands where the body less the cut is the body again, by
volume, the wall is kept everywhere, and more is left than with the bridge. Where the grown cut
takes all of the hollow, the shell is refused and says that (`ShellCutsTakeHollow`). Anything that
can't be made so stays bridged
(`a_cut_capsule_that_does_not_hold_the_inner_walls_meeting_keeps_its_rim`,
`a_dome_beside_a_hole_keeps_its_rim`, `a_hole_whose_wall_takes_the_whole_hollow_is_told_so`,
`solidcore-ops/src/offset/tests.rs`).

**An opening the body passes through** (`offset_executive/past_opening.rs`). The open faces
lie on one plane P, the body reaches past P only in faces that pass through it (or lie on the
surface of one that does, the piece a seam splits off), and a concave edge E on the body's
side of P, parallel to P, is the side towards P of a plane face N1, where it meets a face N2 on a plane, cone
or cylinder whose material hides the line of N1 and P (a cylinder joined across the end
wall of a notch and lying through the opening's plane). From some wall on, N1's inset between E and P
lies wholly outside N2's inset: the cavity has no edge for E, N1's inset ends on P along an
edge with the opening that the input does not have, and N2's inset closes round beyond P. An
offset that keeps each face's loops puts E's offset beyond P and was refused as no manifold
solid. The event is decided before anything is offset: the box of E's hull points moved onto
N1's inset and of their drops along that inset onto P is proved past N2's inset surface, on
its implicit equation in rounded interval arithmetic (`reach::beyond_surface`). For a wall
x = 25 beside a cylinder of radius 3.75 about (x, z) = (27.5, −2.5) over an opening at z = 0
that is from a wall of 1/8, where (2.5 + d)² + 2.5² passes (3.75 − d)². The source of the
inner offset is then cut at P and each side inset as a body of its own, open on P, its seams
first turned clear of the features on its rims and its seam splits joined (`side_cavity`, as
the retry below turns the whole body's): the cut gives a side rims on P the whole body does not
have. Each side lies on one side of its opening, so an inset face that passes P is cut there by the merge
(§5.2) and its part beyond bounds no region. The two cavities are united, their faces on P
meeting and going, and the difference takes the input as it is
(`crossed_cylinders_shell_past_the_wall_where_their_edge_dips_below_the_open_face`,
`solidcore-ops/src/offset/tests.rs`). The construction declines, and the ordinary offset
runs, where another face of the body lies wholly beyond P, where a side's inset is refused or
leaves no cavity, and where the united cavity keeps a face on P that faces the body's side:
the far side's cavity ending under material whose own inset left none there, a wall thinner
than the one asked for. From the wall at which N1's and N2's insets no longer meet at all
(5/8 in the example) the near side's inset is refused: its faces part along E, which is the
arrangement's job (§5.1).

**A hole across the rim whose wall reaches the side's** (`offset_executive/lost_bores.rs`). A
hole of radius r, its axis along the opening's plane P and a depth d below it, parts the plane
face there into the opening and a closed piece, the cap. Once the hole's offset (radius r + w)
reaches the inset of the body's side, the cap's inset has shrunk to a point or to nothing, and
the offset is refused, or closes with only a piece of the hole's wall. For a hole of radius 4 at
y = 12 in a bar of radius 20 that is from a wall of 2, where 12 + 4 + w = 20 - w. So where a hole
parts P, the cavity is first made apart from the caller. If it is nowhere nearer than w to the
body's outside (`wall_kept`), the ordinary offset runs. Otherwise two pieces are cut from it: the
step, all that lies past the hole's axis on the cap's side and nearer to P than w, and the
cylinder of radius r + w along the hole. No point of either belongs to the cavity: the way
straight up from the step, and towards the axis from the cylinder, leaves the body within w
through a wall that is not open. The result stands only where `wall_kept` then holds; if not, the
ordinary offset runs as before. A hole that leans against P, or ends in the body, is left to the
ordinary offset (`shell_keeps_the_wall_of_a_hole_at_the_rim_beside_a_second_hole`,
`solidcore-ops/src/offset/tests.rs`).

**An opening the wall covers** (`offset_executive/covered_opening.rs`). An open face O on a
plane P runs between a concave edge, with a face that stands on it, and a convex edge, with a
face that falls away from it: a pocket's floor that is only a rim round a recess with shallow
sides. The inset by `t` moves the wall's edge out of O by `t / sin α` and the recess' edge into
O by `t / sin β`, with α and β the angles of the two faces to P. Once the second passes the
first, O's loops cross in its inset, which was refused, or lost a lump of the hollow without a
refusal. The event is decided in closed form before anything is offset, for segments between
planes and for whole circles of cones and cylinders square to P (`outlines_pass`). The cavity is
then the union of two insets without it: the body's with O closed, in which no wall is thinner
than asked and which so lies in the cavity whatever is open, and that of the body's side of P
(the cut of `past_opening.rs`), open on P, which adds what the opening does. For a recess that
falls 4 over 238 beside a rim of 0.5 that is from a wall of 0.0085 on; a wall that covers the
whole rim leaves the cavity closed, as in a rib the wall fills
(`a_rim_narrower_than_the_wall_beside_a_shallow_recess_is_shelled`,
`solidcore-ops/tests/shell_narrow_faces.rs`). The construction declines, and the ordinary offset
runs, where a face beyond P that does not stand on O comes nearer to P than the wall: the second
inset does not know it and could leave less than the wall below it.

**A hollow that closes before it reaches an opening** (`offset_executive/closed_short.rs`). The
open face O is a disc on a plane P, and the face N round it is a sphere of radius R or a cone that
narrows towards P. N's inset ends `R - t` from the ball's centre, or in a tip that lies
`t / sin α` before the cone's own, α its semi-angle. Once that end lies on the body's side of P,
the hollow has no point on O, but an offset that keeps N's loops still gave its inset a rim there
and was refused. The event is decided from those two lengths, once the ordinary offset was refused
(many such cones build without this, and stay as they are). The body is then completed past O with the rest of the ball or the cone, and its inset is the cavity: past
P the completed body has no wall but N's own, whose inset ends below P. O stays whole, and the
hollow is closed unless another opening reaches it. The check that every opening is open
(`wall_room::opening_lost`) leaves out a face with this proof. The construction declines, and the
shell stays refused, where N's inset only touches P (no wall is left in that point) and where the
body reaches past P. So it stays where the inset lost the point it ends in (`wall_room::hollow_ends_at`):
the wall of a hole across the body can part that end from the rest of the hollow. Flat faces round O need none of this: their insets are mated across it
(`a_ball_opened_where_its_hollow_does_not_reach_is_shelled`,
`a_cone_opened_past_the_tip_of_its_hollow_is_shelled`,
`solidcore-ops/tests/shell_narrow_faces.rs`).

**A strip beside an opening that its inset runs backwards** (`eliminated_strip::beside_opening`).
A plane strip P has a reflex edge with an open face N2, which stays, and a convex edge with a face
N1, which is inset. From some wall on, P' meets N2's plane past N1', and the cavity built from it
cuts into the wall of N1. P is then left out where N1' meets the open face, and otherwise the shell
is refused. Nothing is wrong, though, where the cavity ends short of all of that. What is too much
is the wedge between N1', P' and N2, cut off by the insets of the faces at the strip's two ends:
six corners, each of three planes. Where all six lie less than the wall inside one outer side of
the body, or outside it, the wedge is in that side's wall and the cavity never reaches it
(`in_an_outer_wall`). The side is a plane face that is inset, has the whole body on its inner side
and no open face on its plane. The other faces do not matter, so N2 and the outer side may have any
number of edges (`a_block_open_at_the_side_of_a_slot_keeps_its_walls`,
`solidcore-ops/tests/shell_slots_meet.rs`).

**Holes in line whose offsets overlap.** Two slots of one width in line grow by the wall
w until, the bridge between them thinner than 2w, they overlap with their sides on one line: on
the face they open through, the two holes' loops run along one another the same way. The face is
bounded by the holes' union, whose boundary holds the shared stretch once: one hole's copy is
kept, the other's goes with the two ends inside one another (`SharedRuns::join`,
`offset_executive/crossing_loops.rs`), and the merge unites the walls behind them, which lie on
one surface. The bridge is solid. Only a merged offset does this; holes that run along one
another in opposite directions (a bridge of exactly 2w), or along the face's outer loop, are
refused (`WallContact::RunAlong`)
(`slotted_half_cylinder_shell_merges_overlapping_bridges`, `solidcore-ops/src/offset/tests.rs`).

**An inside edge whose insets part** (`offset_executive/parted_edges.rs`). A
pipe lying along a disc's rim and reaching r into it meets the rim in an inside edge. The mitre
there is where the pipe's inset cuts the rim's. From a wall of r/2 on the two insets have no curve
in common (at r/2 they touch), and the edge has no mitre. The points nearer than the wall to that
edge still lie in the ball of the wall's radius about it, so the hollow is bounded there by the
round that ball makes as it rolls along the edge, tangent to both insets: the same cap as an
offset without `extend_convex_edges` gives the edge. The shell is made with sharp mitres first. A mate
that finds no curve, or only a touch, at an inside edge between two walls notes it
(`Kernel::parted_edges`), and only a shell that is refused with such an edge is made again
with its insets tested along every inside edge (`insets_part`) and those that part closed so.
Every other edge keeps its sharp mitre, and a shell that builds without the rounds keeps its
result.

The round ends on two rails, one on each inset, level with the edge. The insets next to them are
extended and cut as beside a tangent edge. Where the disc's face lies less than a wall above the
edge, its inset has passed the rail on the rim's: the rim's inset is turned inside out between
the two, and goes. The inset of the disc's face is carried on past it, level with its own edge,
until it ends on the round (`extend_walls_across`, `offset_executive/crossing_loops.rs`).
Where the two fall on one line, nothing is left of the rim's inset between them, and both edges
go (`SharedRun::closes`).

The result stands only where it keeps its openings and the wall (`wall_room::opening_lost`,
`wall_room::wall_kept`), as any second try's does. A touch counts only where it is proved
along the whole curve (`query::seam_bound::seam_angle_enclosure`); an edge whose insets are not
shown to part keeps its mitre.
Tests: `a_pipe_bent_along_a_discs_rim_shells_with_a_wall_past_half_its_reach`,
`two_cylinders_side_by_side_shell_with_a_wall_past_half_their_overlap`
(`solidcore-ops/src/offset/tests.rs`). Not built: a disc's face that lies below the edge, within
the pipe, beside a closed end of the pipe. That is refused at thinner walls too.

**An open face split into pieces of one surface** (`offset_executive/open_splits.rs`). A wall's
offset that runs straight on into an open face is mated to the one open face beside it (§5.2). A
dome split into a band and a cap below the crossing did not hold it, and one split upright into
halves was refused. An edge between two open faces on one surface
(`Surface::same_analytic_surface`) bounds nothing in the cavity. So where a wall's crossing is
certified, the open faces on that surface that follow each other edge to edge are joined on the
private copy the cavity is made from (`run_shell_offset`), before anything is offset. The input
keeps its split, and so does the result. The pieces of a sphere are first given one seam, and the
joined sphere is placed about the wall's axis, so that no pole lies beside its rim. The joined
copy stands only where no wall loses a crossing it had and, where some lacked theirs, one gains
it; where each edge keeps to ten times the body's tolerance (or its own, if larger); and where the
joined face passes the trimming check. Otherwise the faces stay as they were. A shell
refused with the pieces joined, and with the seams turned clear, is made again with the pieces
joined before the seams are turned: turned on the pieces these stand elsewhere than on a dome never
split, and the joined face could be refused
(`a_pin_with_a_hole_across_and_its_dome_split_beside_the_middle_is_shelled`,
`crates/engine/tests/shell_opening_regressions.rs`). Refused so too, it is made with the pieces
apart
(`shell_brep_simple_reporting`): a block open at a round along one edge builds with the round in
two pieces and is refused with it in one, as the two walls' insets meet before either reaches the
opening (`a_block_open_at_a_split_round_shells_with_its_walls_cut_square`)
(`a_capsule_open_at_a_split_dome_keeps_the_dome_up_to_the_inner_wall`,
`solidcore-ops/src/offset/tests.rs`).

A sphere read back from a record can end a rounding short of its poles, and two pieces of a dome
split near a pole are not merged on it. Where a wall still lacks its crossing, they are joined on
that sphere made exact. And where seams and splits cut a dome's rim in four pieces or more, a piece
across from the one looked at, which it does not touch, is part of that rim and no edge in its way
(`rim_pieces`, `reach/opening.rs`). Both are asked for by a shell alone (`Kernel::whole_rims`). One
that is refused where either changed something is made again without them, and what comes of that is
the answer, its refusal too: the ways tried next in `thin_features.rs` hang on the reason
(`a_dome_split_upright_at_any_angle_keeps_its_rim`,
`a_bore_on_the_split_of_a_dome_is_shelled_as_with_its_halves_apart`,
`solidcore-ops/src/offset/tests.rs`).

`shell_brep_simple` (`offset_executive/p2.rs`), the entry every caller's shell goes through, first
turns the seam of each cone or cylinder face whose loops are a band and holes about its axis to
the middle of the widest angle the holes leave free (`offset/shell_seams.rs`): the offset keeps
each face's loops, so a hole whose offset grows past a seam its rim did not reach would cross an
edge nothing splits. One hole whose rim the boolean put through a vertex of the seam (its wall
within the tolerance of the seam line) is part of the seam's loop, touching it at that vertex;
where its rim's edges close up among themselves and meet the seam there only, the seam is
turned clear of it as of an inner loop. The faces the shell keeps get their seams back
afterwards. A turn stands only where the turned face passes the trimming check of its loops
(`check_face`): put back through such a touching hole, the seam runs within the rim's tolerance
along a short stretch, the seam's completion splits the rim at both its ends, and the piece
between, on the seam, gets its trim on the hole's side, so its loop jumps a period in UV; that
face keeps the turned seam. Where that shell
is refused, the shell is made again with more seams turned (#18285). A notch cut into such a
band's rim then counts as a hole: the rim's pieces are the loop's edges on one parallel (a circle
about the axis), and the seam is turned clear of every other edge of the loop and its vertices
(the notch), and of a point where two of the rim's pieces meet off the seam (a boss touching
the rim there), so that the seam's end stays on the rim. It does not move onto the notch's offset
floor, and it is not a vertex of the notch's edge, whose offset, on a frustum whose notch floor
lies inside it, ends just above the offset floor and breaks the merge of the offset faces. A
notch edge whose angles span half a turn or more about the face's axis (a frustum's side cutting
a notch's wall round 187° of it) is enclosed piece by piece. Before those turns, two faces on one cone that its seam splits apart (a
notch's wall crossing its own seam) are joined into one face on the surface turned clear of both:
one of them can be a sliver whose offset is empty. A joined face the shell keeps is split at its
seam again. Last, a sphere whose rims do not run round its axis (a ball halved by a block's side
that its axis runs along, both poles on the rim) is placed about the axis through its centre along
the face's area vector, which puts a plane rim on a parallel: the offset's rim no longer meets a
pole. This is done on a fresh copy, because a turn can run the sphere's seam across its face, pole to
pole, and split it in two. That sphere is not put back, and that shell is kept only where it passes
the full check. A shell made with the seam turned so keeps the poles on its rim, and stands only
where the one with the sphere placed is refused. After that, again on a fresh copy and kept only
where it passes the full check, comes a band between a hole's ring and a plane that cuts it at a
slant (a hole that widens into a taper until it breaks out through a leaning side wall, #36539):
its seam goes where the band is longest, since on the short side the offset of the seam vanishes
or turns round, and the vertex at which the boolean starts the ellipse is taken out. In a thick
wall the offsets of the ring and the ellipse cross, on either side of the seam; the face is cut
there like any other whose loop crosses itself, its seam being its own edge
(`offset_executive/crossing_loops.rs`). The second shell is the same solid as the first would be, and the first refusal stands where the
second is refused too. A face that is not such a band is left, and the reason is kept as
a value (`Leave`), not as an error. A turn that is tried and fails is a failure: the face keeps
the seam it had, and the turn's typed cause goes into the shell's `SeamReport`
(`shell_brep_simple_reporting`). It does not refuse the shell, because a seam turn moves no point
of the body. If a turn before the shell fails, the shell builds, or is refused, exactly as it
would without that turn. If a turn back fails, the result is the same valid body, with that face's
seam left on the turned ruling. An inward shell refused for a thin feature
(`offset/thin_features.rs`) takes off together every feature with a face whose inset collapses,
then each other feature on its own. Each cap's rim is taken out where the cap and the face beside
it lie on one plane (`remove_cap_rims`), so that face runs on across the footprint; left in, a
footprint touching the face's outer edge pinched the face, and the offset refused it (solidcraft#22785).
With faces left open, only a feature clear of the opening comes off (`clear_of`): none of its faces
is open and it stands on no open face, so it is still filled by the wall of its own sides and the
face it stands on is kept. A feature on an open face leaves the refusal as it was.
Under a feature taken off, the wall may not come out thicker than asked (`thicker_under_a_cap`).
That is measured to the faces that stay closed only: an open face is no outside of the wall
(solidcraft#43217).

Round bosses that overlap keep their hollows joined only while the wall leaves their insets
crossing. Past that each boss holds a column of its own, and a shared top would need a disc for
each, which the offset cannot make: it keeps every face's loops. For bosses in a row or a tree,
`shell_with_parted_columns` takes them off, shells the rest, joins them back on solid and cuts the
columns out. `parted_row` first proves that every point of a column is at least the wall from every
face. It leaves alone a ring of bosses, insets that just touch, and a body that is no manifold
solid because two bosses only touch along a line (`bosses_whose_insets_part_get_a_hollow_each`,
`solidcore-ops/src/offset/tests.rs`).

**The parts of an opened flat end** (`offset/flat_ends.rs`, `Body::rest_of_flat_ends`). Two bars
from one point that still overlap at their far ends each pass through the other's flat end, so each
end is two flat faces on one plane that meet at two corners only. Opened at the large faces alone,
the shell would keep the small ones, and the narrow strips between them, as a lid that touches the
other walls at corners only. The query gives the faces that lie on the plane of an opened face,
face the same way and touch it at corners only. It also says when no lid can be made: every closed
face joined to them across edges stands on an opened face, flat or ruled, and rises over it by no
more than the wall takes off the height of a level face there. Under such a face the wall holds
nothing. The query changes no shell; a caller uses it to say which faces to open as well.

**An edge through a point where its two offset faces touch** (`ContactReadings::keeping_edges_whole`,
solidcraft#37302). Two sides of a loft can turn from meeting convexly to meeting concavely along
their seam. Their offsets touch there, and two curves they share cross. The seam's offset comes out
of the intersection in halves, which `join_through_tangent_points` joins where each has one way on.
Where one half was traced twice, the other had two ways on and was joined to neither, and the edge
ran on along the wrong curve: a wall up to 2 mm out of place, with no message. In this reading a
piece that lies wholly on its rival is taken out first. And where a neighbour's offset cuts a rim
more than once near a corner, the rim ends where the mated edge at that corner ends, not at the cut
nearest the old vertex. SolidCraft's shell is made this way first (`settling_node_ends`). Where that
made a difference and the shell is refused, it is made without, as before, so no shell is lost.

**A thread whose teeth the wall consumes** (`offset_executive/consumed_thread.rs`, solidcore#3361).
A modelled internal thread is a screw sweep of its groove: two straight flanks and a root on a
cylinder of radius R about the screw axis, each flank a face per piece of each turn with its own
copy of the source line. The copies are read as two flanks when they are one line a whole number of
turns apart (`turns_apart`). Inset by the wall t, the root moves to the cylinder R + t, and each
flank's exact inset (`ScrewOffsetSection`, which leaves the axial plane) meets that cylinder beyond
the root's corner, at a height enclosed by `section_order::Flank::inverse`. Where the upper flank's
corner lies more than a pitch above the lower flank's, proved in intervals, the insets of
neighbouring grooves meet on the cylinder and no tooth holds cavity; an M6 × 1 groove (root P/8
wide, 60° flanks) does from a wall of 0.875 cos 30° = 0.758. The cavity is then made from a private
copy with the teeth filled to the root cylinder, except the lowest turn: the copy is the body less a
hole of radius R from 1.2 pitches past the end cap's groove to a tenth of a pitch past the thread's
far end, and less a screw sweep with the thread's own motion, a turn and a half from the cap, of a
section from the groove's middle line 1.3 pitches on. Only the lowest turn's lower flank and the end
cap keep insets of their own. A thread with no end cap is filled by a hole of radius R from a tenth
of a pitch before its lowest face to a tenth past its highest. A thread a slot crosses is in
stretches, the heights its faces cover (`stretches`), and each stretch is filled by itself; that of
the end cap as above. The holes run along the thread only: past it, material within R of the axis is
not a tooth (a shoulder, or a narrower plain hole on from the thread, such as a bracket's clearance
hole under its tapped arm), and so is a narrower plain ring left between two stretches; a hole run
on through it left the wall round it R − r too thick. So each open end of a stretch must open into a
space at least as wide as the root: a cylinder of radius R from a hundredth to a tenth of a pitch
past it, clear of the faces the teeth end on, meets no material (`opens`). This is done only there,
and where no material lies inside the flanks' inner end all along the filled lengths (a boolean
intersection with a slimmer coaxial cylinder is empty): there the bore's inset covers what the
grooves' insets leave inside, and the filling takes off teeth only, not a core the groove winds
round. An end cap's stretch is checked from the cap's plane on, where the filling starts: a floor
before it, a blind hole's within a pitch of the thread's end, is nearer the bore's room over it than
anything the filling takes off. And the grooves must be empty all along each stretch
(`groove_empty`): a screw sweep with the thread's motion of the groove's section, drawn in by a
hundredth of a pitch from the flanks and the root, reaching in to the slimmer cylinder and cut to
the stretch's heights less a hundredth of a pitch at each end, meets no material; with an end cap it
starts a hundredth of a pitch round from the cap. Material in a groove is no tooth: a plate in a
slot beside the thread, a pin poking into it or a key in the bore, which the core check misses
outside the flanks' inner end, was taken off with the teeth and the wall left too thick there. The
teeth are consumed only where the grooves beside them are empty. The copy is used only where it is a
manifold solid whose remaining screw walls are copies of that lower flank; otherwise the shell
offsets the body as it is. The shell's outer operand keeps the thread. Where the flanks are one face
each, as the Thread feature makes them (flush with the bore), the lowest turn's lower flank is left
one face round a whole turn, and its inset was lost from the cavity; it is cut along its own lines
into pieces of half a turn at most, each piece's surface shrunk to it (`half_turns`), as a sweep
made per half turn leaves them. The copy's seams are then turned clear of features and its seam
splits joined (`shell_seams::Clearance::Features`), as the shell's retry would: a notch whose wall
the boolean split at its seam is not offset without that, and the retry turns the thread's roots
each to its own seam, which the filling's hole then meets in pieces. The thread's own cylinders,
coaxial with it (the filled root and the bore), keep their seams
(`features_clear_of_loops_keeping`): the filled root's seam lies where its merge leaves it, and
where it ran through a vertex of the lowest turn's flank the clearance turned it, and the root's
offset left the corner of the end cap, that flank and the root open (a blind M10 × 1.5 under a wall
of 2.196 was refused after minutes with a thread 19.06 to 19.5 long, and built at 18.9 and 21). With
an end cap, the bore's seam, where it runs through a vertex of the thread's screw walls, is then
turned into the middle of the widest gap between those on it (`seam_clear_of`): the Thread feature
leaves the bore's seam at a fixed angle while the cap's angle goes with the thread's length, and a
seam through the lowest flank's corner with the bore split it; within a wall of a blind hole's floor
that corner's offset meets the floor's rim, and its pieces did not meet there (with the thread 19.06
long, 0.3 over the floor, refused after minutes; 19.5 built). The copy makes the cavity only, so its
turns are not put back. An 80 × 60 × 30 block tapped M6 × 1 shells with a wall of 1.2 in about 2 s,
with its flanks flush or not and with acid-3's notch at a corner; it was refused after minutes
(`a_tapped_blocks_closed_shell_fills_the_consumed_teeth`, `solidcore-ops/src/offset/tests.rs`;
`a_thread_is_filled_only_where_the_bore_is_open_inside_it` and
`a_thread_is_filled_only_along_its_length_and_where_its_ends_open_out`, `consumed_thread.rs`; an M8
× 1.25 bracket with a clearance hole under its tapped arm,
`a_closed_shell_of_a_tapped_bracket_stops_at_the_clearance_hole`; a thread a slot leaves in two
stretches with a plate bored narrower than R between them,
`a_closed_shell_of_a_thread_in_two_stretches_keeps_the_ring_between` and `consumed_thread.rs`'s
`each_stretch_of_a_thread_is_filled_by_itself`; a plate in a slot beside the thread, a pin and a
key, `a_thread_with_material_in_its_groove_is_not_filled`; the blind M10,
`a_closed_shell_of_a_blind_m10_tap_builds_at_each_thread_length`, and ending 0.3 and 1.0 over its
floor, `a_closed_shell_of_a_blind_m10_tap_ending_near_its_floor_builds`; with the notch,
`a_closed_shell_of_a_tapped_block_with_a_notch_at_a_corner_builds`, SolidCraft's
`crates/engine/tests/shell_regressions.rs`).

**The rules for a touching wall** (`Kernel::with_touching_wall_rules`, solidcore#3776). Three of
the rules of §5.2 are for a curved wall that touches its neighbours at a corner of four faces: an
edge run straight on through its faces' contact, the corner opened by its convex and concave
edges, and the gap's section in place of a segment only one of the two faces holds. They build a
block lofted to a cylinder whose walls touch it, but they are not better everywhere: where the
circle also touches two of the block's sides, they refuse shells that build without them
(`a_block_lofted_to_a_circle_two_of_its_sides_touch_shells_closed`,
`solidcore-ops/src/offset/tests.rs`). So `shell_with` (`solidcore-ops/src/offset.rs`) makes the
shell without them first (`ShellRules::Usual`). Only where that is refused, its result's checks
included, and four faces or more meet at a vertex with a curved one among them, is it made once
more with them (`ShellRules::TouchingWalls`), under the same checks. Where the second is refused
too, the first refusal is the answer. A caller with other ways of making the shell without the
rules tries those before them: SolidCraft (`crates/kernel-solidcore/src/offset_backend.rs`) first
draws the curve ends again where two faces touch (`settling_node_ends`), and with "Certify
geometry" off it leaves the rules out of the fast run, because the certified run that follows a
refusal can build the shell without them
(`a_shell_only_the_certified_run_builds_keeps_the_body_0_70_0_made`,
`crates/engine/src/tests/robustness.rs`). Two faces measured apart at a corner
(`OffsetFailure::LoopGapOpen`) are refused at once there, without the rules. A shell that builds
without the rules therefore keeps its result.

Thicken takes them the same way, for a sheet with two faces that touch at an end of the sharp edge
between them (`Body::faces_touch_at_edge_end`, `thicken_with`), as the walls of a loft from a
polygon to a circle do at the circle: only in the certified run, and only after the usual rules
gave no wall that passes its checks. No other operation takes them.

The trace can also come to such a point more than once along one branch. An end that two others
continue is joined to neither. Where the join leaves such ends over, one is kept of the curves that
repeat one another (the same ends, the same direction at the point, and middles that agree), and
they are joined once more.

**The try over meeting branches** (`session::stepping_over_meetings`). The insides of two
neighbouring walls of a loft can cross in two curves that meet. The march along one of them takes
that point for a step onto the other and comes to it in ever smaller steps (`ssi.md`, the tangent
curve tracer); with the step standing instead, some shells build that were refused, and others are
refused that built. So a shell is made as above first. Only where all of that is refused, and a
march turned aside at such a point, is it made once more by the usual rules with the marches going
on there. Where that is refused too, the first refusal is the answer. The thinner walls that
SolidCraft tries for its message are not made again so, and its fast run leaves this try to the
certified run.

On a closed spline extrusion, a blind bore parallel to the rulings can break through the wall
at its seam. The edge above the bore floor belongs to the spline and the bore; both uses of
the edge below the floor belong to the spline alone. When the inward parallel of the old ruling
falls inside the enlarged bore, the material edge must follow the walls' intersection, not the
old seam's endpoint.
`offset_executive/spline_seams.rs` places the **cavity's** chart in the middle of the widest run
of knot spans proved clear of all the adjacent bores: the projected control hull of each span
stays outside the enlarged bore by more than the wall thickness plus the input tolerance.
`surface/spline_seam.rs` splits and rejoins the spline by knot insertion [11, §§5.2–5.3].
A crease is not a chart cut; it is never moved. Without a proved free strip the face keeps
its chart. The outer operand of the difference keeps its own chart in either case.

Ops (`solidcore-ops/src/offset.rs`) calls this as `SmApiShellBrepFull` with convex edges extended,
results merged, the offset solid made and the sheet's side walls merged. `thicken` with
`symmetric` first offsets the sheet by −t/2 (`offset_brep_simple`), then shells it by t. Where
that move or that shell is refused, or the shell is not closed, the sheet itself is shelled by t/2 to each side and the two
walls are united (`thicken_by_halves`): each side wall is then two faces that meet on the sheet's edge.
`offset_sheet` is `offset_brep_simple` alone. `offset_solid` takes the first of its routes that
applies (a torus grown past its hole, pinched rims, the offset by a shell, else
`offset_brep_simple`; a sharp inset that is refused is tried with its necks cut out), then puts
the written nets of §3.2 in for the faces with a seam whose offset stayed implicit and whose
seam edge the check passes on the net. A result is
put in place only once it meets the expectation (`finish`, a closed solid for a thicken).

**The body tolerance is the input's.** The executive's approximation tolerance is the input's
B-rep tolerance (`configured_executive`, `p2.rs`), the offset body is allocated with it
(`allocate_offset_brep`), the merge B-rep takes the original's, the implicit offsets are certified
within it, and the shell's boolean runs at it. Edge and vertex tolerances only grow from
there: an offset edge takes at least its source edge's tolerance, and each of its ends its source
vertex's (`keep_source_tolerances`, `p1.rs`; an offset end stands for each original end it lies
on in UV, within `MapEdgeuses`'s base UV tolerance `EFF_ZERO_SQRT * (1 + |uv|)` and never the
scaled one that matched a piece's middle, so a split end of a piece stands for none unless it
lies within that base tolerance of an original end, where it is that end's point). An offset
never makes a body tolerance of its own.

## 8. Invariants

A reviewer checks each of these on a change to offsets or shells.

1. **The offset of S.** A face's offset is built from its definition: a closed form for the
   analytic kinds, the round of the moved radius for a round, S + d n otherwise. A change never
   offsets a net where a definition exists; the ledger `blend_definition_ledger/offset.md` only
   shrinks.
2. **Exact or certified.** An analytic offset is exact; a net standing for S + d n is certified at
   every parameter (`certified_offset`), never fitted and checked at samples. The revolved
   generator's fit (§3) and the round offset as its net (§3.2) are known exceptions, not
   precedents.
3. **No folded body.** A face whose offset folds or collapses is refused before its offset is
   built, naming the face, the distance and the radius; it is never built and trimmed.
4. **Typed refusals.** A refusal should name its entity and size in `OffsetFailure` and pass
   through ops; today only `Folds` passes its size through ops (§4.2), and some earlier
   failures have no typed offset reason.
5. **The reach is derived.** A face's extension is its reach plus one offset, from its edges'
   geometry (`extension_reach`); a new fixed multiple of the distance is a regression. The local
   operation's 2.5 radii is the one exception, stated in its code.
6. **The input's tolerance.** The offset body, the shell's net replacements and the shell's
   boolean run at the input body's tolerance; tolerances only grow.
7. **Bounded work.** Certificates and searches run fixed budgets (14 rounds, 2048 spans, 20,000
   patches, 2048 room samples, 48 climbing steps and 64 halvings of a climb's stride) over
   explicit stacks, and poll the cancel token.
8. **Tests gate on values a wrong result changes:** exact volumes (the tube formula
   20 (t L ∓ t² π/4) for the parabolic sheet, closed forms for the cup, the sphere and the torus),
   the named radius, distances to the exact offset, face and edge counts. Never timings.

## 9. Status

**Flags.** S1 has none: the certified nets and the fold refusal are the default. The other
offset fixes named here are off by default (`kernel.rs`); AGENTS.md §4b asks for them to be turned
on and their old paths deleted. The collapse and fold refusals are on for every offset but the
local operation.

**Tests.**

| part | tests |
|---|---|
| S1: certified offset, regularity, collapse | `offset/construction/sheets.rs` tests (`parabola_folds_past_its_apex_radius`, `rational_cylinder_folds_inside_its_radius`, `a_round_offset_by_its_radius_is_proved_to_collapse`) |
| S1 in the shell | `tests/issue_2350_shell_offset_construction.rs` (`parabola_thickens_to_its_certified_offset`, `parabola_fold_is_refused_naming_its_apex_radius`, `analytic_shells_keep_their_closed_forms`) |
| the collapse and fold refusals | `tests/offset_shell_extrusion_extend.rs` (`inset_by_the_rounds_radius_is_refused_naming_why`, `inset_past_face_2s_radius_is_refused_naming_its_largest_wall`); `tests/offset_fillet2_rounded_outset.rs`; `tests/hang_51_extrusion_old_offset.rs` |
| rounds offset by their definition | `tests/wr669_exact_round_classes.rs` (`a_box_round_offsets_to_the_round_of_r_plus_d_on_the_offset_faces`, `the_offset_of_a_circle_round_is_its_round_of_r_plus_minus_d`); `tests/wr669_exact_conic_rounds.rs` (`the_offset_of_a_conic_round_is_the_round_of_the_moved_radius`, `the_offset_of_a_conic_pair_round_is_the_round_of_the_moved_radius`); `tests/wr698_gn_round_is_its_definition.rs` (`the_offset_of_a_round_is_the_offset_of_its_definition`) |
| the reach | `offset/offset_executive/reach.rs` tests (`signed_reach_is_the_foot_of_the_offsets_meeting`, `an_unmoved_face_is_met_where_it_stands`) |
| a seam tangent only within the tangency angle | `offset/offset_geometry_creation.rs` tests (`a_curve_that_bows_off_another_between_shared_points_does_not_lie_on_it`); `offset/offset_executive/edgeuse.rs` tests (`a_stand_in_or_a_trim_on_the_extension_raises_its_edge_by_upstreams_distance_at_most`); kernel cases `shell/24961-shell-finished-form-box-08`, `-quadball-12` (a stand-in and trims on an extension) and `-tiny-box` (a curve dropped in pieces) |
| the room test | `offset/wall_room.rs` tests (`an_open_block_has_room_up_to_its_half_width`, `a_witness_that_does_not_certify_is_passed_over`, `a_cavity_is_kept_from_the_resolution_on`, `a_block_has_room_down_to_its_tolerance_whatever_its_size`, `a_ball_has_room_down_to_its_tolerance_whatever_its_size`, `a_feature_the_wall_fills_keeps_its_margin_of_a_thousandth_of_the_wall`, `a_sphere_face_is_bounded_by_its_sphere_or_its_patches`); ops `a_block_shelled_closed_keeps_a_cavity_down_to_the_kernels_tolerance`, `a_ball_shelled_closed_keeps_a_cavity_down_to_the_kernels_tolerance` |
| drafts | `offset/draft.rs` tests (`a_side_turns_about_its_line_on_the_neutral_plane`, `a_draft_goes_through_its_record_and_certifies_again`) |
| a moved face whose offset is implicit | `crates/solidcore-ops/src/offset/tests.rs` (`a_spline_wall_between_planes_moves_onto_its_parallel`, `a_spline_wall_leaning_over_its_neighbours_moves_onto_its_parallel`) |
| a grown solid's seam on its written net's seam | `crates/solidcore-ops/src/offset/tests.rs` (`a_grown_closed_lofts_wall_is_its_written_net`, `a_grown_closed_prism_is_grown_again`, `a_grown_spheroids_seam_keeps_its_exact_trims`) |
| a grown solid's seam the check would refuse on its net | `solidcore-offset/src/offset/offset_executive/p1.rs` tests (`a_seam_curve_is_refused_past_the_checks_one_degree`); `crates/solidcore-ops/src/offset/tests.rs` (`a_grown_loft_whose_nets_seam_kinks_keeps_its_wall_and_seam`) |
| the ops recipes | `crates/solidcore-ops/src/offset/tests.rs` |

**Open work**, to be filed as issues before it is claimed:
- S2 to S5 of §5.1: the mitre as a stage, the arrangement, the winding-number cavity rule and
  extraction; then the executive's path is deleted.
- The shell's offset of a Gⁿ round, a radius law or a round on a B-spline support from S, not B
  (§3.2; the ledger's one entry).
- The revolved B-spline or conic generator's offset certified (§3).
- The named `largest` and collapse radius enclosed, not sampled (§4.2).
- `SheetClass` used: an inverted analytic sheet refused by name (§4.2).
- `Collapses` mapped through ops with its radius (§4.2).
- A local operation whose face copy, merge and checks visit only the faces it moves and their
  neighbours (§6).
- A face kept on its extended surface for a sliver only (beside a seam tangent within the
  tangency angle the lifted curve passes the face's box by about d θ, §5.2): near the fold
  limit the net's normals turn over across the old side inside that sliver, and the check
  refuses the result. A finished Form box with one extruded face (least radius 2.2 at its
  five-patch points) shells up to 1.8 and is refused from 1.9, before its fold.
- The offsets of two faces that meet only at a vertex with smooth seams touch there, and the merge
  intersects them (`piecewise_merge` leaves out only pairs across a seam). At single walls rounding
  makes a piece of that touch and the shell is refused: a Form Box of 4 x 2 x 2 faces at 2 (1.8, 1.9,
  2.1 and 2.2 build), one of 5 x 2 x 2 at 0.2. Both build with such pairs left out, which needs a
  proof that they meet nowhere else (as `offset_clears_edge_round`). Edges raised to their trims'
  own distance (§5.2) hide the touch, so the second builds, and the first with "Certify geometry"
  off. But then a Form Quadball is refused at 1.0 to 1.5, and with "Certify geometry" off a Form Box
  of 3 x 3 x 3 faces at 2.1 comes out with a wrong volume.
- A symmetric thicken of an open sheet leaves the skin behind on implicit offsets, as a sheet
  offset does. The app's export writes the certified net of such a face (`certified_offset_net`),
  except one with a `C0` knot not proved smooth, which a later offset can refuse as a crease:
  that face is fitted. Beside such a knot its distance only halves with every division, and not at
  all where the surface steps there: where the step keeps every division the fit makes above
  the tolerance, or the divisions the jumps take would come to more patches than its budget
  (`MAX_PATCHES`, `surface/surface/approximate.rs`), each patch is read from the surface on its
  own side of the knot, a kink within the angle tolerance (the turn of a step) is turned out of the
  fit, and the fit is refused where the fitted face, which passes midway between the two sides, is
  read farther than twice the tolerance from one of them. Only where the fit is refused or ends
  above the tolerance is the certified net written, and a later offset of the face can then be
  refused.
- A face extended by a rounding width (its neighbour smooth across the edge, so the reach between
  their offsets is rounding) leaves its net an end span whose control points coincide. A net that
  the check's internal pole test refuses is made again without such ends
  (`domain_without_sliver_ends`, `p1.rs`). The nets a writer makes of the skin behind a symmetric
  thicken are not, and an edge's fit can still get a break a rounding beside its end there, a span
  the check refuses (tests 14 and 15): a symmetric thicken of a sheet of several smooth faces, such
  as a T-spline with a star point, can be refused where the one-way one builds.

## 10. If you're stuck

- **Reproduce at the face.** Take the failing face's surface and call `create_offset_surface`
  (`primitive/api_surface_ops.rs`, `create_offset_surface`) or `certified_offset` on it alone. A
  face whose offset is right puts the defect in the mitre, the merge or the boolean.
- **Look up the kind in §3.** A plane, cone, sphere or torus whose offset is not its closed form
  means dispatch missed the kind (a NURB that lost its analytic label: `copy_and_add_analytics`).
  An `OffsetSurface` on a round means the round has no definition the offset can read.
- **Compare d with the radius.** Find the least radius of curvature on the displaced side
  (`proved_singular` returns it). A distance at it is a collapse, past it a fold; neither is a
  mitre bug.
- **Check the reach.** A mitre that misses (`mate_edges` finds no curve to trim) on a face with a
  sharp sector angle: print `extension_reach` for the face; a meeting outside the extension, or
  one that only touches its side, is the cause. A local operation uses its fixed bound instead.
- **Check the side and the regions.** A face use opposite its surface negates the distance
  (`faceuse_offset_with_backend`). An inset that keeps a sliver region: check
  `cavity::region_sides`' verdict for each finite region of the merge (a shell asks only with two
  or more finite regions, §5.2).
- **Look at the tolerances.** Edge tolerances far above the body's after an offset mean a face
  was built across a collapse or a fold; run `cargo run --release -p diagnostics -- FILE.smb --out
  DIR` and read the large-tolerance edges.
- **Read the literature before designing.** Farouki [1] and Maekawa's survey [2] for regularity
  and approximation, Elber and Cohen [4] for the bound, Forsyth [6] and Chen and McMains [7] for
  solids and the cavity rule.
- **Fix the cause.** No retry at another distance, no second method after the first fails, no
  widened tolerance. Several failing shells usually share one fold, one reach or one sign.

## 11. References

1. R. T. Farouki. The approximation of non-degenerate offset surfaces. *Computer Aided Geometric
   Design* 3(1) (1986) 15–43. doi:10.1016/0167-8396(86)90022-1
2. T. Maekawa. An overview of offset curves and surfaces. *Computer-Aided Design* 31(3) (1999)
   165–173. doi:10.1016/S0010-4485(99)00013-5
3. N. M. Patrikalakis, T. Maekawa. *Shape Interrogation for Computer Aided Design and
   Manufacturing*. Springer (2002), ch. 11 (offsets; Eq. 11.28). doi:10.1007/978-3-642-04074-0
4. G. Elber, E. Cohen. Error bounded variable distance offset operator for free form curves and
   surfaces. *International Journal of Computational Geometry and Applications* 1(1) (1991)
   67–78. doi:10.1142/S0218195991000062
5. J. R. Rossignac, A. A. G. Requicha. Offsetting operations in solid modelling. *Computer Aided
   Geometric Design* 3(2) (1986) 129–148. doi:10.1016/0167-8396(86)90017-8
6. M. Forsyth. Shelling and offsetting bodies. *Proc. Third ACM Symposium on Solid Modeling and
   Applications* (1995) 373–381. doi:10.1145/218013.218088
7. X. Chen, S. McMains. Polygon offsetting by computing winding numbers. *Proc. ASME IDETC/CIE
   2005*, DETC2005-85513 (2005) 565–575.
8. J. W. Bruce, P. J. Giblin. *Curves and Singularities*, 2nd ed. Cambridge University Press (1992):
   evolutes, parallels and their cusps.
9. I. R. Porteous. *Geometric Differentiation*, 2nd ed. Cambridge University Press (2001): focal
   sets and ridges.
10. J. Wallner, T. Sakkalis, T. Maekawa, H. Pottmann, G. Yu. Self-intersections of offset curves
    and surfaces. *International Journal of Shape Modeling* 7(1) (2001) 1–21.
11. L. Piegl, W. Tiller. *The NURBS Book*, 2nd ed. Springer (1997): interpolation at the Greville
    abscissae, knot insertion. doi:10.1007/978-3-642-59223-2
12. B. Pham. Offset curves and surfaces: a brief survey. *Computer-Aided Design* 24(4) (1992)
    223–229.
13. M. P. do Carmo. *Differential Geometry of Curves and Surfaces*. Prentice-Hall (1976): parallel
    surfaces and the shape operator.
14. O. Aichholzer, F. Aurenhammer, D. Alberts, B. Gärtner. A novel type of skeleton for polygons.
    *Journal of Universal Computer Science* 1(12) (1995) 752–761: the wavefront of edges moving
    in parallel and its edge events; G. Barequet, D. Eppstein, M. T. Goodrich, A. Vaxman.
    Straight skeletons of three-dimensional polyhedra. *Proc. ESA 2008*, LNCS 5193, 148–160: the
    same for faces of a polyhedron moving as planes.
15. M. Peternell, H. Pottmann. Computing rational parametrizations of canal surfaces. *Journal of
    Symbolic Computation* 23(2–3) (1997) 255–266. doi:10.1006/jsco.1996.0087: the offsets of a
    canal surface are the canal surfaces of its spine with the radius moved by the distance, and
    a rational spine with a rational radius gives a rational canal surface.
