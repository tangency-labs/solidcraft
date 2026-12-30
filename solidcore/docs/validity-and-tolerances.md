<!-- SPDX-License-Identifier: Apache-2.0 -->

# Validity and tolerances

This page describes what a valid body is in solidcore, how the B-rep stores it, what its tolerances
mean, how a body read from a file is healed, and when a tolerance may grow. It is written for a
reader who knows boundary representation and is new to this code, and for anyone stuck on a body
that fails the check, or on a result whose tolerances came back large. Numbers in brackets are
references (end of page). Every statement about the code names the file it was checked in; paths
are relative to `crates/`.

Contents:
1. [Purpose and the one rule](#1-purpose-and-the-one-rule)
2. [Scope](#2-scope)
3. [The data model](#3-the-data-model)
4. [What valid means](#4-what-valid-means)
5. [Tolerances](#5-tolerances)
6. [Seams, poles and closed surfaces](#6-seams-poles-and-closed-surfaces)
7. [Healing](#7-healing)
8. [When a tolerance may grow](#8-when-a-tolerance-may-grow)
9. [Invariants](#9-invariants)
10. [Status](#10-status)
11. [If you're stuck](#11-if-youre-stuck)
12. [References](#12-references)

---

## 1. Purpose and the one rule

**A tolerance is a bound on where the exact boundary is.** A body is a tolerant model [6, 9]: each
vertex, edge and face carries its own tolerance, and the stored geometry stands for an exact solid
whose boundary lies within those tolerances of it. A vertex's tolerance τ_v is the radius of a ball
about its point, an edge's τ_e the radius of a tube about its curve, a face's τ_f the half-width of a
band about its surface. The body is valid when one exact solid fits inside all of them at once and
its topology is the stored one.

The rule this page settles (§8): **a tolerance grows only to a bound, never to a sample.** In
imported data it may grow to cover an enclosed gap between the data's own curves and surfaces, with
the growth recorded; in a construction it is set from the faces' certified ε and the curve's proved
deviation. A measured gap beyond what the construction proves means the construction is wrong, and
the result is refused or its curve recomputed from its surfaces. This is the rule of
[definitions-and-certificates.md](definitions-and-certificates.md) §1 ("a tolerance is never widened
to let a result pass") applied to the local tolerances of the B-rep.

## 2. Scope

**In.** The arena data model (`solidcore/src/topology.rs`); the validity check
(`solidcore/src/topology/brep/validation`, `solidcore-ops/src/check.rs`); the solid test
(`solidcore/src/topology/brep.rs`, `is_outward_solid`) and the result contract of ops
(`solidcore-ops/src/body.rs`, `finish`); the arena integrity check
(`solidcore/src/topology/integrity.rs`); the tolerance model (`solidcore/src/geom/tol.rs`); read-time
healing (`solidcore/src/topology/brep/p10.rs`, `solidcore/src/heal`); stitching
(`solidcore/src/heal/stitch`).

**Out**, each with its own page: how a face's net is certified against its definition
([definitions-and-certificates.md](definitions-and-certificates.md)); how an intersection curve is
traced and how far it is from both surfaces ([ssi.md](ssi.md) §6); how the boolean imprints and
glues ([booleans.md](booleans.md)); offsets and shells ([offset-and-shell.md](offset-and-shell.md)).

## 3. The data model

`Brep` (`solidcore/src/topology.rs`) holds one `Arena` per entity kind, addressed by typed ids:
`ShellId`, `FaceId`, `LoopId`, `EdgeId`, `VertexId`, `RegionId` and the use ids `FaceuseId`,
`LoopuseId`, `EdgeuseId`, `VertexuseId`. An arena appends; a removed item leaves its slot empty for
good, so ids are never reused and iteration is insertion order, which keeps results deterministic.
There are no pointers, `Rc` or `RefCell` graphs. The edge and edge-use arenas are copy-on-write
(`Shared`), so a query can snapshot a body cheaply.

The topology is Weiler's radial-edge structure [10, 11], the one SMLib uses:

| entity | carries | its uses |
|---|---|---|
| region | its shells, a void flag | the infinite region is first |
| shell | its face uses (or a wire or a vertex) | `ShellType` |
| face | a surface, a UV domain, its loops (outer first), `tolerance` | two face uses, one per side, mates of each other |
| loop | its edges in order | a loop use in each face use, mates |
| edge | a curve, an interval on it, its two vertices (one when closed), `tolerance` | edge uses in radial order round the edge |
| vertex | a point, `tolerance` | vertex uses, one per edge use end or vertex loop |

An edge use is one side of one face seen along the edge: it has an orientation (`Same` or
`Opposite` to the edge), counter-clockwise and clockwise neighbours in its loop use, a mate (the same
face's other side) and its UV trim curve, the pcurve, in the face's surface parameters, on the
edge's own parameter interval. A manifold edge, between two faces, has four edge uses
(`topology::edge::is_manifold`); a lamina edge bounds one face; a spine has six or more. The gap
caches the healer and the check read live on the uses (`Edgeuse::max_edge_face_gap`,
`Vertexuse::vertex_face_gap`, and the others in `heal/gap.rs`).

Some fields are the port's caches of what upstream reads through the uses: `Edge::vertices`,
`Face::shell`, `Face::loops`, `Loop::face`, `Loop::edges`, `Shell::faces`. Inside an operation the
uses are the truth; `Brep::refresh_cached_topology` rewrites the caches before an operation returns,
and `topology::integrity::check` proves they agree and that no live record names a dead one.

## 4. What valid means

A solid is a bounded regular set whose boundary is a closed, orientable 2-manifold [8, 7]; in a
B-rep that becomes conditions on the uses and on the geometry. Validity has four layers, each a test
the code runs:

1. **Integrity** (`topology/integrity.rs`, `check`): every id a reachable record holds names a live
   record, and every cached field equals its derivation. Not upstream; for tests and debugging.
2. **Pointers** (`brep/validation/pointers.rs`, `validate_pointers`, upstream
   `SmBrep::ValidatePointers`): the use links are consistent (a loop use's counter-clockwise walk
   closes, a mate's mate is itself, an owner lists what names it), walked with a 100,000-step bound.
3. **`AssertValid`** (`brep/validation/assert_valid.rs`): the whole-body check, below.
4. **A solid** (`topology/brep.rs`, `is_outward_solid`): `is_manifold_solid` (at least two regions,
   no shell vertices, every edge manifold), the pointer check clean, `AssertValid` at level 0 true, no
   unsure region, and the volume proved positive by its certified enclosure (`mass/enclosure.rs`,
   `volume_sign`); a sign the enclosure leaves undecided is not a solid. The volume's sign
   catches a body turned inside out; the pointer check catches faces flipped without their uses.

`check_brep` runs the pointer check and, when it reports nothing, `AssertValid`. Ops exposes it as
`Body::check` (`solidcore-ops/src/check.rs`) at three levels: `Basic` (level 0, topology),
`Geometry` (level 1) and `All` (level 2, the slow geometric tests); each failed test is one line
`<type>::Test #<n> <name>: <message>`, and warnings (`SmBrep` test 21) are not failures. Every
operation's result in ops passes `finish` (`solidcore-ops/src/body.rs`): a result with no faces is
`Error::Empty`, and a solid input whose result fails `is_outward_solid` is
`Error::NotSolidBecause`, naming the test it fails. A
boolean's result is checked with `is_outward_touching_solids` instead, which allows solids that touch
along an edge or at a vertex, and the boolean returns `None` for an empty result
([booleans.md](booleans.md) §3).
`finish` runs level 0, so the tolerance tests of level 2 are not part of the result contract.
A blend is the one exception: where the body it is given is a solid that passes the check at
level 2, its result must pass it too, else it is `Error::NotSolidBecause` naming the failed check
(`Expect::with_valid`, `solidcore-ops/src/body.rs`). A blend that opens corners into holes
returns a sheet and is not held to it.

The tests that decide each property, by the test numbers the check reports:

| property | test | where | level |
|---|---|---|---|
| 2-manifold at an edge | four edge uses, loop uses (`is_manifold`); radial angles increase round the edge (Edge 9, 10) | `assert_valid/edge.rs` | 0 |
| use orientation | edge uses alternate Same, Opposite round the edge (Edge 14); a radial pair and a mate pair have different orientations (Edgeuse 23, 24); a radial pair's normals point into their sector (Edgeuse 10) | `assert_valid/edge.rs` | 0 |
| uses belong together | a radial pair is in one shell, a mate pair on one face (Edgeuse 8, 22) | `assert_valid/edge.rs` | 0 |
| pcurves | a trim's interval is the edge's (Edgeuse 25, 26), it does not jump across a periodic boundary (Edgeuse 7), has length (11), does not dog-leg at a pole (20); a radial pair's trims give one binormal point (27) | `assert_valid/edge.rs` | 0 |
| loops | edge ends close within the edge zones or meet one shared vertex within their local zones (Loopuse 5); inner loops nest in the outer one, loops are disjoint in UV and share no vertex (Face 37, 38, 39) | `assert_valid/loops.rs`, `face.rs` | 0 |
| an edge is not smaller than its tube | curve length ≥ τ_e (Edge 7) | `assert_valid/edge.rs` | 0 |
| edge ends at its vertices | \|C(t_end) − P_v\| ≤ τ_e + τ_v (Edge 16, 17) | `assert_valid/edge.rs` | 0 |
| edge on its faces | the largest edge/face gap ≤ τ_e + τ_f (Edge 13) | `topology/edge/edge_form.rs` | 2 |
| vertex on its faces | face gaps within the vertex's local tolerance, floored at the body's intersection tolerance (Vertex 1) | `assert_valid/vertex.rs` | 2 (report) |
| the tolerance pass | vertex/edge and vertex/face gaps ≤ τ_v / 2, edge/face gap ≤ τ_e (`SmBrep` list 2, tests 0 to 4) | `assert_valid/brep.rs`, `validate_and_update` | 0 |
| seams and poles | §6 | `assert_valid/face.rs`, `vertex.rs` | 0 and 2 |
| closed shells | a region's outer shell is a closed face-use shell (Brep 10, 11), its inner shells lie inside it (Brep 12), every region is reached across face uses (Brep 18, 19) | `assert_valid/brep.rs` | 0 |
| no coincident topology on a face | no two vertices of a face coincide (Face 32), no two of its edges coincide (Face 33, 34) | `assert_valid/face.rs` | 2 |

Two loops of a face share no vertex, but one loop may pass through a vertex more than once. Where
a hole touches its face's outer boundary at one point, or two holes touch, the face's boundary
there is one loop: along the first to the vertex, round the second and on along the first. Tests
32, 38 and 39 compare the vertices of a loop once each and loops in pairs, so they pass it. Import
makes a file's loops that touch at one vertex that one loop
([import-assembly.md](import-assembly.md), `finish`).

Test 33 finds two edges of a face that share their vertices coincident when the sampled
coincidence check reads them within the intersection tolerance and, where both curves have
certified hulls (lines, B-splines and the conics on them), `curve_runs_along` proves them within
it as wholes: the proof by which the boolean merges an intersection curve into an edge. The
samples alone can miss the largest gap: a boss overhanging a block's edge by 2e-5 at a tolerance
sum of 2e-5 keeps the sliver of its bottom face past the edge, its arc 2.0000000000131e-5 from the
edge at the apex, and samples 1.7e-6 beside the apex read 1.99999997e-5 (#30012).

A containment ray starts from a sampled face. A face with no interior sampling iso line supplies
no ray. The containment test can still use the other faces to decide (Brep 12). The first ray that
decides speaks for the whole shell, which is right only when no other shell crosses it. Before the
conversion of a mesh to a faceted solid builds the body, it proves on the mesh's facets that the
outer shell a cavity lies in does not cross it (`mesh_reduce/nesting.rs`).

A shell is closed (`Shell::is_closed`, `topology/shell.rs`) when a face use's mate lies in another
shell: in the radial-edge structure the two sides of a closed shell's faces belong to the shells of
two different regions.

## 5. Tolerances

### 5.1 The model

![Left: across an edge, the stored curve C is a point with its tube of radius τ_e; the two faces' surfaces S1 and S2 meet at S1 ∩ S2, each with a band of half-width τ_f; the gap g_1 from C to S1 is shorter than τ_e + τ_f. Right: along the edge, the tube about C contains the exact edge S1 ∩ S2 and ends in a vertex ball of radius τ_v at each end.](validity-and-tolerances/tolerance-tube.svg)

*Figure 1. Look at the gap g_1 across the edge: the tube about C reaches S1's band because g_1 is at
most τ_e + τ_f, which is Edge test 13; along the edge, the exact edge stays in the tube and its ends
in the vertex balls.*

Three scales live in the body (`topology.rs`):
- **the body's zone tolerance**, `Brep::tolerance` (upstream `m_sThisZoneTol3d`), from which a face
  takes its own (`calc_face_zone_tol_3d` returns it). Two points closer than it are one point;
- **the local tolerances** `Face::tolerance`, `Edge::tolerance`, `Vertex::tolerance`, which the
  formula of §5.2 floors at the body's, and nested: `topology::edge::set_tolerance` with its
  default cascade grows the edge's vertices to it, and `Fix_TolSizes` floors each vertex at its
  largest edge tolerance, so τ_v ≥ τ_e at both ends;
- **the derived tolerances** (`geom/tol.rs`): the intersection tolerance of two entities is the sum
  of their zone tolerances (`xsect_tol_3d_from_zones`); the system's is twice the zone tolerance and
  its approximation tolerance half of it. The kernel's defaults are zone 1e-5, intersection 2e-5,
  approximation 5e-6 (`Kernel::tolerances`; [ssi.md](ssi.md) §6.2 lists the rest).

The default zone tolerance follows the model's size class (`size_estimate_to_zone_tol_3d`): 1e-5 for
a size between 0.5 and 500, 1e-4 up to 5e4, 1e-6 down to 0.005, and so on by factors of 100 in
size. Vertex tolerances must be finite and at least the body's (allowing the check's 1% rounding
margin). A vertex tolerance under 1000 times the body's passes Test 82 as ever. One at or past that
limit, an imported corner whose gap is local, is accepted only if its ball reaches no face or edge
it does not bound or neighbour (rule 7); a ball that does, or whose clearance cannot be established,
is refused with Test 82, and so is any past twice the limit (a tolerance covers a gap, never a
misplaced vertex; the boolean's tolerance update grows a vertex no further either). The refusal past
twice the limit reads the tolerance alone, so it applies to every body, faceless or already failing
other pointer checks; on a body whose topology failed those checks clearance cannot be proven, and a
vertex from the limit up to twice it is refused as before. Vertex Test 1 accepts a vertex/face gap
within the vertex's own tolerance (the body's intersection tolerance is the floor), except that a
tolerance past twice the limit excuses no gap. Geometric gap checks still apply. The pointer check keeps its ratio of 1000
for faces and edges (`validation/pointers.rs`); the separate Edge tests 5, 6 are obsolete, and Face
tests 25, 26 and 30 are not run (`assert_valid/face.rs`).

### 5.2 What an edge's tolerance must cover

An edge e between faces F1 and F2 stands for the exact curve S1 ∩ S2 over its interval. Its stored
curve C is one representation of it, the pcurves p1, p2 two more. The tube is consistent with the
faces when every point of C is within τ_e + τ_fi of S_i (Figure 1), which is what Edge test 13 checks
per face. The code's formula for an edge's tolerance from its gaps is
(`geom/tol.rs`, `calc_gap_zone_tol`):

τ_e = max(τ_0, max τ_f, 1.1 · g_ee / 2, 1.1 · g_ef − τ_0),

with τ_0 the zone tolerance, g_ef the largest edge/face gap over the edge's uses, g_ee the largest
gap between an edge use's end and its loop neighbour's start, and 1.1 the gap gain
(`TOL_GAP_GAIN`). The last term is test 13 solved for τ_e with a 10% margin; the third makes two
neighbouring tubes overlap across their gap. A vertex's tolerance has the same form with its
vertex/edge and vertex/face gaps and the largest τ_e at it.

Where the faces carry definitions, the distances compose. With B_i certified within ε_i of S_i
([definitions-and-certificates.md](definitions-and-certificates.md) §4) and C proved within δ of
S1 ∩ S2, C lies within δ + ε_i of the net B_i, and the gap any check measures against the net is
bounded by that sum. So **an edge's deviation bound in a constructed body is δ + max ε_i, known
before any gap is measured**, and its stored tolerance is that bound, raised to the body tolerance
where it is smaller (§5.1, invariant 5). A measured gap larger than the bound is evidence against
the construction, not a quantity to cover (§8).

A body a stitch produced is checked under `ValidityScope::Stitched` (`check_brep_scoped`, used by the
stitch's result check only). The rule for every body is unchanged: vertex/edge and vertex/face gaps within
half the vertex tolerance, the edge/face gap within the edge tolerance. A stitch closes a gap by giving the
glued entity the tolerance that covers it, so a gap may exceed those and still lie inside the two zones it
spans. The scoped check takes such a gap, up to τ_v + τ_e (vertex/edge), τ_v + τ_f (vertex/face) or
τ_e + τ_f (edge/face), only where the tolerance ball that covers it provably reaches no topology it does
not bound: the vertex ball by the clearance proof of Test #82 (`vertex_ball_reaches`), the edge tube by
boxes over pairs of curve and surface pieces against every face and edge not incident to the edge or its
end vertices (`edge_tube_reaches`, `assert_valid`'s sibling `pointers.rs`). Boxes only, never samples;
a box that cannot be had, a piece that cannot be split or a proof that runs out of boxes leaves the gap
reported. The explicit `validate_and_update_tolerances` repair API is unaffected.

The gaps themselves are measured, not enclosed. `calc_max_edge_face_gap`
(`topology/edgeuse/p1.rs`) takes the largest of 20 samples of the distance from C to the face's
surface (`GapFunction::crv_srf`, `heal/gap.rs`); a vertex/face gap is the distance from the vertex to
its projection on the surface (`topology/vertexuse.rs`, `calc_vertex_face_gap`). The pcurve does not
enter the edge/face gap: the labelled "Edge/UVTrimCurve" and "UVTrimCurve/Vertex" tests of
upstream's tolerance list (tests 5 to 7) are not evaluated, and `EdgeFaceTrimCurveGap` has no caller.

## 6. Seams, poles and closed surfaces

A closed surface (a cylinder or cone in U, a sphere in U with its V ending at the poles, a torus in
both U and V) has a seam where its parameter wraps; a
sphere or cone has poles where a whole parameter line is one point. The B-rep makes both explicit:
- **a seam is an edge.** A face that crosses its surface's seam must carry a seam edge there, used
  twice by the same face with two UV trims at the two ends of the period
  (`topology::edge::is_seam_of_surface`). Face test 31 reports a missing seam edge, 29 a boundary
  that crosses the seam, 36 an edge within tolerance of the seam that is not on it (a near miss);
  Vertexuse 5 a vertex sector that contains an unmarked seam. These run through
  `has_seam_problem_in_brep_mut`, reported at level 2;
- **a pole is a vertex.** A pole inside a face must be marked by a vertex (Face 24), and a trim must
  not turn along the collapsed boundary near it (Edgeuse 20, `has_dog_leg_near_pole`). Every point
  of the collapsed boundary is the pole, so a vertex there is on the face where its trims meet it:
  the face check (Face 12) classifies such a vertex at its edge use's trim end, not at its foot on
  the surface, which a vertex a hair off the pole puts at the parameter of the direction it is off
  and so outside the face's range (`topology::vertexuse::uv_on_singular_side`);
- **a trim never jumps** across a periodic boundary (Edgeuse 7, `assert_no_periodic_jump_of`).

A vertex at a shared classification boundary ends a coincident seam interval when that
interval is on either side of the boundary. The near-miss check applies its existing local
vertex-zone rule from both sides; a separate edge whose coincident interval runs beside the
seam still counts as a near miss (`intersect/curve_class/p7.rs`). At a vertex, the vertex zone
is withheld where another edge at it runs beside the seam and bounds a face that one of the
seam's own edges bounds too: the sliver test 36 is for. An edge at the vertex beside the seam
on other faces, such as the tip of another hole's wall touching the face's wall along the
seam, does not withhold it.
When dropping a curve along a seam, equivalent parameter endpoints stay on one side only when
the two are the same 3D point (a crossing keeps the approximation bound) (`intersect/surface_drop_lib/p1.rs`).
Subdivision drops a pending endpoint again only when the new span makes its seam branch
ambiguous, and a failed redrop falls back to the saved endpoint
(`intersect/surface_drop_lib/p3.rs`). Within a boundary's tolerance band, a trace whose tangent
runs mostly across the boundary keeps that tangent; only a curve running along the boundary, or
touching it, is flattened onto it (`surface_drop_lib/p1.rs`).

The healer's seam steps (§7.2) repair the same three: `fix_move_seam` turns a face's seam away from
its boundary, `fix_split_edges_at_seam` splits boundary edges at interior poles and then at the U and
V seams, `fix_split_face_at_seams` inserts the missing seam edges.

## 7. Healing

### 7.1 On read

`make_topology_from_data` (`topology/brep/p10.rs`) builds the body from a file's records. It first
sets the body's tolerance from the data (`zone_tolerance`): the stored zone tolerance clamped to
[1e-8, 1e-4] times the vertices' size, or 1e-5 times that size when none is stored. Then, when the
data's healer version is below `HEALER_VERSION` (10) and the healer is enabled, it runs
`heal_brep(HealerOpType::All)` (`heal_made`); upstream's read heals the same way.

### 7.2 The sequence

`HealData::heal_targets` (`heal/heal_data/p3.rs`) runs, in order: cache the edge, vertex and face
properties and gaps; `Fix_TolSizes`; find and merge coincident vertices; squeeze degenerate faces and
edges; the coincident-edge and missed-intersection steps; `Fix_UncontainedEdges`; `Fix_BadGaps`; the
face properties again; the seam steps of §6; split bad sheets into regions; the seam split of faces;
make the UV trim curves (and adjust edge and vertex tolerances to the gaps they measure,
`heal_data/p1.rs`); fix the infinite region.

**`Fix_TolSizes`** (`heal/heal_data/p2.rs`, `fix_tol_sizes`):
1. The model size is the longest target edge's length (50 when there is none), snapped to the
   centre of its size class (50 for 0.5 to 500, 5000 up to 5e4, 0.05 down to 0.005, and so on).
2. The body's tolerance is that class's zone tolerance, raised where an edge this step
   re-measures would reach the pointer check's limit (1000 times the body's tolerance, §5.1) to
   hold that edge's enclosed gap: the largest certified bound of such an edge's edge/face gap, with
   the formula's other terms, over 990, the check's 1% margin under the limit. Under the raise,
   every edge past the size class's limit holds its certified bound, step 4's, an edge the step
   would keep at its read tolerance included. The raise is taken only when every such edge has
   a certified bound under the raised limit (§8: a bound must be a bound), when it
   stays within §7.1's read clamp (1e-4 of the vertices' size), and when every vertex the raised
   body leaves at or past the size class's limit, the end vertices of a raised edge among them, is
   proved clear at the tolerance it gets (§8: a tube must stay clear of what it does not bound);
   the check proves no ball clear below the raised limit, so the step proves it. Otherwise the
   class's tolerance stands and the check refuses the edges past the limit.
3. Every face whose tolerance differs from the computed one takes the body's tolerance.
4. Every edge whose tolerance differs from the one its gaps call for (`bad_small_zone_tol_3d` or
   `bad_large_zone_tol_3d`, either direction past `EFF_ZERO`) is re-measured with the formula of
   §5.2, its faces' largest tolerance as the floor, and set without the only-grow guard: a stored
   tolerance larger than its gaps need shrinks. Its `g_ee` is the larger of the gap between the
   edges' 3D curves and the gap the loop test measures (Loop 0, invariant 6): between the face's
   images of the two UV trims that meet at the corner, on the loop use the test walks, where both
   uses have a trim and both images meet the corner's vertex within their edge's and the vertex's
   tolerances. So a trim that ends short of its edge's end inside the read tolerance keeps a
   tolerance that covers the corner. The recorded gaps stay the 3D curves'. Where the formula's gain on the sampled gap would
   take the edge to the size class's limit (1000 times the size class's tolerance, §5.1, which a
   raise in step 2 does not move), the edge takes the certified bound of its edge/face gap
   instead (`curve_face_gap_bound`) when that bound is under the pointer check's limit (1000
   times the body's tolerance); otherwise the formula stands and the check refuses the edge.
5. Vertices the same way, the largest edge tolerance at each as the floor.

The original tolerances are kept in the healer's properties (`orig_zone_tol_3d`) for the call, not
on the body.

**What upstream leaves unimplemented**, ported as such: `Fix_BackPointers` runs no repair;
`Cache_CoinEdges` and `Cache_MissedEdgeXSects` find nothing, so `Fix_CoinEdges` and
`Fix_MissedEdgeXSects` never act; `Fix_UncontainedEdges` clamps only the healer's cached interval,
not the body; `fix_bad_gaps` does nothing; `Fix_BadLoops` is disabled. A gap the formula covers stays
in the body as a large tolerance; no step closes it by moving geometry.

### 7.3 Stitching and gap repair

Stitching joins faces whose boundaries coincide within a stitch tolerance (`heal/stitch`), the sewing
problem of [1, 2]. `Stitch::do_stitching` (`stitch/p2.rs`) sorts the vertices along (1, 1, 1),
glues each pair within the stitch tolerance (moving the kept vertex to the midpoint when the gap is
over half the deleted vertex's tolerance), splits edges where a vertex lands inside them, and glues
coincident edges that share both vertices and lie within the larger of the stitch tolerance and the
summed edge tolerances. After a glue the kept vertex's tolerance rises to the larger of its own and
1.001 times the glued gap (`geom::tol::update_object_tolerance`). `stitch_into_solid` starts at a
tenth of the body's tolerance and doubles it while lamina edges remain, up to 1/200 of the box
diagonal; the result is a solid when no lamina edge is left and there is more than one region.

`validate_and_update_tolerances` (`assert_valid.rs`) is the other gap repair: it grows a vertex
whose gap is over half its tolerance to twice the gap, and an edge whose edge/face gap is over its
tolerance to twice the gap when the gap is under 1/800 of the box diagonal; tolerances only grow.
The check holds a vertex's gap to exactly half its tolerance, and reads the gap again, often off
another copy of the body (its record read back, a move of it), where the same distance comes out
some rounding larger. So the vertex's half tolerance covers the gap and that rounding, `γ_32` of
the body's largest coordinate (`rounding_of_copies`, `geom/tol.rs`, rounded up to a power of two),
and a vertex whose tolerance leaves less room is grown too: a boolean's imprint covers a
contact's gap with its rounding where the operands lie then, moved to the origin, so a vertex
7e-6 off a cone at (1000, 250) was refused by its last digit once the result was moved back and
read back (#36333).
The offset executive calls it (`offset/offset_executive/p2.rs`); with `validate_only` it is the
tolerance pass of `AssertValid`.

### 7.4 Worked example: `nurb_fillet.smb`

`upstream/TestFiles/pt_TestFiles/Solids/nurb_fillet.smb` holds a sphere with a wavy pocket cut into
it: an extruded wall (face 17, a surface of extrusion) meets the sphere (face 5) along edges 13 and
14 and a B-spline floor (face 18) along edge 43. The file has healer version 0 and zone tolerance
1e-4, so reading it heals it.

![nurb_fillet.smb with the sphere see-through: the pocket's wall and floor highlighted, and edges 13, 14 and 43, whose tolerances are above 1e-3, drawn thick.](validity-and-tolerances/nurb-fillet-pocket.png)

*Figure 2. Look at the pocket in the sphere: the thick loops are the three edges whose tolerance
healing set to millimetres' worth of gap. Drawn by `cargo run --release -p diagnostics --
nurb_fillet.smb --out DIR --highlight 17,18 --see-through 5 --edges-above 1e-3 --view -35,55`.*

`Fix_TolSizes` takes the body's tolerance to 1e-5 (the longest edge, 20.3, is in the 0.5 to 500
class). The three pocket edges, measured with `max_edge_face_gap` and by evaluating C against each
face's surface along its pcurve at 2,000 points:

| edge | faces | stored τ_e | largest edge/face gap (20 samples) | healed τ_e = 1.1 g − 1e-5 |
|---|---|---|---|---|
| 14 | sphere 5, wall 17 | 6.15e-3 | 6.62e-3 on the sphere | 7.27e-3 |
| 43 | wall 17, floor 18 | 6.81e-3 | 3.56e-3 on the wall | 3.90e-3 |
| 13 | sphere 5, wall 17 | 4.71e-3 | 3.23e-3 on the sphere | 3.55e-3 |

The stored curves lie up to 6.6e-3 off the sphere and 3.6e-3 off the extruded wall, while edge 43's
curve is on the floor to 1e-14. Each pcurve follows C's foot on its surface: |C(t) − S(p(t))| along
the pcurve matches the projection gap on the sphere and the floor. The two pcurves' images, measured
directly at the same parameter, are 7.32e-3 apart on edge 14 (3.56e-3 on 43, 3.23e-3 on 13): the
faces' trimmed boundaries do not meet, and the tube is what joins them. The healed body passes every gap test at every level; its check
fails only on a surface discontinuity and curve kinks. Healing re-measured these tolerances in both
directions (43 and 13 shrank, 14 grew) and closed no gap. The construction §8 asks for here is the
edge recomputed on the sphere and the wall's intersection, which no healer step does.

## 8. When a tolerance may grow

![The decision for a gap g: (1) a gap between an entity and what it bounds; (2) if this kernel did not build the result (imported data), ask whether g is enclosed; (3) if it is, grow τ to cover g and record the old τ and g; (4) if it is not, enclose g first, since the healer samples it today; (5) if this kernel built the result, ask whether g is at most ε1 + ε2 + δ, each proved; (6) if it is, set τ to that bound with its certificate; (7) if not, the construction is wrong: refuse, or recompute C on S1 ∩ S2. In every branch τ grows only while its tube stays clear of every entity it does not bound.](validity-and-tolerances/tolerance-growth.svg)

*Figure 3. Look at the two questions: whether the kernel built the result decides what may justify
a tolerance, a bound on imported data or the certificate of a construction.*

The local-tolerance model grows a tolerance to cover a deviation [6]; the certificate rule says a
tolerance is never widened to let a result pass. They agree once a tolerance is read as what §1
says it is: a claim that the exact boundary lies within τ. A claim is sound exactly when τ bounds
the distance from the stored entity to the exact one. Three consequences follow.

**What justifies the bound depends on whether an exact object exists apart from the data.** In
imported data there is none: the file's curves and surfaces are all there is, the exact solid is
whichever one fits inside the tolerances, and the gap between the data's own curve and surface is
the data's error. Covering it with τ states that error; nothing better can be recomputed without
choosing new geometry. In a construction the exact object is known: S1 ∩ S2 of the faces'
definitions. The bound is then δ + ε_i (§5.2), proved by the construction before anything is
measured. A measured gap above it shows that C is not within δ of S1 ∩ S2, or a net not within ε of
its S: the certificate is false and the result wrong. Growing τ there turns a wrong curve into a
claim the body makes about itself, which every later operation inherits [3, 4]. The result is
refused by name, or C is recomputed from the surfaces' intersection.

**A bound must be a bound.** A sampled gap is a lower estimate of the largest gap; covering it with
a 10% margin is not a proof that the tube contains the exact curve. Where the gap is the
justification (imported data), it must be enclosed, as a certificate is
([definitions-and-certificates.md](definitions-and-certificates.md) §4.2), and the growth recorded
with the old tolerance and the gap.

**A tube must stay clear of what it does not bound.** A tolerance region that reaches an entity the
entity is not incident to merges topology that the body says is separate [9, 5]: an edge whose
tube covers its own length (Edge 7), two vertices or edges of a face that coincide within tolerance
(Face 32, 33, 34). Past that size the stored topology no longer has one meaning, and
no growth is valid whatever the gap.

**Where the code stands.** `Fix_TolSizes` and `validate_and_update_tolerances` take 20-sample gaps, and
the stitch grows vertices to the glued gap: those are imported data, where the gap is the data's own
error. A record whose pcurves lie off their edges, as a body an earlier version saved can, has
each edge the record check finds off (it looks at the start, the middle and the end of each use)
given a bound of its gap proved over the whole edge as its tolerance, with the edge's vertices
raised to it, or is left as it was where a bound is not proved or a vertex would reach its limit
(`state_pcurve_gaps`, `solidcore-ops/src/curve_gap.rs`). An edge the check does not find off keeps
its tolerance, even where its gap between those places is larger.
An imported side whose edge the check refuses as shorter than its tolerance, because it lies off a face
by more than half its length, is made one edge. Each edge at its four corners first needs twice the
sum of its own proved gap and how far a corner moves (in the kernel's tolerance, half the record's);
the side's two long edges both need the larger of their two. An edge that holds more already keeps it.
A side is left as it was, whatever becomes of the body's others, where a gap is not proved, where an
edge would need more than 0.05 mm or 990 times the body's tolerance, or where such a tolerance reaches
another vertex or the whole of another edge. All of a body's sides are left, where the healed body's
tubes and balls there are not proved clear of what they do not bound. As in its other uses,
the proof for a tube passes over the faces and edges that meet the tube's edge at one of its ends
(`solidcore-kernel/src/heal/narrow_sides.rs`).
An edge the check refuses as shorter than its tolerance, between faces that keep their shape without it,
is made a vertex where the heal can prove that. Where an edge beside it holds too little for its own gap and the move of its end, that
edge is first given what the two need and a hundredth more, by the same rule, limits and proof
(`solidcore-kernel/src/heal/short_edges.rs`).
In a construction the topology intersector bounds each tolerance update by the entity's current
(or inherited) tolerance plus the other entity's, `max(current, this_tol) + neighbour_tol` (a current
tolerance of 1 and a neighbour of 2 give a bound of 3), and refuses a measured gap past it
(`update_object_tolerance_within` in `geom/tol.rs`);
a drop onto a face (`make_edge_in_face` without a UV trim, `topology/brep/p5.rs`) states its own
measured error: the new edge's tolerance covers the drop's distance and its UV curve's
approximation deviation, so its growth is the construction's measured δ, not a gap between two
certificates. The merge refuses a gap past the two inputs' tolerances (`merge_edge_interval` and
`merge_face_interval` in `intersect/curve_class/p6.rs`), because it identifies two existing
representations of one exact entity and constructs no new approximation between them.
The merge keeps it along a seam edge too: a seam edge stands for the surface's own parameter
seam, not for S1 ∩ S2, so a curve it runs along is not a second representation of the edge's
exact curve and their distance is the merge's own identification of the two. The seam merge and
the curve imprint (which also serves read-time healing) mark their gaps as imported data's and
keep upstream's growth, as does the blend's insertion, whose gap is its own δ (the fillet
surface's approximation and a closed loop's closure residual), which it does not carry in the
edge's or the face's tolerance yet. Where a blend carries a face of its input on (past an inside
corner, or over an end that runs on), the cap it adds lies on that face's surface, and the face
keeps the tolerance it had: the one the blend is fitted at bounds the blend's surfaces and stays on
the blend's edges (`restore_target_face_tolerances` in
`blend/fillet_executive/session/finish.rs`). The lens collapse
(`topology/brep/p3.rs`, not upstream) gives the kept edge the larger of the two edges' tolerances,
within their sum, and can therefore leave an edge its tolerance would cover (invariant 7);
refusing it would leave the zero-area lens, whose two edges already coincide within tolerance, so
neither topology meets invariant 7 until the sliver is not built. After a boolean, the lens that
`SmFace` test 33 refuses (`collapse_proved_coincident_two_edge_faces`) is collapsed once
`Curve::proved_together` encloses its two edges within that sum, the bound test 33 judges them by
(`constructed_gap_bound`); the tighter edge stays, and the collapse is undone if the gap the
boolean's tolerance update measures from it to the faces it took over lies past the sum. None
records the growth on the
body, and the general intersection curve carries no δ, so the bound is the two tolerances' sum
(§10).

A shell raises a tolerance at five places after its faces are cut, each with a proof of the
clearance: the loop close, the trimmed edge end, the bridge over a sharp trim, the ends of a wide
seam, and the healing before the final gate.

The offset's loop close (`close_loop_gap` in `solidcore-offset`) is a measured
growth of the same kind, listed here so it is not taken for a certified one. Where an offset
face's loop is left open at a vertex, the vertex grows to twice
an enclosed cover of the gap and of its distance from each face at it (`certified_gap_cover`), where
that is at most 64 tolerances (so it closes gaps of up to about 32), and
only where the grown ball reaches no other vertex or edge of the body (`ball_is_clear`); the copies
of that vertex which the neighbouring offset faces hold until they are merged are told by the
corner of the input body they come from, not by how near they lie. The gap
lies between the ends of two offset intersections, which carry no δ; on the shells this closes it
is 0.00010 to 0.00028 mm, five to fourteen times the two edges' tolerances, so the bound above
does not hold for it. Bridging those gaps instead refuses shells that build with the close: a
dome's shells open at its end or side, and lofts. A δ carried by an
intersection's end, or the vertex recomputed on the faces that meet there, would make this growth
a certified one (§10).

A bridge over a sharp place of a trim (`heal/curve_cusps/bridges.rs`) raises the edge's tolerance
to the gap proved between the trim's image and the edge's curve, and its two vertices' with it,
where no vertex or edge of the shell lies within that tube but those named below
(`raise_is_clear`). Without a
caller that proves the clearance, a bridge has to keep within the edge's own tolerance.

Where the loop close trims the gap's own edge and moves its end onto the vertex instead of adding
a bridge, the edge takes the tolerance of that move. It is installed only where a proved bound
keeps the edited curve within it on every face of the edge, where the curve crosses no other edge
of those faces, and where the wider tube reaches nothing but what is named here (`raise_is_clear`).

A seam that the stitch welded wider than the body allows (1000 body tolerances, the check's
largest) gets one curve midway between its two faces, and its edge the certified distance of that
curve from both (`mate_wide_seams` in `offset_executive/wide_seams.rs`), which lowers the edge's
tolerance. The vertices at its ends move to the middle of the curve ends that meet there, and each
takes a little over twice the enclosed distance to them, or the edge's tolerance where that is more.
That can be more than the vertex had, so it is kept only under the same 1000 body tolerances, and
only where the moved ball reaches no vertex or edge of the body that it did not reach before
(`moved_ball_is_clear`). Otherwise the seam is left as the stitch made it, which the check refuses.

These clearance checks ask what a growth newly takes in. They pass over the edges that end at the
grown vertex or edge, what its ball or tube reached before it grew, and the copies of the same corner
or edge of the input that the neighbouring offset faces hold until they are merged. So they do not say
that a grown ball or tube holds nothing else, only that it holds nothing it did not hold before.

The healing before the final gate (`sound_or_healed`) is an exception to invariant 9, listed here
as one. Where the gate finds an edge or a vertex off its face or its edge, `heal_bad_gaps` grows
its tolerance from a certified bound of that distance, which may be no larger than 64 tolerances:
a vertex takes twice that bound, up to 128, as the loop close does, so that the check's own reading
of the distance passes. The clearance of the grown tube or ball is proved, and the gate then judges
the whole body again. The
bound is certified, but it is taken from the finished body, not carried by the construction. On the
outward shells of a loft from a square with cut corners into a circle it is 0.0001 mm against a
tolerance of 0.00002; without it they are refused. The edge's curve with its own δ, carried from
where the two moved faces were intersected, would replace it (§10).

The loop close's raise and the bridge's go past `δ + ε`, and are an exception to what is said above
of a construction. What that rule guards against is a wrong curve passed off by a wide tolerance.
Here the curve is made anew, and its gap is no sample: an enclosure over the whole bridge proves it.
It is also small: at
most 64 tolerances of the body for the gap at the corner, whose vertex takes twice the gap, so 128 at
most, and for the bridge 64 tolerances of the body or 64 times the edge's own, whichever is more. Past
that, or without the clearance, the shell is refused.

The gap of a bridge is proved to the face's net. Where the net is fitted to an exact offset, how far
it lies from the offset is the face's own bound, the same for the trim the bridge takes the place of,
so the edge's tolerance states no more and no less about the exact surface than it did before. A
proof about the exact offset itself, as that a wall keeps its thickness, has to add the face's
bound (`FaceClearance`).

## 9. Invariants

A reviewer can check each of these on a change to the topology, the check, the healer or a
tolerance.

1. Topology is arenas and typed ids; a removed id is never reused, and iteration is insertion order.
2. The use links are the truth; the cached fields equal their derivation after every public
   operation (`integrity::check`).
3. A manifold edge has four edge uses, alternating Same and Opposite, radially ordered; a mate pair
   is on one face, a radial pair in one shell, each pair of opposite orientations.
4. A pcurve shares its edge's interval, stays inside its surface's domain, never jumps a period, and
   a seam crossed by a face is an edge of it.
5. τ_v ≥ τ_e at both ends of an edge; every local tolerance is at least the body's (not checked
   today, §10).
6. Every gap is within its tolerances: edge/face ≤ τ_e + τ_f, an edge's ends ≤ τ_e + τ_v. At a
   shared vertex, a loop's endpoint gap is bounded by τ_e1 + τ_e2 + 2τ_v, provided both endpoints
   meet that same vertex within their own edge and vertex zones.
7. No tube or ball reaches an entity it does not bound: an edge is longer than its tolerance, and no
   two vertices or edges of a face coincide.
8. A solid result is one closed manifold, valid at level 0, facing out (positive volume); a
   boolean's may be closed solids that touch along an edge or at a vertex.
9. A constructed result's tolerances come from its certificates (§8); a measured gap past them is a
   refusal or a recomputed curve, never a larger tolerance. The raises of a shell that §8 names (the
   loop close, the bridge over a sharp trim, the ends of a wide seam, the healing before the final
   gate) are the exception: each to a gap that is proved, within a set most, where the grown tube or
   ball stays clear.
10. Imported data may be given larger tolerances only to an enclosed gap, recorded.
11. A check is a function of the body: running it twice gives the same report, and the
    validate-only pass changes nothing (`validate_only`).

## 10. Status

**Built.** The arena model and its integrity check; the pointer check and `AssertValid` with the
tests of §4, at three levels, reported through ops; the solid test and the ops result contract;
read-time healing with `Fix_TolSizes`, the degenerate and coincident-vertex fixes, the seam and pole
fixes, the sheet and region fixes; stitching (`api_stitch`, `stitch_into_solid`, `stitch_into_shell`)
and the tolerance pass.

**Open.**
- Gaps are sampled (20 samples), not enclosed; every growth path of §8 rests on them.
- A file import raises an edge's tolerance over a trim by a sampled distance, not an enclosed one: for
  every trim a face is read with (`Kernel::with_sampled_trim_raise`), and, where the faces of a part
  with very long edges are sewn, for the trims of those edges (`Kernel::with_long_trims_sampled`). A
  proof fast enough for them removes both.
- In every command, the proof of a trim of an edge of more than 4,096 knots stops at a number of
  pieces (`trim_raise_distance`). Where they run out, the raise is the measured one.
- No growth is recorded on the body. Imported data (the healer, the stitch) grows to the gap; a
  construction refuses a measured gap past the tolerances its two inputs certify
  (`ToleranceGrowthPastBound`, or `EdgeMergeOverreaches` in the imprint), and the lens collapse
  leaves an edge its tolerance would cover (invariant 7). `make_edge_in_face`'s vertex step
  (WR-469) grows each end vertex to twice the farthest edge end at it so `AssertValid`'s
  half-tolerance rule passes, which can exceed the edge's and the vertex's tolerances; that
  growth is not bounded yet.
- The blend's insertion keeps upstream's unbounded growth: its gap is its own δ (the fillet
  surface's approximation to the rolling-ball surface, and a closed loop's closure residual),
  which the blend does not carry in the edge's or the face's tolerance yet, so their sum does
  not certify it. Carrying the blend's δ and bounding it is the follow-up.
- Constructed edges do not carry their δ, so a construction's tolerance cannot be set from its
  certificate yet; the general intersection curve is not certified ([ssi.md](ssi.md) §6.1).
- The pcurve is not measured against its edge: upstream's Edge/UVTrimCurve tests are not evaluated.
- Edge test 13 checks each face separately; the joint condition (one point within the tube and both
  bands) is not checked.
- No step closes a gap by recomputing geometry: `fix_bad_gaps` is empty, the coincident-edge and
  missed-intersection steps are not implemented upstream.
- A vertex tolerance from 1000 to 2000 times the body's is decided by clearance from non-incident
  topology, not by the ratio; past 2000 times it is refused; faces and edges retain the pointer check's ratio of 1000. The separate Edge
  tests 5, 6 are obsolete; Face 25, 26, 30 are not run.

## 11. If you're stuck

- **Draw the body first.** `cargo run --release -p diagnostics -- FILE.smb --out DIR` draws it with
  its large-tolerance edges over everything and writes every face's and edge's tolerance to JSON;
  `--highlight` and `--see-through` take face indices.
- **Run the check at level 2** (`Body::check(CheckLevel::All)`), and read the test numbers against
  §4. A level 0 failure is topology; a gap failure is §5; a seam or pole test is §6.
- **A tolerance came back large.** Find which term of §5.2 set it: the edge/face gap on which face,
  or a loop gap. Then decide by §8: imported data, or a construction whose curve is off its surfaces.
  For a construction, measure the curve against both surfaces' definitions, not against each other.
- **A valid-looking body is `NotSolid`.** Check `is_manifold_solid` (a lamina or non-manifold edge, a
  shell vertex), then the volume's sign (a body inside out), then an unsure region.
- **A healed file differs from the stored one.** `Fix_TolSizes` resets the body's tolerance to the
  longest edge's class and re-measures edges both ways; compare against the file's stored tolerances
  (`BrepData::edges`, `zone_tol_3d`) before calling it a regression.
- **Fix the cause.** No retry with a larger tolerance, no second stitch at a looser one to make a
  case pass. A gap that several cases share has one construction behind it.
- **Read the literature before designing.** Jackson [6] for the model, Segal [9] and Fang,
  Brüderlin and Zhu [5] for keeping tolerant topology consistent, Barequet's papers [1, 2] for gap
  repair.

## 12. References

1. G. Barequet, M. Sharir. Filling gaps in the boundary of a polyhedron. *Computer Aided Geometric
   Design* 12(2) (1995) 207–229.
2. G. Barequet, S. Kumar. Repairing CAD models. *Proceedings of IEEE Visualization '97* (1997)
   363–370.
3. C. M. Hoffmann. The problems of accuracy and robustness in geometric computation. *IEEE
   Computer* 22(3) (1989) 31–41.
4. C. M. Hoffmann. *Geometric and Solid Modeling: An Introduction*. Morgan Kaufmann (1989).
5. S. Fang, B. Brüderlin, X. Zhu. Robustness in solid modelling: a tolerance-based, intuitionistic
   approach. *Computer-Aided Design* 25(9) (1993) 567–576. doi:10.1016/0010-4485(93)90072-V
6. D. J. Jackson. Boundary representation modelling with local tolerances. *Proceedings of the Third
   ACM Symposium on Solid Modeling and Applications* (1995) 247–254.
7. M. Mäntylä. *An Introduction to Solid Modeling*. Computer Science Press (1988).
8. A. A. G. Requicha. Representations for rigid solids: theory, methods, and systems. *ACM Computing
   Surveys* 12(4) (1980) 437–464. doi:10.1145/356827.356833
9. M. Segal. Using tolerances to guarantee valid polyhedral modeling results. *Computer Graphics
   (SIGGRAPH '90)* 24(4) (1990) 105–114.
10. K. Weiler. *Topological Structures for Geometric Modeling*. PhD thesis, Rensselaer Polytechnic
    Institute (1986).
11. K. Weiler. The radial edge structure: a topological representation for non-manifold geometric
    boundary modeling. In M. J. Wozny, H. W. McLaughlin, J. L. Encarnação (eds.), *Geometric
    Modeling for CAD Applications*. North-Holland (1988) 3–36.
