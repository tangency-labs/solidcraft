<!-- SPDX-License-Identifier: Apache-2.0 -->

# Edge cases: six questions, one answer each

This page is a design proposal (AGENTS.md §0). It is for anyone about to fix an edge case in an
operation, and for anyone reviewing such a fix. It says which question the fix is answering, where
the kernel already has one answer to that question, and where operations still answer it on their
own. Paths are relative to `crates/`.

Contents:
1. [Why this page exists](#1-why-this-page-exists)
2. [The six questions](#2-the-six-questions)
3. [Where the seam goes](#3-where-the-seam-goes)
4. [Whether a point is a pole](#4-whether-a-point-is-a-pole)
5. [Whether two things are one, given their tolerances](#5-whether-two-things-are-one-given-their-tolerances)
6. [Which way faces tangent along an edge turn](#6-which-way-faces-tangent-along-an-edge-turn)
7. [What happens past the end](#7-what-happens-past-the-end)
8. [Whether a decision is proved or sampled](#8-whether-a-decision-is-proved-or-sampled)
9. [Migration order](#9-migration-order)
10. [The trigger matrix](#10-the-trigger-matrix)
11. [If you're stuck](#11-if-youre-stuck)

---

## 1. Why this page exists

We reviewed the kernel's edge-case fixes from the port and from SolidCraft use, about 1,600 of them
over seven weeks. A fix counts as an edge-case fix when it makes one specific input situation behave
correctly: a hole a hair off a seam, a pole on a rim, faces flush within tolerance.

Three things stood out:

- **The same situation was fixed once per operation.** A notch or hole near a cylinder's or cone's
  seam was found and fixed separately in fillet, chamfer, boolean cut, shell and Offset Face: eleven
  pull requests in under two weeks. Each was a local fix in that operation's code. None moved the
  seam out of the way at one shared place.
- **The same logic exists twice.** Two functions order the faces round an edge
  (`eval/pcurve.rs::radial_order` and the edge check's walk in
  `topology/brep/validation/assert_valid/edge.rs`). Fillet and chamfer each fixed the foot of a
  cylinder tangent to a plate edge, in the same function (`trim_sheet_into`).
- **Fixes in shared primitives reach every operation; fixes above them get repeated.** A few
  functions received fixes from four or more operations: `drop_curve_base_in`,
  `do_intersection_in`, `imprint_body`, `simple_coincidence_checker`,
  `cover_coincident_surface_inner`, `trim_sheet_into`, `bound_trim_pair`. A fix there covers all of
  them. Most repeated fixes were written one layer up, inside one operation.

93 of these fixes were regressions or follow-ups ("again", "no longer"), mostly
on seams and tangency, the triggers whose fixes live in operation code with no shared test.

## 2. The six questions

Most edge-case fixes answer one of six questions:

| Question | Fixes about it | The one answer today | §
|---|---|---|---|
| Where does the seam go? | ~165 | `topology/brep/seam_turn.rs::turn_seam`, `surface/step_seam.rs::seam_into_widest_gap` | 3 |
| Is this point a pole? | ~125 | `eval/collapse.rs` (#15384) | 4 |
| Are these two things one, given their tolerances? | ~80 (and ~200 "a hair" fixes) | `geom/tol.rs::coincidence_tol_3d`, `within_coincidence_tol` (#20465); `contact_tol_3d` (WR-787); a crossing's reach, tolerance / sin of the angle (#17340) | 5 |
| Which way do faces tangent along an edge turn? | ~215 tangency fixes | `eval/pcurve.rs::radial_order` | 6 |
| What happens past the end? | ~170 | `surface/extend/sides.rs::extended_sides` | 7 |
| Is this decision proved, or sampled? | ~110 | certified bounds: `query/curve_surface_gap.rs`, `blend/fillet_section/certificate.rs`, `eval/collapse.rs::certified_partials` | 8 |

**The rule this page proposes:** an operation that meets one of these questions asks the one answer.
A fix that finds the answer wrong fixes the answer, with a test in the trigger matrix (§10) that
runs every operation. A fix that answers the question again inside one operation is not taken.

## 3. Where the seam goes

**The answer.** `surface/step_seam.rs::seam_into_widest_gap` turns a closed surface so its seam lies
in the widest gap of a face's boundary. `topology/brep/seam_turn.rs::turn_seam` gives a face that
turned surface: the old seam edges deleted, the new one completed, the vertices the old seam split
taken out, the UV trims made again. It works on a copy, so a failure leaves the body as it was.

**Who uses it.** Fillet's short seam pieces (`blend/seam_pieces.rs`, #24554), the chamfer of a
spline's top loop (`blend.rs::chamfer_sides_impl`, #23818), roll-over corners
(`blend/blend_corner/rollover.rs`) and shell (`offset/shell_seams.rs`).

**Who answers it on their own.**
- Three copies of the widest gap: `blend/seam_pieces.rs::widest_gap_middle`,
  `topology/brep/seam_turn.rs::widest_gap` and `solidcore-step/src/topology/swept.rs::widest_gap`.
- Booleans fix near-seam cases inside proto-topology instead of turning the seam:
  `topology/proto_topology/p2.rs::combine_proto_edge` (#19638),
  `p3.rs::split_intersecting_proto_edges_with_boxes` (#23047),
  `p3.rs::glue_coincident_brep_vertices` and `topology/vertex.rs::is_on_face_seam` (#18308),
  `boolean/merge/p1.rs::face_corner_to_move_to` (#23829).
- Offset Face (`offset/offset_faces.rs`, #24678), shell's thin features
  (`offset/thin_features.rs`, #21994), the draft's walls
  (`primitive/primitive_creation/p2/taper_walls.rs::seam_pcurve`) and the fillet solver's rail fit
  (`blend/fillet_solver/p5/rails_fit.rs`, #23429) each handle a seam near their site locally.
- Functions that received three or more seam fixes from more than one area:
  `topology/face/p1.rs::move_seam_notified`, `surface/surface/p3.rs::cover_coincident_surface_inner`,
  `offset/offset_geometry_creation.rs::trim_extended_edge`, `assembly/seams.rs::band_seam`.

Across solidcore, solidcore-ops and solidcore-step, 361 functions have "seam" in their name.

**Proposed.** One widest-gap function. Then one pre-pass at the operation layer: before an operation
edits a face of a closed surface, if the operation's site (an edge to blend, a tool's footprint, a
face to move) lies within the face's tolerances of the seam, the seam is turned into the widest gap
on a copy first, and the operation runs on a face whose seam is clear of the site. The local
near-seam cases then become dead code, removed one by one, each removal proved by the matrix.

## 4. Whether a point is a pole

**The answer.** `eval/collapse.rs` (#15384): a surface is collapsed along a direction at a point when
its iso-line there is one point. That is decided on the iso-line's own control points with a
certified rounding bound, never from derivatives (which vanish at other singular points too).
`collapse_near` and `collapse_near_certified` take a reach for a boundary point a tolerance off the
pole.

**Who answers it on their own.** About 125 pole fixes touched 112 different functions with pole,
singular, apex, degenerate or collapse in the name. 80 of those fixes came after #15384. In the
kernel today, 237 functions have pole, apex or singular in their name, and 13 files call the
collapse classifier. Those with repeated fixes from more than one area:
- `surface/surface/p1.rs::offset_collapses` (fillet, geometry, shell);
- `intersect/surface_intersector/p1.rs::step_back_from_singularity_points` and `compute_step_size`
  (boolean, intersection);
- `surface/cone/p2.rs::create_offset_surface` and `offset/offset_executive/p2.rs::do_extended_offset`
  (shell);
- `sweep/analytic_revolution.rs::candidate` (revolve);
- the vertex tests `topology/vertex.rs::is_on_pole` and `topology/vertexuse.rs::is_on_pole`, and
  `has_internal_pole` for curves (`nurbs/b_spline_curve/p3.rs`) and surfaces
  (`surface/surface/assert_valid.rs`).

**Proposed.** The vertex pole tests first (every operation reads them), then the intersector's
singular-point stepping, then the offset collapse test, each as "ask `collapse_near` at the point
with the entity's tolerance as the reach".

## 5. Whether two things are one, given their tolerances

**The answer.** Two places are one within the **larger** of their tolerances, not their sum
(`geom/tol.rs::coincidence_tol_3d`, `within_coincidence_tol`, `coincidence_reach_3d`; #20465). A
contact (two circles or a circle and a line overlapping past touching) is decided at one contact
tolerance whatever earlier operations grew the edges to (`contact_tol_3d`, `within_contact_tol`;
WR-787). Two crossing points are one only when their uncertainty regions overlap, each region
reaching the tolerance over the sine of the crossing angle across the curve
(`curve/proximity.rs`, `intersect/curve_class/p1.rs::SourceReach::contact_tolerance`; #17340).

**Who answers it on their own.**
- `geom/tol.rs::xsect_tol_3d_from_zones`, the **sum** of two zone tolerances, has 82 call sites;
  `coincidence_tol_3d` has 6 and `within_coincidence_tol` 7. Some sum sites are right (how far an
  intersection curve may lie from both surfaces); every site that decides "are these one" is not.
- `curve/curve/p6.rs::simple_coincidence_checker`: one upstream defect (it took a crossing for a
  coincidence range) has had nine follow-up fixes: tangency traces, fit noise, a section through a
  sphere's seam at its pole, G2 judged by curvature.
- The imprint and proto-topology provers:
  `topology/proto_topology/p2.rs::imprint_edge_definition_inner`, `collapsed_beside_sibling`,
  `topology/proto_topology/p1/proto.rs`, `boolean/merge/p1.rs::boolean_post_process_with_notifications`,
  `boolean/topology_intersector/p2.rs::intersect_topology`.
- `surface/cone/p3.rs::intersect_with_plane_owned` (six tangency fixes from three areas).

Tangent contact and near-coincidence are largely one question: a tangent contact is a coincidence
that holds only to first order. The reach rule of #17340 is the answer for both.

**Proposed.** Sort the 82 sum sites into "is this one place?" (moved to the coincidence rule) and
"how far may a curve lie from both?" (kept, with a comment saying so). Then
`simple_coincidence_checker` asks the coincidence rule and the reach rule instead of its own
distance tests. Then the proto-topology provers.

## 6. Which way faces tangent along an edge turn

**The answer.** `eval/pcurve.rs::radial_order`: faces are ordered round the edge by the direction
each leaves it in, `(S_u × S_v) × t`, from exact surface derivatives; faces that leave along the same
ray are ordered by how fast they bend away (the surface's second derivative along the ray), and
refused only where that ties too.

**Who answers it on their own.**
- The edge check's radial walk (`topology/brep/validation/assert_valid/edge.rs::radial_order`,
  tests 8 to 11) measures each face by its binormal and, where two tie, by the direction to a point
  20 edge tolerances into the face (WR-540), or at the step `tangent_sections` certifies past the
  contact band (#18639).
- Roll-over and run-on deciders in the blend code, each deciding which face a blend continues onto:
  `blend/blend_corner/rollover.rs::classify_roll_over`, `blend/blend_corner/end.rs::end_rolls_over`
  and `calc_end_edge_geom`, `blend/fillet_executive/session/tangent_rollover.rs::roll_over_tangent_edges`,
  `blend/fillet_executive/p3.rs::choose_cliff_overflow`,
  `blend/fillet_corner/topology.rs::make_nx1_corner_topology` (seven tangency fixes, one function).

**Proposed.** The edge check's walk asks `radial_order` for the order where faces tie (one order,
two readers). Then the roll-over deciders ask it which face continues the blend.

## 7. What happens past the end

**The answer.** `surface/extend/sides.rs::extended_sides`: a surface continued past a side as the
exact extension of its definition (`docs/definitions-and-certificates.md`), refused where that has no
exact form.

**Who answers it on their own.**
- Offset's own extension: `offset/offset_executive/p1.rs::with_geometry_parameters`,
  `get_create_extended_surface`, `clear_relations`, `piecewise_merge`;
  `offset/offset_geometry_creation.rs::trim_extended_edge` and `mate_edges` (twelve fixes each, four
  areas).
- The fillet solver's run-on: `blend/fillet_solver/p2.rs::run_side_edge_on_along_its_line`,
  `rail_edgeuse_intersect`, `bspline_part`; `blend/fillet_solver/p4.rs::c1_collect_points`.
- `intersect/surface_drop_lib/p3.rs::drop_curve_base_in`, a curve dropped onto a surface past the
  surface's domain (fourteen fixes from eight areas).

**Proposed.** Offset's `get_create_extended_surface` onto `extended_sides` first (shell, thicken,
Offset Face and draft all read it), then the solver's run-on.

## 8. Whether a decision is proved, or sampled

**The answer.** A certified bound in place of samples: `query/curve_surface_gap.rs`
(`curve_face_gap_bound`, `bound_trim_pair`), `blend/fillet_section/certificate.rs` (`gn_enclose`),
`eval/collapse.rs::certified_partials`, `offset/offset_executive/reach.rs`. About 110 fixes replaced
a decision made from samples with one of these ("seam closure on the control net, not on six
samples", "which side along the whole edge, not at 7 points"). 92 of them came in the last three
weeks. Every sample-based decision still in the kernel is likely a future fix of this kind.

**Who still samples.** 123 decisions are still made from a fixed number of samples, listed by area
and ranked by how often that area has needed edge-case fixes, in
[solidcore#3472](https://github.com/tangency-labs/solidcore/issues/3472): 39 in fillet and chamfer,
31 in shared geometry predicates (`is_line`, `is_arc`, `is_degenerate`, `curve_max_distance_between`,
`base_coincidence_check`, `is_periodic`, `base_is_closed`, which every operation calls), 12 in surface
intersection, 11 in STEP, 10 in profile features, the rest in boolean, shell, face edit and the
check.

**Proposed.** Replace them in that order, each with a bound from the ones above, never a larger
sample count.

## 9. Migration order

Each step is one small pull request with the same gate: the naming corpus identical, the goldens and
the kernel rig with no new regressions, no input that built before refused now, and the trigger
matrix (§10) unchanged or better.

1. The trigger matrix itself, so every later step is measured across every operation.
2. One `radial_order` (§6).
3. Tolerances that are lengths compared with lengths: the B-spline curve check's radius test reads a
   tolerance made from the curve's average speed (`nurbs/b_spline_curve/p3.rs::bounded_scale`), so
   the same curve passes or fails by how it is parameterised.
4. One widest-gap function (§3), then the seam pre-pass for one operation family, then the others.
5. The vertex pole tests onto `eval/collapse.rs` (§4).
6. The "are these one?" sites of `xsect_tol_3d_from_zones` onto the coincidence rule, then
   `simple_coincidence_checker` (§5).
7. Offset's extension onto `extended_sides` (§7).
8. The sampled decisions, in the ranked order (§8).
9. The roll-over deciders onto `radial_order` (§6).

## 10. The trigger matrix

`solidcore-ops/tests/trigger_matrix.rs` ([#24839](https://github.com/tangency-labs/solidcraft/pull/24839)) builds one body per recurring trigger from primitives (a
notch at a cylinder's seam, a hole a hair off a seam, a pole on a rim, a tangent chain over a pole, a
body 2 m from the origin, faces flush with each other, a 0.02 mm sliver) and runs each through every
operation: fillet, chamfer, cut, join, shell, Offset Face, draft and Extend. Every cell's outcome is
pinned: pass, a typed refusal, a bare status, wrong, crash or hang. A change that moves any cell
fails the test with the whole table, so a fix in one operation shows what it does to the others.
A cell that is not a pass and not an expected refusal has an issue.

Its first run (main at 43d8e727abb, every fix on, 56 cells in 14 s):

| Trigger | Fillet | Chamfer | Cut | Join | Shell | Offset Face | Draft | Extend |
|---|---|---|---|---|---|---|---|---|
| Notch at a cylinder's seam | pass | pass | pass | pass | pass | pass | pass | wrong ([#3481](https://github.com/tangency-labs/solidcore/issues/3481)) |
| Hole 1e-5 off a seam | refused ([#3474](https://github.com/tangency-labs/solidcore/issues/3474)) | refused ([#3474](https://github.com/tangency-labs/solidcore/issues/3474)) | pass | pass | invalid ([#3475](https://github.com/tangency-labs/solidcore/issues/3475)) | refused ([#3476](https://github.com/tangency-labs/solidcore/issues/3476)) | refused ([#3477](https://github.com/tangency-labs/solidcore/issues/3477)) | - |
| Pole on a rim | pass | pass | pass | pass | pass | refused ([#3478](https://github.com/tangency-labs/solidcore/issues/3478)) | refused ([#3479](https://github.com/tangency-labs/solidcore/issues/3479)) | - |
| Tangent chain over a pole | pass | pass | pass | pass | pass | refused ([#3480](https://github.com/tangency-labs/solidcore/issues/3480)) | refused ([#3480](https://github.com/tangency-labs/solidcore/issues/3480)) | - |
| 2 m from the origin | pass | pass | pass | pass | pass | pass | pass | pass |
| Flush faces | pass | pass | pass | pass | pass | pass | pass | - |
| 0.02 mm sliver | pass | pass | pass | pass | pass | pass | refused (right) | pass |

The hole a hair off a seam fails five of its seven cells; the same hole a quarter turn away passes
all of them. That is §3's point in one row: the seam question, answered per operation, is answered
wrongly by most of them for the same input.

A new edge-case fix adds its trigger as a row, so the next operation that meets it is tested too.

## 11. If you're stuck

Ask on the solidcore hub issue for the area, or in `#solidcore-dev` on Discord, before writing a
local fix for one of these questions.
