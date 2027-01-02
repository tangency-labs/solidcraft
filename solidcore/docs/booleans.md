<!-- SPDX-License-Identifier: Apache-2.0 -->

# Booleans

This page describes how solidcore computes the union, difference and intersection of two bodies:
the theory the code rests on, the steps and where each lives, what is decided on the exact surfaces
and what is not yet proved, the refusals, and what is open. It is written for a reader who knows
boundary evaluation and is new to this code, and for anyone stuck on a boolean that drops or keeps
the wrong material. Numbers in brackets are references (end of page). Every statement about the code
names the file it was checked in; paths are relative to `crates/`.

The boolean today is the port: SMLib's `SmMerge` and `SmTopologyIntersector` carried over unit by
unit (`solidcore/src/boolean/`), with the fork's fixes and solidcore's own behind `Kernel::fixes`
flags, all off by default. Its units are checked against their goldens (`crates/goldens/expected/boolean.*.jsonl`).
What the boolean takes from surface/surface intersection is in [ssi.md](ssi.md); this page starts
where its §4.6 stops.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [Scope](#2-scope)
3. [The pipeline](#3-the-pipeline)
4. [Classification](#4-classification)
5. [Coincident and near-coincident faces](#5-coincident-and-near-coincident-faces)
6. [Tangent contacts](#6-tangent-contacts)
7. [Definitions through trimming](#7-definitions-through-trimming)
8. [Failure modes and refusals](#8-failure-modes-and-refusals)
9. [Invariants](#9-invariants)
10. [Status](#10-status)
11. [If you're stuck](#11-if-youre-stuck)
12. [References](#12-references)

---

## 1. Purpose and the one rule

**A boolean's result is the regularized set operation on the two solids, decided on their exact
surfaces, or a typed refusal.** A solid is the closure of its interior; the regularized operation
(A op B taken on interiors, then closed) drops the dangling faces, edges and points an ordinary set
operation leaves where the two boundaries touch [1, 2]. The boundary of the result is made of pieces
of the two boundaries, each kept or dropped by where it lies against the other solid: inside, outside
or on [3]. Boundary evaluation is that classification, and the boolean is right exactly when every
piece's class is.

The rule follows the contract of [definitions-and-certificates.md](definitions-and-certificates.md):
a face's surface is its definition S, and its net B is only a certified approximation within ε. So:
- **Classification reads S, never a mesh.** Surface hits and explicitly surface-solved points are
  roots on the surfaces themselves. `classify_remaining` may use an evaluated operand-edge point
  only as a ray origin; that origin is not itself a surface solve. A display mesh decides nothing
  ([layers.md](layers.md) §3).
- **A region is dropped or kept only by its class.** No piece is removed because it is small,
  because a sample missed it, or because a tolerance was widened.
- **A case the code cannot decide is refused by name**, never guessed.

The rule is the target. §4 and §10 say where the port meets it: points are solved on S, and the
search boxes are grown by each definition's ε; the decisions themselves (which side of a face, which
sector of an edge) are made by Newton roots and angle thresholds, not yet proved.

## 2. Scope

**In.** The two-body booleans `boolean::api_brep::{boolean, boolean_union, boolean_difference,
boolean_intersection, boolean_with_options}` and the manifold engine under them
(`boolean/merge/p4.rs`, `manifold_boolean`); the topology intersector
(`boolean/topology_intersector`); the point classification the classify step calls
(`query/brep.rs`, `BrepQuery::point_3d_classify`; `intersect/point_class.rs`); and the ops entry
points (`solidcore-ops/src/boolean.rs`). The ops union of a list (`union_all`) unites it pairwise,
level by level; two solids of a pair that are proved apart are put side by side instead of
intersected (`boolean/apart.rs`): every shell's certified box lies farther than their intersection
tolerance from every shell box of the other, or, where two boxes come nearer, as those of pins on a
turned plate do, the two shells lie that far apart along a direction read from their own axes and
planes (`boolean/apart_across.rs`), so a boolean would pair none of their faces, and
the second operand's topology is copied into the first (`MergeBrep`) with the boolean's operand
preparation and union tail.

**Out**, each with its own page:
- Surface/surface intersection, its curves and their certification: [ssi.md](ssi.md).
- What a definition is and how a net is certified: [definitions-and-certificates.md](definitions-and-certificates.md).
- List and tree booleans, the non-manifold boolean and the planar 2D boolean (`boolean/merge/p3.rs`,
  `primitive/primitive_creation`), which reuse the same engine and are not described here.
- Validity and tolerances of a body: [validity-and-tolerances.md](validity-and-tolerances.md).

## 3. The pipeline

![The boolean pipeline as a flow: ops' boolean() hands the operands to step 1, Intersect (face pairs by SSI and the coincidence check); then step 2, Imprint (the curves become edges in both bodies); then step 3, Classify (each face inside, outside or on the other body); then step 4, Select (keep or delete by the operation); then step 5, Merge (copy, delete and merge regions); Merge hands the body to ops' finish(), which returns the result or a refusal.](booleans/pipeline.svg)

*Figure 1. Look at the line between kernel and ops: the five steps all run in the kernel; ops only
hands the operands in and checks the result's contract.*

The problem: given two closed bodies A (the primary) and B (the other), make the boundary of
A op B. Every boundary-evaluation method has the same parts [2, 7]: intersect the boundaries, split
each boundary along the intersection, classify each piece against the other solid, select the pieces
the operation keeps, and glue them into one body. The port does them in that order, in one call,
`manifold_boolean_translated` (`solidcore/src/boolean/merge/p4.rs`), after moving both bodies by a
temporary origin shift (`merge/p1.rs`, `temporary_brep_transform`) that it undoes on every exit.

| step | what it does | code | layer |
|---|---|---|---|
| 1 intersect | every face pair whose boxes meet: a stored intersection, else the coincidence check, else SSI; the curves classified on both faces | `TopologyIntersector::intersect_topology` (`topology_intersector/p2.rs`), `face_intersect` (`topology/face/p3.rs`) | kernel |
| 2 imprint | the kept curve intervals and points become proto edges and vertices, are resolved against each other and imprinted as edges in both bodies; the two copies of each are mated | `intersect_insert_relate`, `resolve_intersections`, `imprint_intersections`, `set_relationships` (`topology_intersector/p1.rs`, `p2.rs`) | kernel |
| 3 classify | each face of each body: inside, outside or on the other, at the common edges by radial sectors, elsewhere by a ray | `classify_edge_faces`, `classify_remaining` (`merge/p4.rs`) | kernel |
| 4 select | keep or delete each face from its class and the operation | `region_keep`, `coincident_keep`, `repair_lists` (`merge/p4.rs`) | kernel |
| 5 merge | copy B's kept faces into A, delete the dropped ones, set each region solid or void, find the infinite region, remove redundant edges and vertices | `make_other_faces`, `delete_faces`, `result_solid`, `boolean_post_process` (`merge/p4.rs`, `merge/p1.rs`) | kernel |
| contract | faces left, and solid operands give a closed, outward solid (touching along edges or at vertices allowed) | `finish` (`solidcore-ops/src/body.rs`), `boolean` (`solidcore-ops/src/boolean.rs`) | ops |

**Bodies whose solids touch.** A body can hold several solids with faces on one another (stacked
boxes from a STEP file). Where the other operand crosses the plane two of them meet in, both have an
edge in one place, and step 4 could pair a face of the one with the edge of the other: a refusal, an
open body, or missing material, by the order the solids were listed in. Such a body is taken apart
first, into as few bodies as greedy colouring finds with no two touching solids in one. The operation
is done on each, and the results are put side by side; solids clear of the other operand are left as
they are. A union joins only solids that meet a solid of the other operand
(`solidcore-ops/src/boolean/touching.rs`). If a step is refused, or a solid is itself several joined
at an edge, only the boolean of the bodies as they are is left. That one is done in any case, and
its body is the one kept where it is closed, holds as much and passes the check once read back from
its record, so later features and saved designs find the same faces and the same order of solids.

**Operands that touch themselves.** Before step 1, each operand that touches itself along a line
has the copies of that line glued into one edge of four faces, the form the merge handles
(`glue_self_touching_edges`, `boolean/api_brep.rs`; WR-754). The record format writes such a line
as one copy per face pair, and a solid whose two shells touch along it with vertices of each
shell's own at its ends; those end vertices are glued first, only where two copies need them
(every two vertices one glue joins within both their tolerances, the copies' curves proved within
the body's tolerance). The end-vertex glues are all or nothing: when the copies they were for are
not all glued into one edge, the operand goes back to its state before them, and only the copies
that already shared both vertices are glued. A cut or an intersect glues a copy with one face on
both of its sides too: the tip of a notch that ends inside the bottom face it touches (#38620). A
union leaves such a copy apart. Left as copies, the other operand's edge along the line is related
to one copy only, the face sets flood across the other, and a union filling a notch beside the line
lost a solid to the outside (refused by the leak check of §8).

**A solid folded onto one surface.** Where a face of one operand stands out of a face of the other
by a hair, the pieces kept on the two sides of the hair bound a lens: a rod's round end, cut across
by a cylinder a billionth of a millimetre thinner, leaves one 3e-4 wide and 1e-9 thick. Merging
two faces that run off to the same side of their edge gives the one less the other, which is right
for a tongue on a larger face; two that cover each other have no boundary left, and the lens became
the whole ball. Such a pair is never merged (`folds_back` and `only_meet_each_other`,
`topology/edge.rs`). A solid whose faces all fold back onto one of them, on its surface within the
clean-up's tolerance (a tenth of the smaller face tolerance), holds no material and is dropped
before the clean-up (`hairline_solids`, `merge/p4.rs`). A thicker lens stays a solid of its
own.

**The region of a copied face.** `make_faceuse` builds a face only in a region that every edge
it already shares with A borders. In a difference, where the region found for an unmated face of B
is none of those (`region_cannot_take_face`, `merge/p1.rs`), it was read wrong at a single edge,
and the face's region is looked for again among the shared ones
(`find_brep_region_of_other_face_with_void`, checking clear-angle mated edges at the edge before
stepping off near-tangent ones). When the region found is shared by every mated edge but lies on
the wrong void/solid side of the operation, `recheck_wrong_void_region` (`merge/p1.rs`) checks
clear-angle mated edges and, if all mated edges are near-tangent, an unmated edge midpoint or an
internal point of the face before switching to a shared region on the kept side — leaving genuine
void-space partition faces in void. A union and an intersection leave that failure to
the radial-sector recovery in `solidcore-ops`; there, `boolean` and each pair of `union_all` not
proved apart unite with that lookup from the start (`boolean_union_constrained`). The lookup only
prefers such a region: with none, the face keeps the region read at one edge. The one-by-one
retry of `union_copies` still starts with the plain union.

Between steps 2 and 3, `mark_common` (`merge/p4.rs`) closes intersection loops that end at a common
vertex used by one common edge (`close_intersection_loop`) and, with more than one such vertex,
closes the gaps (`fix_gaps`); it repeats at most ten times. A pass goes on past each closure that
deleted no topology and gave the vertex a second common edge, so ten passes are not a limit of ten
gaps; a closure that leaves the vertex a loop end still ends the pass. A loop end is closed first along
an edge to another loop end, which closes the gap between them rather than branching the loop at a
vertex it already passes through. The classify and select steps also repeat
(at most ten times) when a coincidence repair changes the topology (§5).

After the cleanup of step 5, `place_vertices_on_face_corners` (`merge/p1.rs`) moves a vertex that lies
more than the intersection tolerance off one of its faces to the corner its faces define, only within
half its tolerance and only when the point leaves every face gap under the intersection tolerance and
every gap to an edge end within half its tolerance (measured at the point before the move). The point is
the corner when every face holds it, and otherwise the one that minimises the largest gap to the faces
(the midpoint of the corner and the nearest point of a face it lies beside, such as a round's patch ending at
its tangent line); otherwise the vertex stays. It runs after the cleanup because
the faces and edges the vertex keeps are final there.

In the cleanup of step 5, the two faces across a common edge become one where one surface covers
the other within a tenth of the smaller face tolerance (`is_topological_without_growth`,
`topology/edge.rs`). The face that gives up its surface gives up its seam with it: its seam edge
is the merged face's seam only where its curve lies on the kept surface's seam, within the near
miss the seam test reads (`is_topological_unless_on_seam`). Beside that seam it is an operand edge
left inside the face, removed like any other, and the seam is completed on the kept surface
(`complete_merged_face_seam`, `topology/face/p1.rs`). A closed circular rim the removed edge
ended on is first turned about its axis until it starts on the kept seam
(`seat_rim_vertex_on_seam`, `boolean/merge/p1.rs`), so the completed seam ends on the seam and not
on a vertex a hair beside it. That is done only where the rim runs exactly once round, its vertex
has no other edge, and the vertex moves by at most half its tolerance; any other rim stays as it
is. The edge's UV trims do not tell the two apart: within the tolerance of a seam they are made on
it. Two cylinders of one radius, stacked
with their axes 1e-7 apart, are one cylinder so; the upper one's seam edge was kept 1e-7 beside the
merged wall's seam, and the seam test refused the union
(`stacked_cylinders_whose_seams_are_a_hair_apart_join_into_one_cylinder`,
`solidcore-ops/tests/boolean.rs`). The edges are looked at again only where the seam test finds a
near miss on the merged face, and then every edge the face that gave up its surface brought in,
also one tested before (two halves of a split cylinder, one slid along the cut, as SolidCraft
hands them over). The near miss is the check's own floor (`seam_near_miss_floor`, `geom/tol.rs`),
which grows with a vertex's distance from the origin, and the edge's curve is measured at its two
ends and at points along it. Its vertices are not: one can stand beside the seam by up to its
tolerance where the curve runs on it, and that edge is the seam. Both read that distance where
the body lies in the model while the boolean has it moved about the origin
(`Kernel::size_in_model`). The offset construction moves its bodies itself
(`arrangement_frame`, `solidcore-offset`) and reads it at the moved place: there a seam edge more
than 1000 from the origin is judged by the floor near the origin.

Ops never computes a geometric quantity here: `boolean` takes the operands, calls
`api_brep::boolean`, and `finish` asks the kernel whether the result is a solid
(`is_outward_touching_solids`, `solidcore/src/topology/brep.rs`). Which `UpstreamFixes` run is the
application's choice (`solidcore-ops/src/session.rs`, `set_fixes`); ops' default is none.

## 4. Classification

![A box A and a circle B in section. At P, where B's boundary crosses A's right face, the dashed directions of B's two faces bound a sector, and A's face below P lies in it: inside B. From Q on A's left face a dashed ray runs in +x to its nearest hit H on B's exact surface, and the sector at H puts Q outside B.](booleans/classify.svg)

*Figure 2. Look at the two ways a face gets its class: at P from the sector of B's faces around the
common edge, at Q from the first hit of a ray on S.*

### 4.1 What is classified

After the imprint, every face of A lies wholly inside, outside or on B, and the other way round
(Tilove's set membership classification [3], at face granularity). The port does not classify each
face separately. It classifies a face at a common edge, then floods: `traverser::collect_faces`
gathers every face reachable from it without crossing a marked (common) edge, and they all take its
class. That is sound because a connected set of faces that meets no common edge cannot cross B's
boundary. A face set that touches no common edge at all (a face of A far from B, or a body wholly
inside the other) is classified once, by one point.

### 4.2 At a common edge: radial sectors

`classify_edge_faces` (`merge/p4.rs`) walks each common edge and its mate in both directions. For a
face of one body on the edge, `edge::find_radial_sector_between` (`topology/edge.rs`) finds which
sector of the other body's faces around the edge contains it, at up to ten points along the edge
until one classifies uniquely. Each test is `query::edge::radial_sector_classify_between`
(`query/edge.rs`): the binormals of the three faces (the direction into each face, square to the
edge) are compared, and when any two are within 10° the faces are stepped off the edge at growing
distances (the two edges' tolerances, twice that, then growing with how fast the step-off points
separate) until the sector test is unambiguous. This is the radial-edge form of Mäntylä's
neighbourhood classification [4, 6]. One thing differs from upstream. A point where every
candidate classifies from the binormals at the edge (all three at least 10° apart) is looked for
first, in the same order of points, and the faces are stepped off only where the edge has none
(`radial_sector_classify_at_edge`, `query/edge.rs`): near tangent, the steps read the faces where
they part, and a stretch of face within the tolerance of the other can lead them past the face to
where the surfaces cross back. Where two equal holes cross a hair off each other's axes, an edge
round the tip of one hole's lens in the other's wall has its midpoint in a neck 0.018 mm wide, the
walls within 1e-5 of each other, and read there the face lying in the material was put in the
holes' space; a point nearer the edge's ends, where the walls cross at a clear angle (36° at the
ends), decides at the edge. A second thing differs: how the steps grow (`parting_step`). The
faces' distance is 0 at the edge and, to second order, a parabola in the step; through the edge and
the last two steps it gives the next step, aimed where the faces are twice the tolerance apart. Aimed
at the tolerance along a line through 0, as upstream's was, faces parting at a small angle and faster
than linearly (a ball dipped 2e-5 into a face leaves it at 0.094°) settled short of it, and the
unchanging distance read as a coincidence. Faces that cross again part only so far: a cylinder sunk
2.2e-5 into a plane meets it in two lines 0.0297 apart, between which the two part to 2.2e-5 at the
middle and close again, and past the middle the cylinder turns back and is read on the other side of
the plane. Where the parabola tops out under three times the tolerance, the step aims midway between
the tolerance and its top, before the middle. Where the top is the tolerance itself the step ends at
the middle, where the two run parallel and their directions show no side. So the side of two faces
that leave the edge under 10° apart is read from how their steps have parted, each measured from its
own edge and the one square to the other, once that is more than the coincidence tolerance (§5), not
from their directions (`side_by_points`). The two edges may lie up to the tolerance apart, and that
offset is no side. A ball of radius 40 dipped 2e-5 into a cone's base was put on the wrong side of
it at some positions, by rounding, and the cut refused. Where two faces part by less than the
tolerance before they cross again, the steps run on past that second crossing and read the other
side. The side at the edge shows it (`side_read`), and such a reading gives way to one at another of
the edge's points where the two are more than the tolerance apart on the side they leave the edge
on. Faces that only touch never are, so a coil cut out of the rod it touches keeps the first
reading. A cylinder's wall that leaves a plane at 0.0061° along the cylinder's axis crosses it in a
hairpin, and where the crossing line's middle lay 0.013 mm from the hairpin's other branch, the
walls within 2e-5 between them, an Intersect kept the whole cylinder. A coincidence read in the same
way, where the steps never part the faces, gives way likewise to another point of the edge where they
part by more than the tolerance (`coincidence_held`, `topology/edge.rs`), unless both faces lie on
planes, which then lie on one plane. A plane tilted 0.0001 rad that cuts a cap 0.0001 deep off the top
of a torus meets it in a loop 9 long and 0.05 wide, the two within 1e-5 of each other over about 0.4
at each end of it; where the cap lies across the torus's seam, the loop is two edges between two
vertices on the seam, each with its middle at an end, and the plane read as coincident there left the
torus whole (`solidcore-ops` `boolean.rs`, `a_tilted_slab_cuts_a_thin_cap_off_the_top_of_a_torus`).
The sector's region gives the class: `region_keep` reads its void flag.

A sector whose faces coincide is the coincident case of §5.

**A sector read off the edge.** A face can cross the other body's face close beside the edge the two
share. The back face of a twisted leg stands on the upper back edge of its block and leans back at one
end and forward at the other. A box whose front plane is a hair inside that edge crosses the leg's
face along a curve that leaves the edge and runs a few 1e-6 above it. Within 10° of each other at the
edge, the two faces were compared by stepping off it, past the curve, and the wedge of the leg behind
the plane read as in front of the box: the cut returned the body whole. So the class a stepped sector
gives a flooded face set is checked against the set's other common edges (`clear_edges_disagree`,
`merge/p4.rs`). No common edge parts the set, so it has one class, and an edge where the faces'
binormals decide says it better than one where they do not. The class is turned over only when no
sector that decides at its edge gives it, one gives the other, and a point of the face, clear of every
tolerance band, lies on that other side (`witness`, the test an open intersection loop is refused by,
§8). A set whose clear sectors disagree keeps the class it had.
Where a tool ends flush with a turned block's far side, the block's wall and the tool's part by a few
1e-6 from one common edge on, and both are misread there: the tool's as outside the block's on the
block's side of it, and the other way round. The tool's sliver of wall past the block is thinner than the
step a point needs to be clear of the bands, so its class was refuted without a proof and stayed, while
the block's was turned over: one wall gone and its partner still there, and the body was not closed. A
proof for one operand's set at an edge therefore holds for a refuted set of the other operand's at that
edge too (`Against`). Where the loop was open and the faces so
classified do not join into a body, the refusal names the open loop.

**Two edges at one place.** An operand can hold two edges between the same two vertices, each with
faces of its own, proved within the sum of their tolerances (`edges_beside`, `merge/p4.rs`): where
it thins to a knife within the tolerance, or where it touches itself along edges never glued into
one. Two edges of one face are the sides of a sliver of it and do not count. A loft that comes down
tangent to an insert's floor meets the round of a bin's pocket corner along the edge of the insert's
bottom and along the edge of its top, 1.66e-5 apart against 2e-5. The relation step mates the other
operand's edge with one of them only (`mate_stands_beside`), so the radial sector read at that
common edge holds the faces of one edge and misses those of the other: the sector of the knife's
bottom faces put the bin's wall, which rises above the knife, in the insert's material. In a union,
difference or intersection that radial sector classifies no face; the face is classified at another
of its common edges, or by a point (§4.3), and stays unclassified where every point it tries is on
the boundary. The coincident-face case of §5 at such an edge is unchanged. The edge left unmated
lies on the other operand's boundary too, so it stops the flood as a common edge does
(`mark_edges_beside_common`): the flood from the insert's bottom inside the bin's corner otherwise
went on across it to the insert's top and side, outside the bin, and the union deleted them. Last,
before the other operand's faces are copied, the faces kept on the two sides of such a place are
joined on one edge (`remate_edges_beside`): where none of the mate's faces is copied and the edge
beside the mate has a face that is, the common edge is mated with that edge instead; where the
common edge keeps no face of its own operand and an edge beside it does, the mate is mated with that
edge. A pair is mated only when `coincidence_bound` proves it within the sum of the two edges'
tolerances, the bound by which two edges of one operand stand at one place, and the edge the copied
faces take then covers that bound and the other edge's tolerance
([validity-and-tolerances.md](validity-and-tolerances.md) §8). Left as it was, the insert's top was
copied onto an edge of its own beside the bin's floor arc, where the bin's wall stayed, each edge
with one face, and the solid leaked out through the slit between them.

![A section across the bin's floor arc at its rounded pocket corner. The bin lies below its floor and beyond its corner wall; the insert sits on the floor, its top coming down to the floor past the wall in a knife. At the wall the bin's edge E43 (floor | wall) and the insert's bottom edge E42 meet at one point; the insert's top edge E45 lies just above it, 1.66e-5 from E42 against 2e-5, drawn enlarged. Before, E43 was mated with E42 only; now E45 stops the flood, the sector at E42 classifies no face, and E43 is mated with E45 before the copy.](booleans/edges-at-one-place.svg)

### 4.3 Away from the edges: a ray

`classify_remaining` (`merge/p4.rs`) takes a point on an edge of the face (at 0.45678 of each edge's
interval in turn for A's faces, 0.456789 for B's) and classifies it against the other body with
`p1::classify_point_editing_disabled`, which is `BrepQuery::point_3d_classify` (`query/brep.rs`):
- the boundary solve runs first: a point on a vertex, edge or face of the other body classifies to
  that entity, which is no region, and the next edge is tried (#6472). A face set none of whose edge
  points finds a region gets no class, as upstream: a face of A then stays in the result, a face
  of B is not copied (`make_other_faces` copies the kept ones);
- a body with one region answers without a ray;
- otherwise a ray is fired along +x, then −x, then ±y, then ±z, until one finds a region
  (`CLASSIFY_RAYS`). `bp2::ray_fire_with_bbox_and_solver` (`topology/brep/p2.rs`) solves the ray
  against the body's cache trees (`SolverOperation::Rayfire`), takes the closest hit and, among hits
  at the same distance, the one of lowest dimension (a vertex before an edge before a face), and
  classifies the start point by stepping back from the hit along the ray (`local_curve_sector`). A face
  hit within the body's tolerance of the face's boundary is taken for a hit on that edge or vertex:
  the ray may pass the edge farther off than its own tolerance (1e-12 here), and near enough for the
  solve to take it for meeting one of the edge's faces and not the other. A hit
  closer than `EFF_ZERO (1 + max |start|)` fails that ray, and the next direction is tried. So does a
  ray that grazes the curved edge it hits (`ray_grazes_edge`), and one that reaches the edge it hits
  in the surface of one of the edge's faces (`QueryFailure::RayAlongFace`): stepping back from the
  hit then runs on the boundary between two of the edge's sectors, and the edge's sectoring without
  the force finds that face coincident instead of taking a side by rounding. A vertex hit is
  classified by a vote of the edges and faces round the vertex, each reading the ray against its
  own faces alone; when the votes name more than one region (`QueryFailure::VertexSectorsDisagree`)
  the ray fails too. An edge's two faces bound the space round the vertex only near that edge: a
  ray leaving the vertex across the end of a seam between tangent faces, under the face that ends
  the seam, is on the far side of the seam's faces and still in the material. Every ray failing
  leaves the point unclassified (`QueryFailure::RegionNotFound`). The grazed edge, the edge reached
  along a face and the split vote are refused only where the region is read (the classification,
  region nesting): the body's ray fire (`ray_fire_kept`), which answers what the ray meets, returns
  the edge or vertex hit with no region. A ray that runs along a
  face it starts on is answered there with the first face it crosses after its start, or with the
  edge or vertex where that face ends, if it ends before.

**What reads S.** The hits are roots on the surfaces themselves: a procedural blend is evaluated as
its net only for the solve's rough guess, and the local solve meets its tolerance on S
(`surface/surface_point_solve/p2.rs`). The cache trees the global solve searches are built on the
nets, with each box grown by its definition's certified ε (`surface/surface_cache/p3.rs`,
`definition_bound`), so no hit on S is lost to a box that holds only B.

**What is not proved.** Ray casting is the standard parity test on a closed boundary [5, 7], and it
is exact only when the ray meets the boundary transversally and away from edges. The port does not
prove that: a ray grazing a face, or a hit on an edge or vertex, is resolved by the lowest-dimension
rule and the local sector, and the sector test of §4.2 is decided by angle thresholds (10°, 0.5°) on
step-off points. Neither is a certificate in the sense of
[definitions-and-certificates.md](definitions-and-certificates.md) §4. A classification proved
with exact predicates [11, 12] or with interval enclosures of the sector test is open work.

### 4.4 Select

`region_keep` and `coincident_keep` (`merge/p4.rs`) are the regularized operations [1]:

| operation | a face of A is kept when it lies | a face of B is kept when it lies | a coincident pair is kept when |
|---|---|---|---|
| union | outside B | outside A | the faces bound material on the same side |
| intersection | inside B | inside A | the same side |
| difference A − B | outside B | inside A | opposite sides |

A coincident pair on opposite sides of a union, or the same side of a difference, is deleted: those
are the faces a regularized operation removes. The result's regions take their solid or void flag
from the source regions they came from (`result_solid`): union solid if either was, intersection if
both were, difference if A's was and B's was not. A region with no record of its sources (no face of
B was copied into it, because B's faces all lie on its boundary, as when a union fills a void
exactly) that a deleted face joins to another such region takes the class a deleted face has on both
sides: solid for a union, void for an intersection or a difference (`deleted_face_sides`).

A slice of A by an oriented sheet B keeps the faces of A on one side of B: the side its `SM_OT_SAME`
face uses bound. A sheet lies in void on both sides, so the sector's region does not tell the side;
the orientation of the sector's face use does. One case differs from upstream. At a lamina edge of
the sheet (an edge of B lying in a face or on an edge of A) the one sector is the whole turn round
the edge, from one side of the sheet to the other: the faces of A on both sides are found in it,
and read from its face use both got one class, so neither part of a body cut through was closed.
At such an edge, classify B in A's material sector (`lamina_side_classify_at_edge`,
`query/edge.rs`). When B enters the material, each side of B borders one wall of A. The wall's
edge use facing the material runs opposite to the edge use on that side of B, as radial partners
do. This also decides a cut from a concave edge that leaves more than half a turn of material
on one side. Both walls can then point into the same half-space of B's tangent plane.

Without a material sector that B divides, read the half-space the face of A leaves into, as
before. A face within 10° of B's plane gives no half-space reading. A flood set that reaches
both walls can mean a touch from outside (`on_one_side`, `merge/p4.rs`). In either case keep
the original sector's reading. A reading that fails at every point of the edge fails the slice.

## 5. Coincident and near-coincident faces

**Coincident faces.** Two faces on the same surface share a region, and its boundary is their
intersection. In step 1, `intersect_topology` runs the coincidence check on each face pair before
SSI (`topology_intersector/p2.rs`); a coincident pair gives copies of both faces' edge curves trimmed
to each other instead of an SSI curve (`face_intersect`, `topology/face/p3.rs`). In step 3, a radial
sector that finds a coincident face use hands the pair to `fix_face_coincidence`, which runs
`check_face_coincidence`, `TopologyIntersector::merge_coincident_surfaces` and
`finish_face_coincidence` (`merge/p1.rs`, `topology_intersector/p3.rs`): every unmated edge of one
face is merged into both until the two faces' edges are all mated, at most
`MAX_COINCIDENT_SURFACE_PASSES` passes. If that changed the topology, the classify step starts again.

**Coincident edges between related vertices.** Before that imprint, `relate_coincident_edges`
(`merge/coincident_edges.rs`, called from `fix_face_coincidence` once the check asks for a merge)
relates an unrelated edge of one face to the one unrelated edge of the other that joins the vertices
related to its two ends, when `certified_line_gap` proves the two curves within the larger of their
two edge tolerances of each other over both intervals (a Hausdorff bound with every rounding
counted; one of the two must be a line, the other is taken through its certain hull points).
Otherwise the imprint copies each onto the other face as a second edge between the same two
vertices, and the two zero-area faces between the copies keep the result from closing (an arc that
grazes a coplanar box face, `boolean_api.rs` `an_arc_grazing_a_coplanar_box_face_joins`). Shared
ends alone relate nothing: two arcs that join the same vertices may bow apart, and a line and an
arc that bow apart by more than the tolerance stay two edges and are imprinted. An edge with more
than one such partner is left to the imprint. An edge already related to an edge outside the other
face that joins the same two vertices, in either body, counts as unrelated, under the same
certified gap: that body has two edges at one place. A trough tangent to the bottom plane has the
edge between the trough's two faces and the edge between the bottom's two faces on the line where
they touch (Figure 3). The relation moves to the edge the coincident pair shares, and since a
common edge then has no mate, the classify step starts again. Left on the trough's edge, the pair
was not matched and the other body's face was classified at the trough's edge as inside: with the
trough in the primary, its bottom face got no class, so a difference kept both faces and an
intersection two copies of one; with the trough in the other body, a union deleted the face the
pair shares (`engine` `a_box_filling_a_trough_that_touches_the_bottom_cuts_and_intersects` and
`..._combines_with_the_cradle_as_tool`).

![A section through a block whose circular trough touches the bottom plane at one point P, with a box drawn dashed over the block's outline, filling the trough. Beside it, the neighbourhood of P enlarged: two wedges of material meet at P; above P the edge e1 between the trough's two faces, below P the edge e2 between the bottom's two faces, both at P. A note says the box's bottom is split at P, its split edge was related to e1 while the coincident bottom faces share e2, and the relation now moves to e2.](booleans/coincident-edge-pair.svg)

*Figure 3. Look at P: two edges of the cradle lie there, and the coincident bottom faces share
e2, not e1.*

**Vertex placed by its best certified edge crossing.** An intersection curve that ends on an edge
places the boolean vertex there; several curves can end on one edge near one point, and the first
one found placed it upstream. A later crossing with a smaller misplacement bound along the edge
(the points' gap over the sine of the curve's angle to the edge) moves the vertex definition only
when two certificates hold over the stretch of the edge between the first placement and the new
one, each a bound over the whole piece in outward-rounded interval arithmetic
(`curve_piece_gap_bound`, `query/curve_surface_gap.rs`): the edge stays within the definition's
tolerance of the other object (face, edge or vertex), and of the curve whose crossing placed it
first. A grazing first crossing runs along the edge and certifies the stretch it covers; a steep one
leaves the edge at once and certifies only a stretch within the tolerance. Every candidate is
certified from the first placement, so the result does not depend on the order the crossings arrive
in. A surface without a NURBS net (an offset surface) or a curve kind without NURBS data gives no
certificate, and the vertex keeps its first placement (`VertexDefinition::place_by_crossing`,
`topology/proto_topology/p1/proto.rs`).

**How coincidence is decided.** `Surface::coincidence_check` (`surface/surface/p8.rs`) is exact only
for the plane: a plane is parallel within the angle that moves its far end by the tolerance and
passes through the other's origin (`surface/plane/p1.rs`). For other surfaces the base check is
sampled: a 6 × 6 grid of points dropped onto the other for whole surfaces, and for an overlap a
boundary curve of one meeting one of the other where the surfaces agree to second order, or the
middle of one dropping onto the other where they agree so. They agree to second order when their
points, normals and normal curvatures match, the curvatures in three directions: the first
surface's two parameter directions and the one between them (`check_shape_match`,
`surface/surface/p3.rs`). The normal curvature is a quadratic form in the direction, so two
directions leave its twist free: two saddles z = cxy and z = -cxy touching at the origin agree
along x and y and differ only along the diagonal. Agreement at one point can also be a contact of
higher order: a profile swept along a bending path and the same profile extruded straight touch
along the profile, and where its arc runs into a wall the path's bend lies in both surfaces, so the
two agree to second order at that point and part as the cube of the distance
(`a_profile_swept_past_its_own_straight_cut_touches_it_at_one_line`, `solidcore-ops/tests/boolean.rs`).
So a point where one of the two is a cone or a sphere counts only when they are not proved apart
beside it. A smooth piece that shares a patch with a cone or a sphere lies on it all over, so a
point of the piece off the whole cone or sphere, by a closed-form lower bound with its rounding,
proves that they share none; it must lie off by a hundred tolerances, towards every corner of
every smooth piece that holds the point (`match_is_one_point`,
`surface/surface/one_point_match.rs`). A sampled check is not a proof; deciding coincidence from the
definitions (two quadrics by their coefficients, a definition against its own copy by identity, a
B-spline pair from the composed implicit field as `ssi/src/coincide.rs` does) is open work. Only the merge gate decides from definitions: `faces_coincide` (`merge/p1.rs`) decides cone (a cylinder is a cone of semi-angle 0), sphere and torus pairs by `Surface::same_analytic_surface`. Two cones or two spheres that are not one surface (axes or centres apart) still count as one over the two faces' boxes when an enclosed bound keeps them within the tolerance there: the box is halved across the axes until a Lipschitz bound on their separation decides each part that can hold either surface (`revolved_within`, `surface/surface/p8.rs`; two arcs through the same corners about centres 8.4e-5 apart stay within 1e-10 over the sliver they share). The intersector's coincidence check is still the sampled one. It compares whole surfaces, so for two round walls the intersector also decides from the definitions where both faces reach (`Surface::is_one_wall_inside`, #36787): a pocket wall that leans by 1e-5 rad and the straight wall raised from the pocket's floor part by 1e-3 at 100 mm, but over the pocket's 1 mm they are one wall, and the crossing the two surfaces have in that band is no edge. The two axes must lie within the faces' intersection tolerance of each other over the box both faces share, and the same enclosed bound must keep the walls within it there; two walls that touch from outside have their axes apart and stay a tangent contact. Two walls standing end to end share only a rim, whose box is as thick along the axis as the two tolerances it was grown by, and are no pair (`Surface::axis_runs_farther_than`). Taking two such walls as one can also leave their rims farther apart than the merge closes (a pocket of radius 1.94 filled by a cylinder of radius 1.940015). A boolean refused on two operands with such a pair therefore runs once more with those walls apart (`Kernel::with_leaning_walls_apart`), and the second answer stands, whether built or refused; so does one whose result the operation layer's own tests refuse (`past_leaning_walls`, `solidcore-ops/src/boolean.rs`); a cancellation or a spent work limit ends the first try as ever. The merge gate, the sector test (`faces_share_one_wall`, `query/face/p1.rs`) and the run along a copied edge (`coincident_copy_run.rs`) accept the same pairs. The sector test also tells two planes apart from their faces (`faces_on_other_surfaces`, `query/face/p1.rs`): two planes closer than 0.001° at a common edge are not coincident when a point of either face is proved to lie farther than the two faces' coincidence tolerance (the coincidence rule below) from the other's plane (walls through a common edge at a tiny angle, within tolerance near it and apart beyond); two planes whose gap cannot change by that tolerance over the faces (the sine of their angle times the diagonal of the faces' box) stand at an offset and part only past the two zone tolerances' sum, the intersection tolerance at which `edge_solutions` placed their common edge on both. The gap is read on each edge curve dropped onto its face's own plane, since the exact edge lies on the plane within the edge's tolerance τ_e of the curve while the curve may stand τ_e + τ_f off it; the band grows by τ_e times the sine of the planes' angle for that. The proof is an enclosure, never samples: a line's ends, and on a B-spline or conic edge the ends of its Bézier pieces, halved by de Casteljau while their hull leaves the band. Two planes, two different kinds (tangent, they can stay within the tolerance over a patch) and any pair with an offset, B-spline, extrusion or revolution keep the sector's answer.

**Walls a hair apart.** Two parallel planes, or the walls of two cylinders of about one radius on
parallel axes, that stand farther apart than the coincidence tolerance are two places, but some steps
still take what lies within the sum of both operands' tolerances for one. For the planes, both
operands are read at an eighth of that distance before the faces are paired, where each passes its
check there (`distinct_parallel_planes`, `boolean/operand_tolerances.rs`). Two such cylinders, as a
rod through a bore of its own radius, cross in two lines and leave a crescent on either side, whose
thickness is the distance (`distinct_parallel_cylinders`; two rods end to end meet in their rims alone
and have none). The lines run nearly along both walls, so where a seam lies beside one of them the
finer tolerance parts what the operands' own took for one line, and the boolean can be refused.
`boolean_with` of two solids therefore runs first with the operands tightened to resolve the crescent
(`with_walls_apart`, `solidcore-ops/src/boolean.rs`), takes a sound body that has every piece of the
operands, and otherwise puts both operands back and does what it does for any others (tests
`a_rod_through_a_ring_of_its_own_radius_a_hair_off_its_axis` and
`a_rod_whose_seam_lies_where_its_wall_crosses_the_bores_joins`). The other entry points (the copying
union and intersection, unions of a list, imprints, trims) do not make that run.

![A ring seen along its axis with a rod of the bore's radius in it, the rod's axis d to the right of the bore's, drawn far too large. The two circles cross at the top and the bottom. On the right the rod reaches into the ring by a crescent d thick, on the left the same crescent is a gap. Beside it, two bars over the distance d. Before: up to 0.00001 mm one wall, from there to 0.00002 mm some steps take the two for one wall and others for two, past that two walls. Now: up to 0.00001 mm one wall, past it two.](booleans/walls-a-hair-apart.svg)

*Look at the band between 0.00001 and 0.00002 mm: the steps of the boolean disagreed there on whether
the crescent is there, and both operands are now read finely enough to see it.*

**Near-coincident strips.** Two planar faces crossing at a small angle θ meet in a line fixed only
to tol / sin θ. The crossing is no event when, on each side of it, one of the two faces lies over its
whole boundary within the intersection tolerance of the other face's plane. Then the two faces lie
within that tolerance of each other wherever both exist beside the crossing (the distance to a plane
is affine, and its maximum over a compact face is reached on the boundary): one coincident pair. The
certificate takes every edge of the face, inner loops included, through its hull points (a line's
ends, a B-spline's control points, with their coordinate errors). Each hull point's slack adds its
offset from the face's own plane and the edge's tolerance times the planes' sine (`boundary_slack`),
since the face is the region its trims bound in its own plane. A boundary that bows outside the band,
a hole or notch edge past it, or an edge with no certain hull, so no face bounds that side, keeps the
crossing as an exit. The rule needs each face to cross the line: an edge end strictly on either side
of the other plane, beyond the same slack. Two faces meeting only along their boundaries, as at a
shared edge, are intersected as upstream does. Upstream still makes
the crossing an edge, whose ends are picked per body and never related, and `make_faceuse` then fails
(`SM_ERR`). The port decides the rule from the planes and the faces' boundaries before the face pair is
intersected, and makes no curve, edge definition or vertex definition for such a crossing
(`topology_intersector/coincident_strip.rs`, `crossing_inside_coincident_pair`; test
`solidcore/tests/wr_614_coincident_strip_crossing.rs`). The rule is for planes only and the default.

Such a strip needs its edges on both faces. Its corners are matched at the intersection tolerance,
but a line across the face comes only from the faces beside the strip, whose curves are read on an
edge within the intersector's own tolerance, half as large or less. Two box bottoms turned against
each other by 0.2° about a line 2 above them have their edges 1.22e-5 off each other: the corners
were matched, the crossing was dropped, neither face got the line of the other's edge, and the merge
found no sector there (test `a_box_turned_a_hair_about_the_side_it_shares_is_joined`). `missing_strip_edges` gives each such edge the
line between its two matched corners, where all of the edge is within the tolerance of the other plane
and that line runs inside the other face from corner to corner. It does so only where it is asked to
(`ContactReadings::with_strip_edges`, which also reads the strip as one patch); elsewhere it notes the
strip, so that an operation no other way builds is tried again that way, last of all. The result follows
one of the two planes over the strip.

A flat wall that leaves a round one at a shared corner edge by a tiny angle s touches it again
`2 r s` further on, never deeper in it than `r s² / 2`. Within the tolerance that second contact is no
event either, and it is dropped once the strip between it and the edge is proved to lie within the
tolerance of the round wall (`Wall::holds`, `topology_intersector/curved_strip.rs`; test
`a_sliver_of_a_face_beside_a_round_wall_is_pressed_past_its_rim`).

Two decisions it relies on are made once, before intersecting, for line edges. A vertex of one
operand within the intersection tolerance of a line edge of the other, off its ends and off its line
by more than rounding (a near miss), is an event there: the edge is split at the vertex's drop and
the two are one proto vertex (`split_edges_at_vertices`, `topology_intersector/p2.rs`). A vertex on
the line to rounding is its own drop and stays with upstream's vertex/edge classification. A vertex
exactly the tolerance off the edge, to the drop's rounding, splits it too where a face of the edge
reaches the vertex, but not where the vertex is a pole, a point inside its face that is no corner of
the body. That last case cannot always be decided from the place alone: when the result is
refused and an edge was split so, the operation runs once more splitting only at vertices strictly
within the tolerance, and that result is taken if it stands (`session::settling_contacts`,
`solidcore-ops`; `ContactReadings::strict`). So it does where the result stands but came apart: the
wall a tolerance thin can end as a solid of its own, two faces that meet all round, which passes
the check beside its block and not alone. The result without the split is then taken if it stands in
one piece (`session::settling_splits`). The same retry holds for a vertex that splits an edge
beside a seam of the other operand: it goes to the seam, and a refused result is tried once more
with the vertex merged as without the seam (`ContactReadings::on_loose_edges`) in two cases. Where
the edge's own tolerance covers the seam's point (an edge read from a file up to 0.04 beside its
face) it stays on the edge; where that point is more than a tenth of the tolerance away (a screwed
groove cut deeper by a disc a hair narrower, whose walls run 2e-5 apart) it goes between the two.
The last retry is for a flat face and a cylinder's face that stay together along a strip only
(`ContactReadings::along_all_over`; §6, "A flat side a hair inside a bore"). Two line edges whose ends then lie within
their intersection tolerance of each other, end for end, are one coincident interval (points at the
same fraction along both are an affine distance apart, so the ends bound it), and a point where the
two cross gets no vertex definition (`coincident_line_edges`;
`ProtoTopologyManager::set_coincident_edges`). That holds for the crossing of the two edges and for
the end of a curve that runs along them: a curve at an angle φ to the pair is placed along it only to
tol / sin φ. The end of a face pair's curve that crosses both edges at a clear angle is an event of
its own (`crosses_edges_clear`): `Curve::crossing_reach` encloses a stretch about the end on which
every tangent of the curve makes at least 10° with each edge, so a curve that bends to run along the
pair near its end is not taken. Nor is an end within tol / sin 10° of a corner of either edge where
the whole stretch of the curve is proved no longer than that (#38274): the curve then only cuts off
the corner, the one point where the two faces meet. The length does not settle every corner, so
a sweep of a solid whose union is refused runs it again with such ends read the other way
(`kernel::CornerEnds`, `settling_corners`). A face that holds one edge of the pair and passes
through the other edge's face plane along that curve (a twisted face above a cut whose edge lies on
the body's edge) is then split along it, and the curve's end gets its vertex on both edges. The rule reads the curve the
surface intersection gave. Two such faces touch at that point, so with the faces a little apart
within the tolerance their curve turns before the pair and has no end on it; the rule does not see
that curve. Measured on the twisted-leg case of `solidcore-ops/tests/boolean.rs`: the cut moved back
by up to five times the tolerance, or down by up to the same, is built with the closed-form volume;
moved up by 5e-7 to 1e-4 mm it is refused (the leg's remnant below the cut is thinner than the
tolerance); moved forward into the body by 5e-7 to 1.5e-5 mm it removes nothing, which is wrong, and
moved down by 5e-6 mm the result fails the check with a slow point on one 2D curve. The last three
are open. An interval of a straight intersection curve whose
ends lie on one straight face edge is classified on that edge when both ends lie within the
intersection tolerance of its line (`CurveClassification::classify_edge_interval`). Such a certified
run is coincident, not "maybe": upstream's `AreCoincidentMaybe` would remove it as mislabelled when
it is short beside its edge, and the two edges were then never made one. A curved run proved within
the intersection tolerance of its edge by enclosure, from where it crosses the edge to the edge's
vertex and inside the other face, is kept the same way, but only while the curve's next point on
either side of that vertex lies farther from it than the radius within which the imprint combines
two vertex definitions (`run_vertex_is_crowded`, `intersect/curve_class/p7.rs`): closer, the vertex
is not held apart from them and the run is removed. The same goes for a run the curve ends with
at that vertex: it has no neighbour past the vertex to be joined to by mistake. A run within the intersection tolerance is a
speck, which collapses onto its vertex.

**A whole ball's poles and seam.** They are where the sphere's parameters begin and end, no feature
of the ball, yet a cut whose corner line passes 2e-5 beside both poles of a ball of radius 10 was
refused: the arcs' ends were taken for the poles, and an arc within the tolerance of the seam for
the seam. Where an operand is one whole ball and the operation does not stand as the ball lies, it
runs again with the ball turned about its centre, to two fixed positions in the ball's own axes, and
the first result that stands is taken (`session::settling_turned_balls`, `solidcore-ops`). The
caller turns a copy of the ball (`boolean::turned_ball`) and hands it to the same boolean, which
knows nothing of the turn; the copy keeps its face, edges and attributes in their order. A ball
that has been cut already is not turned: its seam ends on edges that stay.

**A face on the surface of the other body's face.** A tool face T that lies on the surface of
a face B of the other body (a hole recut coaxially at the bore's own radius) meets B in a
coincident pair, which copies B's edges onto T, and meets each neighbour F of B across an edge E
along E itself, since T and B are one surface. The surface/surface curve of F and T then runs
along E a few microns off it wherever E stands off the surface by its tolerance, and made a
second edge on T beside E's copy, both related to E ("another entity is already related").
Such a run is dropped from the pair (F, T) before any edge or vertex definition is made of it
when B and T are proved one surface from their definitions over E's box
(`Surface::same_analytic_surface`, coaxial cones and cylinders of equal radius, equal spheres and
tori), the coincident pair (B, T) has a curve that is E whole on B, and every end of the run on
an edge or vertex of T is also an end the coincident pair places there
(`topology_intersector/coincident_copy_run.rs`, `drop_runs_along_coincident_copies`; test
`boolean_api.rs` `a_bore_recut_coaxially_at_its_own_radius_keeps_the_block`).

**Tangent along the copied edge.** When F is tangent to B along E (a slanted wall that leaves
a flat side face smoothly, a spline round on a plane), F also touches T tangentially along E, and the
curve of (F, T) is fixed only to the strip beside E where F stays within the intersection
tolerance of T: the marching finds it anywhere there. It then runs along E near E's ends and
leaves E's band in between (an imported wall within 1.1e-6 of the plane 1.4 mm from E: the
curve 6.96e-4 off E, beyond E's band of 5.16e-4), and each piece off the band ends at points
inside T that no other curve reaches, beside the split points the coincident pair's copy of E
makes on T's edge along E: two vertices and two edges of T for one, which `Relate` refuses.
The rule above then reads the curve as a chain: consecutive intervals of the curve on F whose
ends all lie on E (on E or at its vertices), each running along E (its middle classified to E)
or leaving E and coming back to it (a detour: its middle inside F, or left unknown by the
classification; any other class ends the chain). At least one is a detour, or a run along E
whose middle T's classification reads inside T or leaves unknown rather than on T's edge G
along E: on the far side of the same rib the curve stays in E's band all along but strays
past G's band (1e-5) in the middle, which made the same second edge inside T. A run counts so
only where the pair's copy of E lies on such an edge G of T. Where E lies inside T (a block
standing on a larger face), T reads the run and the copy alike inside itself, the merge makes
them one edge, and the run is kept (test `boolean.rs`
`a_block_joined_on_a_larger_face_keeps_its_intersection_curves`). E's band is
the cross-section tolerance from both zones (`xsect_tol_3d_from_zones`), up to twice E's
tolerance (5.16e-4 against 2.58e-4 there). A chain of runs alone is dropped on three facts
together: each run's middle is classified to E on F; the coincident pair (B, T) copies E
whole; B and T are one plane within tolerance over E's box. Together they put the dropped
piece within about E's band plus G's band of G, so it is the copy. If F is not tangent but
crosses T's plane next to E, the drop only moves T's split from the run to G, across a strip
of T no wider than E's band. This is an argument at E's tolerance, like the detour's, and it
does not need the run rule's tie (the run's middle on T reading as the copy's does). The
whole chain is dropped from the pair, on both faces, when:
- B and T are proved one surface over E's box, one plane by the plane test of
  `query::same_surface` (its rounding counted) or by `same_analytic_surface`;
- the coincident pair (B, T) has a curve that is E whole on B (it imprints E's copy on T);
- no interval of the chain is vertex/edge/vertex on T, and its two outer ends, and every
  inner end T's classification puts on a vertex of T or on an edge of T other than the ones
  the pair's copy of E runs along, are ends the coincident pair places there (as for a run);
- no other interval of the intersection ends on E strictly inside the chain's stretch of E,
  where the drop would leave it with nothing to meet;
- every other interval that ends where the chain does on F (at the same vertex of E, or at the
  same point of E) is read by the other body at the chain's end there. Where one is read
  elsewhere, such as the coincident pair's curve along B's next edge, read as ending on T's
  next edge a little short of the corner the chain ends at, the chain's end is what brings that
  end to the corner. Without it the end splits T's edge beside the corner, and E's vertex cannot
  be one with both points (test
  `boolean.rs` `a_slab_cut_out_of_a_strip_between_rounds_is_cut_out_of_the_part`);
- every detour is certified tangent: the strip of F between the detour and E's trim between
  its two ends lies within the intersection tolerance of T's surface (a plane or a cone),
  by the certificate of a curve over a strip of a curved face within the tolerance of a
  coincident pair's face (`topology_intersector/curved_strip.rs`, `detour_within`): the boxes
  of both pieces' certified hulls and of their two junctions bound the strip in F's parameter
  plane, F's net over every slab of them is enclosed against T's implicit equation
  (`off_surface_bound`, every rounding counted, plus the net's certified distance from F's
  definition), and the detour is tied to its UV curve by `curve_uv_gap_bound`.

Then every point of F between the detour and E is within the tolerance of T, so at that
tolerance F meets T along the whole strip and E bounds it as well as the detour does; and the
pieces along E are E within its band. The copy of E that the coincident pair imprints is the
chain's one edge. The certificate bounds F's distance from T over the strip, not its angle:
F may really cross T at the detour (tangent to T at E with height a s² (d − s) at distance s
from E, it passes while 4 a d³ / 27 ≤ tol and crosses T at s = d). The drop is still right at
the tolerance: moving the cut from the detour to E only changes the side of the cut a strip
falls on that lies within the tolerance of T everywhere. F leaving T between E and the detour
by more than the tolerance fails the enclosure, and the curve is kept. A curved coincident pair is covered where `same_analytic_surface`
proves B and T one cone or cylinder (the strip is enclosed against a cone); spheres and tori
are not (the enclosure takes planes and cones only). F must be a B-spline face or a procedural
blend whose net's bound is proved (`detour_faces` asks for the proof; a blend built with
"Certify geometry" off has a net too, but its bound is a sampled estimate); an analytic F meets a plane or a cone in a curve
computed from the two definitions, which does not stray, and any other F is intersected as
before. A detour from one vertex of E to the other, with no end classified to E itself, is
not covered: the certificate names E from such an end, so that chain is refused as before. A curve that never leaves E's band and that T reads on its edges all along is the run
rule's, above (tests `boolean.rs` `a_slab_pressed_onto_an_imported_rib_side_joins_the_part`
and `a_slab_pressed_onto_the_far_side_of_an_imported_rib_joins_the_part`).

**One point per proto vertex.** Each body classifies a curve end within its own band, so a point
1.4e-5 from a vertex of each body classifies onto both even when the two vertices are 2.8e-5 apart,
beyond the 2e-5 they may differ by. `find_or_create_proto_vertex_pcs` (`proto_topology/p3.rs`)
makes no proto vertex for two classifications onto vertices farther apart than the two vertices'
intersection tolerance; upstream made one with that distance as its tolerance and merged the two
vertices. The rule is for vertices only: an edge's or a face's classified point follows parameters
that may not be settled yet (`ResolveOverlappingProtoEdges` re-parametrises overlapping edges, whose
first points can lie 18 mm apart in an outset of `Boolean/extrudeHoles1.smb`), so their distance
proves no separation.

**One point per crossing of an edge with a face.** A face pair's curve ends where its own face's
surface meets the other face. At an edge with a loose tolerance τ the two faces' surfaces lie up to
τ off the edge's curve, so their two curves end at two points of the edge, up to τ / sin φ apart
along it, φ the angle between the edge and the face it crosses, whatever the angle at which the
curves meet the edge (an imported edge of tolerance 4.0e-3 crossed at 1.3° to 1.8°: the ends 0.057
apart). Both are the one crossing of that edge with that face. A proto vertex's ball cannot take
both in: the capture distance stays below half the smallest distance between two vertices of either
operand, so that no ball reaches two vertices the body keeps distinct (`intersect_insert_relate`,
`topology_intersector/p2.rs`), and the two points lie farther apart than such vertices do. So the
lookup of `find_or_create_proto_vertex_pcs` (`find_proto_vertex_holding`, `proto_topology/p3.rs`)
holds a point in a proto vertex by its ball or by its crossing: the proto vertex has a definition on
the same edge and the same face, and the edge between that definition's parameter and the point's
is proved inside the band of the face (`edge_piece_in_face_band`). The band is the tolerance that
puts a point of the face on the edge: the zone of what was classified with the edge's zone, or with
the gap at which either of the two points was taken to be on the edge where that is wider (a point
the face's trims put there, below), up to the most a local tolerance may be, 1000 times the zone
([validity-and-tolerances.md](validity-and-tolerances.md) §5.1). Inside the band the edge lies in
the face, and where on that piece it passes through is not determined. The proof is a bound, not
samples: a part of the piece is within half the sum of its two ends' distances to the surface and
its length (an enclosed upper bound, `Curve::length_bound`), parts not proved are halved (ten times
at most), and a piece not proved stays two points. The edge must also cross the face at both
points: the sine of its tangent against the face's normal at least 0.017, the angle below which
the coincidence check takes a curve for running in a surface (`COINCIDENT_TANGENT_SINE`). Two
points where the edge is tangent to the face are the ends of a stretch the two share, and stay
two (an edge of tolerance 7.6e-3 running 4.5e-3 off a face: two curve ends 0.019 apart on it,
their distances from the face 4e-5 apart). With two vertices for one crossing the intersection
loop stayed open between them.

An edge can cross a face below that angle, too. A round of radius 10 that ends 7.5e-4 past a wall
crosses it at a sine of √(2 · 7.5e-4 / 10) = 0.0122. Below 0.017 the points are one crossing only
where the edge is seen to pass through the face. `2 band / sine` is as far as a straight edge goes
from one side of the band to the other. The two points are no farther apart than that at a sine of
0.017 (2.4e-3 for a band of 2e-5). The edge runs through the face the same way at both. That far past
either of them, at the sine there is, the edge is out of the band, on one side of the face before
them and on the other after them. An edge that touches the face goes in at one point and comes back
out at the other, or is still in the band, and its two points stay two
(`a_shallow_crossing_is_one_place_and_a_touch_is_not`, `proto_topology/p3.rs`), also where it
crosses the face farther on (`a_touch_before_a_crossing_further_on_is_not_one_place`). So do points
farther apart, the ends of a stretch the edge and the face share: a cone's seam that a notch's wall
crosses at a sine of 2e-4 keeps the 0.2 they share as an edge
(`a_round_notch_overlapping_a_cones_seam_backwards_is_cut`).

**A spur on an edge in a face.** A tube's hole rim, read at a STEP file's tolerance of 0.01, runs
within that of an M4 thread's flank over about 80° of the hole, up to 0.0095 below the flank's curve
across the hole's wall. That curve is classified on the rim where the gap is within the rim's
tolerance (-13° to -54° about the hole) and off the wall beyond it: the piece on the rim ends at
-54°, where no other curve does, while the loop runs through its other end on the flank's curve
across the tube's outside, which meets the rim at -15° and -82° only. Imprinted, it left the loop
open. A proto edge on an edge of one body and in a face of the other, one end of which no other
proto edge reaches while an even number of others (at least two) run through the other, is taken for
such a spur and deleted after `ResolveOverlappingProtoEdges` (`drop_loose_edge_in_face_pieces`,
`proto_topology/p3.rs`), where both bodies are closed and manifold. Another body's curves may end on
its open boundary, where such a piece is the loop's own end, so there it stays (the shell an offset
rounds an inset with). A piece with both ends loose (two bodies touching along a line) or one
that continues a chain stays too: the merge may close the loop with it. So does a piece coincident
with a face, the copy of an edge a coincident pair places whole on the other body's face of the same
surface (a bore recut coaxially at its own radius, above). And so does a piece whose loose end is on
a vertex of its edge or on the boundary of its face: the edge or the face ends there, so the piece is
a whole line the bodies touch along, not a curve that left the edge, which ends inside both (the rig
case `booleans/3665-join-extrude-column-on-floor-and-curved-walls`: the seam of a channel's inner
wall lies on the line where a column standing in the channel is tangent to the wall, and the
column's top circle touches the seam in one point, where the piece ends).

Two edges that coincide, one of each body, are one proto edge. The crossing of the one's face with
the face beside the other runs there too, off the one by up to its tolerance. Where the gaps come
near the tolerance (a tool swept along a pocket's curved rim) a stretch of that crossing leaves the
tolerance of one edge, or of both, and becomes a proto edge in a face, with an end on the edges at
each side. Most booleans build with it. One that fails is done again without it
(`ContactReadings::without_lines_beside`, `session::settling_splits`): it is taken out before the
imprint (`drop_curves_beside_coincident_edges`, `proto_topology/p3.rs`) where no other curve
reaches it and its whole length is proved within the two edges' tolerances, taken twice, of the
edge they share (`curve_runs_along_strictly`, no samples).

**A curve end on the face's boundary.** An interval of a curve inside a face used to take an end
the boundary intersections left unclassified for a point inside the face
(`ClassifyFaceInterval`). Such an end is now classified by the face's trims first
(`classify_face_interval_on`, `intersect/curve_class/p7.rs`), and stays on the edge or vertex that
finds. An intersection curve that ends on its surface's natural boundary ends on the face's edge
there; where that edge's 3D curve lies farther from the surface than its tolerance (3.3e-3 against
2.8e-3 on an imported edge) the curve/edge intersection finds no crossing, and the end, taken for
inside the face, became a vertex short of the edge with the loop open beside it.

**A curve that runs along an edge without crossing it.** An interval between two points on a face's boundary edge that runs within the band of that edge is on the edge, not inside the face (WR-305). A curved interval runs along the edge when its ends are farther apart than the band and the whole curve over it and the edge piece between its ends' drops are proved within the band of each other on enclosures, the pair halved where the bound is too coarse (`curve_runs_along`); on a closed edge the pair may run through the edge's seam, and a piece whose ends are one point runs along it only all the way round. A curved interval with an end in the ball of one of the edge's vertices, past the band but certified within that vertex's tolerance as a whole (typically a round's arc leaving a straight edge tangentially at its end), raises the edge's tolerance to its certified distance (cascading to the edge's vertices) and is then on the edge (`EdgeToleranceRaise`). The fork read the interval's midpoint alone, which also took a curve bowing far out of the band between its ends, and a piece about as short as the band that crosses the edge (a sphere clipping a box corner by about the tolerance, whose arc on a side face cuts across the corner: taken as on the edge, the union failed to relate the operands' entities). An end the edge intersections find no crossing for (an arc 1.4e-11 from another arc, ending 2.8e-5 short of that arc's corner) used to stay unclassified, so the interval was imprinted as a second edge beside the first; now such an end counts as on the edge when it lies within the band of it and clear of its vertices, the curve is tangent to the edge (within the angle tolerance) at both ends of the interval, and the whole curve over the interval is proved within the band of the edge on control points: the curve piece's control points against the chord of its ends, those ends against the edge piece's ends, and the edge piece's control points against its own chord, rounding counted (`piece_within_band`); the end is then classified to the edge with its parameter on it (`CurveClassification::classify_edge_interval`, `intersect/curve_class/p3.rs`). Without the tangency (a curve that crosses the edge at the interval's classified end and stops a hair past it, whose short piece lies within the band whatever its angle) or the proof (another curve kind, or a curve that bows out of the band between its ends) the end stays unclassified. An interval whose ends both classify onto the edge is decided by the run test alone (a straight piece along a straight edge by its ends, a curved one by `curve_runs_along`).

**An edge that weaves about a face of the other operand.** A spline edge that should lie on a face of the other operand, and strays from it by the error of its own construction (a bead swept along a fitted helix on a cylinder: 8e-3 either way, against a body tolerance of 2e-5), crosses that face several times, and the face cuts a sliver off the edge's own faces between each two crossings. Those curves leave the edge and come back to it tangentially, farther from it than the band, so the run test above leaves them inside the face; imprinted, the slivers' sides run within tolerance of the edge and the result is refused ("Face has Coincident Edges") or the merge fails. After every pair is classified, `merge_runs_beside_edges` (`boolean/topology_intersector/edge_along_face.rs`) decides once per open B-spline edge, over the curves of all the other operand's faces in the edge's faces: when every piece that grazes the edge comes from a face on an analytic surface, is proved within one distance of the edge under 500 body tolerances (on enclosures) and runs parallel to it at both its ends, and at least one of those pieces has both its ends on the edge (it leaves the edge and returns: a weave, not a curve arriving at the edge), the edge's tolerance is raised to that distance and the pieces are classified as on the edge. That holds only for an edge that can be off by its construction and lies along those faces: one of its own faces is on a fitted surface, and the whole edge is proved within 1000 body tolerances of each of them. A plane that dips 1e-3 into the arched top of an extruded bar cuts the bar's end face beside the arch in the same kind of piece, but the arch is exact and leaves the plane by its whole height; taken as on the arch, the piece was gone, and the bar and the block above the plane shared nothing (`a_block_that_dips_a_little_into_an_arched_top_shares_the_dip`). An edge that runs flush with one of those faces for a stretch is held to neither condition: the end of the flush stretch is not imprinted across the wall, and with the pieces beside the edge imprinted more unions lose a shallow dip there. When one grazing piece is not (it is farther off, turns into the face, or is cut by a fitted face, against which neither is the exact one), nothing changes for that edge. An edge on a line or a conic is never raised this way. The module's docs give the argument and what it does not cover; `a_bead_whose_edges_weave_about_a_cylinder_joins_to_it` (`solidcore-ops/tests/boolean.rs`) is the case.

**A curve beside an edge both operands have.** Where some curve of the intersection is an edge of each operand from end to end, the operands share that edge, and a face of one at it can cross a face of the other at it at a shallow angle (a half joined to its mirror image, the walls leaning 6° to 7° out of the mirror plane). The two faces' curve is then fixed only to about the tolerance over the sine of that angle across the edge, and weaves about it, farther off than the band (1.4e-4 against a body tolerance of 1e-5). Imprinted, its pieces left slivers of both walls around the edge and the join was refused ("wrong sector"). `drop_runs_beside_shared_edges` (same module) drops every piece of that curve with both its ends on the shared edge, on both operands, when one of them is inside both faces and all are proved within 100 body tolerances of both copies of the edge, and raises the copies' tolerances to the largest distance. The faces may be fitted ones: the shared edge says where the boundary is. `a_half_with_leaning_end_walls_joins_to_its_mirror_image` (`solidcore-ops/tests/boolean.rs`) is the case.

**A tangent touch that reaches the curve's end.** Where a curve touches a boundary edge tangentially, the distance between the two grows with the square of the distance from the touch, so the curve lies within the band of the edge over a stretch much longer than the band, and the point the intersector reports is some point of that stretch (an intersection curve arriving at a face's spline outline tangent to it: reported 2.4e-9 from the edge, 2.6e-4 before the curve's end on it). When the curve also ends on the edge within that stretch, the classification had two points on the edge for one touch, and the piece between them, within the band whatever it is, was taken for a run along the edge: the edge was split at both, and the imprint left a face with no area between them (the cut for a round on a cone's flat: an invalid body at one radius, refused at another, right at a third where the intersector happened to report the end). Now a point solution at which the two curves are tangent (upstream's tangency angle, five times the angle tolerance) is moved to an end of the classified interval when the piece of the curve from it to that end is proved within the band of the edge (`piece_within_band`) and so is the piece of the same parameter length on its other side. A run along the edge starts where the curve comes into the band, so the piece before a point of it is outside the band once it is as long as the run; a touch has the band on both sides. Two curves of nearly one curvature (two arcs whose axes lie 8.4e-5 apart) stay within the band of each other over a long stretch, any piece of which is a run: the stretch is a touch only when the curve is out of the band a twentieth of the classified interval before the solution, the size below which upstream takes a run for a tangent touch. Two curves that cross at a small angle meet at the solution itself: it is on the edge, where a point of a touch is off it by half its angle to the edge times its way to the touch, so a solution nearer the edge than an eighth of that product stays. An end at a vertex of the edge is that vertex's: only an end inside the edge, clear of both its vertices by the tolerance and the vertex's own tolerance together, takes the solution. A solution within the band's length of the end is that end already and stays (`snap_tangent_touch_to_end`, `intersect/curve_class/p3.rs`).

**Two open edges tangent at a shared end.** Where a round runs out tangentially into a floor, the side face next to both is bounded by the round's end curve and by the floor's end line, tangent at their common end. They part with the square of the distance from it, so the curve/B-rep solve of a face-by-face merge can report them as one stretch (5 um long at a 0.5 mm radius) or as the end alone, depending on rounding. Taken as shared, the stretch splits both edges where they part, and the side face keeps it twice in its boundary: the merged shell then has edges with one face (a drafted L with a round ending at its inner corner was refused at walls of 2.499 and 2.5 mm and built at 2.501 mm). A stretch from an end of both edges to a point inside both is replaced by that end when the distance between the curves at its far end is the one their tangents and curvatures at the touch predict, at least half of it from the curvatures (`touches_not_stretches`, `boolean/topology_intersector/edge_touch.rs`). Edges that share a stretch have one curvature along it and are never taken for a touch. The point where the curve leaves the band of a face that edge bounds, which the solve can report beside the stretch or alone, is dropped as well. The two ends need only lie within the tolerance of each other: where one edge starts a hair past the other (the foot of a post that stands 5e-6 proud of a wall, against the wall's own top edge), the two cross once more `√(2 r δ)` on, 6 um at r = 3.5. That crossing is dropped where the distance their points, tangents and curvatures at the shared end predict is nowhere beyond the tolerance on the way to it (`crosses_beside_a_touch`): split there, the wall and the face over it no longer had one edge in common, and the shell was refused (`a_post_barely_proud_in_a_corner_of_the_open_top_shells`, `solidcore-ops/src/offset/tests.rs`). Ends farther apart are shared where their vertices' tolerances reach that far, as at a touch found on a fitted curve; the two are then compared from where both have begun (`a_post_barely_proud_under_a_sloping_top_still_shells`, in the same tests).

**The corner of a touching cut follows the refined curves.** Where a curve meets an edge and either is
off its surfaces, the meeting is moved to a point of the surfaces, the curve that was off is made to
pass through it, and the two curves are intersected again
(`refine_large_gap`, `intersect/curve_class/p2.rs`). Where they cross, the new solution is that point.
Where they only touch, as a level plane's cut and the rim of a bar whose top it touches, they run
within the tolerance of each other, and the solution can lie farther along them (1.6e-4 mm on a bar of
radius 5 mm). The curve was cut at the solution and the edge at the point, so the two shared the
stretch between and the split was refused ("partially Coincident Edges"). When the two are apart by more
than half the intersection tolerance, the solution's point is now the corner of both.
`a_posts_side_splits_where_the_plane_touches_the_rim_of_a_bar_or_a_hole` (`solidcore-ops`
`split/tests.rs`) is the case.

**Which of two glued vertices stays.** Two definitions of one proto vertex can leave two vertices
within tolerance in each operand, and `glue_coincident_brep_vertices` (`proto_topology/p3.rs`) glues
them into one. The first definition's vertex stays, unless only the other's lies on a seam: the
operand's own vertex at the end of a seam edge, or, where the imprint made both vertices, the one
made for such a vertex of the other operand. Both definitions can have that vertex: a point on the
rim's edge within the tolerance of its end splits nothing there and takes the vertex at the end. Then
the one made nearer to it stays. With three definitions or more, the first one takes
over the vertices that stay, and each still counts as what it was, the operand's own or made by the
imprint (`own_final_vertices`). The two operands' vertices become one vertex of the
result, so it ends on the seam whichever definition came first. A shell opened at the end of a loft
needs this: the cavity's closed rim is a curve whose own ends lie beside the wall's seam by up to
the rim's tolerance, and its vertex is on the seam.

**One image for each vertex.** Where two faces of one operand that are not adjacent come within the
tolerance of each other, as the two faces of a wedge do near its knife edge, the operand is thinner
than the tolerance there, and a vertex of the other operand lying on that stretch is on both faces.
Each face pair through the vertex gives its proto vertex a definition, and each definition imprints
its own vertex in the thin operand, the two a few tolerances apart. `set_relationships`
(`topology_intersector/p2.rs`, `combine_images_of_one_vertex`) combines the second image into the
first (`CombineCoincidentVertices`) when each relation would hold on its own, so the mate maps stay
one-to-one; upstream dropped the second relation and left its vertex without a mate. An edge the two
images share is squeezed away with them only for a proto vertex that straddles a seam (below), where
an edge's crossing and the seam's definition of the one proto vertex imprint two vertices that close
on that edge, and only when the whole of the edge (a bounding box of its curve) lies within the
largest of the three vertices' tolerances of the shared vertex: it is then a piece of the one point,
as a proto edge between two combined proto vertices is a self-loop dropped within its ends' reach.
Any other shared edge keeps the two images apart and `Relate` refuses. A face of the other operand
lying in that stretch can then be coincident,
within the tolerance, with a face of the thin operand that was already classified at another edge,
or that the coincidence repair (`FixFoundFaceCoincidence`) will not pair with it. When the two
surfaces are of different analytic kinds, they coincide only over such a tangent patch, whose
boundary the imprint need not draw in the other face. When the whole face lies within the tolerance
of the other face's surface, the face is the patch, a copy within the tolerance of that part of the
other face, and once every common edge has been visited it is classified as one
(`resolve_tangent_patches`, `merge/p4.rs`, for union, difference and intersection). That the whole
face lies there is proved, not sampled, and only for a face on a cylinder or cone against a plane
(`cone_face_gap_to_plane`): the plane's distance over the cone is linear along each generator and a
sinusoid round the axis, so its extremes over a box of angle and height are found exactly, and the
box holds the face because it holds the convex hulls of the face's edges (their ends for a line,
their Bezier control points for a B-spline) and the face's one loop does not wind round the axis. The
rounding of that calculation is bounded too (the comment on `cone_box_gap`). The face must also lie
within the other face's edges, not only on its plane: its vertices and three points along each of its
edges must classify to the other face (`points_in_face`). That part is sampled, not proved. Any
other pair of kinds, and a face that leaves the plane or the other face anywhere, is only possibly a
copy and goes to the ray. Where the operation keeps one copy of coincident faces, the copy is the
other face's when that face is kept, so the patch goes, and the patch's when the other face is
deleted. Where it keeps none (a difference of faces facing the same way, a union or an
intersection of faces facing opposite ways), a deleted other face takes the patch with it. A kept
other face still covers the patch, since the imprint drew no edge round the patch in it, so the
space between the two, thinner than the tolerance, lies against a face of the result, and the
patch stays to close it: a thin wedge less a part whose round grazes the wedge's plane keeps that
plane, which lies outside the part, and the sliver of the round on it closes what is left of the
wedge beside it. Which side of the other face the patch lies on is below the tolerance and is not
read. A patch of the other operand that stays is copied into
the primary like the other operand's kept faces, but not in the region its edges' radial sectors
find: lying on the other face within the tolerance, it can be put on either side of that face, and
on the wrong side it splits no region with the faces it bounds the result with, so the result has
no solid region. It is made in the region on the side of the other face where the operation keeps
the other operand's faces (`kept_patch_region`): the solid side for a difference or an
intersection, the void side for a union. This replaces a ray cast from a point within the tolerance
of the other boundary, whose answer there can go either way. The patches are visited again until a
pass classifies none, so a patch whose other face is classified by a later patch follows it; one
whose other face is still unclassified then is left to the ray. Two faces of one kind are left as
before.

This is the problem Segal's tolerant modeller and Jackson's local tolerances address [9, 10]: two
entities within tolerance are one, and a decision across that band has to be made once and kept by
every later step. The port's strip rule is one such decision; a general one for curved faces within
tolerance is open.

**The coincidence rule.** Whether two places are one (a point on a side of a surface's
domain, a curve along an edge, two points one vertex) is decided by one tolerance:
`coincidence_tol_3d` (`geom/tol.rs`), the larger of the contact tolerance (`contact_tol_3d`, §6)
and the two objects' zone tolerances, read by `within_coincidence_tol` at the tolerance or a
rounding of the copies past it (`γ_32` of the coordinates' size, as `within_contact_tol` reads a
contact). A zone tolerance is how far an object's stored geometry may stand from what it stands
for, so a place within it of an object is on the object by the object's own statement; two
places farther apart than both tolerances are on neither by either, and nothing makes them one.
Upstream reads such places at the intersection tolerance, the two zone tolerances' sum, twice
the zone tolerance where they are equal: one place up to 2e-5 at the default 1e-5, where the
contact rule (§6) takes circles overlapping by more than 1e-5 for two crossings, two places.
In that band, a groove more than 1e-5 and up to 2e-5 deep cut into a block face (a 50 mm
block less a box reaching `depth` past its face, 10 wide) comes out as the block unchanged,
and a boss overhanging a cut ball's rim by as much is dropped by the union.

Two parallel planes in that band are told apart before the imprint: the operands are read at a
finer zone, so that every site that still reads the sum tells the two from each other
(`distinct_parallel_planes`, `boolean/operand_tolerances.rs`). A cylinder lying along a flat face
that crosses it by a depth in the band (`distinct_sunk_cylinders`) is told apart only on request
(`Kernel::set_sunk_cylinders_apart`). The plane and the strip of the cylinder between their two
lines part by at most the depth, so at the sum the radial sector (§4.2) reads the strip as the
plane, and a difference keeps the flat face whole. That result stands: a shell of the body is
refused, or comes apart, at a groove that shallow. Close to the sum the steps no longer agree, and
the union is refused. A caller whose boolean was refused in every other way it tries makes it once
more with the two told apart (`session::settling_sunk_cylinders` in `solidcore-ops`); that try
starts no other. The depth is the reach of the cylinder's rims square to the plane less its axis's
distance from it, smallest at an end of the stretch of the axis that both faces reach.

The finer zone holds for the whole of both operands, so it can also open a contact. Two flat faces
resting on each other are joined up to a gap of half the zone (the approximation tolerance), and
two cylindrical faces likewise. Where the operands' own zone joins such a pair and the finer one
would not (a foot 3e-6 above the face the cylinder is sunk into), the operands keep the tolerances
they came with (`rests_past`). They keep them too where one of them is not valid at the finer zone.
The finer zone is the boolean's alone: the result gets the zone its operands came with
(`CoarserTolerance::give_back`), so that a later shell or fillet is not held to the finer one. A
result that is valid only at the finer zone, such as a sliver no wider than the operands' own,
keeps it.

The sites move to the rule one at a time (§10, "The coincidence rule in migration"). Reading it:
- two parallel planar faces in the intersector's coincidence check (`intersect_topology`,
  `topology_intersector/p2.rs`): one place within `coincidence_reach_3d` of each other,
  whatever the shape of their edges, where the check read the operation's own tolerance and
  only faces with a mated line edge pair more. Two equal cylinders end to end 7e-6 apart had
  their rims related and their end faces not, so the union left two solids
  (`solidcore-ops` `boolean.rs`,
  `flat_faces_apart_by_up_to_the_tolerance_join_whatever_their_outline`);
- the side test of an edge use (`is_edgeuse_side_in_surface`, `topology/edgeuse/p2.rs`; the
  check's Loop test 2): a sample of the edge, dropped onto the surface, lies on a non-periodic
  side of the surface's domain within the larger of the surface's zone tolerance and the
  edge's tolerance (`zone_reach_3d`), where upstream took twice the zone tolerance. The edge
  and its face are one body's, held to the tolerances it states, so those decide: the contact
  tolerance, which keeps a contact between two operands' curves and their coincidence in
  agreement, is no floor here. The edge's tolerance counts up to the contact tolerance, the
  band this site read before, so no body that band took is refused. A notch twice the zone
  tolerance deep has edges, where its walls meet the faces across it, that leave the side
  square to it; at the intersection tolerance every point of them lay on it, across the
  side's direction, and the check refused the body (`solidcore-ops` `heal.rs`,
  `a_block_notched_twice_the_tolerance_deep_is_valid`). With the contact tolerance as a
  floor, a face and edges held to 1e-7 with an edge 1.17e-6 inside the face's domain side,
  running along it the other way (the floor of a U whose base is that thin), were refused
  the same way (#17689; `a_u_whose_base_is_well_past_a_tight_tolerance_thick_is_valid`);
- a point on an edge of a face's loop (`contains_uv_point`, `query/loop.rs`, which a face's
  point classification asks): the point is on the edge when it lies within the edge's
  tolerance of the edge's curve, read at the tolerance or a rounding of the copies past it
  (`zone_reach_3d`), where upstream's drop took only a point closer than the tolerance. The
  band is the edge's own, as before; only its reading at the tolerance changed. Two equal
  parallel cylinders overlapping by exactly the contact tolerance have rims that touch by
  the contact rule (§6), while each cylinder's rim point at the touch lay the tolerance
  inside the other's cap, a rounding past it, and was classified inside that face: each
  cap got an isolated vertex at its own rim vertex, and the union failed the check (`SmFace`
  tests 32 and 39; a half torus with two such pins below its flat face, the same).
- two planar faces one surface in the radial sector (`faces_on_other_surfaces`,
  `query/face/p1.rs`, above): the faces part when a point of either is proved farther than
  the coincidence tolerance from the other's plane, where the band was the two zone
  tolerances' sum. An insert's side 5.6e-6 rad off a chamfered block's facet, 1.1e-5
  outside it at the insert's corner, was one wall with the facet in the sector, while the
  intersector's plane check, at the tolerance, had found the two apart and made no curve
  where the side leaves the chamfer below it: the intersect kept the insert whole and lost
  both chamfer wedges (kernel case
  `booleans/21687-insert-intersect-chamfered-block-corner`). Two planes at an offset (their
  gap changes by less than the coincidence tolerance over the faces) keep the sum until
  `edge_solutions` moves: two boxes whose bottoms lie 1.98e-5 apart, read apart while their
  common edges stood on both, lost their intersection (goldens `boolean.api_brep` `more0080`);
- two points one proto vertex (`find_proto_vertex_within` and `DeclaredContact::overlaps`,
  `proto_topology/p1/proto.rs`; "One point or two" below): two points, or their uncertainty
  regions, are one within the larger of their tolerances (radii), where upstream took their
  sum. A point classified on a vertex is that vertex's point, so its proto vertex also holds
  the ball of the vertex's own point (`find_or_create_proto_vertex_crossing`,
  `proto_topology/p3.rs`): a later point within the vertex's tolerance of it is at that proto
  vertex though it lies farther from the average the pair was placed at;
- a point of a curve on the vertex where a seam ends on a boundary of material (the seam stretch
  of `edge_solutions`, `intersect/curve_class/p9.rs`; "Seams and poles" below), with the proto
  vertices: within the larger tolerance, not the band of both.
- When two source edges produce overlapping proto edges, `resolve_overlapping_proto_edges`
  (`topology/proto_topology/p3.rs`) compares their curves over the trimmed intervals.
  For this search, each edge's zone is capped at its owning B-rep's tolerance, with the
  manager's effective tolerance as a floor and as the bound for an unresolved owner.
  Earlier vertex merges can raise an edge's zone, so those raises must not decide a new
  shared interval. `coincidence_reach_3d` includes model contact and rounding at the trimmed
  curves' scale. Both faces then classify the first edge's curve with its true zone
  tolerance, using the manager's tolerance as a lower bound.
- The ordinary curve/edge classifier can prove an entire curve clear of a boundary even
  inside the intersection search band. The semi-axis radii bound every point on an ellipse.
  Projecting a positive-weight B-spline's control hull onto the normal of an ellipse's
  plane bounds every point on the spline. A surface–surface intersection also lies on
  both of its defining surfaces. If either surface is provably clear of the trim, the
  intersection is clear of it too. A gap past the local coincidence reach rules out a
  shared edge. This prevents two concentric circles from sharing only part of their
  circumference when their actual separation is constant.
- A seam can end on a smooth closed material edge at a vertex that marks the start of the
  edge's parameter interval. Before ruling out a snap to that vertex, the classifier
  checks both the vertex and its complete material edge. An oblique cut can cross the
  edge elsewhere even though it misses the vertex. When both are proved clear, the
  curve intersector keeps its transverse crossing at the solved parameter.
  Where several material edges meet, their crossing regions still determine how a corner
  participates in the Boolean. A vertex without a complete material edge proved clear
  retains the existing tolerant classification. Explicit gap repairs retain their allowance.
- On a planar face, the control points of a rational circular arc can lie outside the
  face's parameter domain even when the complete circle lies inside it. Rotating a
  cylinder's seam moves these controls. If the projected ellipse fits within both
  parameter bounds, the face keeps its exact rational trim. Its annular area then
  agrees with the two spatial boundary circles at every seam orientation.

Still on the intersection tolerance:
- an intersection curve along an edge (`edge_solutions`, `intersect/curve_class/p9.rs`).
  Where the curve/edge classifier lacks a separation proof, a curve that stays within the
  sum of the two zone tolerances can be classified along the edge. For a rectangular groove
  this still puts the groove's floor on the edge of the block and loses the groove.
  One case is off it (`crossing_of_a_short_line`): where both are lines, the curve is no
  longer than twice that sum, and one of its ends is on the edge by the coincidence rule and
  the other is past it, the curve may cross the edge at their closest approach. Each curve of
  a crossing is asked on its own, and askew or near an edge's end their answers differ, so an
  operation reads it so only on a second try, after the first failed or its result did not
  pass the check (`session::settling_short_lines`), or after a union whose first result is
  sound but joins nothing (`session::settling_short_lines_that_join`): there the edges were
  read as touching, and a second result that joins the bodies is taken instead. A curve that stays 1.5e-5 beside the edge,
  both ends past the rule, is still along it, and so is a longer one that leaves the edge at a
  smaller angle.
- a vertex of one operand on a line edge of the other (`split_edges_at_vertices`,
  `topology_intersector/p2.rs`), the two vertices of a pair that a proto vertex relates
  (`find_or_create_proto_vertex_crossing`, `proto_topology/p3.rs`) and the combine radius of
  two exactly placed definitions (`EXACT_TOL_FACTOR`, `proto_topology/p2.rs`): moving the
  first with the proto vertices turns the unions of two boxes whose faces cross at
  atan(0.1), 8e-7 and 1.5e-5 off (`wr_614_coincident_strip_crossing.rs`,
  `wr_619_union_solid_leak.rs`), into refusals, so these move with the curve along an edge;
- an interval of a curve along an edge (`classify_edge_interval`,
  `intersect/curve_class/p3.rs`): the boss over the rim;
- the check's Surface test 6 (an open surface's opposite domain sides partially coincident:
  a notch's wall more than 1e-5 and under 2e-5 wide fails it) and the healer that reads an imported body (`Body::from_record`
  untrusted), whose healing changes the topology of a block notched more than 1e-5 and under
  2e-5 deep, so the import is refused;
- the side test's own degenerate edge (a sample box under twice the zone tolerance).

**One point or two.** A proto vertex holds the points the two operands' intersections give for one
place. Each point is known to its tolerance (a proto vertex's, or the one a proto vertex made of
the point would get: the largest of its deviation, the intersector's tolerance and its objects' zone
tolerances). By the coincidence rule (above), two points whose distance exceeds the larger of their
tolerances (and the contact tolerance) are on neither's ball, two points, and no proto vertex may
hold both: `find_proto_vertex_within` (`proto_topology/p1/proto.rs`) takes a proto vertex only
within that tolerance (`within_coincidence_tol`), the distance shrunk by its rounding (`γ_4`), a NaN
one apart. Upstream's sum made two points with tolerances of 1e-5 one point up to 2e-5 apart: the
corners of a groove 1.5e-5 deep were one vertex. A proto vertex made of a point on a vertex (a pair
of operand vertices, or a vertex and an edge or a face) holds the ball of that vertex's own point
as well as the ball about the average it is placed at: a vertex says every point within its
tolerance is on it. A cylinder's seam vertex 1e-5 off a bar's edge, made one with its drop on the
edge (placed midway), is 1e-5 from where the seam crosses the bar's face beside the edge, and
1.12e-5 from the midway point: the crossing is on the seam vertex, so it is the same proto vertex
(`solidcore-ops` `boolean.rs`,
`a_cut_whose_seam_edge_ends_within_tolerance_across_the_seam_is_valid`). The capture distance (0.01, or half the nearest vertex pair of either operand) only says
where to look. Upstream merges everything within it, and points 1.4e-4 to 1.7e-4 apart (a box edge
crossing a 0.3 mm sphere twice, each crossing fixed to 5e-6) became one vertex: the arc between them
a loop, the boolean the sphere alone or "no radial sector of the edge takes the new edge use".

Where the piece of a curve that closes an intersection loop runs through a vertex of each operand,
as a circle does past a pocket's corner where the seam of the circle's cone ends, no one edge of
either operand closes the loop. The two vertices are then one point when they lie within their
intersection tolerance of each other, and the two short edges beside them on the one operand lie
along those on the other, proved over their whole lengths (`relate_across_a_corner`). A loop's end
within reach of the joined vertex is no vertex of its own, and such a cut is still refused
(`solidcore-ops` `boolean.rs`,
`a_cone_cut_meets_a_pocket_whose_corner_is_a_hair_off_the_end_of_its_seam`).

On curved edges upstream makes two points one up to five times their summed tolerances apart, and it
takes a point farther off a face than its tolerance for one outside the face. Both fail beside a
cylinder's seam (tangency-labs/solidcraft#42578): two walls that cross midway between their seams,
0.00005 mm from each, had the crossing made one with one seam, within reach of the other, and a seam
vertex imprinted on the other wall stands off it by just its tolerance, or by a rounding more, and
went to the wrong half when that wall was split. An operation that is refused after either is done
once more with points read by their tolerances: two points one only within the sum, and a point past
its tolerance read at its foot on the surface (`ContactReadings::points_by_tolerance`). The first
try stays as it is: with the foot read at once, three intersections that were right were refused.

Two intersection curves of one tool face can end at one point that a third runs through. A hole's
flat floor touches the wall of a bore along a line, and that line is an edge of the floor but not of
the bore: a narrower hole through the floor meets the bore in one closed curve, and the floor in an
arc on either side of the line, and all three pass the two points where the hole's wall crosses the
line. The closed curve has to be split at both, or the arcs have no vertex on the bore's face and are
left out (tangency-labs/solidcraft#40935). Where the two proto edges already share one of the points
nothing intersected them, so an end of one within the tolerance of the other is looked for
(`split_where_the_other_ends`, `proto_topology/p3.rs`). An edge that never goes more than four times
the tolerance from the other runs along it instead, and is not split: the walls of a prism turned
about a leaning axis have such edges, and splitting them left strips that no union joined
(`leaves_the_other`; `a_prism_turned_about_a_leaning_axis_joins_walls_that_run_together`). Where they share none, the curves touch
there, and the solver answers a point, or a short overlap, up to the root of the tolerance off the
end; the split is made at the end instead (`touch_at_an_end`, `touching_stretch_at_an_end`). The
split's point is classified on the curve's own face where the body's nearest object there is an edge
that face does not have and the tool's face crosses it there (`source_point_3d_classify`); a second
floor that only touches the bore along the same line parts nothing (`solidcore-ops` `boolean.rs`,
`a_hole_through_a_floor_that_touches_a_bore_opens_into_the_bore`).

A point's tolerance is how well it is known across the curves that fix it. Along an edge that a
curve crosses at angle θ, the crossing is known only to tolerance / sin θ: a curve moved by the
tolerance moves its crossing that far along the edge (the bound of the near-coincident strips
above). So a point that a curve fixes on an edge has an uncertainty region, the segment tolerance /
sin θ either way along the edge, widened by the tolerance (`DeclaredContact::of_crossing`). θ is
enclosed over the whole reach, not read at the point (`Curve::crossing_reach`, `curve/proximity.rs`):
the tangents of a curve piece lie in the cone of the differences of its Bézier control points, so
over a parameter window about the point θ is at least the angle between the two curves' cones'
axes less both half angles, and the window is widened until tolerance / sin θ lies inside what
both windows cover. For two edges crossing, the two curves are the edges; so they are where an edge
of a lamina or wire is run against the other operand and its own curve ends the interval there,
since a curve does not cross itself (`crossing_region`, `proto_topology/p3.rs`). For those two
edges, where no window's tangents prove a reach, the chords from the crossing to the points beside
it may (`Curve::crossing_reach_by_chords`): a point of one curve within the tolerance of a point of
the other, both seen from the crossing at the angle θ or more to each other, is within tolerance /
sin θ of it. A chord turns half as fast as the tangent along a steady bend, so a line that cuts a
cap off a circle is told to cross it at two points from a cap little deeper than the tolerance, by
the tangents only from one of over twice as deep: a wall of radius 0.08 that runs 2e-5 through a
plane crosses it at 1.3°, twice, 3.6e-3 apart, each known to 5.5e-4. An intersection curve has the
tangents' bound alone: a boss 1.5e-5 past the edge of a half torus's flat face (`solidcore-ops`
`boolean.rs`, `a_boss_overhanging_a_half_torus_flat_face_by_a_tolerance_at_its_seam_joins`) crosses
that edge twice as shallowly, and is joined there at one point. Where no bound proves a
reach (a curve grazing or running along its edge: an arc of radius 2 crossing at 0.16° turns by
more than that within its first-order reach of 3.6e-3) the region reaches as far as the capture
distance looks. The segment runs along the edge's tangent and is widened by how far the edge
strays from that line within the reach, enclosed by the tangent cone of a window on each side of
the point (`Curve::stray_from_line`); an edge with no such enclosure gives the ball of the capture
distance. A point that no curve fixes but that lies on an edge of one operand and in a face of
the other (a face pair's single point, a degenerate interval) is where the edge crosses the face's
surface, known along the edge to tolerance / sin θ of that angle, which nothing encloses there: its
region reaches as far as the capture distance looks. Two drills 1e-9 apart, the lower one 1e-9
through the plate's bottom: its rim crosses the bottom at 2.8e-5 rad, twice, 1.4e-4 apart, and both
crossings are one point with the end of the line where its wall touches the bottom, as for drills a
hair inside. Any other point with no crossing angle has the ball of its tolerance. Two points
are one when their regions are not proved apart (`DeclaredContact::overlaps`: the gap between the
two segments' projections onto the direction of their closest pair, less its rounding, which no
pair of their points is closer than even where the near-parallel solve picks the wrong pair, within
the larger radius by the coincidence rule), and
each proto vertex keeps the regions of the points it holds, also when it is combined into another. A
point goes to the closest proto vertex it is not proved apart from, so a point whose region also
reaches a second proto vertex (one made after it, or merely farther) leaves two proto vertices that
nothing proves two places: once every face pair's proto vertices are made, each such pair is
combined (`combine_proto_vertices_not_proved_apart`), and a proto edge between them becomes a
self-loop that is dropped within its ends' reach or refused (WR-214), or kept where it is a ring
whose ends both lie on the vertex, within its tolerance and the proto edge's: that is a closed edge on
one vertex, and only the scraps beside it in the same proto edge are dropped (#39719). A ring whose
ends pass that tolerance by grazing the vertex is one too, where nothing proves them apart from it, and
the vertex grows to hold them (`ends_graze_one_vertex`): a ring's rounded end and the round cutter
that touches it along the arc of its seam lie 2e-10 apart, a coordinate's ninth decimal, so the curve
that the cutter leaves on the ring's outside, radius 4.5, starts and ends √(2 · 4.5 · 2e-10) = 4.3e-5
to either side of the seam's corner (#20533;
`a_round_cutter_touching_a_rings_end_along_an_arc_cuts_it`, `solidcore-ops/tests/boolean.rs`). A scrap and a
ring at one vertex are two proto edges to begin with, where the ring's midpoint is proved farther from
the vertex than the scrap's hull reaches, by more than the capture distance: the scrap's midpoint lies
on the ring, but the ring's does not lie on the scrap (`midpoint_leaves_definition`). A box corner 1.58e-5 inside a
0.5 mm sphere (tess0033) crosses the sphere along its three edges 2.2e-5, 2.3e-5 and 9.9e-5 from the
corner; the far crossing, on an edge 15° off the sphere, is fixed only to 1.2e-4 along it by one of
its arcs, which reaches the corner: one point, the box and the sphere meeting there. A wall/round curve
along a slab's edge at 5° and a rod/round curve across it at 40° end 9.3e-5 apart at 1e-5: one
point (1e-5 / sin 5° = 1.1e-4). The two crossings of the sphere's circles by the box edge, 1.5e-4
apart, are crossed at sines of 0.26 and more: 3.9e-5 each, two points.

A self-loop that runs from a corner, where a line edge of each operand cross, to a point not proved
apart from it is that corner. A bar goes through a slab's lower edge, which is rounded at r = 8. The
bar's own lower edge is chamfered, and the two undersides lie on one plane. The round meets the
chamfer in an ellipse. It passes the crossing of the chamfer's lower edge, along x, and the round's
lower edge, along y, tangent to the first and square to the second. With the bar lifted by 1e-9, a
rounding, the ellipse meets the chamfer's edge √(2 · 8 · 1e-9) = 1.3e-4 along x from there. The two
crossings are one proto vertex, and the ellipse's piece between them is a self-loop there. Upstream
splits a self-loop longer than twice its tolerance into two definitions, one at each end. Both lay on
the same two edges, and the merge refused the vertex for both ends (`MergedVertexReaches`). The
piece's ends are one place along the round's edge, and it is absorbed into the corner's definition,
as a piece grazing a face is (`grazing_self_loop_absorbable`, `proto_topology/p2.rs`;
`a_chamfered_bar_flush_with_a_slabs_rounded_edge_joins`, `solidcore-ops/tests/boolean.rs`). Where one
of the two edges is a seam, the piece must also lie along the other one, proved on its own curve or,
where a spline was fitted to it, only if it is a stretch of that edge itself: a groove's end face that
touches a turned cone along its seam, its lower edge 1e-10 inside, meets the cone twice, 4.6e-5 to
either side of the seam (#20533; `a_groove_ending_along_a_cones_seam_is_cut`). A stretch of the edge
itself counts only where no other curve runs from this corner to another of the seam's
(`curve_runs_beside_seam`): a line along which two faces touch, turned 7e-6 off the seam, would bound
a sliver with it, and the corner stays split. A
straight piece crosses an edge once, so its two ends are two crossings and it still splits: two boxes'
edges that cross askew, 1.09e-5 deep, are refused with one corner there
(`edges_that_cross_askew_or_near_an_end_still_join`). A stretch whose ends lie apart along both edges
still splits: a boss's arc that crosses a block's edge twice, 2.8e-3 apart, keeps the sliver between
the crossings (`a_boss_overhanging_a_block_edge_by_the_tolerance_sum_is_valid`).

A corner whose own tolerance is wider than the gap beside it takes the other operand's edge for its
own. Each blend widens the corners it touches: a post's corner stands at 3.2e-4 once a round and a
chamfer have both ended there, while the body's tolerance is still 1e-5. Its front 3.4e-4 past a
slab's wall, the post's edges cross the slab's edge beside that corner, the crossing takes the
corner for its vertex, and the merge refuses the vertex for both (`MergedVertexReaches`). Before a
boolean, operands are tightened for the narrowest feature between them (`tighten_for_clearance`,
`boolean/operand_tolerances.rs`), but by the bodies' tolerances alone. So after such a refusal, the
last try tightens an operand that has a corner wider than the feature needs beside a line edge of the
other, no farther than twice the two tolerances and no nearer than half the feature
(`tighten_grown_corners`; `a_post_whose_corners_reach_past_its_shift_off_a_wall_joins`). It is a
retry, not a step before the first try: tightened first, joins of such posts that build as they are
were refused (`LoopLeftOpen`). A refusal of the last try leaves the first error.

Two straight edges that cross within the coincidence rule of each other touch at one point.
Each also crosses the two faces beside the other, a little way along itself, and the face pairs'
curves run between those crossings: all of it is at one proto vertex, by the regions above.
`resolve_edge_touch` (`proto_topology/p2.rs`) makes that proto vertex one definition, edge against
edge, and drops the curves, when it holds nothing else, each face crossed is one of the other
edge's, and each curve lies within the sum of the two tolerances of the touch. Imprinted apart and
glued together again, the four crossings of two boxes' edges 7e-6 to 1e-5 deep left a record no
reader took, or one box alone, by how the scene was turned. Past the tolerance the edges cross: the
four points are at two proto vertices, and the four curves between them are one proto edge's
definitions. Each runs the way its ends lie at the two (`runs_against`): two of them stand at an
obtuse angle, and by their tangents, upstream's test, one was joined end for end.

Two points stay two before there are proto vertices, too. A face pair's interval whose ends are two
points (farther apart than any of their tolerances reaches, `interval_ends_are_two_points`,
`intersect/curve_class/p3.rs`) is a curve of its own even when it is shorter than the intersector's
tolerance, when it lies inside both objects. An end piece of that kind that is not kept (outside an
object) is cut off at the end of an open curve instead of moving the curve's end to its far side. A
boundary one object finds two points from the other's interval end, inside that interval, with its
own piece between them inside it, stays a boundary of its own instead of being snapped onto that
end, when the interval's middle has the end's class (`homogenize_boundaries`, `p6.rs`). When a face
splits, a definition within the splitting edge's tolerance is on neither child's interior; it
follows the new child when each of its ends has an imprinted vertex there and one of them only there
(`final_vertices_child`, `proto_topology/p2.rs`). A plane on the flat top of a faceted body whose
corner vertex lies 1.4e-5 below it crosses the two thin wall triangles at that corner in pieces 7e-7
long: each piece's ends are 7e-7 apart with tolerances of 5e-7, two points. Dropped as shorter than
the 1e-6 tolerance, they left the cut's loop open (`solidcore-ops` `split/tests.rs`,
`a_faceted_body_cut_on_its_flat_top_splits`). Ends exactly their reach apart are one point: they
must lie past it by a thousandth of it (#32502). Where a block's top corner lies g inside two walls of
a box, the line its top plane crosses a wall in has an end piece g long, from the wall's corner edge
to the corner's foot, and that end lies g from the corner: one length read twice, which rounding
called two points at some corners and poses and one at others, and a union at g 1.9e-5 was refused
(`a_drafted_block_less_a_box_whose_walls_its_top_stops_a_hair_inside`). Far from the origin the two
readings differ by the rounding of the boolean's move near the origin (2.8e-11 at 1e5), which the
margin covers.

For a chart vertex on a smooth closed material edge, overlapping crossing regions can
reach the old rim even when the new intersection lies on a different face. During lookup
and coalescence the Boolean checks the fixed vertex and its whole material rim against
the opposite operand's defining plane, sphere or cylinder. If both are proved farther
than the local coincidence reach, the two crossings retain separate vertices. A coaxial
cylinder can thereby be distinguished from an older circular rim, while a plane that
actually crosses the rim can still meet it near the seam. The check uses the face recorded
by the classification and preserves the allowance for raised local tolerances.

Two points farther apart than that are one only where a rule proves them one contact point, and the
rule declares it before any proto vertex of a face pair is made (`DeclaredContact`,
`set_declared_contacts`): every point within a radius of a segment, whatever their distance. The
strip is such a proof. Two planes crossing at θ stay within tolerance of each other across a strip
about the crossing line, bounded by an edge of either face lying within tolerance of the other plane
(the gap between two planes is linear across it, zero on the crossing): the crossing is fixed only
to that strip, so at each end of it the crossing's end and the bounding edges' ends are one contact
point, the segment across the strip widened by the tolerance within which the edges cover the
crossing and by how far their ends lie off the edges' offsets (`strip_contacts`,
`coincident_strip.rs`; a half strip where only one edge bounds it). The strip ends at the
innermost edge on each side, each proved on the other face's plane by its hull; an edge farther
out bounds nothing beside the crossing. A
crossing inside a coincident pair (near-coincident strips, above) makes no curve and so declares
nothing; the contacts are those of the crossings that stay, read from the edge-on-face curve
intervals beside them with each curve bounded over its certified hull. To declare them before those
proto vertices exist, `intersect_topology` first intersects every face pair, then makes their proto
topology in the same order (shell vertices and wire edges before them, as upstream).

A crossing beside a corner both operands have can be that corner whatever its distance. Let edge
`e1` of one operand be coincident with edge `e3` of the other, end for end, and let `e3` and `e2`
be two line edges of that other operand that meet at a vertex `v`. The result has one edge for `e1`
and `e3`, and two lines meet once, so `e2` meets that edge at `v` only. The computed crossing of
`e2` with `e1` is off `v` because `e1` lies a gap g within the tolerance off `e3`: it lies about
g / sin θ from it, 2.2e-5 for 3.5e-6 at 9°. The two are one proto vertex by their regions, and
their definitions are combined although they lie farther apart than the two tolerances' sum
(`crossing_at_shared_corner`, `proto_topology/p2.rs`): kept, the crossing split `e1` and `e2` beside
the corner and not `e3`, and the union was refused
(`a_wedge_whose_side_leaves_a_shared_corner_at_a_shallow_angle_joins_its_plate`,
`solidcore/tests/boolean_api.rs`). With no such `e3` the crossing stays: two walls that leave a
corner at a shallow angle and cross beyond it are one up to the crossing and two past it. It
stays too where a face of `e1` and a face of `e2` are flush, in one plane and facing one way, as
the caps of two bodies of one height are (`flush_faces`): there the merge can refuse, without
the crossing, a cut, an intersection or a union that it builds with it.

**What a vertex stands for.** The points a proto vertex takes for one become one vertex in each
body, placed at one of them, and that vertex stands for all of them: a curve that fixed another of
the points still ends at that point, not at the vertex's. An edge's end has to lie within half its
vertex's tolerance ([validity-and-tolerances.md](validity-and-tolerances.md) §5.2), so the vertex's
tolerance is at least twice the distance from its point to the end of each curve that ends at it:
a distance between two computed points, exact to rounding, whatever the points lie on (a
construction's bound, §8 there). After the imprint each vertex a definition made is given that
tolerance (`certified_vertex_gaps`, `topology_intersector/p1.rs`), and only while its ball stays
clear of the far vertex of each of its edges, that vertex taken at its own grown tolerance (or at
the tolerance a growing edge of it passes on to its ends, whichever is larger): a vertex cannot
stand for both ends of an edge. The tolerance a growing edge passes on is judged the same way at
each end it raises and at every vertex that end becomes one with. The two operands' vertices of one definition become one, which
takes the larger tolerance of the two, so each ball is judged at that one, about its own point,
and the two are covered together or not at all. For a definition placed exactly (each source a
vertex, a line edge or a plane face) the gap is all there is to cover, so its edges grow to their
own ends' gaps too and a ball that is not clear is refused (`MergedVertexReaches`). Any other
vertex keeps its tolerance where its ball is not clear (`covers_staying_clear`): the points of
its proto vertex may lie as far apart as their regions reach (a box edge grazing a unit sphere
at 0.17° crosses it twice, 5.8e-3 apart, one point by its reach of 3.4e-3), and an edge that
ends at another of them is not at this vertex for a tolerance to say so. Upstream grows a vertex
to its distance from its edges' curves, not from their ends, and leaves an intersection curve's
end where it is. Two vertices of a 0.68 mm sphere united with a box (`ub175` of
`boolean.api_brep`) show both. A box corner 9.8e-6 outside the sphere is taken for the nearest
point of the circle the box's bottom face cuts, 9.97e-6 away; it kept the 1.95e-5 that covers
its 9.77e-6 from the corner's edge lines, 2e-7 short of the corner at half. And the sphere's seam
meets a box edge that runs 4.2e-6 inside the sphere, 2.17e-5 below where the circle of the box's
next face crosses the seam: the two crossings are one point (tolerances of 1.4e-5 and 1e-5), the
vertex lies at the lower one (1.2e-5 in the union), and the circle's two halves end 2.17e-5 above it
(Level2 "Edge/Vertex gap", twice). The corner now has 2.0e-5 and the seam vertex 4.3e-5, 7.5e-5
from its neighbours.

A curve that runs beside a seam within the band can share both its vertices with the seam piece.
#19680's part is a 2 mm extrusion of a closed spline that leans about 7° at its seam, cut by a
hole of radius 0.145 whose wall passes 5e-6 to 1.5e-5 inside the seam. The hole's wall meets the
spline wall in a line L1, 7.86e-5 from the seam at 1e-5. The hole's rims cross the spline's
outline at the same 7°, so each crossing is known along its rim only to about 2e-5 / sin 7° =
7.9e-5 ("One point or two"). That takes L1's end into the seam's corner vertex, at the top and at
the bottom. L1 then runs between the same two vertices as the seam piece, 7.86e-5 from it, past
the band of 2e-5 that the edge proof below holds the two to, and the face kept both as edges: a
sliver between them ("Face has Coincident Edges"). The strip between L1 and the seam is proved
where the seam piece lies within the band of the hole's wall and the two walls' normal cones prove
them to cross along L1 (the spline wall's an extrusion's, from its generator's tangent cone:
`surface/normal_cone.rs`). Its width is then the band over the sine of the least angle the cones
allow (`seam_strip_width`). Its two ends are declared contacts, L1's end and its foot on the seam
(`seam_strip_contacts`, `coincident_strip.rs`), and the edge proof takes the seam piece as L1's
edge within that width (`find_edge_proved_along`, `geom/tools.rs`). No other seam widens. Only
this proof reads a linear sweep's normal cone (`sweep_intersection_reach`): building it walks the
generator at every ball, some 40 ms for a pipe crossing a plane, so every other proof leaves a
sweep without one, as upstream. At 1.5e-5 the cut is still refused, by name: the intersection
loop is left open across the cut (`LoopLeftOpen`).

A strip no wider than the band is the plain case, a wall that crosses the seamed face steeply. The
curve L1 is then on the seam as any curve within the band of an edge is on that edge, and
`read_runs_on_seams` (`topology_intersector/seam_run.rs`) reads it there before a proto vertex is
made. Read inside the face, as a seam's own reach has it past 1e-5, L1 stayed a second edge between
the seam's two points. A curve that crosses the strip from the seam to L1's end lies in that one
contact, so it is no edge: an interval of a curve all of which is proved within one tolerance of
the segment across the strip is dropped. A groove revolved to end 1.1e-5 to 2e-5 past a rod's seam
had both faults: the arcs of its floor and ceiling gave an edge from the contact to itself, and the
cut was refused or lost part of the rod (`solidcore-ops` `boolean.rs`,
`a_groove_that_ends_a_hair_past_a_revolved_rods_seam_gives_valid_booleans`). The edge the two
operands then share keeps the wall's own curve, up to the band beyond the seam. The check that an
edge's inside lies in the surface reads the side of a seam from the edge use's trim, not from where
that curve drops, a period away (`is_edgeuse_side_in_surface`, `topology/edgeuse/p2.rs`).

**One edge or two.** The same holds one dimension up. An intersection curve that runs between two
vertices of a face which already has an edge between those two vertices is that edge when the two
are proved one curve: every point of each within the sum of their tolerances (the larger of the
face's and the curve's, plus the edge's, read at most the B-rep's) of the other, over their whole
lengths, or within a vertex's tolerance of that vertex, which holds both ends. An edge's tolerance
grows as its vertices take in points, so read as grown it made the answer depend on the order of
the merges before (a sheet shelled by exactly two tolerances lost one of its four alike side walls).
A vertex's tolerance grows the same way, as the curves that end at it are imprinted, so each of the
two vertices is read with the ball that covers the asked curve's own end there, twice its distance
from the vertex's point (what the vertex has once that curve is an edge: "What a vertex stands
for"), where that is more than its stored tolerance and the ball stays clear of the vertex's far
vertices, the curve's other end among them (two balls that hold a whole edge between them would
prove any curve along it). A curve the proof cannot enclose (a composite curve) is no edge. `SmEdgeDefinition::Imprint` then takes the
edge and makes no second one beside it, in either operand (`face_edge_proved_to_be`,
`proto_topology/p2.rs`; `find_edge_proved_along`, `geom/tools.rs`). Only the face the curve is on is
asked, so where a cut splits that face through both ends of such an edge, and the curve lies on
neither part's interior, the curve goes with the part that has the edge (`existing_edge_child`,
`a_hole_ending_a_hair_before_a_bore_s_wall_ends_keeps_its_rim_once`): left on the other, it was drawn
there as a second edge.
The proof is an enclosure, never
samples (`Curve::proved_together`, `curve/proximity.rs`): each curve is cut into pieces, a piece is
enclosed by its chord and the largest distance of its Bézier control points from it (read off the
knot span by blossoming, with their rounding), and a piece of one curve lies within its own radius,
plus the distance of its chord's ends from the facing chord, plus that chord's radius, of the other
curve; a piece that fails is halved, and what is not proved within a fixed number of pieces is two
edges, as upstream makes them. Upstream always makes the second edge: the face then has coincident
edges (`SmFace` tests 33 and 34). Two equal tubes meeting end to end are the case: the seat tube's
end circle crosses the top tube's wall 2.9e-4 from its own seam vertex, itself 8.6e-5 from the
corner where the two end circles meet. The three are three points (1e-5 each), and between the seam
vertex and the crossing the wall's cut by the seat's end plane, an ellipse of radii 71 and 16, runs
4e-9 inside the circle: the circle's edge. The capture distance used to make the three one vertex,
which hid the question. A sliver between two such edges is no solid: two boxes overlapping in a
wedge 1e-4 across and 5e-6 thick intersect in nothing (kept as two edges, the wedge was a body of
three faces that failed its check). Nor is a lens between two such curves a face. In `ub175` the box
edge runs 1.5e-4 inside the sphere, 4.2e-6 deep, and the circle the box's next face cuts rises
2.13e-5 above it at the sphere's seam, where the seam vertex splits both: each half of the circle
lies in the vertex's ball (4.3e-5) or within 1.6e-5 of its half of the edge, and is that edge.
Read with the tolerance the vertex had when the circle was asked (1e-5), the two halves were
second edges and the two slivers of the box face between them (5.5e-10 each) faces of the
intersection and the difference, whose edges the face check takes for coincident.

An edge stands for one edge of the other operand. A plate's hole rim can be a spline up to 2.3e-3
off the hole's cylinder, within the rim's own tolerance, and a prism raised from the plate's top
then has that same spline as its rim. The two rims are one edge. Where the spline runs inside the
cylinder, the circle the cylinder cuts in the prism's end face also lies in that face. It is within
the tolerance of the plate's rim, but not of the prism's, which is tighter, so it was imprinted
beside the prism's rim, and the plate's rim was asked to stand for both. A curve that runs along an
edge of one operand, in a face of the other that has an edge the first is defined as between the
same two points, is now that edge, where the two are proved together within the largest of the
face's, the curve's and the two edges' tolerances (`mate_of_own_edge_in_face`,
`proto_topology/p2.rs`). The tolerances are not added up: the two rims of a sheet two tolerances
thick are within such a sum and are still two edges. Both edges get the larger of their two
tolerances when they are related.

**An edge in a face, off it by more than the zone tolerance.** An edge of one operand can lie in
a face of the other within its own tolerance but further than the system zone tolerance from it:
a revolved tool's rim (radius 2.1000073) in a 2.1 mm hole's wall, the revolve axis 1.2e-5 off the
hole's, so the rim is 4.6e-6 to 1.9e-5 from the wall (#17527). Both of the tool's faces at the rim
meet the wall along it, each in a curve of its own (the disc's plane in the wall's circle, the
cone's in a marched curve), and their proto edges overlap. `ResolveOverlappingProtoEdges` replaces
the overlapping ones with the rim's own curve classified against the wall. Upstream classifies it
within the proto topology's tolerance, half the zone tolerance, where the rim lies in the wall
nowhere: the overlapping pieces were deleted, nothing replaced them, and the cut failed in
`make_faceuse`. The rim is now classified within its own tolerance where that is the larger, as
the face pairs classified it. The replacement then holds every piece of the rim in the wall, so
a piece of the same rim and wall that the overlap test (ends dropped within the zone tolerance)
did not find goes with the group too; left beside its replacement, it was imprinted twice and the
rim was related to both copies ("another entity is already related to the other one";
`absorb_pieces_of_edge_in_face`, `proto_topology/p3.rs`). A rim further off than its tolerance
somewhere is still not one edge with the wall: with the axis 1.3e-5 off, the cut leaves a sliver
face that fails the check.

**Seams and poles.** A tolerance band says where a boundary of material may lie. A seam (an edge
with the same face on both sides: `face_on_both_sides`, `topology/edge.rs`) and a pole (a vertex
all of whose edges are such seams: `inside_face`, `topology/vertex.rs`) bound no material: they
are where the surface's parametrisation ends or degenerates, and the face goes on across them. So
their tolerance adds nothing to a contact: a curve meets a seam edge or a pole only where the
curve's own uncertainty region reaches it (`SourceReach` and `in_reach_region`,
`intersect/curve_class/p1.rs`; `edge_solutions`, `p9.rs`; `intersect_vertices_in`, `p5.rs`). For the
same reason no other face pair meets a curve that runs along a seam: the face on the seam's
other side is the face itself. Such a run, proved within the intersection tolerance of the seam
(`Curve::proved_near`), is kept as on the seam rather than removed as mislabelled
(`are_coincident_maybe`, `intersect/curve_class/p7.rs`), and its end is where it leaves the seam,
known to its tolerance, not a crossing of the seam (`runs_along_seam`,
`proto_topology/p3.rs`): a drill whose wall passed within the tolerance of a cut ball's rim
vertex on the seam was left open there (tangency-labs/solidcore#3339). A sheet's boundary edge has
the same face on all its uses too, and two sheets on one plane run a copy of each one's edges
against the other. The piece of such a run outside the other sheet ends where the two sheets' edges
cross, at the same point as the piece inside. Where the other edge's crossing there is proved to a
reach short of the capture distance, that alone fixes the point (`Along::Outside`): counted as a
crossing of its own edge too, the piece made that point one with a corner 3.6e-4 along the edge, and
the shell of a block with a slot turned 3.4° was refused (tangency-labs/solidcraft#38217). Where no
such reach is proved, the copy reaches the capture distance as before; the edge's own curve still
has the chords ("One point or two"). The merged edge keeps the
intersection's curve, which can lie on the far side of the seam from the face, so its trim there is
put back on the face's side (`trim_back_on_seam`, `boolean/merge/p2.rs`). The run was proved within
the sum of the two edges' tolerances, so the moved trim is held to that sum, and the edge takes the
proved gap as its tolerance where its own is smaller.

Where a seam ends on a vertex of the face, the check asks whether it runs on inside the face, from
the turn between the directions the face's two edges leave the vertex in. The two edges of a
crescent's tip leave in one direction, so that turn is nothing or everything by its last digits. One
that comes out as everything is checked a little way along the edges, where they have parted
(`cusp_is_sliver`, `intersect/curve_class/p4.rs`): joining or cutting two rings, one touching the
other's seam, was refused with "Face crosses Seam" at some positions and not at others
(tangency-labs/solidcraft#41230).

Where the face's edges run on through that vertex along the seam and then bend away from it, the
seam's side is read from the gap between a point on an edge and one on the seam. The two are taken at
one distance from the vertex: at different distances the gap is mostly the way between them along the
seam, and its side says nothing of the seam's. The common of two rings, one touching the other's
seam, was refused there with "Face crosses Seam" (tangency-labs/solidcraft#18804).

A proto vertex can also stand on a seam that no curve meets. Near a tangent touch a crossing is
known along an edge only to tolerance / sin θ, so one proto vertex (one point, "One point or two")
can take in two points on one face of an operand, one just after its seam and one just before it,
their parameters more than half the face's span apart (`params_across_seam`,
`proto_topology/p2.rs`). On the same two objects they make one vertex definition, at the first;
the manager notes the second (`note_seam_straddle`). The point both stand for is on both sides of
the seam, so on the seam edge: the proto vertex gets a definition there, the seam's point nearest
it paired with the other operand's object at that point, when that point is within the proto
vertex's reach (`seam_straddle.rs`, `topology_intersector`). Before, whether the seam got a
definition hung on accidents of the surface intersection: a short curve of the touch split at the
seam, or an isolated tangent point. Without either, the vertex was imprinted inside the face at
one of the two points and the face's loop through it jumped a whole period. A ball-ended hole whose
ball crossed a circular edge of the body by 2e-10, 5e-5 either side of its seam, failed so (its
face's loop had a gap); by 1e-10, relating the operands' entities failed; at the touch and by 1e-9
it built (`a_ball_ended_hole_cutting_a_hair_across_a_circular_edge_cuts_like_the_touch`).

The region depends on what fixes the curve. An edge's curve is given: it is known to its
tolerance. An intersection curve of two surfaces is known across itself only to
tolerance / sin θ, θ the angle between the two surfaces along it: a surface moved by the tolerance
moves the curve that far within the other (the bound of the near-coincident strips, and one
dimension up from the crossing of two curves under "One point or two"). Along itself the curve is
known to its tolerance: the angle of its own two surfaces says nothing about where it ends, so a
curve that stops short of a seam is short of it by its own tolerance. A point is outside the region
only where that is proved, each distance less the rounding of the difference it is read from.

θ is enclosed over everywhere the exact curve can lie, not read at points (`intersection_reach`,
`surface/normal_cone.rs`): the curve is cut into pieces, each inside a ball (its hull); for a
ball, the normals of a plane, cylinder, cone, sphere or ring torus at its points inside lie in a
cone given in closed form (a sphere's within `asin(ρ / |m - c|)` of the direction from its centre
`c` to the ball's centre `m`, `ρ` the ball's radius), and θ is at least the angle between the two
cones' axes less both half angles. The balls are widened by the reach they prove until that reach
lies inside them. A plane square to the axis of a cylinder or cone needs no balls: every normal of
either makes one angle with the axis (a quarter turn for a cylinder, `atan(1 / slope)` for a cone),
so the plane crosses it everywhere at that angle (`plane_across_axis`). It holds up to the apex,
which no ball about a small section near it stays clear of. Before, such a section had no reach, and
the crossing of a cone's seam up to 2e-5 from the apex was taken onto the apex: the tip lost its
seam. A section that leans has points nearer the apex than others, and a reach between the two would
take part of the loop onto the apex, so it is left to the balls. Where no angle is proved (the
surfaces tangent or nearly so somewhere along the curve, a surface of another kind, a curve without
a hull) the curve may lie anywhere across itself within the band of both tolerances, as at a boundary edge. That band is also the most a proved
reach counts: the seam edge that then stands for the curve has to hold it within both tolerances.
A loop whose two ends the reach puts on one pole, and which stays within that band of the pole, is the
pole: the two faces meet there at a point, and the loop makes no edge (`lies_on_pole`,
`intersect/curve_class/p5.rs`). That is a plane at most its tolerance under a cone's apex.
A classification reads the reach of its two surfaces (`SetIntersectData`) the first time it meets
a seam or a pole (`source_reach_in`); the face intersection sets it for its curves
(`intersection_curve_reach`, `topology/face/p3.rs`).

A face without a seam has no pole either: a pole's edges are all seams of the face. The face
intersection finds once whether each face has a seam edge (`face_has_seam`, `query/face/p2.rs`)
and keeps the answer while the face's B-rep is unchanged (`FaceIntersectCaches`); on a face
without one, its curves' classifications ask no edge whether it is a seam and no vertex whether
it is a pole (`face_known_seam_free`, `intersect/curve_class/p1.rs`). Asking for every curve
grew with the curves times the face's edges, the square of a face that meets as many faces as it
has edges (`WorkCounters::seam_tests`, counted in
`a_plate_joined_onto_its_top_tests_each_face_for_a_seam_once`).

A stretch of the curve along a seam is what the curve/edge intersector finds within the reach. It
reports a stretch only where all of it lies within the distance it is given, and the seam's end is
no pole where the seam ends on a boundary edge: that vertex bounds material, and a point is on it
by the coincidence rule (§5, "The coincidence rule": within the larger of the two tolerances and
the contact tolerance). So a stretch the intersector finds within the band also stands where an
enclosure (`Curve::proved_near`) proves every point of it within the reach of the seam or on such a
vertex (`BoundaryEdge::seam` carries the two). Upstream's band of both tolerances about the vertex
let a curve leaving a cylinder's seam run "along" it to a point 2.2e-5 to 2.4e-5 from the seam's
end vertex, which the proto vertices hold apart from the vertex: the bar the seam vertex lies that
far off (`a_cut_whose_seam_edge_ends_within_tolerance_across_the_seam_is_valid`) came out empty.

"One edge or two" takes a seam for an intersection curve by the same reach
(`find_edge_proved_along`, given the crossing face's surface), and the loop check takes an edge as
running along a periodic side of its face's domain only within the edge's own tolerance
(`is_edgeuse_side_in_surface`). `HasSeamProblem` (face test 36) classifies the face's own seam
curve against its edges within both tolerances, as upstream does (`SourceReach::Boundary`), so it
reports an edge beside the seam inside that band as a seam it nearly misses.

Two cases fix the two ends. A box face 1.97e-5 beside the seam plane of a 0.3 mm sphere (`gen0150`
of `boolean.api_brep`) cuts it at a right angle: the circle is known to 1.05e-5 (enclosed; 1e-5
exactly) and is an edge of its own beside the seam, passing the pole. A second face cuts a shallow
cap at about 13°: no reach within the band is proved for that circle, but it ends 1.99e-5 short of
the seam, along itself, and so does not reach it. With the 2e-5 band the first
circle had half its length classified on the seam and its top on the pole, and the slab between
the seam plane and the face went with the wrong side (union 4.2e-3 off, intersection and
difference 4e-2). Two tubes of radius 16 joined end to end with 1e-5 between them
(`wr575_tube_ends_join_adds_no_check_failure_at_any_gap`): a short intersection curve of two
surfaces that cross at a right angle (reach 1e-5) starts on a tube's seam (1e-13) and ends 1.03e-5
from it, beside the vertex where the seam ends. It lies within the reach but for its last stretch,
and that within the band of the vertex: the seam's piece, as upstream has it within 2e-5. Held to
1e-5 by the intersector alone it met the seam in one point only, and the union was refused ("the
related vertex is not an end of the edge use").

## 6. Tangent contacts

Where the two boundaries touch without crossing (a cylinder on a plane, a sphere in a cone, two boxes
sharing an edge) n1 × n2 = 0 along the contact, SSI has no marching direction there
([ssi.md](ssi.md) §4.4), and the regularized result keeps no contact face, edge or point that bounds
no material.

What the port does today:
- **Touch points.** A degenerate SSI curve is classified at its point on both faces and kept as a
  point when it is on or inside both (`face_intersect`); `intersect_topology` imprints it only where
  it classifies to imprintable topology in both faces (`topology_intersector/p2.rs`).
- **Contact curves inside a face.** A union, intersection or difference removes the zero-area
  inner loops a contact curve leaves and splits shells joined only through them (`merge/p4.rs`;
  `topology/brep/p3.rs`, `remove_slit_loops_where_solids_touch`). The parts of a split shell
  are regrouped by nesting: parts apart from each other bound solids of their own (a cylinder
  resting on a box, united), and a void part lying inside an outer part bounds the same solid
  (a cavity cut that touches the body's outside along a line: one solid with a void).
- **Solids touching along an edge or at a vertex** are a valid result: ops checks the result with
  `is_outward_touching_solids` (§3).
- **The sector test near tangency** steps off the edge and compares binormals until they separate
  (§4.2); where they never do within the face, it returns the coincident or zero-sector class.
  Tangent faces part as the square of the step over their relative radius, so fixed steps and
  angle thresholds read the faces of a large enough part as parallel. Two readings therefore step
  on, three times further each round, until the faces are more than the tolerance apart: a sector
  whose own two faces look parallel (a zero sector), and a classified face that looks coincident
  with a face the definitions show to lie on another surface (`query/face/p1.rs`,
  `faces_on_other_surfaces`: two different analytic kinds, or two quadrics of one kind that
  `Surface::same_analytic_surface` tells apart). A tangent pair with no definitions to compare (a
  B-spline on a plane) is still read as coincident once its relative radius passes about 1.7e7
  times the sum of the two edges' tolerances, 330 mm at 1e-5 each (`query/edge.rs`, the 0.01°
  rule over eight rounds).
- **A flat side a hair inside a bore.** A plane along a cylinder's axis, δ inside its radius r,
  stays within the tolerance t of the wall over a strip about √(2 t r) to either side of the line
  nearest it, which is hundreds of times wider than t. The radial sector at an edge in the strip
  reads the two faces as coincident, and that is right for the narrow piece the other body cuts off
  there, and wrong for the rest of either wall, which leaves the strip: a box whose side stops
  1.7e-7 inside a bore was put on the wrong side of it (#41541). `plane_lies_along_wall`
  (`boolean/wall_strips.rs`) tells the two apart from the faces' edges, in tubes that hold them: one
  of the faces lies within t of the other's surface all over, or neither does. Near t either
  reading can be the one that builds, so the boolean first takes every such pair as coincident, as
  the sector says, and a refused one is done once more with the pairs of the second kind apart
  (`session::settling_splits`, §5). What built before is not touched.
- **Circles a hair less than tangent.** Two coplanar circles that overlap past touching by δ
  cross at two points `2√(2δ r1 r2 / (r1 ± r2))` apart (`2√(rδ)` for equal radii from
  outside), far beyond δ, while the circles stay within δ of each other between them; each
  crossing is fixed along the wall only to the tolerance over the crossing angle, so the two
  cannot be told apart. `circle_coplanar_circle_intersect_in_contact`
  (`geom/geom_utility/p1.rs`) takes an overlap up to a contact tolerance of its own as one
  touching point midway between their nearest points, apart from the near-miss band in which
  circles that far apart touch. On the boolean's path every site that decides the contact
  passes the same contact tolerance, `contact_tol_3d` (`geom/tol.rs`: the system zone
  tolerance, 1e-5 by default, not the edges' and faces' grown tolerances, so the same holes
  give the same topology whatever came before; the touching point lies δ/2 from each operand,
  within the approximation tolerance the intersection curves through it are held to): the wall
  intersection of parallel cylinders that both bound faces (`surface/cone/p3.rs`), the
  circles of an edge and a face's intersection curve (`curve/ellipse/p2.rs` through
  `intersect/curve_class/p9.rs`) and the curve/surface classifier's osculating circles where
  an edge meets a face (`surface/surface/p4.rs`). Two holes a hair less than tangent then
  touch along one line and at one point on each rim. Bare curves and surfaces keep upstream's
  zero: their radius-relative bands are a search heuristic, not a modelling tolerance. Holes
  overlapping by more than the zone tolerance and less than the intersection tolerance (twice
  it) cross in two lines at every site and are still refused as not a solid, as before; with
  the intersection tolerance as the contact tolerance they came out a valid solid that kept the
  second tool whole, as a void.
  Such an overlap is a real overlap, and two parallel cylinder walls crossing in that band are
  joined into one solid by a strip rule (#18235, `boolean/wall_strips.rs`). Between the two
  crossing lines each wall lies inside the other cylinder, within the overlap δ of its wall,
  along a thin strip; every edge point of a strip lies on the other operand's boundary (the
  crossing lines on its wall, the rim arcs on its coplanar end faces), so since those points
  are classified with the boundary solve (§4.3, #6472; the band's failures bisect to that
  change, #24065) a strip took no class, and near the intersection tolerance (1.99e-5) the
  radial sector at a crossing line, stepped off it within the tolerance of the other wall,
  read it outside; either way the union was not a closed solid. A face is merged as a strip
  only where the other operand has a solid region (an open sheet wall has no interior material
  for the witness point to classify into) and its distance from the other wall is proved within
  twice the intersection tolerance
  over the whole face, from the definitions (as `band_witness` reads a crossing band: the radial
  sector steps off to the sum of the two edges' tolerances, so an overlap at or just past the
  intersection tolerance — including a nominal intersection-tolerance overlap nudged past it by
  coordinate rounding before the temporary origin shift, #34643 — still leaves the walls within
  or barely past the step-off threshold): its edges are rulings and cross sections of its
  cylinder, evaluated at the edge curves' own endpoints and midpoints (a shared seam vertex can
  stand off the cylinder within its vertex tolerance); on that cylinder the distance ρ from the
  other axis is √(d² + r₁² − 2 d r₁ cos φ), increasing in |φ|, so no point lies nearer the other
  axis than d − r₁ = r₂ − δ, and with every edge curve's ends and middle within r₂ + t of it (t
  the intersection tolerance, read by `within_contact_tol`) in a window under a quarter turn, so
  does every point of the face up to r₂ + t; every cross-section arc's midpoint lies strictly
  inside the other cylinder (ρ < r₂, excluding an outside sliver), at least one ruling lies on
  the other wall, and its heights lie within the other face's. The strip then takes the class of the point a hundred
  intersection tolerances inside the other wall from its middle, classified with the boundary
  solve (`strip_region`, `merge/p4.rs`), at a common edge before the radial sector and among
  the remaining faces before the edge points. A union drops both strips and joins the walls
  along the crossing lines: two cylinders of radius 5, or two pins of radius 0.95 under a half
  torus, overlapping by 1.01e-5 to 1.99e-5, unite in either order into one valid solid of the
  two less their lens (`solidcore-ops` `boolean.rs`). Where a cylinder's seam lies just outside a
  crossing line, on the other wall within the tolerance, it is imprinted there and leaves two
  slivers past the crossing, one of each wall, with the same edges. A union or an intersection
  classifies them together, as the coincident pair they are (#37662, `classify_outside_slivers`, `merge/p4.rs`), where each
  is proved within the tolerance of the other wall by the same window. Open: a cylinder whose seam lies on the
  line the walls touch along (solidcore's `make_cylinder`; SolidCraft's seam lies 0.6131 rad
  off it) still fails in the intersection before the strips are classified for most of the
  band (status 1001, or a body the check fails), as it did before #24065; and the strips of
  cones, and of one cylinder inside another, are not merged, except the bands all round of a
  ball centred on a cone's or a cylinder's axis.
  Two cylinders whose axes run at an angle and pass each other δ nearer than touching cross in
  one small loop, and each wall's patch inside the loop takes the class of the point a hundred
  intersection tolerances inside the other wall on the axes' common perpendicular (
  `crossed_strip_witness`). No point of the wall lies nearer the other axis than r₂ − δ; the
  distance to an axis is convex, so an edge lies within the farthest of its hull's points, and
  where those are within r₂ + t the face is too, since the points of the wall that near the other
  axis form a disc. The patch must hold its point on the common perpendicular, and the other
  face its own. The point steps no more than half the way to the nearest other face of the other
  operand (in a tube 0.001 thick a hundred tolerances in is the bore, and a union kept the patch);
  where that is under the intersection tolerance the patch is classified as any other face.
  This point is read only in a second attempt (`ContactReading::CrossedStrips`,
  `session::settling_contacts`): the first classifies the patch as any other face and notes that
  such walls were met, and only where its answer does not stand does the operation run again.
  The radial sector builds some of these cuts that the point loses, and which ones turns on the
  rounding, so no tolerance or angle separates them.
  Such a ball (#29896, `band_witness`) whose radius R is a hair δ more than its centre's
  distance from the wall crosses the wall in two circles about the axis, and the two bands
  between them took no class in the same way; up to 2.5e-5 past touching the cut and the union
  were not a closed solid, or the merge put a face in the wrong sector. Where a face of each
  operand has just the same two whole circles and at most a seam for edges, each is all of its
  surface between them, and in a plane through the axis the one is a chord c and the other the
  arc over it, at most the sagitta R − √(R² − c²/4) = δ apart. The circles must be the same and
  on both surfaces to half of δ (two rims a hair apart are not). Within twice the intersection
  tolerance each band takes the class of the point a hundred intersection tolerances off its
  middle, away from the other band: the region the other band's face bounds on that side, read
  from the face itself. (A ray cast from that point can pass a thin band within its edges'
  tolerance and meet nothing, and took a point inside a ring for one outside.) There is no lower
  bound: the circles are imprinted below the contact tolerance too.
  The same proof holds for any two coaxial surfaces whose meridians are a line and a circle or
  two circles (#34750): a torus about the axis of a cylinder, a cone, a plane square to it or a
  ball centred on it, and two tori. Each circle meridian passes through both of the circles'
  points, so its centre lies on the chord's bisector and its arc lies off the chord's middle by
  its sagitta on the side away from its centre; the bands lie at most the difference of the two
  offsets apart (a sagitta against a line, their sum for a lens, their difference for a
  crescent). A torus's face between two of its circles may be either arc of the tube, so it
  must hold the middle of the short one. The ring a cylinder of radius 22000.00002 keeps of the
  30000/8000 torus was refused as empty, and the 30/8 torus cut from 7.99998 up was not a closed
  solid. A torus's own seam circle, round its outer equator, splits a band there into two faces.
  A face and the one beside it on the same torus or sphere, over a circle they share, are read
  as one band where that circle lies between the band's two, and each face must hold the middle
  of its own short arc. The face takes the class of the point off its own middle. The same torus
  inside a cylinder of radius 37999.99998 was refused: the proof passed over its two half bands,
  the radial sector read them as coincident with the cylinder's wall, and the seam was imprinted
  on the wall. A circle or arc of one body with one surface on both its sides (a torus's seam, or
  the circle a wall was split at) that lies past the coincidence reach from a coaxial wall, yet
  within the sum of the two zones, was taken for a circle on that wall before the bands were
  read: a ball of radius 12 less a cylinder of radius 11.999985 whose wall is split at the ball's
  middle lost the ring, and a rod with a split wall 1.5e-5 clear of its hole was refused. The
  zones are lowered for that gap first (`distinct_smooth_circles`), as they are for two rims in
  one plane. The gap is the least the wall comes near the circle: where the two axes lie a hair
  apart it is less that offset, and it allows for rounding at the wall's size, not only the
  circle's. The zones are lowered where a point of the circle lies in the wall's face, asked once
  in each piece the circle is cut in by its quarters and by the face's vertices, so that a wall
  kept over a narrow sector counts; a wall that dips to the circle between two of its vertices
  can still be passed over. The same holds for a torus's own seam beside a ball, whose cut out of
  the ball ran out of steps at 1.05e-5, and for the end of a cylinder's wall beside another
  cylinder: the wall comes to that corner at its own radius, so the gap is the two walls' all
  along, and a plain pin 1.05e-5 to 2e-5 clear of its hole was drawn on the hole's wall and
  refused, or taken for part of the plate. So was a pin as much too thick for it. A corner beside
  any other wall is left as it was, since the gap there can close right beside it.
  Left to the pieces below: a cone's or a cylinder's band split by a circle.
  A band can also come in more pieces (`piece_region`, `boolean/band_pieces.rs`). A torus's
  seam circle runs along its outer equator, where a coaxial cylinder comes nearest it, so there
  the seam splits the thin band in two; and the seam of each wall is imprinted in the other
  wall's band where the two seams lie apart, which splits it again. No piece has the two whole
  circles for edges, every edge of every piece lies within the tolerance of the other wall, and
  the radial sector read either side: an intersection kept the bands of both walls (the join of
  their vertices then drew the two circles into one edge half the band's height wide), a cut
  dropped both and came out empty. A face is read as such a piece where the other operand has a
  face on a coaxial wall, one of the two meridians is a circle (a ball's or a torus's) and the
  other a line or a circle, they part between their two crossings by more than the contact
  tolerance and at most twice the intersection tolerance over a half chord c of at most half
  the smaller radius, and every edge of the face, a circle about the axis or a line or arc from
  one such circle to another, lies between the crossings on its own wall's short arc. A point of
  the band midway between the face's outermost circles must classify into the face, and its foot
  on the other wall into a face of that wall. The piece lies in the region that
  face bounds on the piece's side, read from the face's own two sides: a ray cast from a point a
  hair off the wall can pass the band's edges within their tolerance and meet nothing, and took a
  point outside a cone for one inside it.
  The proof gives a class only where every face of either wall that lies in the band beside the
  other wall is proved: one piece read by it beside another read by the radial sector can leave
  the sliver between them open. An edge both operands share across the band, such as the end of a
  ring cut in two, must be shared from one crossing to the other. And both operands must be
  solids: a split slices with an open wall, and wants the pieces on both sides of it.
  Faces outside the band can still be read by the sectors in a way that does not go with it (a
  torus whose seam circle runs beside the band's middle, cut by a ring of rectangular section, was
  an open shell). Where the answer does not stand, `settling_contacts` does the operation once
  more with every piece left to the radial sector (`ContactReadings::by_sectors`), as before.
  Not yet: a ball against a torus whose crossing circles the intersection does not find.
  Two walls whose axes part by more than a hundredth of the contact tolerance over their own size
  do not cross in circles and are left to the radial sector, and so is a ball whose poles are off
  the axis (its seam runs at a slant past the other wall's).
  Open: a cylinder and a torus with their seams at one angle, less than the intersection
  tolerance past touching at the outer equator, share a stretch of the seam line, and the merge
  refuses them.
  Two planes crossing at a small angle θ leave the same kind of strip where one stops a hair
  inside the other (#32349, `plane_strip_witness`): a block's side drafted until its top edge
  stops g inside a box's wall crosses the wall g / sin θ below that edge, and between the
  crossing and the edge the side lies within g of the wall, the wall within g of the side. The
  edge lies on the wall by the summed tolerances and is imprinted there, so each strip has
  both its long edges on the other operand's boundary, and the radial sector at either,
  stepped off within the tolerance, reads past the strip to where the planes have crossed:
  for every g from 5e-6 to the intersection tolerance both strips were kept, four faces met
  at the crossing line, and the merge refused (the wrong sector, or no face use of the other
  operand). The distance to a plane is affine, so a plane face with line edges lies between
  its vertices' distances from the other plane; a face is such a strip where every vertex lies
  within the intersection tolerance of a plane face of the other operand that its plane
  crosses, all on one side past the rounding (none on the other past the contact tolerance),
  one of its edges lies on that plane to the contact tolerance (the crossing), and every
  vertex's foot falls within that face's box. The two strips lie on opposite sides of each
  other's planes, unlike two cylinders' strips, which each lie inside the other: each takes
  the class of the point a hundred intersection tolerances off a point of the strip on its own
  side. That point is the crossing's middle stepped across it, in the strip's plane, half the
  way to the nearest other edge of the strip that line meets, and it must classify into the
  strip and its foot into the other face, against their loops, or the strip is left to the
  radial sector: the vertices' mean is not enough, since a U-shaped strip's lies in its notch
  (a notch out of the top of the box's wall leaves both strips U-shaped, and at the mean, over
  the notch, the side's strip was taken for outside the box: for every g from 1e-5 the cut was
  no solid, the union refused, the intersection empty;
  `a_drafted_block_less_a_notched_box_whose_strip_is_u_shaped`). A
  cut then drops both and ends the walls at the crossing line, a union keeps the wall's strip
  and an intersection the side's. Two parallel planes within the tolerance are the coincident
  case of §5, not a strip, and so are two whose gap changes by no more than the intersection
  tolerance across both faces' box, the sine of their angle times its diagonal: they part nowhere
  either face reaches (a ring's and a tube's rib sides drawn at one angle from rounded points,
  1.3e-7 rad apart over 80 mm, taken for strips, lost the ring's rib side from the union;
  `a_rounded_tube_rib_root_joins_a_ring_with_the_same_ribs`). That diagonal counts the length along
  the crossing too, where the gap does not change: two walls 4 thick, their end corners 2.5e-6
  off each other's sides, passed for crossing planes from 40 high (#38927). So where the radial
  sector reads the two planes as one surface (under 0.001° apart, their faces nowhere parting by
  the coincidence tolerance) and the strip lies on one side of the other plane, it is a strip
  only if the planes cross at a line that both bodies run on past in the same plane, as they do
  at an edge the intersection made. Where a body ends or turns there (the walls' common corner), the
  pair is the coincident case of §5 (`two_walls_meeting_at_a_rounded_corner`). The two faces must
  also bound their bodies on the same side (outward normals within a quarter turn), so that each
  body runs on into the other past the strip, as
  the block's top runs into the box: two faces facing each other across such a strip are two
  bodies touching along a sliver within the tolerance (two cubes, one turned a few degrees,
  `wr_619_imprint_skips_collapsed_definition`), whose overlap is under the tolerance
  everywhere, and stay the contact of §5's near-coincident strips. Between the coincidence and the
  intersection tolerance (1e-5 and 2e-5) the sector did not read that contact: a wall standing on
  another's side with one corner 1.1e-5 inside it has its bottom edge related to the line on the
  side beside it, and at that edge the bottom rises to the side, which by the angle alone is
  outside the other wall. The union kept both faces and was refused (#40612). So two plane faces
  facing each other, with every edge of each related to an edge of the other, all lines, and every
  corner within the intersection tolerance of the other's plane, can be read as coincident, and both
  are then decided at once (`touching_strip`). The same holds for two such faces facing the same way,
  whose edges relate one to one: a union and an intersection keep one of the two, a difference
  neither. That reading leaves out a strip or a wedge up to the tolerance thick, which the angles at
  the edges resolve where the planes cross (the drafted block above; `solidcore-ops` `boolean.rs`,
  `a_wedge_a_hair_steep_is_cut_or_empty_never_refused`). So the boolean only notes such a pair, and
  an operation whose answer stands under none of the readings tried first is done again with it
  (`ContactReadings::one_patch`, `session::settling_splits`;
  `a_wall_with_a_corner_a_hair_inside_the_wall_it_stands_on`).
  Two more sites read the same contact where a surface intersection meets such a lens. The
  surface intersection of a curved face with a wall standing on the other face's flat (a
  ball cut flat, or a half torus, under a boss a hair past its rim) finds the lens where it
  meets the faces' boundaries, at its two crossings, as isolated points, each on an edge of
  both faces; with no curve through it, a point classified onto an edge of each operand is
  the crossing of those two edges, and where they are circles in one plane that touch by the
  contact rule it is their touching point (`touch_of_edges`, `proto_topology/p3.rs`, before
  the proto vertex is looked for). So is a point where a wire or lamina edge's own curve
  meets an edge of the other operand (`intersect_wire_lamina_edges`): the merge of a shell's
  offset faces, where the offsets of a boss's wall and of the side it overhangs by up to the
  contact tolerance keep that lens, met it at both crossings and split one face's edge at
  the far one, which the next face's edge did not share. And a flat face's domain is the box of its trims, so a
  side of it runs along the face's round edge where that edge reaches the box: the plane's
  section of a cylinder or cone standing on the face, a circle a hair past the edge, was
  cut at the side, its two ends the lens's half length off the touch; it now touches that
  side when it overlaps it by up to the contact tolerance, where both surfaces are
  faces' (`Plane::make_new_plane_ellipse_in_contact`, `surface/plane/p2.rs`, from
  `surface/cone/p3.rs`). The overlap is the cap's exact depth past the side, the ellipse's
  support distance along the side's normal less the side's offset from the centre, never
  the sagitta of a circle of the smaller radius, which takes a long ellipse's cap near its
  major vertex for about a hundredth of its depth at radii 100 and 1. Either left the crossings as vertices of their own beside the
  touch, or curves ending there, so the union of such a boss failed or kept a vertex a
  crossing away (`boolean_api.rs`, `a_boss_a_hair_past_a_cut_balls_rim_joins`;
  `solidcore-ops` `boolean.rs`, the half torus's seam).
  The walls of a cone and a cone or a cylinder with parallel axes that both bound faces are
  read the same way (`parallel_walls_in_contact`, `surface/cone/p3.rs`): each plane square to
  the axes cuts them in two circles whose overlap past touching is linear in the height, so
  over the faces' common heights it is a concave, piecewise linear function, greatest at an end
  or where a radius equals the axes' distance or the radii are equal. Where it is greatest at an
  end and nowhere past the contact tolerance, the walls touch at the end circles' touching
  points (one point, or the generator between the two ends) and cross nowhere; a hole whose
  wall grazes a hollow cone's inner wall at its rim had its wall traced along the thin lens
  between the rim circles' crossings, a face of the hole that the merge then found in no region.
  Faces sharing no more than one height (a drill's point against the other drill's wall, which
  meet only at their rims) are left to the marching intersection: a touching point there left
  the other rim unsplit at the end of the walls' touching line
  (`solidcore-ops` `boolean.rs`, `parallel_holes_a_hair_less_than_tangent_cut_as_touching`).
  Parallel cones overlapping past the tolerance (drill points) are still met by the marching
  intersection, and so are coplanar faces bounded by such circles.
  Two cylinders whose axes cross and whose walls overlap past touching by no more than the
  contact tolerance, where both bound faces, touch at one point (`crossed_walls_in_contact`,
  `surface/cone/p3.rs`): on the common perpendicular of the axes, the walls are nearest there,
  and the point is taken midway between them, which must lie within that tolerance of both
  walls and on both faces' domains; elsewhere they cross nowhere. A hole along a pocket wall
  that ends in an exact round, the round's start a hair inside the hole's wall, had the
  marching intersection trace a loop about ten micrometres long across the round, which the
  wall's line of contact with the hole did not meet, and the merge put a face in the wrong
  sector (`kernel-solidcore` `tests.rs`,
  `a_hole_along_a_pocket_wall_leaning_a_hair_into_it_at_an_exact_round_cuts`, and
  `solidcore-ops` `boolean.rs`,
  `a_hole_whose_wall_dips_a_hair_into_a_crossing_hole_cuts_as_touching`). Where that point
  lies off a face (outside its domain, or past the end of its wall's sweep), the walls touch
  at the face's point nearest it instead, kept only where it lies within the contact
  tolerance of the other wall too: a round that starts a hair off its wall's direction (a
  kink of 0.0005° or 0.01°) has the walls nearest just before its start, and they touch at
  its start, where the round meets its wall; the marching loop there left a face in the
  wrong sector, or every region void (`solidcore-ops` `boolean.rs`,
  `a_cylinder_cut_along_a_pocket_wall_that_meets_its_fillet_at_a_kink_is_valid`). Walls
  overlapping past the tolerance are still met by the marching intersection.
- **A contact at the tolerance.** Each site decides the contact from its own copy of the two
  curves (an edge's circle, a face pair's intersection curve, an osculating circle), the same
  curves by different constructions, a few roundings of their coordinates apart. A boss placed
  exactly the tolerance over a rim (stress corpus S0051) read its overlap as 9.99999999962e-6 at
  some sites and 1.0000000000673e-5 at others: a touch at one, two crossings 0.0148 apart at
  another, and the merge then related the operands' edges across the lens both ways. So the
  contact is read once, by one predicate, `within_contact_tol` (`geom/tol.rs`): a distance is
  within the contact tolerance unless proved past it by more than the rounding the copies can
  differ by (γ₃₂ of the largest coordinate), as two points are one unless proved apart ("One
  point or two", §5). Every site that decides a contact reads it: the circle/circle and
  line/circle intersections in contact (`geom/geom_utility/p1.rs`), and through them the walls
  of parallel cylinders, the edge/curve circles, the classifier's osculating circles, the
  touching point of two edges (`touch_of_edges`) and the sector a curve leaves that point into
  (`sector_classify_curve_on`, `query/face/p3.rs`); the plane's section touching a side of its
  domain (`surface/plane/p2.rs`); and the plane's tangent line on a cylinder or a cone's
  generator (`surface/cone/p3.rs`, with the faces' zone tolerance). A contact at the tolerance
  is a touch at every site; one proved past it crosses at every site. Where two nested circles
  (one inside the other) touch by this rule, they stay within the contact tolerance of each other
  over a long arc either side of the touch, and the ends of their edges at a vertex there lie up
  to that tolerance apart. The sector then reads the second edge's and the curve's steps from
  their own ends (only there: everywhere else every step is read from the first edge's end): read
  from the first edge's end, the offset leans them to the side of the overlap, and two nested
  circles part so slowly that the steps never get past it. A hole 3e-5 wider than a round pocket
  of radius 73.66 with its axis 4e-5 beside the pocket's overlaps it by 1e-5, and the rim lies
  outside the hole's circle, by up to that, for 53 mm either side of the touch. Read from the
  rim's end, the hole's circle left the touch inside the rim, it split the top face with the rim
  outside it, and the cut kept the pocket's wall and floor: the body came out the pocket's volume
  short. Two circles touching from outside part as fast as their curvatures add, and keep the
  first edge's end: read from their own ends, two equal cylinders of radius 794 overlapping by
  7.8e-6, the seam of one 1.8 half widths of the overlap from the touch, found a sector for the
  rim at the touch where the steps from the first end find none, and the cut built a body with no
  material where the boolean is refused. What remains open (§10):
  circles overlapping by more than the contact tolerance and up to the intersection tolerance
  cross at every site, as above, and two such holes are refused as not a solid; and at a small
  zone tolerance the marching intersection of a wall with the other face can trace a curve
  inside the lens, from the touch to a crossing along both edges (a boss 5e-8 past a rim at a
  zone tolerance of 1e-7), which the contact does not end.
- **A curve ending tangent to an edge.** A curve that touches an edge in contact of high order
  (where a wall's intersection with a top tangent to the floor ends on the floor's arc, apart from
  it as the fourth power of the distance) stays within the scaled zero of the edge for a while
  beside the touch, and the curve/curve intersection can report a range there with both ends
  exact. Upstream keeps such a range as a coincidence and the curve is cut at its far end, which
  is no event. `drop_ranges_of_tangencies` (`curve/curve/p8.rs`) drops a range whose gap grows
  faster than linearly from a touching point beyond one of its ends (a point solution, or where
  the two curves' interval ends meet) at which the curves are tangent, when the range stops short
  of the touch and its far end, exact, lies off the ends of both curves: the touch is the
  intersection. The growth is read at the range's two exact ends, not between the range and the
  touch, where a fitted intersection curve strays by up to its fit tolerance, more than the flank's
  gap. A coincidence through the touch reaches it, and one that ends where a curve ends
  is not a flank; along a coincidence the gap is rounding and shows no growth either way. The
  range is dropped before point contacts move to the curve ends (`move_contacts_to_curve_ends`),
  which leaves a point whose stretch to the end crosses a range where it is: the flank's points
  on the far side of the range then move to the touch.
- **A patch tangent at its corner.** Where a round over a slab's end runs over a
  curvature-continuous round of its side, the patch where they meet touches the plane of the
  slab's top at one vertex X and leaves it slowly: the side's round as the cube of the distance.
  The patch is a fit, and one that rises 3e-10 over the plane beside X makes the surface
  intersection trace a curve from X to a point 0.011 along the patch's edge, which cuts off a
  sliver 7.5e-5 wide. A block standing on the slab past both rounds was refused in the union, and
  a cut kept the sliver as a face. `drop_strip_crossings`
  (`topology_intersector/curved_strip.rs`) drops such a curve where the region it cuts off at X
  is proved within the tolerance of the other face on enclosures of the patch, a face at X is
  coincident with that face (so X stays imprinted), that face passes through X within
  rounding, and nothing else ends on the edge's piece between. A face δ below X, δ within
  the tolerance, is not such a case: the curve on the patch is then part of the crossing,
  the curves on the faces beside the patch end on it about √(2rδ) from X, and dropping it
  got the union refused. Open: where the curve lies within the tolerance of the edge itself it
  is classified on the edge, not inside the patch, and the edge is still split at its end.
- **A line a hair inside a circle.** A line in a circle's plane, δ inside the circle, crosses
  it at two points `2√(2rδ)` apart and stays within δ of it between them, as two circles do.
  `line_coplanar_circle_intersect_distinct` (`geom/geom_utility/p1.rs`) takes an overlap below
  its contact tolerance as one touching point at the chord's midpoint, unless the whole circle
  lies within that tolerance of the line. `Ellipse::intersect_with_line` (`curve/ellipse/p2.rs`)
  moves that point to an end of the arc or the line that lies on the stretch between the two
  crossings, so an arc that starts on the line there touches it at its start. A line's end
  counts only where the arc passes within the stretch's band of it (`touch_at_an_end`). A bar's
  side face meets a ball a hair larger than the bar's corners in a circle that its upright edge
  lies just inside: the surface intersection cuts the circle where it crosses that edge, 0.004
  above the bar's bottom corner for a ball 1e-6 mm past it, and the arc from that crossing up the
  face has its start there, the one point it shares with the edge. The edge's own end, the bottom
  corner, also lies on the stretch and is nearer its middle, but lies off that arc: the touch went
  there, the arc's drop found no point of it, and the arc ended inside the face, beside the edge it
  starts on. The side faces were not split, and an Intersect kept the whole bar or was refused.
  The two sites above that pass `contact_tol_3d` for circles pass it when one of the two is a
  line: an edge
  against a face's intersection curve
  (`curve/ellipse/p2.rs` through `intersect/curve_class/p9.rs`), and the curve/surface
  classifier's line against an osculating circle where an edge meets a face
  (`surface/surface/p4.rs`). A flat side a hair inside a round tangent to it then touches the
  round's end circle at one point. A line tilted out of the circle's plane keeps its crossings:
  it meets the circle where it pierces the plane, and the chord's midpoint lies off the line.
  The other line/circle callers keep upstream's zero. The touching point is found only where
  it lies on both curves' intervals.
  The wall such an arc sweeps reads the contact the same way against the plane of that
  flat side (`surface/cone/p3.rs`, with `contact_tol_3d` as the rim does, where either
  surface is a face's): the plane, a hair inside
  the wall, crosses it in two lines and stays within that hair of it between them, and its
  tangent line is off a face that starts between them. Such a face touches the plane along
  the end of its sweep that lies between the tangent line and the crossing, one tangent
  line, where it used to keep the crossing a little further on. The face's edge at that end
  lies on the plane by every tolerance, so the crossing was a second line of the same
  contact: the flat side's edge was split at both, and the piece of intersection between
  them had no vertex to end on (a plate cut by notches whose entry arcs are tangent to its
  side). The touch is taken only along an end that the requested part of the wall holds and
  where its line meets the plane's own patch; else the crossing stays.
  A plane along a cone's axis that comes within the contact tolerance of the cone's nearer
  rim from inside, by `lens`, cuts the wall in a hyperbola that dips `lens / sin(a)` below
  the rim and crosses the rim's plane, so the rim and a line edge of the plane's face, at
  the lens's two ends; the curve lies within the tolerance of both edges all across the
  lens, and each edge met it wherever the rounding put the solve: a hexagonal prism whose
  flats lie 2.4e-10 inside a cone ring's rim of radius 8 had the line edge met at a
  crossing and the rim 2e-5 further on, or both at the touch, as the revolve's axis origin
  moved along the axis (#36333). Where the touch lies within the contact tolerance of a
  side of the plane's domain (a line edge of the plane's face runs through it,
  `touch_on_a_side`), the section is taken instead of the cone narrowed by `lens` at that rim and
  not at the far one (`section_touching_a_rim`, `surface/cone/p3.rs`): on the plane exactly,
  at most `lens` inside the wall, its vertex the touch both edges read, the foot of the axis on
  the plane at the rim, and its far end on the far rim itself. The branch is trimmed to the plane's domain whole, and a piece that
  runs through the touch is split there, so each edge meets it at a piece's end. Where the
  wall's sweep ends within the contact tolerance of the touch, the piece stays whole and
  ends there; where the plane's patch lies beyond the side, so the branch only grazes it
  from outside, the section is that one point, a touch (#33610). A plane face that runs on
  past the rim keeps the exact section in one piece: a vertex there, at an exact tangency
  with the face's own curve, is one the face narrows to (a chamfer between walls tangent to
  a round shoulder).
  A plane that leans a hair off a cylinder's axis direction, past the parallel test's angle
  (3.6e-8 rad), is read as a cone's generator is: where a face's wall and the plane meet and
  both ends of the wall's generator under the normal lie within the zone tolerance of the
  plane (by `within_contact_tol`), the plane touches the wall along that generator. The
  plane's distance is affine along the generator, so the whole of it lies within that
  tolerance. The exact section is an ellipse of major radius r / θ (1.5e7 mm at r = 7.55 and
  θ = 5e-7): trimmed to the face, a hairpin round the generator whose tip has a radius of
  curvature θ r, a few millionths of a millimetre, about a sliver no deeper than the
  tolerance, which the check refused as a cusp (a hole whose side runs along a pocket wall
  drawn 1e-6 off parallel, `solidcore-ops` `boolean.rs`,
  `a_cylinder_cut_along_a_pocket_wall_leaning_a_hair_into_it_at_a_fillet_is_valid`). Bare
  surfaces keep the ellipse.
- **A cusp swept onto a face.** A profile whose arc runs tangentially into its line at a
  corner (a cusp) has two edges there that stay within the tolerance of each other for
  `√(2rτ)` past the corner, about 0.02 mm at r = 30, and swept, two faces as close.
  Where the line sweeps onto a face of the other body, every contact near the cusp is a
  tangency, and its crossings lie `√(2rδ)` off it, δ the rounding by which the two bodies
  overlap there: a sketch read back from a face a few billionths of a millimetre off put
  them 3e-5 to 2.5e-4 from the cusp, within the tolerance of both of the tool's edges, and
  a vertex there split one edge while the intersection ran along the other (the imprint
  failed with no vertex at an edge definition's end, or the merge with a vertex that is no
  end of its edge; #15049). Six sites now read each such contact as one touch:
  - Two surfaces of revolution about one axis meet in one circle per meeting of their
    generators in a plane through the axis (`intersect_revolved_into`,
    `surface/surf_of_revolution/p3.rs`). Where both are faces' surfaces the generators are
    intersected at `contact_tol_3d` (`revolved_contact_tol`), so a circle and a line in its
    plane a hair less than tangent touch at one point, moved to a generator's end on the
    stretch between the two crossings as above, and the surfaces touch along one circle.
  - A crossing or near-tangent curve of a face pair that runs beside the pair's tangent
    curve is the other edge of the same contact and goes (`crossing_beside_tangent_contact`,
    `topology/face/p3.rs`): between two zeros a distance D apart the surfaces' separation is
    to second order a quadratic, no larger than `θD/4` with θ the angle of their normals
    at the zeros, and where that is within the tolerance the band between the curves is
    one contact, as the cap rule reads a closed crossing (WR-79). D is proved on
    enclosures (`curve_runs_along`) and at most a thousand times the tolerance; θ is read
    at samples, as the cap rule reads it, and so is the band's middle, which must lie within
    the tolerance of both surfaces (a separation that is not quadratic across the band
    refuses). An enclosure of the separation over the whole band is open.
  - A point with no curve classified onto a circle edge of one body and a line edge of the
    other in its plane, the line a hair inside the circle, is their touch
    (`touch_of_edges`, `line_touch`, `proto_topology/p3.rs`), as two such circles' is.
  - Where the cut ends on a face that holds its axis (a floor, the face the cut started
    from), that plane meets the tool's swept arc in a meridian, the arc turned into the
    plane, which runs tangentially into the plane's side at the cusp a hair outside it:
    trimmed to the plane's domain it crossed the side once, `√(2rδ)` from the cusp (2.5e-4
    mm at r = 30 and δ = 1e-9), and the two pieces met at a vertex of no contact; the result
    was not a solid. Where both surfaces are faces', the meridian is trimmed without a break
    at a point where it lies inside the domain on both sides
    (`Plane::trim_curve_to_plane_domain_joined`, `surface/plane/p2.rs`, from
    `surface/surf_of_revolution/p1.rs`), as a graze already is: one curve, which the
    boundary rules above end at the cusp.
  - A point with no curve classified onto a circle edge and a line edge in its plane that
    meet at one point by the contact rule, the point beside that meeting within the band
    where the two edges lie within the tolerance of each other, is that meeting
    (`meeting_beside`, `proto_topology/p3.rs`). The surface intersection of the block's arc
    face swept to the start plane and the tool's face swept from its line touches at the
    cusp, and found that touch 1.5e-4 from it: a vertex there split the tool's line edge and
    not the block's arc edge, and the merge failed in `make_faceuse`. The meeting is taken
    where it lies more than the tolerance and at most a thousand times it from the point,
    and the point and the meeting lie within the tolerance of both edges and so does the
    whole stretch between them, by enclosure and not by sampling: the line's distance is
    convex, so its two ends bound it, and the circle's out-of-plane and radial deviations
    along the stretch are bounded in outward-rounded intervals (`stretch_within_circle`).
  - In a coincident face pair a face's own edge is classified on its own face against the
    neighbour edge it shares the cusp's vertex with, and the curve/curve solve reports the
    stretch where the two lie within the tolerance of each other as a range that ends at
    the vertex and as single points farther out (0.085 mm before the vertex, the edges
    1.3e-5 apart, on the outline of the material a G2 round of 5.5 adds beside its contact
    arc; #15417). Such a point split both edges, and the tip of the cusp became a face
    between two coincident edges. A solution whose stretches of the two edges, from it to
    the vertex, are proved within the tolerance of each other (`coincidence_bound`, at the
    tolerance the solution was found at) is the contact the edges have at the vertex
    (`contact_at_shared_vertex`, `intersect/curve_class/shared_vertex_run.rs`).

  Bare surfaces and curves keep upstream's zero contact.

**The refusal that names a tangent contact.** The kernel's boolean has none today. The `ssi` crate
refuses a contact it cannot prove with `Error::Tangent`, code `BOOLEAN_TANGENT`, carrying where it
is (`ssi/src/lib.rs`), but nothing in `crates/solidcore` calls it yet ([ssi.md](ssi.md) §9). In the
port, a tangent contact the intersector misses shows up later as a misclassified face set or an
`SM_ERR` from the merge (§8). Wiring a named tangent refusal into the boolean, with the contact's
place, is open work.

## 7. Definitions through trimming

A boolean cuts faces; it must not change what their surfaces are. "The definition is a set's"
([definitions-and-certificates.md](definitions-and-certificates.md) §3.3): a piece of S trimmed by
an edge is still on S, so a trimmed face keeps its definition.

**What keeps it.** A face split by an imprinted edge gets a copy of its surface from
`Surface::copy_and_add_analytics` (`topology/brep/p9.rs`, `make_edge_in_face_with_vu_with_curve_identity`), and a face
copied from B into A does too (`merge/p2.rs`, `make_faceuse`). For a B-spline without a procedural
definition, a vertex surrounded by that face's seams (`vertex::inside_face`) marks a pole. Its
trim ends can have different parameters at one point. If an analytic fit opens a singular side
into a ring, or a sphere's analytic generator fails the surface check, the copy keeps the
original B-spline. The surface copy carries the definition
(`surface/surface/p2.rs`, `carry_definition`): a `ProceduralBlend` is copied whole, and a
`KeptDefinition` (an exact round, a corner, a draft) rides on the copy. A sweep's definition is kept
only on a B-spline piece, since it is read point for point on its net. The test
`a_boolean_cuts_a_reopened_round_on_its_definition` (`solidcore/tests/wr698_gn_round_is_its_definition.rs`)
cuts a cylinder through a round, once as built and once rebuilt from its record, and checks the same
volume, the same edges on the round, and every such edge on S within its own tolerance.

**Where exact edges still get fitted trims.**
- A curve from a closed form (a line, circle or ellipse, [ssi.md](ssi.md) §5) has no UV curves; its
  trims are made by dropping the 3D curve onto each surface (`Surface::drop_curve`,
  `intersect/surface_drop_lib`), which traces and fits a cubic within the drop tolerance. So an exact
  edge can carry fitted trims. The exact pcurve of a plane section on a cylinder
  (`surface_drop_lib/cylinder_section.rs`) replaces one class of them; sphere, cone and torus
  sections are open.
- A traced SSI curve's UV curves are cubic Hermite interpolants, checked at samples and not certified
  ([ssi.md](ssi.md) §6.1); the imprint passes a copy of them to `MakeEdgeInFace`
  (`topology_intersector/p1.rs`, "Intersection trims").
- A face B gives to A is built without B's own trims; they are copied over where the new edge
  runs on a copy of B's edge curve over the same interval (`merge/p2.rs`), and the other edge
  uses get new ones. The copy is made only onto an edge `MergeEdge` copied from B's own edge
  (an edge the intersection made keeps its dropped trim, unless B's trim ends at a
  singularity of the surface, where the drop finds no parameter), only when the new edge's
  tolerance is at least B's, never for a line edge on a plane (`Plane::drop_curve` is exact
  there), and only when the surface copy keeps B's parameterisation.

## 8. Failure modes and refusals

**What a misclassification does.** A class is given to a whole flooded face set (§4.1), so one
wrong decision moves whole material: a set of A's faces called inside B in a union is deleted and
the result loses that part of A, or keeps a face that should have gone and is no longer closed. That
is why a classification bug looks like "half the part vanished" or "an inner wall stayed", not like a
small error.

| mode | what goes wrong | port today | open |
|---|---|---|---|
| SSI misses a contact or a branch | no common edge where the boundaries meet; a face set is flooded across the true crossing | wrong class for the whole set; [ssi.md](ssi.md) §7's gaps | a proved SSI ([ssi.md](ssi.md) §4.2) wired into the boolean |
| ray grazes a face or hits an edge | the parity of the crossing is ambiguous | lowest-dimension hit and its local sector; a hit at the start fails that ray, and the next axis is tried; no ray finds a region: `SM_ERR` | a certified classification (§4.3) |
| faces within 10° at a common edge | the binormals do not separate the sector | stepped off the edge at growing distances; 0.5° is taken as coincident | an enclosure of the sector test |
| coincident faces not recognised | the coincidence check is sampled off the plane | the pair goes to SSI with parallel normals | coincidence from the definitions (§5) |
| near-coincident planar strip | a crossing fixed only to tol / sin θ, its ends unrelated | upstream's `make_faceuse` `SM_ERR`; the crossing is no event, decided before the face pair is intersected | curved strips but parallel cylinders' (§6); offsets where the crossing's distance to an event equals the tolerance |
| an intersection loop stays open across a cut | two curve ends on an edge with a loose tolerance lie apart (each face's curve ends where its own surface meets the other face, up to tol / sin φ along the edge), or one ends inside a face; the face is not cut through and the flood crosses the gap | the two causes found are closed before the imprint: one proto vertex per crossing of an edge with a face, and a curve end classified by the face's trims (§5); with the loop still open, the radial sector is read at every common edge use of a classified face; where one the binormals decide at the edge (every candidate read clear, exactly one holding the face) gives the face the other class than its flood set's, a point of the face stepped off the edge by the edges' tolerances over sin 10°, on the face clear of its boundary's band and strictly inside a region of the other operand of the other class, refuses the boolean by name at the end of the merge, after the leak refusal and before an empty result's refutation (`LoopLeftOpenAcrossCut`, `sector_conflict` and `witness` in `merge/p4.rs`; ops `Error::LoopLeftOpen`): the edge neighbourhood is a wedge only at a radius above the tolerance (Tilove; Requicha and Voelcker); a sector not found, through coincident faces, read stepped off the edge, into a region whose side is undecided, or without a witness is no evidence; a loop still open with no such witness is classified as before. A closed loop is read the same way, as it can close round one piece where two crossings a hair apart were drawn as one, and the other piece takes the wrong class whole (tangency-labs/solidcraft#39067): there the witness also lies 5e-4 mm clear of the other operand (`LOST_PIECE_DEPTH`), so a sliver thinner than that is no evidence, and it counts only where the finished result is wrong at that point, its boundary there or not (`wrong_in_result`; the refusal then names the point, `misplaced`, and has its own message): walls that lie on each other can read as a conflict that the rest of the merge sorts out, and at an edge beside a zero-width slit no point is taken, as the region it is found in can be that of the slit's other wall. With a closed loop only the common edges in doubt are read (`edges_in_doubt`): where every face at an edge is a plane, a cylinder or a cone, its direction off the edge's middle is known by formula, and an edge whose faces are clearly apart and all lie in sectors that give their recorded classes has nothing to prove. The evidence pass runs on snapshots of both operands, put back after it, and any error of its readings, or of asking the finished result, but a cancellation or a spent work budget is no evidence; passes of the classification that never settle give none. A proved conflict whose result comes out empty is refused here too (carrying `result_empty: true`): a witness strictly inside a kept region proves the result is non-empty, so `boolean_difference` never returns an empty body as success, while `solidcore-ops` still gives `EmptyRefuted` priority when an operand vertex proves material. In a two-B-rep boolean, closing a loop along an edge where the measured gap would grow the edge's tolerance to 1000 times the result's (the operands' larger body tolerance; pointer test 59) is refused too; a tolerance the source or the edge already carries is inherited and passes. Both refusals carry one message: which a cut reaches first can hang on a discrete decision of the merge that platforms' maths libraries take differently (whether one interval is classified along an edge), and both refuse the same wrong result (`EdgeMergeOverreaches`, `intersect/curve_class/p6.rs`) | an open loop whose crossing no common edge of a classified face sees; a crossing whose piece of the edge is not proved inside the band |
| an imprint fails half way | both bodies are partly imprinted | the imprint's error is returned, not overwritten (`topology_intersector/p2.rs`) | |
| union deletes a face between the outside and a solid | the solid merges into the infinite region | after post-processing, a union is refused with `SM_ERR` naming the face (`merge/p4.rs`) if the solid side of any such face (the uses of that solid's faces that stay) lies in no solid region, even when another solid region is left; when none of those uses is left, it is refused if no solid region is left | a leak whose solid's remaining face uses all end in solid regions is kept without a check that the union is right (no known input records one) |
| result not a solid | an open or inward body from solid operands | ops refuses with `Error::NotSolid` under the closed contract, or `Error::NotSolidBecause` naming the test under the proved contract | |
| a pairwise union builds a curve the check refuses | the union of two valid bodies builds a 2D curve that fails `SmBSplineCurve` Test #13 (Bad CurveCusp; #26689, the join of 14 coils) | `union_all` puts a solid result that a pair's boolean built through the validity check (pointers and `AssertValid`, no volume) under the closed contract too, and refuses it with `Error::NotSolidBecause`; `boolean` under the closed contract returns it | a kernel fix for the curve |
| a join of many bodies fails one pairwise union | a pair the level scheme cannot classify (`compute_point_parameters` finds no single nearest point on a face's surface, `union_all`) refuses the whole join; the cause is unresolved, as for any pairing | the typed refusal (`Error::NotOneFoot`, its count carried) is retried on fresh copies one body at a time against the result so far, a mitigation that builds the join without classifying that pair; a pair that keeps failing fails the join, and any other failure keeps its own error (`core/boolean.rs`, `union_all_fifteen_chain` in `core/boolean_tests.rs`) | a kernel fix for the classification itself |
| result empty | no faces left | ops returns `None` (`boolean`) or `Error::Empty` (`union_all`, `imprint`) | |

**Refusals.** The kernel refuses with `SolidError` statuses: `SM_ERR` (a failed classification, a
face list past `MAX_FACE_LIST`, a coincident merge past its passes, the leak above, an invalid input
to `Slice`), `InvalidInput` for what upstream dereferences null, and `Unported` for a callee not yet
ported, which always propagates (`ignore_soft`, `topology_intersector/p1.rs`). Many upstream
statuses are ignored as upstream ignores them, listed in each file's Deviations; a refusal that
names its cause and place, as the blend's do, is the target and not yet the boolean's.

## 9. Invariants

A reviewer can check each of these on a change to the boolean.

1. Every surface hit or explicitly surface-solved decision point is a root on the surfaces'
   definitions S. An evaluated operand-edge ray origin is only a seed and need not itself be a
   root; a net answers only a guess or a box, and a box is grown by ε.
2. No display mesh or tessellation is read by any step.
3. A face's class is inside, outside or on, from a sector at a common edge, a ray, or a coincident
   pair; nothing is kept or dropped for any other reason.
4. Faces connected without crossing a common edge have one class.
5. The keep rules are the regularized operations of §4.4, and a region's solid flag follows
   `result_solid`, or `deleted_face_sides` for a region joined with no record of its sources.
6. A trimmed or copied face keeps its surface's definition (§7); a change that drops one is a bug.
7. Two bodies' imprinted edges are mated pairwise; unpaired common objects are `InvalidInput`
   (`pairs`, `merge/p4.rs`).
8. Every loop is bounded: the ten-pass loops of `mark_common` and the classify step,
   `MAX_FACE_LIST`, `MAX_EDGE_LIST`, `MAX_COINCIDENT_SURFACE_PASSES`; no input-dependent recursion.
9. The same input gives the same output, whatever the thread count: mates are `BTreeMap`s over
   handles, never address order (`topology_intersector/p1.rs`).
10. A fix changes the default result and lists what changed; a change that moves a `boolean.*`
    golden shows each moved case with numbers and pictures and why the new result is right.
11. A change's tests check exact volumes, face, edge and vertex counts, and distances to S; never
    timings.

## 10. Status

**Built.**
- The port of `SmMerge` and `SmTopologyIntersector`: units `boolean.api_brep`, `boolean.merge_p1` to
  `_p5`, `boolean.topology_intersector_p1` to `_p3`, `query.brep` and `intersect.point_class`, each
  checked against its golden.
- Point solves on S with ε-grown cache boxes (§4.3).
- Definitions carried through face splits and copies (§7), tested on a round.
- The ops entry points with the result contract (`solidcore-ops/src/boolean.rs`).
- The rig: 130 boolean cases in `solidcore/tests/kernel_cases/booleans/`, four listed in
  `kernel_cases_known_failing/`: the two 3012 sliver cases (the kernel absorbs the 1e-4 wide faces, so it
  returns 8 faces, 18 edges and 12 vertices instead of 10, 24 and 16; #15669), and the two cuts of a
  screwed groove by a screw-swept disc lying on its wall, refused as a loop left open across the cut
  until the cut is built (§8).
- No opt-in fixes are left for the cases in §5, §6 and §8. Always on: the operand's exact trims on
  a face B gives to A (WR-361), the union's solid-leak refusal (WR-619), a boolean
  vertex placed again by a later edge crossing with a smaller misplacement bound (gap over sine) only
  where a certificate proves the move stays one point (WR-410, §5), the outer shell first, the clean-up of slits and the split of a coincident
  definition across a split point (WR-533). Every boolean, 3D included, skips the face pairs
  whose boxes lie apart, and a new planar face leaves in place the inner loops whose boxes lie
  outside its outer loop's box (WR-527), always.

**Open.**
- Retiring those flags: each fix on by default with its old path deleted (AGENTS.md §4b).
- A certified classification: the ray's parity and the radial sector test proved with exact
  predicates or enclosures, not thresholds (§4.3).
- Coincidence decided from the definitions rather than by samples (§5), and a strip rule for curved
  faces within tolerance beyond parallel cylinders' (§6): cones, one cylinder inside another,
  and a seam on the line two walls touch along.
- A flat side a hair inside a bore whose seam lies in the strip the two share, and one so near the
  wall (up to about 3e-7) that the two crossings are one line: the common part's faces then come out
  of order round it (§6, "A flat side a hair inside a bore").
- A named tangent refusal in the boolean, with where (§6).
- The `ssi` crate's proved intersection wired into the boolean ([ssi.md](ssi.md) §9).
- Exact pcurves for sphere, cone and torus sections, so that exact edges stop carrying fitted trims
  (§7).
- Refusals that name the cause and the place in the body, in place of bare `SM_ERR`.
- Circles overlapping past touching by more than the contact tolerance and up to the
  intersection tolerance cross at every site; two such parallel cylinder walls join by the
  strip rule, but a seam on their touch line still fails (§6, "Circles a hair less than
  tangent").
- A curve the marching intersection traces inside a lens of two circles in contact, from the
  touch to a crossing along both edges (a boss 5e-8 past a rim at a zone tolerance of 1e-7),
  is kept as a curve; the contact makes it no event (§6).
- The coincidence rule in migration (§5, "The coincidence rule"): the side test of an edge use
  reads `zone_reach_3d` (the body's own tolerances, no contact floor); parallel planar faces
  in the intersector's coincidence check read `coincidence_reach_3d`; the proto vertices
  (`find_proto_vertex_within`, `DeclaredContact::overlaps`) and a seam's end vertex in the
  seam stretch of `edge_solutions` read `coincidence_tol_3d`; the intersection
  curve along an edge (`edge_solutions`), a vertex on a line edge (`split_edges_at_vertices`),
  the vertex pair of a proto vertex, the exactly placed combine radius, the interval along an
  edge (`classify_edge_interval`), the
  check's Surface test 6 and the import healer still read the intersection tolerance. Until
  they move, a groove more than 1e-5 and up to 2e-5 deep (at the default 1e-5) is lost by the
  difference and a boss overhanging a rim by as much is dropped by the union. The intersection curve, the
  proto vertices and the side test together restore the groove; the interval along an edge
  restores the boss.

## 11. If you're stuck

- **Find the step first.** Run the boolean with `MergeOptions::imprinting` (or
  `BooleanOperation::Imprint`, ops' `imprint`) and look at the imprinted edges. If they are wrong or
  missing, the bug is in step 1 or 2: reproduce the face pair at the surface level as
  [ssi.md](ssi.md) §10 says. If they are right, it is classification or select.
- **Look at the classes.** `BooleanOperation::ImprintClassify` (or
  `MergeOptions::imprint_and_classify_faces`) stops after select and labels each face kept or deleted
  (`label_classification`, `merge/p4.rs`). Draw the body with `cargo run --release -p diagnostics --
  FILE.smb --out DIR --highlight <faces>` and find the face set whose class is wrong.
- **Then find which test gave it.** A set at a common edge took its class from a radial sector:
  check the binormal angles at that edge (§4.2), and whether the faces there are tangent or
  coincident. A set with no common edge took it from a ray: check whether the ray from the point on
  its first edge grazes a face or runs through an edge of the other body (§4.3).
- **Missing material** is a face set called inside (union) or outside (intersection) wrongly, or a
  coincident pair taken for opposite sides. **An open result** is a face kept on one side and
  dropped on the other, usually a common edge one body has and the other does not.
- **Check the flags.** The fixes are off by default; SolidCraft names its own. A result that differs
  between the two is usually a flag (`UpstreamFixes::NAMES`).
- **Check tolerances last.** A near-tangent or near-coincident pair within the zone tolerance is §5
  or §6, not a classification bug; the answer is a decision made once, never a widened tolerance.
- **Read the literature before designing.** Requicha and Voelcker [2] for the algorithm,
  Mäntylä [4] for neighbourhood classification, Hoffmann, Hopcroft and Karasick [8] and Segal [9]
  for robustness, Keyser et al. [13] for exact boundary evaluation on curved solids.
- **Fix the cause.** No second ray direction tried because the first answer looked wrong, no retry
  with a looser tolerance. A failure several cases share has one cause.

## 12. References

1. A. A. G. Requicha. Representations for rigid solids: theory, methods, and systems. *ACM Computing
   Surveys* 12(4) (1980) 437–464. doi:10.1145/356827.356833
2. A. A. G. Requicha, H. B. Voelcker. Boolean operations in solid modeling: boundary evaluation and
   merging algorithms. *Proceedings of the IEEE* 73(1) (1985) 30–44. doi:10.1109/PROC.1985.13108
3. R. B. Tilove. Set membership classification: a unified approach to geometric intersection
   problems. *IEEE Transactions on Computers* C-29(10) (1980) 874–883. doi:10.1109/TC.1980.1675470
4. M. Mäntylä. Boolean operations of 2-manifolds through vertex neighborhood classification. *ACM
   Transactions on Graphics* 5(1) (1986) 1–29. doi:10.1145/7529.7530
5. M. Mäntylä. *An Introduction to Solid Modeling*. Computer Science Press (1988).
6. K. J. Weiler. *Topological Structures for Geometric Modeling*. PhD thesis, Rensselaer Polytechnic
   Institute (1986).
7. C. M. Hoffmann. *Geometric and Solid Modeling: An Introduction*. Morgan Kaufmann (1989).
8. C. M. Hoffmann, J. E. Hopcroft, M. S. Karasick. Robust set operations on polyhedral solids. *IEEE
   Computer Graphics and Applications* 9(6) (1989) 50–59. doi:10.1109/38.41469
9. M. Segal. Using tolerances to guarantee valid polyhedral modeling results. *Computer Graphics*
   (SIGGRAPH '90) 24(4) (1990) 105–114. doi:10.1145/97880.97891
10. D. J. Jackson. Boundary representation modelling with local tolerances. *ACM Symposium on Solid
    Modeling and Applications* (1995).
11. J. R. Shewchuk. Adaptive precision floating-point arithmetic and fast robust geometric
    predicates. *Discrete & Computational Geometry* 18(3) (1997) 305–363. doi:10.1007/PL00009321
12. C. K. Yap. Towards exact geometric computation. *Computational Geometry* 7(1–2) (1997) 3–23.
    doi:10.1016/0925-7721(95)00040-2
13. J. Keyser, T. Culver, M. Foskey, S. Krishnan, D. Manocha. ESOLID: a system for exact boundary
    evaluation. *Computer-Aided Design* 36(2) (2004) 175–193.
