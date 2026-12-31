//! Offset geometry creation (`SmOffsetGeometryCreation`): the offset surfaces of
//! faces, the cap surfaces of edges and vertices of an offset, and the mating,
//! extension and trimming of the offset edges, used by the offset executive.
//!
//! Upstream: `source/SMLib/src/SmOffsetGeometryCreation.cpp`,
//! `source/SMLib/inc/SmOffsetGeometryCreation.h`.
//!
//! | Rust                                                        | Upstream                                              |
//! |-------------------------------------------------------------|-------------------------------------------------------|
//! | [`OffsetGeometryCreation`], [`OffsetGeometryCreation::new`] | `SmOffsetGeometryCreation`, its constructor           |
//! | `Drop` (implicit)                                           | `~SmOffsetGeometryCreation`                           |
//! | [`OffsetGeometryCreation::this_approx_tol_3d`]              | `GetThisApproxTol3d`                                  |
//! | [`OffsetGeometryCreation::tangency_tol_radians`]            | `GetTangencyTolRadians`                               |
//! | [`OffsetGeometryCreation::tangency_tol_degrees`]            | `GetTangencyTolDegrees`                               |
//! | [`OffsetGeometryCreation::offset_distance`]                 | `GetOffsetDistance`                                   |
//! | [`OffsetGeometryCreation::set_make_analytics`]              | `SetMakeAnalytics`                                    |
//! | [`OffsetGeometryCreation::faceuse_offset`]                  | `SmOffsetGeometryCreation::FaceuseOffset`             |
//! | [`LocalOperationGeometryCreation`], [`LocalOperationGeometryCreation::faceuse_offset`] | `SmLocalOperationGeometryCreation`, its `FaceuseOffset` |
//! | [`OffsetGeometryCreation::vertex_offset`]                   | `VertexOffset`                                                |
//! | [`OffsetGeometryCreation::update_face_surface_domain`]      | `UpdateFaceSurfaceDomain`                             |
//! | [`OffsetGeometryCreation::replace_edge_curves`]             | `ReplaceEdgeCurves`                                   |
//! | [`OffsetGeometryCreation::trim_extended_edge`]              | `TrimExtendedEdge`                                    |
//! | [`OffsetGeometryCreation::extend_trim_edges`]               | `ExtendTrimEdges`                                     |
//! | [`OffsetGeometryCreation::mate_edges`]                      | `MateEdges`                                           |
//! | [`OffsetGeometryCreation::have_tangent_gaps`]               | `HaveTangentGaps`                                     |
//! | [`OffsetGeometryCreation::edgeuse_offset`]                  | `EdgeuseOffset`                                       |
//! | [`OffsetGeometryCreation::is_step_across_edge`]             | the fork's `IsStepAcrossEdge` (tangency-labs/smlib 5d428ae; opt-in) |
//! | [`OffsetGeometryCreation::create_step_wall`]                | the fork's `CreateStepWall` (tangency-labs/smlib 5d428ae, 90aabff; opt-in) |
//! | `make_non_rational` (private)                               | the fork's uniform-weight rail made polynomial (90aabff) |
//! | [`SsiData`]                                                 | `SmSSIData` (`SmSSIData.h`, CO-PORTED: no unit owns it) |
//! | [`OffsetExecutive`]                                         | what this unit uses of `SmOffsetExecutive` (ported in `offset.offset_executive_p1`), over handles |
//! | [`OffsetBrep`]                                              | what the unit reads from and writes to the two B-reps |
//! | `VertexOffsetBrep` (private)                                | the vertex creator's topology/owned-geometry subset |
//! | `FaceOffsetBrep` (private)                                   | the face creator's topology/owned-geometry subset |
//! | `create_analytic_extension` (private)                       | the SolidCraft fork's `sm_CreateAnalyticExtension` (tangency-labs/smlib@fddc366, @98ab1b0; opt-in) |
//! | `exact_piece` (private)                                     | the fork's `sm_ExactPiece` (tangency-labs/smlib@fddc366; opt-in) |
//! | [`make_edges_on_analytics_exact`]                          | the fork's `MakeEdgesOnAnalyticsExact` (tangency-labs/smlib@cd85d34) |
//! | [`OffsetGeometryCreation::default_tangency_tol_radians`]    | the constructor's `m_dTangencyTolRadians` (half a degree in the fork's tangency-labs/smlib@2e1bb8c; opt-in) |
//! | `first_cut_from_far_end` (private)                          | the fork's cut-first-from-the-far-end choice in `TrimExtendedEdge` (tangency-labs/smlib@2e1bb8c; opt-in) |
//! | `offset_vertex_image` (private)                             | not upstream: a vertex's image on its face's offset (WR-736; opt-in) |
//! | `grazing_end` (private)                                      | not upstream: an end where a neighbour's offset grazes the curve, on the three surfaces (solidcore#3495) |
//! | `tangent_seam_end` (private)                                 | not upstream: an end across a collapsed face at a tangent edge's offset |
//! | `passages_on_one_turn`, `middle_passage` (private)          | not upstream: a vertex image the continued curve passes on several turns, taken on the edge's (WR-736) |
//!
//! Deviations:
//! - **Disappearing periodic seams.** Genuine support roots bound each SSI
//!   component's active interval. A seam outside that interval emits a boundary
//!   event; its branch is identified by an already mated opposite boundary,
//!   rather than proximity to the old edge. Seam walks use explicit visited sets. A
//!   support root that is a limit root (`Solution::limit_root`) leaves the boundary
//!   unresolved: it may be one of two crossings, the other unreported.
//! - **Curved tangent crossings.** A local operation may create two intersection
//!   branches beside an originally tangent edge. A plane/curved pair keeps the curved
//!   face's side. Two curved faces require a proved unique physical component
//!   ([`unique_cone_meeting`]); otherwise they are refused explicitly before SSI.
//!   Midpoint distance cannot identify a retained curved branch.
//! - **The crossing an edge had (solidcraft#39008).** In a local operation, as faces move, their edges and corners move
//!   with them, and the sense in which two faces cross along an edge (`n1 x n2` against its
//!   direction), or three at a corner (`n1 x n2 . n3`), changes only where they become tangent,
//!   where the edge or the corner ends. So a curve, a trim point or an arc of the other sense is
//!   no candidate, however near (`crosses_the_other_way`, `trim_extended_edge`, `runs_onward`);
//!   upstream takes the nearest, which past the axis of a round top is the far side's. Between
//!   candidates of one sense the nearest is taken as before.
//! - **Four faces at a vertex (WR-666, the only path).** The fork's
//!   tangency-labs/smlib@2e1bb8c: the tangency
//!   tolerance is half a degree, `trim_extended_edge` keeps a near-tangent trim point where
//!   the curve passes through the surface by more than the tolerance, and at an all-convex or all-concave vertex takes the cut
//!   reached first from the edge's other end. That choice also skips, on an open edge's
//!   second end, a cut at the first trim point again (the fork's `bFirstAgain`, used there
//!   only; the main candidate search is upstream's, WR-463's opt-in covers closed curves).
//! - **A lamina edge's corner at its vertex image (WR-736, #2611, #2769).**
//!   `trim_extended_edge` ends a lamina edge's offset, at a vertex whose next edge is
//!   lamina or a tangent sector, where the offset curve passes nearest the vertex's image
//!   `V + d n(V)` (`offset_vertex_image`), not at the crossing of the two edges' UV trim
//!   curves (a parameter of the UV curve, which the lifted 3D curve does not keep: corners
//!   landed up to 4.3e-5 apart) nor at the neighbour's offset vertex. Upstream's reading is
//!   gone (no flag). Where the lifted curve passes the image more than once (an arc's UV
//!   curve continued ten lengths each way runs round its circle several times), an open
//!   edge takes it on one turn at both its ends: of the parameters of that one point, the
//!   one nearest where the edge's middle drops onto the curve (`passages_on_one_turn`;
//!   of that drop's own passages the one farthest from the curve's ends, `middle_passage`),
//!   not whichever rounding leaves nearest the base vertex. `extend_trim_edges` knows where
//!   the edge itself runs on the curve it continued, and that span's middle is taken, not a
//!   drop, whose solve can give a point of another turn only (#38395). In a local operation `d` is
//!   no face's own move, and the vertex itself is dropped onto the curve (solidcraft#38616).
//!   Solidcore-native, no fork commit.
//! - **An open edge's cuts, on its own turn.** Where a neighbour's surface cuts a continued circle,
//!   it does so on every turn, at one point but for rounding. `extend_trim_edges` knows where the edge
//!   itself runs, and in a local operation on an open sheet each end takes the passage nearest its own
//!   end along the curve (`on_own_turn`), a free edge the nearest of all its cuts so.
//!   Upstream takes whichever is a rounding nearer the base vertex, and the two ends could be on
//!   different turns: the free arc of a flat face beside a deleted round came back as the rest of its
//!   circle (solidcraft#38616). A closed body, a shell and a thickening end their edges as before.
//!   Solidcore-native, no fork commit.
//! - **An edge between coplanar planes, at its vertex's image.** `trim_extended_edge` takes
//!   the vertex's image as an end candidate, as for a lamina edge, for an edge between two
//!   planar faces on one plane whose tangent neighbours at the vertex run between the same
//!   two faces, not the crossings of their extended UV curves: those continue one another,
//!   and on one circle (a capped footprint split where it touches its face's rim) they
//!   coincide and crossed at thousands of points within the tolerance. Solidcore-native, no
//!   fork commit.
//! - **A smooth vertex, at its image.** `trim_extended_edge` takes the vertex's image as an
//!   end candidate, as for a lamina edge, at a vertex where every edge is a tangent sector
//!   or a sheet's free edge
//!   and every face moves by the one distance (no local operation, no face the shell keeps
//!   unmoved: `smooth_vertex`): every face's offset passes through that one image, and a
//!   neighbour's offset meets the curve there tangentially, so its crossing is only found
//!   to about the square root of the residual along the curve. Solidcore-native, no fork
//!   commit.
//! - **A tangent edge's ends and its other UV curve (#17514).** `trim_extended_edge` takes a
//!   grazing cut by a neighbour's offset as a crossing where the end has no tangent
//!   neighbour and the curve meets the offset at more than the tangency tolerance (the
//!   angle that classed no neighbour tangent there), and `extend_trim_edges` gives an edge whose two uses are on one surface (a
//!   seam), with UV curves a period apart, the extended UV curve moved onto the other use's
//!   side instead of a drop (`same_surface_twin`). Solidcore-native, no fork commit.
//! - **A tangent edge between faces tangent only within the tangency angle (#24961).** The
//!   edge's offsets on its two faces agree where the faces' normals do and lie apart between,
//!   so `curve_lies_on` also reads the edge between its breakpoints. Where the two meet at both
//!   ends, a trim made on the second face's extension, or standing in until that face is extended
//!   ([`OffsetBrep::edgeuse_set_uv_trim_curve`]), raises its edge by upstream's distance
//!   at most. Solidcore-native, no fork commit.
//! - **A grazing neighbour's end (solidcore#3495).** Where no neighbour's offset cuts an
//!   offset edge's curve at its vertex but one meets it at a shallow angle (its cut taken
//!   for a touch), `trim_extended_edge` ends the curve where its two surfaces and that
//!   neighbour's offset meet, solved on the three surfaces (`grazing_end`), not at the old
//!   vertex's drop onto the curve. Solidcore-native, no fork commit.
//! - **A neighbour the curve touches at its vertex (#40370).** Where an offset edge's curve
//!   stays within the tolerance of a neighbour's offset over a stretch, coming up to it and
//!   turning back (`touch_between`), and that touch is where the edge's two faces carry the old
//!   vertex, `trim_extended_edge` ends the curve there. Neither the two places where a dip
//!   within the tolerance crosses the offset nor the place where another neighbour's extension
//!   stops is the corner. A curve the solve gives only those two places for, each a touch by
//!   itself, stays within the tolerance between them, and the touch there counts too (#41702).
//!   Where the edge's two faces do not stand square, as under a sloping top, they carry the
//!   vertex past the touch, and the end is the touch nearest its drop onto the curve
//!   (`touch_at_vertex`, #40621). Solidcore-native, no fork commit.
//! - **A collapsed round's end at a tangent edge.** Where a chain of rounds thinner than the
//!   wall collapses and the face beyond a collapsed round is tangent to one of the curve's
//!   faces along an original edge T, `trim_extended_edge` ends the curve where T's offset
//!   crosses its other face's offset (`tangent_seam_end`), not at the beyond face's grazing
//!   cut: two of the three offsets are tangent there, and the cut landed 0.1 mm short of the
//!   corner, leaving a sliver the shell's boolean turned inside out. Solidcore-native, no fork
//!   commit.
//! - **Object handles.** Every `SmObject*` (topology, curves, surfaces) is a caller
//!   handle `O` ([`ClassObject`] + [`SolutionObject`]), as in
//!   [`proto_topology`](crate::topology::proto_topology) and the topology intersector.
//!   The B-reps are reached through [`OffsetBrep`] (each method names the ported
//!   function it stands for), geometry through [`ClassGeometry`] /
//!   [`ProtoGeometry`]; new curves and surfaces go to the owner's stores
//!   (`insert_curve` / `insert_surface`) and their handles are returned where upstream
//!   returns owned pointers. The offset executive is reached through
//!   [`OffsetExecutive`] (its stored flags, shell faces, edge-use map and
//!   extended-surface cache), which its owner implements over the ported
//!   [`crate::offset::offset_executive::p1::OffsetExecutive`]. The executive's face and
//!   vertex adapters use narrow internal backends; public full-backend methods delegate
//!   to the same algorithms, preserving lookup/storage error translation.
//! - **Context.** `crContext` is the [`Kernel`] passed to each method.
//! - **Out-params** become return values ([`VertexOffsetGeometry`], [`EdgeuseOffset`],
//!   [`ReplaceEdgeCurves`], the trim interval of `TrimExtendedEdge` as an `Option`,
//!   the surface and self-intersections of `FaceuseOffset`). The `NotUsed`
//!   parameters are kept.
//! - **Deleted objects.** Geometry retained by handle stays in the owner's store
//!   when upstream deletes it ([`ReplaceEdgeCurves`] reports the `rbDelete*` flags).
//!   Trimmed UV and approximated offset-rail temporaries instead stay locally owned.
//! - **Callees not ported yet** are private stubs returning [`SolidError::Unported`],
//!   each tagged `UNPORTED(<unit>)`:
//!   `SmCircularCrossSectionFSG::CreateSurfaceFromCurves` is
//!   `blend.fillet_standard_solver_p1`'s, on the centre line's `SmBSplineCurve` part.
//!   The code after a stub is ported in full;
//!   `SmEdgeuse::NormalizedEvaluate` / `CreateUVTrimCurve` (`topology.edgeuse_p3`,
//!   through [`OffsetBrep`]), `SmBrep::MateLaminaEdgeToSurface` / `ReplaceSurface`
//!   (`topology.brep_p2`, through [`OffsetBrep`]), `SmSurface::GlobalCurveIntersect` (`surface.surface_p8`) and
//!   `SmSurface::CreateOffsetSurface` / the `SmOffsetSurface` constructor
//!   (`surface.offset_surface`) are real calls. `EdgeuseOffset` approximates its
//!   missing rails through [`crate::curve::crv_on_surf::CrvOnSurf`] on the actual
//!   offset surface, retaining its concrete evaluation and supplied knot sequence.
//! - `SM_CAST_PTR(SmOffsetSurface, ..)` on an analytic copy: an offset surface gets
//!   `SetAllowExtension(FALSE)`, as upstream.
//! - **Undefined behaviour upstream** (null objects dereferenced, a curve that is
//!   not an `SmBSplineCurve` cast as one and used, a null curve extension used) is
//!   [`SolidError::InvalidInput`] with [`UNDEFINED_UPSTREAM`] as operation, which tells
//!   it apart from a callee's real `SM_ERR_INVALID_INPUT`; the statuses upstream
//!   ignores are ignored whatever they are, except these and [`SolidError::Unported`].
//! - **Loose tangent edges (WR-530, #402, not upstream).** In a local operation ([`OffsetExecutive::is_local_operation`]) `ExtendTrimEdges`
//!   fails when the lifted edge drops onto the other extended surface farther than ten
//!   times `max(edge tolerance, approximation tolerance)`
//!   ([`OffsetFailure::LooseTangentEdge`]), and `EdgeuseOffset` passes that refusal on
//!   (the fork's tangency-labs/smlib@23c5b0a); any other failure of `ExtendTrimEdges` is
//!   only reported, as upstream's (the fork's passed every failure on, refusing a lone
//!   disc's lamina edge).
//! - **UV curve off the extended domain (#21743, not upstream).** `ExtendTrimEdges`
//!   lifts the piece of the extended UV curve that `FindUVCurveIvlInDomain` keeps (the
//!   one holding the original curve's midpoint) only when that midpoint is inside the
//!   extended surface's domain (within the UV point tolerance `EFF_ZERO_SQRT * (1 + |uv|)`,
//!   which a seam trim's fitting noise stays within), and only when the whole trimmed
//!   piece is (`uv_piece_in_domain`: Bezier control-point hulls certify it, a curve point
//!   outside refuses; at most 40 halvings and 4096 segments, past which it is lifted as
//!   before). The piece runs between boundary
//!   crossings, so it is wholly inside or wholly outside; outside (an edge use whose UV
//!   curve is on another surface), upstream lifted it through the surface clamped at its
//!   boundary, a 3D curve along that boundary and not over the edge. The port refuses
//!   with [`OffsetFailure::ExtendedCurveOffDomain`] instead, which `EdgeuseOffset`
//!   only reports, as any non-loose failure: the edge keeps its curve.
//! - **Step walls (WR-530 addendum).** A
//!   local operation's tangent edge whose two faces stay parallel but apart (one moved
//!   along its normal) gets the ruled step wall between the two offset edges instead of
//!   the extension (the fork's 5d428ae, 90aabff); `EdgeuseOffset::closing_wall` marks it.
//!   `IsStepAcrossEdge` samples 11 points along the edge (a fixed count).
//! - **`ExtendTrimEdges`' empty seam drop.** When a candidate's `GlobalPointSolve`
//!   (`SM_SR_SINGLE`, minimize) finds no solution, upstream reads `sSolutions2[0]`
//!   anyway (cpp:1610): defined behaviour, the array's backing `sData2[0]` (a default
//!   `SmSolution`, value `0.0`, or an earlier candidate's result). A single minimizing
//!   solve always has a solution, so this is unreachable; the port refuses it with the
//!   same [`UNDEFINED_UPSTREAM`] error instead of reproducing the stale value.
//! - **Virtual calls.** `pSur->CreateOffsetSurface` dispatches on the surface kind
//!   (the plane, surface-of-revolution and B-spline overrides, else the base); the
//!   curves cast `SM_CAST_PTR(SmBSplineCurve, ..)` keep their kind (a line or a circle
//!   is not sliced to its B-spline part), so `IsArc`, `IsLine`, `IsClosed`,
//!   `CalculateBoundingBox`, `Trim`, `Copy`, `DropPoint` and the evaluations take the
//!   kind's override; only `new SmBSplineCurve(*p)` and the static B-spline routines
//!   (`CreateTrimmedPlaneFromRuled`'s reading of an arc, `MakeCurvesCompatible`, the
//!   knots and extension of a UV curve) see the B-spline part.
//! - **Code behind stubs** is ported as upstream runs it, unchecked statuses included:
//!   `HaveTangentGaps` ignores `ClosestPoint`'s status (a failed closest point counts as
//!   `bSuccess == FALSE`; a sample it cannot evaluate is skipped, as the fork does, see
//!   below), `TrimExtendedEdge` ignores the `Evaluate` / `EvaluateNormal` of a solution
//!   the same way, and `ExtendTrimEdges` keeps
//!   `pOtherUVCurve` as the edge use's or radial's own UV trim curve when there is no
//!   other extended surface (`cpp:1452`, `1458`), passes it to `TrimExtendedEdge` and trims
//!   it in place (`cpp:1694`). The unchecked `Copy` calls of `ExtendTrimEdges` and
//!   `MateEdges` copy B-spline or line curves, which cannot fail in the port (upstream's
//!   only failure is an allocation), so their `?` never fires.
//!   `SmBSplineSurface::CreateTrimmedPlaneFromRuled` fills its trimming arrays in place
//!   before its last step (the bilinear plane from the plane's own corners) and keeps
//!   them when that step fails; the port returns them only on success, which differs
//!   only if that bilinear surface fails.
//! - **Trim intervals.** A `Trim(SmExtent1d &)` may snap its interval to knots; where
//!   upstream trims several curves to one interval, the snapped interval reaches the
//!   next trim as it does there.
//! - `MSG` / `SM_ASSERT` only report; the `SM_DEBUG_CODE` and `#if 0` blocks and the
//!   empty `bShelling` branch are not ported. `SM_VALIDATE_INTERSECTORS` is not
//!   defined in the reference build.
//! - **Centre line of the circular FSG.** `CreateSurfaceFromCurves` receives the centre
//!   line as the [`Curve`] itself, so `GetDegree` / `IsLine` / `IsArc` / `Evaluate`
//!   dispatch on an `SmLine` (or other analytic) centre line as upstream does
//!   (`SmFilletStandardSolver.cpp:3353-3384`).
//! - **Exact analytic mates (WR-495).** `mate_edges` runs the SolidCraft fork's
//!   exact-piece swap (tangency-labs/smlib@fddc366 with @98ab1b0) between the marched
//!   intersection and its trimming; upstream keeps the marched pieces. `exact_piece` counts the whole turns it moves a conic angle by and
//!   returns [`SolidError::NotConverged`] past `MAX_EXACT_PIECE_TURNS` (65536), where
//!   the fork's loop would not end for a non-finite or huge angle.
//! - **Fork fix.** The shell's result always runs [`make_edges_on_analytics_exact`]
//!   (WR-545; the fork's tangency-labs/smlib@cd85d34, which upstream lacks). Upstream's
//!   `CreateTrimmedNURBSCurve` gives `NULL` where the port returns an error; any error
//!   but [`SolidError::Unported`] skips the edge as `NULL` does, as does a failing
//!   `GlobalSurfaceIntersect`. `SmBrep::ReplaceCurve` is
//!   [`crate::topology::brep::p2::replace_curve`]. The faces'
//!   surfaces are intersected through a [`BrepFaceServices`] of the result (the face
//!   context upstream's `SmSurface::GetFace` gives each surface's trimmed cache), made
//!   for each edge: the face caches are not kept from one edge to the next, where
//!   upstream's stay on the surfaces between curve replacements.
//! - **Recursion.** None.
//! - **Failures (#15034, #15368).** Every failure keeps upstream's status and is named:
//!   the caller's arguments (no vertex, no edge use to mate, a face not listed for a local
//!   operation) and body as supplied (an edge with no curve, a face with no surface) are
//!   invalid input; a curve kind the routine does not read, a UV trim curve the body does not
//!   carry, a vertex whose bounding curves are not arcs or whose arcs miss their neighbours'
//!   planes, an edge whose extended curve or intersection is cut at neither end, the gaps
//!   at a concave tangent edge, rails over different intervals, an undecided crossing and a
//!   shell's tangent gap that cannot be certified are each an [`OffsetFailure`] of their own;
//!   a step that fails through the kernel's fault is an [`OffsetFailure::Defect`] whose
//!   reason (one of the named `const`s) says why. A caught error is kept as the cause.
//!   `edgeuse_offset` leaves an edge without its offset edge uses unmated without asking
//!   `MateEdges` (which refuses it), and passes a defect of the mating on.
//! - **Periodic seam topology (#18803).** An SSI component that does not meet a
//!   same-face seam's chart boundary in its active support interval ends on the
//!   genuine boundary beyond that seam. The supports must give one agreeing root. The selected mate reports
//!   these ends so the executive can rebuild the periodic quotient boundary.
//!
//! As the fork does (#483; fork 4803d6d, since #2009), `HaveTangentGaps` skips a sample
//! it cannot evaluate (upstream measured an unset point); `ClosestPoint`'s status stays
//! dropped, its success flag decides. A successful query without a solution retains its
//! existing meaning.
//!

mod contact_branches;
mod net_cells;
mod thread_cap_rail;
mod thread_corner;
pub use contact_branches::faces_touch_at_edge_end;
use thread_corner::ThreadCornerEnd;
mod thread_separator;
mod whole_conics;

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_standard_solver::p1::CircularCrossSectionFsg;
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::curve::curve::p4::is_closed_base;
use crate::curve::curve::p6::DroppedPoint;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::ellipse::Ellipse;
use crate::curve::line::Line;
use crate::error::offset::OffsetFailure;
use crate::error::{EntityRef, Failure, Reason, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::assert_array::ObjectKey;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::context::MarkType;
use crate::geom::expansion as exact;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::point_project_to_plane;
use crate::geom::geom_utility::p2::{circle_plane_intersect, ContinuityType, CurveIntersection};
use crate::geom::global_solver::{ObjectZoneTol, SolutionRequested, SolverOperation};
use crate::geom::solution_array::{SolutionArray, SolutionEnd, SolutionObject, SolutionType};
use crate::geom::tol::{
    approx_tol3d, are_same, scaled_zero2, within_contact_tol, zone_tol_3d_of_curve,
};
use crate::intersect::point_class::{ClassGeometry, ClassObject};
use crate::kernel::{Kernel, NodeEnds};
use crate::math::det;
use crate::math::{
    max2, min2, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQRT, PI,
    UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
use crate::nurbs::b_spline_curve::p2::{ArcData, BoundingBoxRequest, ControlPointForm};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::nurbs::nurbs_crv::is_clamped;
use crate::query::brep::BrepFaceServices;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::query::distance_bound::bspline_curve_distance_lower_bound;
use crate::query::edge::ClosestPoint;
use crate::query::one_branch::OneBranch;
use crate::query::seam_bound::{curve_b_spline, seam_angle_enclosure};
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN as OFFSET_SS_UNKNOWN};
use crate::surface::surface::p1::{SurfaceIntersectContext, SurfaceSolveContext};
use crate::surface::surface::p2::{
    SurfaceIntersection, SurfaceKind, TsectCurveType, CONE_TYPE, CYLINDER_TYPE, PLANE_TYPE,
    SPHERE_TYPE, TORUS_TYPE,
};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::surface::surface_cache::{SurfaceCache, SurfaceCacheState};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2 as brep_p2;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge::{self as topo_edge, NotificationStores};
use crate::topology::face::p3::create_uv_trim_curves;
use crate::topology::proto_topology::ProtoGeometry;
use crate::topology::{Brep, EdgeId, FaceId, VertexId};
use solidcore_kernel::Beside;

#[cfg(test)]
use crate::curve::joint_copies::joint_knot_tolerance;
pub(crate) use crate::curve::joint_copies::remove_joint_copies;

const OP_LOCAL: &str =
    "offset::offset_geometry_creation::LocalOperationGeometryCreation::faceuse_offset";
const OP_FACEUSE: &str = "offset::offset_geometry_creation::faceuse_offset";
const OP_VERTEX: &str = "offset::offset_geometry_creation::vertex_offset";
const OP_UPDATE: &str = "offset::offset_geometry_creation::update_face_surface_domain";
const OP_EXTEND: &str = "offset::offset_geometry_creation::extend_trim_edges";
const OP_MATE: &str = "offset::offset_geometry_creation::mate_edges";
/// Why a mate whose second offset edge could not be replaced after the first was is refused.
const HALF_MATED: &str =
    "the second offset edge of a mated pair could not be replaced after the first was";
/// (not upstream, #34749 review) the first replacement's failure: the pair may be unchanged
/// or the first edge half replaced, so it is a defect too, said apart from the second's.
const FIRST_UNMATED: &str = "the first offset edge of a mated pair could not be replaced";
const OP_TRIM: &str = "offset::offset_geometry_creation::trim_extended_edge";
const OP_EDGEUSE: &str = "offset::offset_geometry_creation::edgeuse_offset";
const OP_EXACT_PIECE: &str = "offset::offset_geometry_creation::exact_piece";
const OP_ANALYTICS_EXACT: &str = "offset::offset_geometry_creation::make_edges_on_analytics_exact";
/// Not upstream (WR-346): the most sides a collapsed round's loop is walked for its other
/// rail; a loop longer than this is no round of two supports and has none.
const MAX_COLLAPSED_ROUND_SIDES: usize = 64;

/// (not upstream, #40370) A stretch of a curve within the tolerance of a neighbour's extended
/// surface.
struct Stretch<O> {
    /// The neighbour's offset edge use.
    neighbour: O,
    surface: O,
    domain: Extent2d,
    tol: f64,
    /// Both ends as the curve's parameter and the surface's, the same twice for a place to look
    /// beside.
    ends: [(f64, Point2); 2],
}

/// (not upstream, solidcraft#16983) An extended edge's trim interval on its curve, and
/// whether its offset is inverted: the trim point of the base edge use's start vertex
/// lies past the one of its end vertex, as the edge use runs. The two faces' offsets
/// beside the edge have crossed over it (a wall thicker than half a rib between them
/// moves each side's offset past the other's), so the edge's offset runs from its start
/// vertex's image to its end vertex's image against the base edge. Its curve is set that
/// way ([`OffsetGeometryCreation::replace_edge_curves`] with `inverted`), so that the
/// edge still ends where its neighbours' offsets do; the merge resolves the faces that
/// turned inside out with it.
#[derive(Debug, Clone)]
struct TrimmedEdge<O> {
    /// The trim interval (increasing).
    interval: Extent1d,
    /// The trim points run against the base edge use.
    inverted: bool,
    /// (not upstream) Neither end had a trim point but the drop of its vertex onto the
    /// curve: no neighbour's offset, tangent or not, reaches the curve at either end.
    unreached: bool,
    /// Material boundaries reached through a chart seam that disappears.
    periodic_ends: Vec<PeriodicBoundaryEnd<O>>,
    /// (#22792) Where `periodic_ends` is not empty: whether every far root those ends were
    /// owned by is the end of its mated far boundary at the edge's far vertex (`None`: not
    /// established at some end). Two SSI branches that each reach a mated far boundary are
    /// told apart by it: only one of them closes the loop at the edge's own far corner.
    periodic_corner: Option<bool>,
    /// (not upstream) How many of the two trim points are the base vertex dropped onto the
    /// curve because no neighbour's offset gave the curve a trim point there: an end no
    /// neighbour bounds.
    dropped: usize,
    /// (not upstream, #24625) The base vertices of those trim points.
    dropped_vertices: Vec<O>,
    /// (not upstream, solidcraft#38166) The base vertices that open into two.
    opened_vertices: Vec<O>,
    /// (not upstream, #29694) The edge runs the arc of a closed 3D curve across its seam:
    /// `interval` is `[a, b + L]` for the arc from `a` on round the seam to `b`, `L` the
    /// curve's period. It is an interval of the curves only started again inside the other
    /// arc ([`OffsetGeometryCreation::restarted_curves`]).
    across_seam: bool,
    /// (not upstream) The trim points of the base edge use's start vertex and of its end
    /// vertex, as they were found.
    ends: [f64; 2],
}

/// (solidcraft#38166) How a vertex of four faces opens into two
/// ([`OffsetGeometryCreation::opening_corner`]).
struct OpeningCorner<O> {
    /// The edge at the vertex that shares no face with the one whose new surfaces cross.
    across: O,
    /// The offset face the crossing edge ends on.
    ends_on: O,
    /// The offset of its curved face, which meets that face along the new edge.
    along: O,
}

/// (#22792) An SSI branch of [`OffsetGeometryCreation::mate_edges`] trimmed with periodic
/// ends: its curve with its two UV curves and its trim.
struct PeriodicClaim<O> {
    curve: (O, O, O),
    interval: Extent1d,
    inverted: bool,
    unreached: bool,
    dropped_vertices: Vec<O>,
    ends: Vec<PeriodicBoundaryEnd<O>>,
    /// [`TrimmedEdge::periodic_corner`].
    corner: Option<bool>,
}

/// An intersection end whose old chart seam no longer meets the intersection.
/// The end instead meets the genuine boundary beyond that seam. All handles name
/// the original B-rep; `point` is on the displaced supports.
#[derive(Debug, Clone, Copy)]
pub struct PeriodicBoundaryEnd<O> {
    /// The genuine original intersection edge use being rebuilt.
    pub edgeuse: O,
    /// Its original endpoint.
    pub vertex: O,
    /// The original same-face seam edge use to remove from this boundary.
    pub seam: O,
    /// The genuine original boundary edge use beyond the seam, on its face.
    pub across: O,
    /// The new intersection endpoint on that boundary's displaced support.
    pub point: Point3,
}

enum BoundaryRoot {
    NoCut,
    /// The support contains the whole component (a range of solutions over its interval): the
    /// smooth continuation of the component's own face beyond a tangent boundary, such as a
    /// round's extension along the cylinder it is tangent to. It bounds no part of the component.
    Contains,
    /// The root's curve parameter, its point, and its (u, v) on the boundary's displaced,
    /// extended support.
    One(f64, Point3, Point2),
    Unresolved,
}

enum PeriodicEnd<O> {
    Ordinary,
    Root(f64, Vec<PeriodicBoundaryEnd<O>>, Option<bool>),
    Unresolved,
    /// (#22792) Resolved but for the branch: the boundaries at the edge's far corner are
    /// not mated yet, so which branch they own is not known. Untrimmed, as
    /// [`PeriodicEnd::Unresolved`], until the edge is mated again after the others.
    Pending,
}

/// The most whole turns `exact_piece` moves a conic's angle by (a guard: the angles
/// are within a few turns of each other).
const MAX_EXACT_PIECE_TURNS: u32 = 1 << 16;

/// The `operation` of the [`SolidError::InvalidInput`] this module raises where upstream
/// dereferences a null pointer or a failed cast (undefined behaviour), so that a runner
/// tells it apart from a real `SM_ERR_INVALID_INPUT` status of a callee.
pub const UNDEFINED_UPSTREAM: &str =
    "offset::offset_geometry_creation (undefined behaviour upstream)";

/// On a common exact unit axis, positive-nappe cones have radial laws
/// `rho = c_i + t_i z`. Unequal signed slopes admit at most one meeting height,
/// hence one physical circle. The reach certificate supplies a regular meeting;
/// SSI pieces can only be fragments of that circle, never competing branches.
/// Failed exact axis proofs retain the refusal. This is used only on crossings
/// certified by reach, and checks the new supports' analytic classes as well.
#[allow(clippy::float_cmp)] // equality of stored coefficients is the exact hypothesis
fn unique_cone_meeting(k: &Kernel, first: &Surface, second: &Surface) -> Result<bool> {
    let mut cones = Vec::new();
    for s in [first, second] {
        let Some(label) = AnalyticSupport::of(s) else {
            return Ok(false);
        };
        let Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } = label.implicit()
        else {
            return Ok(false);
        };
        if !radius.is_finite() || !tan_angle.is_finite() {
            return Ok(false);
        }
        match AnalyticSupport::check(k, s) {
            Ok(_) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
        cones.push((origin, axis, tan_angle));
    }
    let [(o1, a1, t1), (o2, a2, t2)] = cones.as_slice() else {
        return Ok(false);
    };
    let sign = if a1 == a2 {
        1.0
    } else if *a1 == -*a2 {
        -1.0
    } else {
        return Ok(false);
    };
    if *t1 == sign * *t2 {
        return Ok(false);
    }
    let Some(norm) = exact::dot(*a1, *a1) else {
        return Ok(false);
    };
    if !exact::is_zero(&exact::sub(&norm, &[1.0])) {
        return Ok(false);
    }
    let (Some(c1), Some(c2)) = (exact::cross(*o1, *a1), exact::cross(*o2, *a1)) else {
        return Ok(false);
    };
    Ok(c1
        .iter()
        .zip(&c2)
        .all(|(x, y)| exact::is_zero(&exact::sub(x, y))))
}

/// (solidcore#3480) Whether `first` (`Some(true)`) or `second` (`Some(false)`) is a sphere
/// and the other a cylinder whose axis line holds the sphere's centre: the axis of unit
/// length exactly and `c × a = o × a` exactly (`c` the centre, `o` the cylinder's origin,
/// `a` its axis), as [`unique_cone_meeting`] shows two cones on one axis line; both new
/// supports' analytic classes checked. Such a pair meets on circles square to the axis,
/// and where they were tangent along one, the two new ones lie one on each side of it: the
/// reach marks the edge crossing only there (the old faces tangent along their axis circle
/// exactly, `reach::quadric::Radical::touching`), so the side is never taken across a
/// near-tangent edge. `None` for any other pair or a failed proof.
#[allow(clippy::float_cmp)] // a cylinder's slope is zero exactly
fn sphere_beside_cylinder(k: &Kernel, first: &Surface, second: &Surface) -> Result<Option<bool>> {
    let mut labels = Vec::new();
    for s in [first, second] {
        let Some(label) = AnalyticSupport::of(s) else {
            return Ok(None);
        };
        match AnalyticSupport::check(k, s) {
            Ok(_) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        }
        labels.push(label.implicit());
    }
    let (sphere_first, centre, origin, axis) = match labels.as_slice() {
        [Implicit::Sphere { centre, .. }, Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        }] if *tan_angle == 0.0 => (true, *centre, *origin, *axis),
        [Implicit::Cone {
            origin,
            axis,
            tan_angle,
            ..
        }, Implicit::Sphere { centre, .. }]
            if *tan_angle == 0.0 =>
        {
            (false, *centre, *origin, *axis)
        }
        _ => return Ok(None),
    };
    let Some(norm) = exact::dot(axis, axis) else {
        return Ok(None);
    };
    if !exact::is_zero(&exact::sub(&norm, &[1.0])) {
        return Ok(None);
    }
    let (Some(c), Some(o)) = (exact::cross(centre, axis), exact::cross(origin, axis)) else {
        return Ok(None);
    };
    let one_line = c
        .iter()
        .zip(&o)
        .all(|(x, y)| exact::is_zero(&exact::sub(x, y)));
    Ok(one_line.then_some(sphere_first))
}

/// When [`OffsetGeometryCreation::replace_edge_curves`]'s shortcut keeps an edge whose
/// curve's ends match the new curve's.
#[derive(Clone, Copy)]
enum KeepOld {
    /// Always (upstream).
    OnMatchingEnds,
    /// As decided by the caller (not upstream: `MateEdges`, whose new curve is the surfaces'
    /// intersection, keeps an offset edge only where it is proved on both surfaces; see
    /// [`OffsetGeometryCreation::replace_edge_curves_in`]).
    Decided(bool),
}

/// A dereference of a null pointer or a cast that fails upstream (undefined
/// behaviour): `InvalidInput` with [`UNDEFINED_UPSTREAM`] as operation.
const fn dangling(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: UNDEFINED_UPSTREAM,
        reason,
    }
}

/// The failure of `operation` for `cause`, with the cause's status (that of the site it
/// replaced: `SM_ERR`, or `SM_ERR_NULL_POINTER` for an `NER`).
#[track_caller]
fn failed(operation: &'static str, cause: OffsetFailure) -> SolidError {
    Failure::new(operation, cause).into_error()
}

/// A defect of `operation` ([`OffsetFailure::Defect`]) with `status`, the status of the site
/// it replaced (`SM_ERR`, or `SM_ERR_NULL_POINTER` for an `NER`).
#[track_caller]
fn defect(operation: &'static str, why: &'static str, status: i32) -> SolidError {
    Failure::new(operation, OffsetFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// The edge of the operation's input behind the handle `h`, where it names one (error
/// context only).
fn input_edge<O>(geometry: &impl ClassGeometry<O>, h: O) -> Option<EdgeId> {
    match geometry.topology_entity(h) {
        Some((_, EntityRef::Edge(e))) => Some(e),
        _ => None,
    }
}

/// (not upstream, solidcraft#39008) The refusal of `edgeuse`'s edge where the new surfaces of its
/// faces meet only the other way, or only at other corners ([`crosses_the_other_way`]):
/// [`OffsetFailure::FacesApart`] at the edge use's face. Nothing after a local operation's mate
/// would find the edge, so it is passed on ([`mating_result`]).
fn meets_elsewhere<O: ClassObject>(
    brep: &impl OffsetBrep<O>,
    edgeuse: O,
    operation: &'static str,
) -> Result<SolidError> {
    let face = brep
        .edgeuse_face(edgeuse)?
        .and_then(|face| brep.topology_entity(face));
    Ok(match face {
        Some((_, EntityRef::Face(face))) => failed(operation, OffsetFailure::FacesApart { face }),
        _ => failed(operation, OffsetFailure::ExtendedEdgeUntrimmed),
    })
}

/// Whether `e` is the refusal of an edge whose new faces meet nowhere near it
/// ([`OffsetFailure::FacesApart`]).
pub(super) fn is_faces_apart(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::FacesApart { .. }))
    )
}

/// The face of the caller's body behind the handle `h` has no surface (`edgeuse_offset`,
/// `SM_ERR_NULL_POINTER`): [`OffsetFailure::FaceHasNoSurface`] at the face, where the handle
/// names one ([`OffsetFailure::UnnamedFaceHasNoSurface`] where it does not).
#[track_caller]
fn face_without_surface<O>(geometry: &impl ClassGeometry<O>, h: O) -> SolidError {
    let cause = match geometry.topology_entity(h) {
        Some((_, EntityRef::Face(face))) => OffsetFailure::FaceHasNoSurface { face },
        _ => OffsetFailure::UnnamedFaceHasNoSurface,
    };
    failed(OP_EDGEUSE, cause)
}

// Why each step that fails here is the kernel's fault (`OffsetFailure::Defect`).

/// Why a curve evaluated with its first derivative has none
/// ([`make_edges_on_analytics_exact`] and the exact pieces of `mate_edges`, [`run_as`]).
const NO_TANGENT: &str = "the evaluation of the exact piece and of the edge's curve with one \
     derivative succeeded but returned no tangent, which an evaluation that succeeds returns";
/// Why the jets of `passes_through` are short.
const SHORT_JET: &str = "the evaluation of the curve to its second derivative, or of the surface \
     to its second-order jet, succeeded but returned fewer derivatives than asked for, which an \
     evaluation that succeeds returns";
/// Why the offset surface is missing ([`OffsetGeometryCreation::faceuse_offset`]).
const OFFSET_SURFACE_COLLAPSED_LATE: &str = "the offset surface's construction found the offset \
     collapses, though `offset_collapses`, asked just before with the same distance and \
     tolerance, said it does not";
/// Why a bounding edge of a vertex has no curve ([`OffsetGeometryCreation::vertex_offset`]).
const BOUNDING_EDGE_WITHOUT_CURVE: &str = "an offset edge bounding the vertex has no curve, \
     though the offset made each such edge with its curve";
/// Why an intersection's UV curve is of no B-spline kind ([`OffsetGeometryCreation::mate_edges`]).
const SSI_UV_CURVE_KIND: &str = "a UV curve of an intersection of the extended surfaces is of no \
     B-spline curve kind, though the intersection gives its UV curves as B-spline curves \
     (marched, or dropped from an exact piece)";
/// Why a matched shell-tangent rail does not span its edge.
const MATCHED_RAIL_OFF_EDGE: &str = "a rail made from the offset edge's own curve trimmed to the \
     edge's interval does not span that interval, though the edge's ends were matched to its \
     settled vertices";

/// How many points of an edge, and of the curve offered as its offset, [`bends_the_other_way`]
/// compares.
const BEND_SAMPLES: usize = 24;

/// A status upstream ignores (whatever it is, `SM_ERR_INVALID_INPUT` included), except
/// the errors that cannot be ignored here: unported callees and undefined behaviour
/// upstream ([`dangling`]).
fn ignore_soft<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput {
                operation: UNDEFINED_UPSTREAM,
                ..
            }),
        ) => Err(e),
        Err(_) => Ok(None),
    }
}

/// A trim miss can leave an edge for the later merge. A failed proof of which
/// branch to retain cannot, nor an edge whose faces meet only on another branch: preserve its
/// reason before the unmated-edge path. Nor can a
/// defect (the kernel's fault, [`SolidError::is_defect`]): it is passed on with its reason,
/// never read as an edge that does not mate.
fn mating_result<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Err(e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Offset(
                    OffsetFailure::ExactCurveUncut
                        | OffsetFailure::FacesApart { .. }
                        | OffsetFailure::TangentBranchUncertified
                        | OffsetFailure::PeriodicBranchAmbiguous
                ))
            ) || is_tangent_end_off_curve(&e)
                || half_replaced(&e)
                || e.is_defect() =>
        {
            Err(e)
        }
        r => ignore_soft(r),
    }
}

/// (#34749 review) Whether `e` is a mate whose replacement failed ([`FIRST_UNMATED`],
/// [`HALF_MATED`]): the pair may be half replaced, so no caller goes on with it, whatever the
/// class its chained cause gives it.
fn half_replaced(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::Defect { why })) if *why == FIRST_UNMATED || *why == HALF_MATED
    )
}

/// Not upstream (solidcraft#39735): whether `surfaces` are proved tangent, within `tangency`
/// radians, all along `curve` over `over`, which they have in common and whose curves in their
/// parameters are `uvs`. `false` where it is not proved, so for surfaces that cross anywhere along
/// it. Nearly all do, and show it at the middle: the proof is worked out only for those that are
/// tangent there.
fn touch_along(
    k: &Kernel,
    curve: &Curve,
    over: Extent1d,
    surfaces: [&Surface; 2],
    uvs: [&Curve; 2],
    tangency: f64,
) -> Result<bool> {
    let limit = tangency.abs().min(PI / 2.0);
    let middle = over.evaluate(0.5);
    let mut normals = [Vec3::ZERO; 2];
    for ((normal, surface), uv) in normals.iter_mut().zip(surfaces).zip(uvs) {
        let p = uv.evaluate_point(k, middle)?;
        let p = Point2::new(p.x, p.y);
        *normal = surface.evaluate_normal(k, p, Side::Right, Side::Right)?;
    }
    let [n1, n2] = normals;
    if n1.cross(n2).length() > det::sin(limit) {
        return Ok(false);
    }
    let Some(spline) = curve_b_spline(curve) else {
        return Ok(false);
    };
    let angle = seam_angle_enclosure(k, spline, over, surfaces, limit)?;
    Ok(angle.is_some_and(|angle| angle.upper <= limit))
}

/// Whether `e` is the refusal of an end beside a crossing tangent edge
/// ([`OffsetFailure::TangentEndOffCurve`]).
fn is_tangent_end_off_curve(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::TangentEndOffCurve))
    )
}

/// Whether `e` is the refusal of a tangent edge whose new faces no longer meet along it
/// ([`OffsetFailure::LooseTangentEdge`]).
fn is_loose_tangent_edge(e: &SolidError) -> bool {
    matches!(
        e.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::LooseTangentEdge { .. }))
    )
}

/// (#22792) Two corner findings together ([`TrimmedEdge::periodic_corner`]): `false` if
/// either is, `true` only if both are, else not established.
fn and_corner(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

/// `SmTArray::FindElement`.
fn contains<O: PartialEq>(list: &[O], item: &O) -> bool {
    list.iter().any(|x| x == item)
}

// ---- the data types -----------------------------------------------------------------------

/// The surf/surf intersection curves of a surface (`SmSSIData`): parallel arrays
/// of 3D curves, their UV curves on each surface, kinds and deviations.
#[derive(Debug, Clone, PartialEq)]
pub struct SsiData<O> {
    /// `m_v3DCurves`.
    pub curves_3d: Vec<O>,
    /// `m_vUVCurves1`.
    pub uv_curves1: Vec<Option<O>>,
    /// `m_vUVCurves2`.
    pub uv_curves2: Vec<Option<O>>,
    /// `m_vCurveTypes`.
    pub curve_types: Vec<TsectCurveType>,
    /// `m_vDeviations`.
    pub deviations: Vec<f64>,
}

impl<O> Default for SsiData<O> {
    fn default() -> Self {
        Self {
            curves_3d: Vec::new(),
            uv_curves1: Vec::new(),
            uv_curves2: Vec::new(),
            curve_types: Vec::new(),
            deviations: Vec::new(),
        }
    }
}

impl<O> SsiData<O> {
    /// Empties every array (the `ReSet` calls at the start of the offsets).
    pub fn reset(&mut self) {
        self.curves_3d.clear();
        self.uv_curves1.clear();
        self.uv_curves2.clear();
        self.curve_types.clear();
        self.deviations.clear();
    }
}

/// What [`OffsetGeometryCreation::vertex_offset`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct VertexOffsetGeometry<O> {
    /// `r3DTrimmingCurves`.
    pub trimming_curves: Vec<O>,
    /// `rOrients`.
    pub orients: Vec<OrientType>,
    /// `rpNewSurface`.
    pub surface: Option<O>,
}

/// What [`OffsetGeometryCreation::edgeuse_offset`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeuseOffset<O> {
    /// `rpNewSurface`.
    pub surface: Option<O>,
    /// `r3DTrimmingCurves`.
    pub trimming_curves: Vec<O>,
    /// `rTrimOrientations`.
    pub trim_orientations: Vec<OrientType>,
    /// `rSelfIntersections` (never filled: the self-intersection block is `#if 0`).
    pub self_intersections: SsiData<O>,
    /// Not upstream (`*pbOptClosingWall`, the WR-530 addendum's step walls,
    /// fork tangency-labs/smlib 5d428ae): `surface` is a step wall, which spans the gap
    /// between two edges and is never extended (as a lamina side wall).
    pub closing_wall: bool,
}

/// What [`OffsetGeometryCreation::replace_edge_curves`] returns: whether the caller
/// should delete the candidate 3D curve and UV curve (`rbDelete3DCurve`,
/// `rbDeleteUVCurve`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaceEdgeCurves {
    /// `rbDelete3DCurve`.
    pub delete_3d_curve: bool,
    /// `rbDeleteUVCurve`.
    pub delete_uv_curve: bool,
}

/// Sample the two geometry services in their original order; a no-solution closest
/// point is a successful query and does not establish a gap.
fn tangent_gap_samples<B>(
    k: &Kernel,
    brep: &mut B,
    num_samples: u64,
    tol: f64,
    mut evaluate: impl FnMut(&Kernel, &mut B, f64) -> Result<Vec3>,
    mut closest: impl FnMut(&Kernel, &mut B, Vec3) -> Result<Option<f64>>,
) -> Result<bool> {
    for i in 0..=num_samples {
        let param = (i as f64 * 1.0) / (num_samples as f64 * 1.0);
        // fork 4803d6d: a sample that cannot be evaluated shows no gap
        let Some(pnt) = ignore_soft(evaluate(k, brep, param))? else {
            continue;
        };
        // `ClosestPoint`'s status is dropped (the fork keeps it so: its `bSuccess`
        // says whether a closest point was found)
        let cp = ignore_soft(closest(k, brep, pnt))?;
        if let Some(Some(distance)) = cp {
            if distance > tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// ---- what the unit needs from the executive and the B-reps --------------------------------

/// Not upstream (tangency-labs/solidcore#3411): for each end of an offset edge use (its start,
/// then its end), whether it stands for the start and for the end of the original use it was
/// matched to. The two uses may run opposite ways. An end stands for neither where the offset
/// use is a piece of the original's offset, and for both where one vertex closes the edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MatchedEnds(pub(crate) [[bool; 2]; 2]);

impl MatchedEnds {
    /// Whether each end of the offset use, its start and then its end, is where the offset meets
    /// the original's start (`at_start`) or end: an end that stands for it. Where none does, an
    /// end that stands for neither of the original's: the offset ends there now.
    pub(crate) fn at(self, at_start: bool) -> [bool; 2] {
        let there = self
            .0
            .map(|[start, end]| if at_start { start } else { end });
        if there == [false; 2] {
            self.0.map(|ends| ends == [false; 2])
        } else {
            there
        }
    }
}

/// What this unit uses of the offset executive (`SmOffsetExecutive`, ported as
/// [`crate::offset::offset_executive::p1::OffsetExecutive`]): its stored flags, the
/// faces to shell, the relation of original edge uses to offset edge uses and its
/// extended-surface cache, over this unit's object handles `O`. The executive's owner
/// implements it on top of the ported struct, mapping handles to its typed ids. The
/// tangency tolerance is not here: upstream's executive calls back into the geometry
/// creation (`m_rGeometryCreation.GetTangencyTolDegrees()`), so this module reads its own.
///
/// # Implementing this trait
///
/// As for [`OffsetBrep`], the only implementation today is the difftest runner's (`Exec`,
/// wrapping the ported struct). An adapter keeps upstream's identities: the extension
/// cache is keyed by the base surface's identity (upstream's pointer; one key per
/// surface object, never per copy), a lookup that hits returns the cached surface's
/// handle (the runner seeds the cache with each surface mapped to itself, as the C++
/// shim seeds `m_vSurfExtSurf`, so a hit returns the base handle), and an extension made
/// on a miss is stored once and its handle returned again on later hits.
/// [`OffsetExecutive::offset_edgeuse`] follows `GetOffsetEdgeuse`'s exactly-one rule.
pub trait OffsetExecutive<O> {
    /// The closed-form section for an offset screw and a cylinder extension.
    /// The wall handle identifies its immutable extension within the operation.
    fn thread_cylinder_section(
        &mut self,
        k: &Kernel,
        (_wall_id, wall, wall_domain): (O, &Surface, &Extent2d),
        (cylinder_source, cylinder_extension, cylinder_domain): (&Surface, &Surface, &Extent2d),
        tolerance: f64,
        wall_first: bool,
    ) -> Result<Option<SurfaceIntersection>> {
        wall.offset_screw_cylinder_section(
            k,
            wall_domain,
            cylinder_source,
            cylinder_extension,
            cylinder_domain,
            tolerance,
            wall_first,
        )
    }

    /// A genuine boundary whose paired curves were successfully installed.
    fn has_mated_edgeuse(&self, original: O) -> bool {
        let _ = original;
        false
    }
    /// Records completion, rather than a traversal mark, of an edge mitre.
    fn note_mated_edgeuse(&mut self, original: O) -> Result<()> {
        let _ = original;
        Ok(())
    }
    /// Records a selected intersection end that passes an obsolete periodic seam.
    /// Candidate curves never notify this: only the installed intersection does.
    fn note_periodic_boundary_end(&mut self, event: PeriodicBoundaryEnd<O>) -> Result<()> {
        let _ = event;
        Err(SolidError::Unsupported {
            operation: OP_TRIM,
            reason: "the offset adapter cannot reconstruct a periodic boundary event",
        })
    }
    /// `GetInset`.
    fn inset(&self) -> bool;
    /// `GetExtendConvexEdges`.
    fn extend_convex_edges(&self) -> bool;
    /// `GetShellFaces`: the faces to shell rather than offset (empty without a list).
    fn shell_faces(&self) -> Vec<O>;
    /// `GetOffsetOperation() == SM_OO_LOCAL_OPERATION`: whether the executive runs a
    /// local operation (`SmBrep::LocalOperation`); `false` unless the adapter says so.
    fn is_local_operation(&self) -> bool {
        false
    }
    /// Not upstream (solidcraft#39008): whether this is a local operation in which a direction
    /// before the move and the one that corresponds to it after are never opposite, so that
    /// comparing them tells which way faces cross and edges run: no face is turned by a right
    /// angle or more.
    fn tells_directions(&self) -> bool {
        self.is_local_operation()
    }
    /// Whether a local operation replaces this original face's support.
    fn moves_face_surface(&self, face: O) -> bool {
        let _ = face;
        false
    }
    /// Not upstream (solidcraft#38616): whether a local operation runs on a body with a free edge, whose
    /// open edges end on their own turn; `false` unless the adapter says so.
    fn moves_open_sheet(&self) -> bool {
        false
    }
    /// Whether the executive has certified an exact thread move.
    fn refines_thread_corners(&self) -> bool {
        false
    }

    /// Whether a rounded thread's adjacent support charts were joined before offsetting.
    fn refines_rounded_thread_corners(&self) -> bool {
        false
    }
    /// Not upstream (solidcraft#34749): the point where the offsets of the faces around the
    /// original vertex `vertex` meet, where it was worked out before they were mated (the end of
    /// a strip's closed part, `closing_strips`); `None` unless the adapter says so.
    fn known_corner(&self, vertex: O) -> Option<Point3> {
        let _ = vertex;
        None
    }

    /// Not upstream (tangency-labs/solidcraft#36673): whether an edge of a local operation ends
    /// on the kept edge of two faces that meet within [`BLUNT_EDGE_DEG`] of tangentially;
    /// `false` unless the adapter says so.
    fn exact_blunt_ends(&self) -> bool {
        false
    }
    /// Notes that an edge was ended so; nothing unless the adapter keeps it.
    fn note_blunt_end(&mut self) {}
    /// Not upstream: whether original edge use `original`'s edge keeps its geometry in a
    /// local operation (its faces and every face at its vertices keep their surfaces):
    /// its offsets keep their faces' own curves, not mated again; `false` unless the
    /// adapter says so.
    fn keeps_edge(&self, original: O) -> bool {
        let _ = original;
        false
    }
    /// Not upstream: whether the new surfaces of a local operation cross along original
    /// edge use `original`'s edge (certified on every normal section,
    /// `reach::LocalReach::crossing`), though its faces may have been tangent in the
    /// input, or an inset shell's wall offset crosses the open face it was tangent to
    /// along that edge (`reach::opening_crossing`); `false` unless the adapter says so.
    fn crosses_at(&self, original: O) -> bool {
        let _ = original;
        false
    }
    /// Not upstream (solidcraft#38166): notes that original vertex `vertex` opens into two in
    /// a local operation, joined by a new edge
    /// (`OffsetGeometryCreation::opening_corner`); nothing unless the adapter keeps it.
    fn note_opened_corner(&mut self, vertex: O) {
        let _ = vertex;
    }
    /// Not upstream (solidcraft#16983): notes offset face `offset_face`, which has an
    /// edge whose offset is inverted (see `TrimmedEdge`); nothing unless the adapter
    /// keeps it.
    fn note_inverted_face(&mut self, offset_face: O) {
        let _ = offset_face;
    }
    /// Not upstream: notes original edge use `original`, whose mated offset reached no
    /// neighbour's offset at either end (see `TrimmedEdge::unreached`); nothing unless
    /// the adapter keeps it.
    fn note_unreached_edgeuse(&mut self, original: O) {
        let _ = original;
    }
    /// Not upstream (#24625): notes that the mated offset of original edge use `original`
    /// had for its end at original vertex `vertex` only the vertex's drop: no neighbour's
    /// offset bounds it there; nothing unless the adapter keeps it.
    fn note_dropped_end(&mut self, original: O, vertex: O) {
        let _ = (original, vertex);
    }
    /// Not upstream (solidcraft#33240): the point where the offsets of the edges at original
    /// vertex `vertex` end, worked out ahead, where a face there is taken out and the offsets
    /// that would cut them only touch them; `None` unless the adapter says so.
    fn known_end(&self, vertex: O) -> Option<Point3> {
        let _ = vertex;
        None
    }
    /// Not upstream: whether original face `face` is a face of two edges whose offset is
    /// empty, its neighbours' offsets mated across it (`empty_lens`); `false` unless the
    /// adapter says so.
    fn is_eliminated_face(&self, face: O) -> bool {
        let _ = face;
        false
    }
    /// Not upstream (#24625): whether original vertex `vertex` is an end of an edge where an
    /// open face's tangent step and another neighbour part (`open_lens::open_lens`); `false`
    /// unless the adapter says so.
    fn is_open_lens_vertex(&self, vertex: O) -> bool {
        let _ = vertex;
        false
    }
    /// Not upstream (#24992): whether original vertex `vertex` is one where a moved face's
    /// boundary touches itself and the local operation keeps it whole, the walls of both
    /// sides meeting the face's new surface at one point; `false` unless the adapter says so.
    fn is_kept_pinch(&self, vertex: O) -> bool {
        let _ = vertex;
        false
    }
    /// Not upstream (WR-346): whether any inset face's offset collapsed (a convex round
    /// thinner than the wall).
    fn has_collapsed_faces(&self) -> bool {
        false
    }
    /// Not upstream (WR-346, `IsCollapsedFace`): whether original face `face` is an
    /// inset face whose offset collapsed.
    fn is_collapsed_face(&self, face: O) -> bool {
        let _ = face;
        false
    }
    /// Not upstream: the two rails (original edges) of collapsed face `face` where it is a
    /// plane strip whose inset is empty between them (`eliminated_strip`); `None` for any
    /// other face, whose rails are its tangent edges.
    fn strip_rails(&self, face: O) -> Option<[O; 2]> {
        let _ = face;
        None
    }
    /// Not upstream (solidcraft#19904): the rail opposite original edge `edge` where it is a
    /// rail of a band that closes (`set_eliminated_bands`) or of a collapsed round whole round
    /// an axis (`pair_ring_rounds`); `None` for any other edge.
    fn band_opposite(&self, edge: O) -> Option<O> {
        let _ = edge;
        None
    }
    /// Not upstream (solidcraft#38694): whether original face `face` is left out with the last
    /// piece of a round (`offset_executive/round_end.rs`).
    fn in_round_end(&self, face: O) -> bool {
        let _ = face;
        false
    }
    /// Not upstream (solidcraft#38694): the use across from `edgeuse`, on a face left out with the
    /// last piece of a round, where a mated face has an edge there.
    fn round_end_rail(&self, edgeuse: O) -> Option<O> {
        let _ = edgeuse;
        None
    }
    /// Not upstream (solidcraft#38694): for `edgeuse`, on the last piece of a round along it, the
    /// use met on from each of its two vertices.
    fn round_end_side(&self, edgeuse: O) -> Option<[(O, O); 2]> {
        let _ = edgeuse;
        None
    }
    /// `GetOffsetEdgeuse`: the offset edge use related to `original`, only when exactly
    /// one is (`m_vEUToEU` is a many-to-many `SmRelation`; none or several give `None`).
    fn offset_edgeuse(&self, original: O) -> Option<O>;
    /// Not upstream (tangency-labs/solidcore#3411): which ends of the offset edge use of
    /// `original` ([`Self::offset_edgeuse`]) stand for which of its own; `None` where that is
    /// not known, as always unless the adapter says so.
    fn matched_ends(&self, original: O) -> Option<MatchedEnds> {
        let _ = original;
        None
    }
    /// Not upstream (WR-344 refinement, tangency-labs/solidcore#1795): `EdgeuseOffset`
    /// could not mate the offsets of `original`'s edge (`MateEdges` failed, which upstream
    /// only reports), so the merge must still intersect them. The default ignores it.
    fn note_unmated_edgeuse(&mut self, original: O) {
        let _ = original;
    }
    /// Not upstream (solidcraft#39735): whether `edge` of the original is an inside edge whose
    /// two faces' insets part, closed with a round
    /// ([`OffsetGeometryCreation::insets_part`]).
    fn is_parted(&self, edge: O) -> bool {
        let _ = edge;
        false
    }
    /// Not upstream (#22792): an end of the edge being mated reaches a material boundary
    /// through a seam that disappears, but none of the boundaries at its far corner is mated
    /// yet, so which branch is the edge's offset is not known
    /// ([`PeriodicEnd::Pending`]). The default ignores it.
    fn note_periodic_pending(&mut self) {}
    /// Whether [`Self::note_periodic_pending`] was called since the last take.
    fn take_periodic_pending(&mut self) -> bool {
        false
    }
    /// Not upstream (#22792): the edge of `original` and `other` was left unmated only
    /// because a seam end of it was pending ([`Self::note_periodic_pending`]): it is mated
    /// again once every other edge is. The default ignores it.
    fn note_pending_periodic_mate(&mut self, original: O, other: O) {
        let _ = (original, other);
    }
    /// Not upstream (#39008): the edge being mated has one branch left through a seam that
    /// disappears, since its faces cross the other way along the others, but the branch's end at the
    /// edge's far corner is not established yet. Whether it waits for that, as an edge with several
    /// such branches does ([`Self::note_pending_periodic_mate`]). The default takes the branch.
    fn waits_for_far_corner(&mut self) -> bool {
        false
    }
    /// Not upstream (#26099): in a local operation, the offset of `original`'s edge closes
    /// to the point `point`: both its trim points are there (`trim_extended_edge`), so the
    /// edge is not mated and the gap search squeezes it out. The default ignores it.
    fn note_closed_edgeuse(&mut self, original: O, point: Point3) {
        let _ = (original, point);
    }
    /// `GetCreateExtendedSurface(pBase, rUVDomainOfOffset, rpExtSurface)`: the extension
    /// of `base` cached by the executive (`m_vSurfExtSurf`), created on a miss by
    /// extending `base` exactly ruled by its face's offset reach (not upstream: upstream
    /// extends by `m_rGeometryCreation.GetOffsetDistance() * 5.0`) with
    /// [`crate::offset::offset_executive::p1::OffsetExecutive::get_create_extended_surface`],
    /// and its natural UV domain. A newly made extension is stored where `brep` resolves
    /// the returned handle; a hit returns the cached handle again.
    ///
    /// # Errors
    ///
    /// The extension's errors, and [`SolidError::InvalidInput`] for a `base` that does not
    /// resolve to a surface (upstream `NER(pBase)`).
    fn get_create_extended_surface<B: OffsetBrep<O>>(
        &mut self,
        k: &Kernel,
        brep: &mut B,
        base: O,
    ) -> Result<(O, Extent2d)>;
    /// The margin the analytic copy of `base` is extended by for the exact mate
    /// (WR-495): the one its extension
    /// ([`Self::get_create_extended_surface`]) is made with, so the copy holds every piece
    /// marched on that extension. The default is `upstream`, the fork's five offset
    /// distances (an implementation compared against it keeps it); the executive's
    /// adapter gives its face's recorded reach (not upstream).
    fn analytic_extension_margin(&self, base: O, upstream: f64) -> f64 {
        let _ = base;
        upstream
    }
    /// Not upstream: the intersection of the extended surfaces of the faces whose
    /// surfaces are `surface1` and `surface2` (in that order) that the executive worked
    /// out ahead for a mate ([`MateSsiAhead`]), taken from it. The default has none.
    fn take_mate_ssi_ahead(&mut self, surface1: O, surface2: O) -> Option<MateSsiAhead> {
        let _ = (surface1, surface2);
        None
    }
}

/// What the unit reads from and writes to the original and offset B-reps,
/// implemented by their owner on top of [`ClassGeometry`] / [`ProtoGeometry`] with
/// the ported topology functions each method names. A method returns `Ok(None)` or
/// [`SolidError::InvalidInput`] where upstream would dereference null.
///
/// # Implementing this trait
///
/// The only implementation today is the `offset.offset_geometry_creation` difftest
/// runner's (`Two` in `crates/difftest/src/units/offset_offset_geometry_creation.rs`),
/// which is compared against upstream; a library-side adapter (for
/// [`crate::offset::offset_executive::p1::OffsetExecutive`]'s `EdgeuseOffset` /
/// `VertexOffset` calls) must make the same choices where a method's upstream call has
/// side effects:
/// - For [`OffsetBrep::edge_set_curve`], a copy of the curve through
///   `topology::edge::set_curve` with `SetCurveOptions { delete_old_curve: true,
///   dbg_warn_leaks: true, call_notify: true }` and the B-rep's notification environment
///   (`topology::edge::NotifyEnv`: its topology records, attribute store and object
///   keys), then `Curve::set_owner` on the edge's new curve with the edge's key.
/// - For [`OffsetBrep::set_edge_tolerance`], `topology::edge::set_tolerance(.., true, true)`
///   (`bUpdateOnlyIfLarger`, `bCascadeToBndries`: upstream's defaults).
/// - For [`OffsetBrep::edgeuse_set_uv_trim_curve`], `topology::edgeuse::p1::set_uv_trim_curve`
///   with a new curve (or null), the given distance and `true` (delete the existing UV
///   trim curve), no drop-curve record.
/// - For [`OffsetBrep::set_vertex_point`], `topology::vertex::set_point` with the same
///   notification environment (vertex uses keyed as the B-rep's topology records).
/// - For [`OffsetBrep::insert_curve`] / [`OffsetBrep::insert_surface`], new objects get
///   handles of their own; they are never attached to topology by the store.
/// - The surfaces of faces keep their face as owner (`Surface::set_owner`), so that a
///   trimmed surface cache built on them reaches the face as upstream's does.
#[allow(clippy::too_many_arguments)]
pub trait OffsetBrep<O>: ProtoGeometry<O> {
    /// Whether this handle names a new independent support made by this operation.
    fn is_new_support(&self, _handle: O) -> bool {
        false
    }

    /// Prepares the surface cache when a numerical solve actually requests it.
    /// Backends with owning topology override this to build the real trimmed
    /// cache; the default retains the existing opaque-owner deferral.
    fn prepare_surface_solve_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCache<O>>
    where
        O: Copy + PartialEq,
    {
        let mut cache = crate::surface::surface::p1::get_surface_cache(k, surface, handle)?;
        // the solve's GetTree: a reused cache whose tree is not built builds it now
        if cache.tree().is_none() {
            cache.get_tree(k)?;
        }
        Ok(cache)
    }

    /// The state bits of the surface cache as `smsurf_GetSurfaceCache` hands it to a
    /// reader of them only, without the solve's `GetTree` (`GlobalPointSolve`'s
    /// fast-drop face test). Backends that keep face caches override this; the default
    /// is the solve's cache's.
    fn prepare_surface_state_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCacheState<O>>
    where
        O: Copy + PartialEq,
    {
        self.prepare_surface_solve_cache(k, surface, handle)?
            .state()
    }

    /// Read-only face queries after cache preparation. One service resolves all
    /// owning B-reps in this operation's object space.
    fn prepared_face_queries(&self) -> Option<&dyn FaceQueries<O>> {
        None
    }

    /// Stores a new curve and returns its handle; `None` when the store is full.
    fn insert_curve(&mut self, curve: Curve) -> Option<O>;
    /// Stores a new surface and returns its handle; `None` when the store is full.
    fn insert_surface(&mut self, surface: Surface) -> Option<O>;
    /// Mutable access to the surface behind a handle.
    fn surface_mut(&mut self, o: O) -> Option<&mut Surface>;
    /// `GetBrep()->GetTolerance()` of a topology object (`Brep::tolerance`).
    fn brep_tolerance(&self, topo: O) -> Result<f64>;
    /// `SmFaceuse::GetFace` (`topology::edgeuse::p1::faceuse_face`).
    fn faceuse_face(&self, fu: O) -> Result<Option<O>>;
    /// `SmFaceuse::GetOrientation` (`topology::edgeuse::p1::faceuse_orientation`).
    fn faceuse_orientation(&self, fu: O) -> Result<OrientType>;
    /// `SmFace::GetSurface` (`topology::face::p2::surface`).
    fn face_surface(&self, face: O) -> Result<Option<O>>;
    /// `SmFace::GetUVDomain` (`topology::face::p2::uv_domain`).
    fn face_uv_domain(&self, face: O) -> Result<Extent2d>;
    /// `SmFace::SetUVDomain` (`topology::face::p2::set_uv_domain`).
    fn set_face_uv_domain(&mut self, face: O, domain: Extent2d) -> Result<()>;
    /// `SmFace::CalculateUVDomainFromUVTrimCurves(rDomain)` with upstream's defaults
    /// (`bLimitDomain = TRUE`, no loop gaps;
    /// `topology::face::p1::calculate_uv_domain_from_uv_trim_curves`). It makes the face's
    /// UV trim curves.
    fn face_uv_domain_from_uv_trim_curves(&mut self, k: &Kernel, face: O) -> Result<Extent2d>;
    /// `SmEdge::GetCurve` (`topology::edge::curve`).
    fn edge_curve(&self, edge: O) -> Result<Option<O>>;
    /// `SmEdge::GetInterval` (`topology::edge::interval`).
    fn edge_interval(&self, edge: O) -> Result<Extent1d>;
    /// `SmEdge::SetInterval` (`topology::edge::set_interval`).
    fn set_edge_interval(&mut self, edge: O, interval: Extent1d) -> Result<()>;
    /// `SmEdge::GetTolerance` (`topology::edge::tolerance`).
    fn edge_tolerance(&self, edge: O) -> Result<f64>;
    /// `SmEdge::SetTolerance(tol)` with upstream's defaults (`topology::edge::set_tolerance`).
    fn set_edge_tolerance(&mut self, k: &Kernel, edge: O, tolerance: f64) -> Result<()>;
    /// `SmEdge::SetCurve(curve, TRUE)`, `curve->SetOwner(edge)` (`topology::edge::set_curve`,
    /// `Curve::set_owner`): the edge takes the curve (its old curve and the edge
    /// uses' UV trim curves are dropped).
    fn edge_set_curve(&mut self, k: &Kernel, edge: O, curve: O) -> Result<()>;
    /// `SmBrep::MateLaminaEdgeToSurface(pEdge, crSurface, dSurfaceExtensionFactor,
    /// dUVCurveExtensionFactor)` of the edge's B-rep (`topology::brep::p2`, with the
    /// owner's arenas and notification state).
    fn brep_mate_lamina_edge_to_surface(
        &mut self,
        k: &Kernel,
        edge: O,
        surface: O,
        surface_extension_factor: f64,
        uv_curve_extension_factor: f64,
    ) -> Result<()>;
    /// `SmBrep::ReplaceSurface(pFace, pNewSurface, bAddToDeletedList, NULL,
    /// bCreateUVTrimCurves)` of the face's B-rep (`topology::brep::p2`): the face takes
    /// the surface behind `surface`.
    fn brep_replace_surface(
        &mut self,
        k: &Kernel,
        face: O,
        surface: O,
        add_to_deleted_list: bool,
        create_uv_trim_curves: bool,
    ) -> Result<()>;
    /// `SmEdge::GetFaces` (`topology::edge::faces`).
    fn edge_faces(&self, edge: O) -> Result<Vec<O>>;
    /// `SmEdge::GetEdgeuses` (`topology::edge::edgeuses`).
    fn edge_edgeuses(&self, edge: O) -> Result<Vec<O>>;
    /// `SmEdge::IsClosed` (`topology::edge::is_closed`).
    fn edge_is_closed(&self, edge: O) -> Result<bool>;
    /// `SmVertex::GetEdges` (`topology::vertex::edges`, no face filter).
    fn vertex_edges(&self, vertex: O) -> Result<Vec<O>>;
    /// `SmFaceuse::GetShell` (`topology::edgeuse::p1::faceuse_shell`).
    fn faceuse_shell(&self, fu: O) -> Result<Option<O>>;
    /// `SmEdge::IsLamina` (`topology::edge::is_lamina`).
    fn edge_is_lamina(&self, edge: O) -> Result<bool>;
    /// `SmEdge::IsSeam(*face->GetSurface())` (`topology::edge::is_seam_of_surface`).
    fn edge_is_seam_of_face_surface(&mut self, k: &Kernel, edge: O, face: O) -> Result<bool>;
    /// `SmEdge::GetVertex` (`topology::edge::vertex`).
    fn edge_vertex(&self, edge: O) -> Result<Option<O>>;
    /// `SmEdge::GetOtherVertex` (`topology::edge::other_vertex`).
    fn edge_other_vertex(&self, edge: O, vertex: O) -> Result<Option<O>>;
    /// `SmEdge::ClosestPoint` (`query::edge::closest_point`): `None` without a
    /// solution (`rbSuccess == FALSE`).
    fn edge_closest_point(
        &self,
        k: &Kernel,
        edge: O,
        point: Point3,
    ) -> Result<Option<ClosestPoint>>;
    /// `SmEdge::CreateTrimmedNURBSCurve` (`topology::edge::create_trimmed_nurbs_curve`):
    /// the handle of the new curve, `None` when the edge's curve is not a B-spline.
    fn edge_create_trimmed_nurbs_curve(&mut self, k: &Kernel, edge: O) -> Result<Option<O>>;
    /// `SmVertex::GetPoint` (`topology::vertex::point`).
    fn vertex_point(&self, vertex: O) -> Result<Point3>;
    /// `SmVertex::GetTolerance` (`topology::vertex::tolerance`).
    fn vertex_tolerance(&self, vertex: O) -> Result<f64>;
    /// `SmVertex::SetPoint` (`topology::vertex::set_point`).
    fn set_vertex_point(&mut self, k: &Kernel, vertex: O, point: Point3) -> Result<()>;
    /// `SmVertex::IsLaminaVertex` (`topology::vertex::is_lamina_vertex`).
    fn vertex_is_lamina(&self, vertex: O) -> Result<bool>;
    /// `SmVertex::AreEdgesTangent(e1, e2, angTolDeg)` (`topology::vertex::are_edges_tangent`).
    fn vertex_are_edges_tangent(&self, vertex: O, e1: O, e2: O, ang_tol_deg: f64) -> Result<bool>;
    /// `SmEdgeuse::GetEdge` (`topology::edgeuse::p1::edge`).
    fn edgeuse_edge(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetMate` (`topology::edgeuse::p1::mate`).
    fn edgeuse_mate(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetRadial` (`topology::edgeuse::p1::radial`).
    fn edgeuse_radial(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetCWEdgeuse` (`topology::edgeuse::p1::cw_edgeuse`).
    fn edgeuse_cw(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetCCWEdgeuse` (`topology::edgeuse::p1::ccw_edgeuse`).
    fn edgeuse_ccw(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetVertexuse()->GetVertex()` (`topology::edgeuse::p1::vertexuse`,
    /// `Vertexuse::vertex`).
    fn edgeuse_vertex(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetFace` (`topology::edgeuse::p1::face`).
    fn edgeuse_face(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetFaceuse` (`topology::edgeuse::p1::faceuse`).
    fn edgeuse_faceuse(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::GetOrientation` (`topology::edgeuse::p1::orientation`), read only by
    /// the step walls (WR-530 addendum); an
    /// implementation that does not provide it fails there.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] unless implemented.
    fn edgeuse_orientation(&self, eu: O) -> Result<OrientType> {
        let _ = eu;
        Err(dangling("edge use orientation not provided"))
    }
    /// `SmEdgeuse::GetUVTrimCurve` (`topology::edgeuse::p1::uv_trim_curve`): the handle
    /// of the UV trim curve, if any.
    fn edgeuse_uv_trim_curve(&self, eu: O) -> Result<Option<O>>;
    /// `SmEdgeuse::SetUVTrimCurve(curve, maxDist, TRUE)`
    /// (`topology::edgeuse::p1::set_uv_trim_curve`, deleting the old curve). Not upstream
    /// (#18009): where `max_dist` raises the tolerance (it is below `2 * max_dist`) and `B`,
    /// the new trim's proved distance from the edge curve, is enclosed, the edge tolerance is
    /// raised to `B` where `B` is past `2 * max_dist` (the bound being the whole bisection's
    /// wherever it is above half the tolerance), and for `B` where it is below `max_dist` only
    /// if every other UV trim of the edge is enclosed within the lowered tolerance
    /// `max(tolerance, 2 * B)`; otherwise for `max_dist`, as upstream
    /// (`topology::edgeuse::p3::trim_raise_distance`). Not upstream (#24961): `extended` is given
    /// for the second face of a tangent edge whose offsets on its two faces meet at both ends. It
    /// raises the edge for `max_dist` at most where it is true (`curve` stands in, a copy of the
    /// original trim where the edge's curve did not drop onto the extended surface) and where
    /// `curve` runs past the face's present surface: a tolerance never shrinks back, and
    /// `extend_result_faces_prefix` drops a stand-in before the offset is merged. The faces it
    /// skips have none: every edge of a kept face is kept, and a closing face is no face's offset.
    fn edgeuse_set_uv_trim_curve(
        &mut self,
        k: &Kernel,
        eu: O,
        curve: Option<O>,
        max_dist: f64,
        extended: Option<bool>,
    ) -> Result<()>;
    /// `SmEdgeuse::IsTangentSector(tolDeg)` with upstream's other defaults
    /// (`topology::edgeuse::p2::is_tangent_sector`).
    fn edgeuse_is_tangent_sector(&mut self, k: &Kernel, eu: O, tol_deg: f64) -> Result<bool>;

    /// Whether the two faces across `eu` are tangent with binormals pointing to the same side
    /// (a zero-thickness knife-edge tangency, `is_tangent_sector(..., coincidence_test = true)`).
    fn edgeuse_is_coincident_tangent_sector(
        &mut self,
        _k: &Kernel,
        _eu: O,
        _tol_deg: f64,
    ) -> Result<bool> {
        Ok(false)
    }
    /// `SmEdgeuse::IsConvexRadialSector(samples)` with upstream's other defaults
    /// (`topology::edgeuse::p2::is_convex_radial_sector`).
    fn edgeuse_is_convex_radial_sector(
        &mut self,
        k: &Kernel,
        eu: O,
        num_samples: u64,
    ) -> Result<bool>;
    /// `SmEdgeuse::IsMarked(eMarkType)` (`topology::topology::Topology::is_marked`).
    fn edgeuse_is_marked(&self, k: &Kernel, eu: O, mark: MarkType) -> Result<bool>;
    /// Not upstream: `SmEdgeuse::EvaluateBinormal` at the middle of the edge's interval
    /// (`topology::edgeuse::p3::evaluate_binormal`): the unit vector across the edge,
    /// perpendicular to the face use normal, pointing into the edge use's face.
    fn edgeuse_middle_binormal(&mut self, k: &Kernel, eu: O) -> Result<Vec3>;
    /// `SmEdgeuse::NormalizedEvaluate(t, bParameterSpaceEval, rPoint, pOptFirstDeriv,
    /// bOKToMakeUVTrimCurve)` (`topology::edgeuse::p3::normalized_evaluate`): the point
    /// (`want_first_deriv` is `pOptFirstDeriv != NULL`; the derivative is not returned).
    fn edgeuse_normalized_evaluate(
        &mut self,
        k: &Kernel,
        eu: O,
        t: f64,
        parameter_space_eval: bool,
        want_first_deriv: bool,
        ok_to_make_uv_trim_curve: bool,
    ) -> Result<Point3>;
    /// `SmEdgeuse::CreateUVTrimCurve(rdMaxDist, rpUVCurve, pdMaxDeviation,
    /// pOptDropCurveFail)` (`topology::edgeuse::p3::create_uv_trim_curve`): `rdMaxDist`
    /// and the new, unattached UV curve (`want_max_deviation` / `want_drop_curve_fail`:
    /// the optional out-parameters are non-null; their values are not returned).
    fn edgeuse_create_uv_trim_curve(
        &mut self,
        k: &Kernel,
        eu: O,
        want_max_deviation: bool,
        want_drop_curve_fail: bool,
    ) -> Result<(f64, Curve)>;
}

/// The topology and owned-geometry subset used by `VertexOffset`. Keeping this
/// interface separate lets the executive borrow the real source and result arenas
/// without implementing unrelated SSI, classification or editing operations.
pub(crate) trait VertexOffsetBrep<O> {
    /// The source vertex's B-rep tolerance, not the result B-rep's tolerance.
    fn brep_tolerance(&self, vertex: O) -> Result<f64>;
    /// `SmVertex::GetPoint` in the source arena.
    fn vertex_point(&self, vertex: O) -> Result<Point3>;
    /// `SmVertex::IsLaminaVertex` in the source arena.
    fn vertex_is_lamina(&self, vertex: O) -> Result<bool>;
    /// The result edge's incident faces in native traversal order.
    fn edge_faces(&self, edge: O) -> Result<Vec<O>>;
    /// `SmEdge::IsSeam(*face->GetSurface())` in the result arena.
    fn edge_is_seam_of_face_surface(&mut self, k: &Kernel, edge: O, face: O) -> Result<bool>;
    /// The result edge's curve handle.
    fn edge_curve(&self, edge: O) -> Result<Option<O>>;
    /// The result edge's parameter interval.
    fn edge_interval(&self, edge: O) -> Result<Extent1d>;
    /// Resolves a curve without replacing its concrete kind by its B-spline part.
    fn curve(&self, curve: O) -> Result<&Curve>;
    /// Stores an owned trimming curve.
    fn insert_curve(&mut self, curve: Curve) -> Result<O>;
    /// Stores the owned cap surface.
    fn insert_surface(&mut self, surface: Surface) -> Result<O>;
}

/// Adapts the existing full backend so public callers keep using the same path.
struct OffsetVertexBrep<'a, B>(&'a mut B);

impl<O: ClassObject, B: OffsetBrep<O>> VertexOffsetBrep<O> for OffsetVertexBrep<'_, B> {
    fn brep_tolerance(&self, vertex: O) -> Result<f64> {
        self.0.brep_tolerance(vertex)
    }

    fn vertex_point(&self, vertex: O) -> Result<Point3> {
        self.0.vertex_point(vertex)
    }

    fn vertex_is_lamina(&self, vertex: O) -> Result<bool> {
        self.0.vertex_is_lamina(vertex)
    }

    fn edge_faces(&self, edge: O) -> Result<Vec<O>> {
        self.0.edge_faces(edge)
    }

    fn edge_is_seam_of_face_surface(&mut self, k: &Kernel, edge: O, face: O) -> Result<bool> {
        self.0.edge_is_seam_of_face_surface(k, edge, face)
    }

    fn edge_curve(&self, edge: O) -> Result<Option<O>> {
        self.0.edge_curve(edge)
    }

    fn edge_interval(&self, edge: O) -> Result<Extent1d> {
        self.0.edge_interval(edge)
    }

    fn curve(&self, curve: O) -> Result<&Curve> {
        curve_of(self.0, curve)
    }

    fn insert_curve(&mut self, curve: Curve) -> Result<O> {
        store_curve(self.0, curve)
    }

    fn insert_surface(&mut self, surface: Surface) -> Result<O> {
        store_surface(self.0, surface)
    }
}

/// The narrow source/owned-geometry interface needed by `FaceuseOffset`.
pub(crate) trait FaceOffsetBrep<O> {
    /// `SmFaceuse::GetOrientation` in the source arena.
    fn faceuse_orientation(&self, faceuse: O) -> Result<OrientType>;
    /// `SmFaceuse::GetFace` in the source arena.
    fn faceuse_face(&self, faceuse: O) -> Result<Option<O>>;
    /// The source face's surface, preserving its concrete kind and owner.
    fn face_surface(&self, face: O) -> Result<Option<O>>;
    /// Resolves either source geometry or newly owned offset geometry.
    fn surface(&self, surface: O) -> Result<&Surface>;
    /// Stores a newly created surface without attaching it to topology.
    fn insert_surface(&mut self, surface: Surface) -> Result<O>;
    /// Stores a newly created intersection curve without changing its kind.
    fn insert_curve(&mut self, curve: Curve) -> Result<O>;
}

struct OffsetFaceBrep<'a, B>(&'a mut B);

impl<O: ClassObject, B: OffsetBrep<O>> FaceOffsetBrep<O> for OffsetFaceBrep<'_, B> {
    fn faceuse_orientation(&self, faceuse: O) -> Result<OrientType> {
        self.0.faceuse_orientation(faceuse)
    }

    fn faceuse_face(&self, faceuse: O) -> Result<Option<O>> {
        self.0.faceuse_face(faceuse)
    }

    fn face_surface(&self, face: O) -> Result<Option<O>> {
        self.0.face_surface(face)
    }

    fn surface(&self, surface: O) -> Result<&Surface> {
        surface_of(self.0, surface)
    }

    fn insert_surface(&mut self, surface: Surface) -> Result<O> {
        store_surface(self.0, surface)
    }

    fn insert_curve(&mut self, curve: Curve) -> Result<O> {
        store_curve(self.0, curve)
    }
}

// ---- callees through the B-rep, and unported callees ----------------------------------------
//
// Each helper carries every argument of the upstream call (literals and header defaults
// included, as named parameters) plus the kernel and the B-rep / executive it is called
// on, so wiring a stub changes no call site.

/// `pEdgeuse->NormalizedEvaluate(t, bParameterSpaceEval, rPoint, pOptFirstDeriv = NULL,
/// bOKToMakeUVTrimCurve = TRUE)`: the point at the normalised parameter (every call
/// here passes `FALSE`, a 3D evaluation, and no derivative).
fn edgeuse_normalized_evaluate<O>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    eu: O,
    t: f64,
    parameter_space_eval: bool,
    want_first_deriv: bool,
    ok_to_make_uv_trim_curve: bool,
) -> Result<Point3> {
    brep.edgeuse_normalized_evaluate(
        k,
        eu,
        t,
        parameter_space_eval,
        want_first_deriv,
        ok_to_make_uv_trim_curve,
    )
}

/// Not upstream (solidcraft#36869): whether the curve `curves` (3D, and UV on each of
/// `surfaces`) over `interval`, offered as the offset of the edge of `uses`, clearly bends the
/// other way than that edge: at a point of it the two faces meet at a ridge where the edge has a
/// groove, or the reverse. An offset keeps each face's normals, so its edge bends as the edge it
/// comes from. Two faces that nearly touch can cross along two curves with both ends in common,
/// which enclose a lens: the edge's offset is one, and along the other each face is replaced by
/// the other's continuation. The ends are the same and the middles about as near, so only the
/// bend tells them apart. An angle within `sine` is no bend, and near a place where the edge's
/// own bend turns over, or past its ends, nothing is told: the edge is to bend one way at the
/// nearest of [`BEND_SAMPLES`] points and at both beside it.
fn bends_the_other_way<O: ClassObject + Copy>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    uses: [O; 2],
    curves: [O; 3],
    surfaces: [&Surface; 2],
    interval: &Extent1d,
    sine: f64,
) -> Result<bool> {
    let fraction = |i: usize| (i as f64 + 0.5) / BEND_SAMPLES as f64;
    let normal_of = |s: &Surface, uv: Point3| {
        s.evaluate_normal(k, Point2::new(uv.x, uv.y), Side::Right, Side::Right)
    };
    // the edge: its points, and at each the faces' normals and the signed sine between them
    let mut points = Vec::new();
    for i in 0..BEND_SAMPLES {
        points.push(edgeuse_normalized_evaluate(
            k,
            brep,
            uses[0],
            fraction(i),
            false,
            false,
            true,
        )?);
    }
    let along = |i: usize| -> Option<Vec3> {
        let (a, b) = (
            points.get(i.saturating_sub(1))?,
            points.get(i + 1).or_else(|| points.last())?,
        );
        (*b - *a).unitize().ok()
    };
    let mut edge = Vec::new();
    for (i, &point) in points.iter().enumerate() {
        let mut normals = [Vec3::ZERO; 2];
        for (normal, eu) in normals.iter_mut().zip(uses) {
            // (the other use may run the other way)
            let mut at = fraction(i);
            let there = edgeuse_normalized_evaluate(k, brep, eu, at, false, false, true)?;
            let back = edgeuse_normalized_evaluate(k, brep, eu, 1.0 - at, false, false, true)?;
            if distance(back, point) < distance(there, point) {
                at = 1.0 - at;
            }
            let uv = edgeuse_normalized_evaluate(k, brep, eu, at, true, false, true)?;
            let face = brep
                .edgeuse_face(eu)?
                .ok_or(dangling("edge use without face"))?;
            let surface = brep
                .face_surface(face)?
                .ok_or(dangling("face without surface"))?;
            *normal = normal_of(surface_of(brep, surface)?, uv)?;
        }
        let Some(along) = along(i) else {
            return Ok(false);
        };
        edge.push((normals, along, normals[0].cross(normals[1]).dot(along)));
    }
    let [c3, uv1, uv2] = [
        curve_of(brep, curves[0])?,
        curve_of(brep, curves[1])?,
        curve_of(brep, curves[2])?,
    ];
    for i in 0..BEND_SAMPLES {
        let t = interval.evaluate(fraction(i));
        let d = c3.evaluate(k, t, 1, false, true)?;
        let (Some(&point), Some(&tangent)) = (d.first(), d.get(1)) else {
            continue;
        };
        let Ok(tangent) = tangent.unitize() else {
            continue;
        };
        let nearest = points
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| distance(**a, point).total_cmp(&distance(**b, point)))
            .map_or(0, |(j, _)| j);
        let Some((normals, along, bend)) = edge.get(nearest) else {
            continue;
        };
        // (the offset may run on past the edge's end, and past a node there: not told either)
        let beside = nearest
            .checked_sub(1)
            .and_then(|before| edge.get(before..nearest + 2))
            .unwrap_or_default();
        if beside.is_empty() || beside.iter().any(|(_, _, b)| b * bend.signum() <= sine) {
            continue;
        }
        // (each normal and the direction the way they have on the edge)
        let faced = |n: Vec3, m: Vec3| if n.dot(m) < 0.0 { -n } else { n };
        let n1 = faced(
            normal_of(surfaces[0], uv1.evaluate_point(k, t)?)?,
            normals[0],
        );
        let n2 = faced(
            normal_of(surfaces[1], uv2.evaluate_point(k, t)?)?,
            normals[1],
        );
        if n1.cross(n2).dot(faced(tangent, *along)) * bend.signum() < -sine {
            return Ok(true);
        }
    }
    Ok(false)
}

/// (not upstream, solidcraft#39008) Where the edge of `edgeuse` has its end `point` on `uv`, and the
/// direction there in which `uv` runs on the face's surface as it stood: a tangent edge's or a
/// seam's own UV curve carried on past its span `own`, whose lift onto the new surface is the
/// edge's offset at the same parameters, so the two directions, and the two ends, correspond.
/// `None` where the span does not end at `point` within `tolerance`, or ends there twice (a closed
/// edge); no direction where the curve stands still there.
fn stood_along<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    edgeuse: O,
    uv: O,
    own: &Extent1d,
    point: Point3,
    tolerance: f64,
) -> Result<Option<(f64, Option<Vec3>)>> {
    let Some(face) = brep.edgeuse_face(edgeuse)? else {
        return Ok(None);
    };
    let Some(surface) = brep.face_surface(face)? else {
        return Ok(None);
    };
    let mut end = None;
    for (t, left) in [(own.min(), false), (own.max(), true)] {
        let d = curve_of(brep, uv)?.evaluate(k, t, 1, left, true)?;
        let &[at, slope, ..] = d.as_slice() else {
            return Ok(None);
        };
        let (here, du, dv) = surface_of(brep, surface)?.evaluate_1st_derivatives(
            k,
            Point2::new(at.x, at.y),
            left,
            left,
        )?;
        if distance(here, point) <= tolerance {
            if end.is_some() {
                return Ok(None);
            }
            end = Some((t, (du * slope.x + dv * slope.y).unitize().ok()));
        }
    }
    Ok(end)
}

/// (not upstream, solidcraft#39008) The sign that turns the natural normal of `edgeuse`'s face
/// into the normal on the side of the face the edge use lies on; `None` without a face use. An
/// offset edge use lies on the side that corresponds to its original's
/// (`OffsetExecutive::map_edgeuses`), so the two normals so turned correspond.
fn facing<O>(brep: &impl OffsetBrep<O>, edgeuse: O) -> Result<Option<f64>> {
    let Some(faceuse) = brep.edgeuse_faceuse(edgeuse)? else {
        return Ok(None);
    };
    Ok(match brep.faceuse_orientation(faceuse)? {
        OrientType::Same => Some(1.0),
        OrientType::Opposite => Some(-1.0),
        OrientType::Unknown => None,
    })
}

/// (not upstream, solidcraft#39008) The normal of `edgeuse`'s face, on the edge use's side
/// ([`facing`]), at `at` of the edge use (0 to 1) or at `1 - at`, whichever lies nearer `point`:
/// two uses of one edge may run opposite ways. `None` where there is no normal.
fn normal_beside<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    edgeuse: O,
    at: f64,
    point: Point3,
) -> Result<Option<Vec3>> {
    let Some(sign) = facing(brep, edgeuse)? else {
        return Ok(None);
    };
    let mut there = |t: f64| edgeuse_normalized_evaluate(k, brep, edgeuse, t, false, false, true);
    let at = if distance(there(1.0 - at)?, point) < distance(there(at)?, point) {
        1.0 - at
    } else {
        at
    };
    let uv = edgeuse_normalized_evaluate(k, brep, edgeuse, at, true, false, true)?;
    let Some(face) = brep.edgeuse_face(edgeuse)? else {
        return Ok(None);
    };
    let Some(surface) = brep.face_surface(face)? else {
        return Ok(None);
    };
    let normal = surface_of(brep, surface)?.evaluate_normal(
        k,
        Point2::new(uv.x, uv.y),
        Side::Right,
        Side::Right,
    );
    Ok(ignore_soft(normal)?.map(|n| n * sign))
}

/// (not upstream, solidcraft#39008) Which way the faces of the original edge `uses` cross at
/// `at` of its first use (0 to 1): `n1 x n2` of their normals there ([`normal_beside`]). It runs
/// along the edge, one way at a ridge and the other in a groove, and vanishes where the faces
/// are tangent. `None` where a normal is missing.
fn crossing_beside<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    uses: [O; 2],
    at: f64,
) -> Result<Option<Vec3>> {
    let point = edgeuse_normalized_evaluate(k, brep, uses[0], at, false, false, true)?;
    let first = normal_beside(k, brep, uses[0], at, point)?;
    let second = normal_beside(k, brep, uses[1], at, point)?;
    Ok(first.zip(second).map(|(a, b)| a.cross(b)))
}

/// (not upstream, solidcraft#39008) [`crossing_beside`] of the new surfaces of the edge's two
/// faces, at parameter `t` of a curve of their intersection whose UV curves on the extensions
/// are `uvs`: with the normals on the sides that correspond.
fn crossing_on<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    executive: &mut impl OffsetExecutive<O>,
    uses: [O; 2],
    uvs: [O; 2],
    t: f64,
) -> Result<Option<Vec3>> {
    let mut normals = [Vec3::ZERO; 2];
    for ((normal, eu), uv) in normals.iter_mut().zip(uses).zip(uvs) {
        let Some(offset) = executive.offset_edgeuse(eu) else {
            return Ok(None);
        };
        let (Some(sign), Some(face)) = (facing(brep, offset)?, brep.edgeuse_face(offset)?) else {
            return Ok(None);
        };
        let Some(surface) = brep.face_surface(face)? else {
            return Ok(None);
        };
        let (extended, _) = executive.get_create_extended_surface(k, brep, surface)?;
        let at = curve_of(brep, uv)?.evaluate_point(k, t)?;
        let n = surface_of(brep, extended)?.evaluate_normal(
            k,
            Point2::new(at.x, at.y),
            Side::Right,
            Side::Right,
        );
        let Some(n) = ignore_soft(n)? else {
            return Ok(None);
        };
        *normal = n * sign;
    }
    Ok(Some(normals[0].cross(normals[1])))
}

/// (not upstream, solidcraft#39008) What tells which way an edge runs at a corner, before a
/// move and after it.
enum Runs<O> {
    /// The crossing of its two faces: their original edge uses, and the UV curves of its offset
    /// on their new surfaces ([`crossing_on`]).
    Crossing([O; 2], [O; 2]),
    /// At a seam or a tangent edge, whose faces cross nowhere near: its own direction, as its
    /// offset is its own UV curve carried on ([`stood_along`]).
    Itself,
}

/// (not upstream, solidcraft#39008) Which way the edge of `uses` ran at its end `vertex`, the
/// end `at` (0 or 1) of its first use, and how that is read on its offset, whose UV curves are
/// `uvs`: a vector of the same sense at any point of the edge moved ([`runs_now`]). `own_span`
/// is as in `trim_extended_edge_ends`. `None` outside a local operation or where nothing tells.
#[allow(clippy::too_many_arguments)]
fn runs_at<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    executive: &impl OffsetExecutive<O>,
    uses: [Option<O>; 2],
    uvs: [Option<O>; 2],
    own_span: Option<Extent1d>,
    vertex: O,
    at: f64,
    sine: f64,
) -> Result<Option<(Vec3, Runs<O>)>> {
    let [Some(first), second] = uses else {
        return Ok(None);
    };
    if !executive.tells_directions() {
        return Ok(None);
    }
    if let (Some(second), [Some(uv), Some(other_uv)]) = (second, uvs) {
        if brep.edgeuse_radial(first)? == Some(second) {
            let crossing = crossing_beside(k, brep, [first, second], at)?;
            // (faces that touch at the corner tell nothing)
            if let Some(crossing) = crossing.filter(|c| c.length() > sine) {
                return Ok(Some((
                    crossing,
                    Runs::Crossing([first, second], [uv, other_uv]),
                )));
            }
        }
    }
    let Some(own) = own_span else {
        return Ok(None);
    };
    let edge = brep
        .edgeuse_edge(first)?
        .ok_or(dangling("edge use without edge"))?;
    let point = brep.vertex_point(vertex)?;
    let tolerance = brep.brep_tolerance(edge)?;
    for (of, uv) in uses.into_iter().zip(uvs) {
        if let (Some(of), Some(uv)) = (of, uv) {
            if let Some((_, Some(along))) = stood_along(k, brep, of, uv, &own, point, tolerance)? {
                return Ok(Some((along, Runs::Itself)));
            }
        }
    }
    Ok(None)
}

/// (not upstream, solidcraft#39008) [`runs_at`]'s vector at `t` of the edge's offset `curve`.
fn runs_now<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    executive: &mut impl OffsetExecutive<O>,
    runs: &Runs<O>,
    curve: O,
    t: f64,
) -> Result<Option<Vec3>> {
    match runs {
        Runs::Crossing(uses, uvs) => crossing_on(k, brep, executive, *uses, *uvs, t),
        Runs::Itself => {
            let d = curve_of(brep, curve)?.evaluate(k, t, 1, true, true)?;
            Ok(d.get(1).and_then(|t| t.unitize().ok()))
        }
    }
}

/// (not upstream, solidcraft#39008) Whether two measures of one crossing, each the sine of an
/// angle times a sign, are clearly of opposite signs: neither within `sine` of a contact.
fn turned_over(was: f64, now: f64, sine: f64) -> bool {
    was.abs() > sine && now.abs() > sine && (was < 0.0) != (now < 0.0)
}

/// Not upstream (solidcraft#39008): whether `curve` with its UV curves `uvs`, trimmed to
/// `interval` and offered as the offset of the edge of `uses`, is where the two new surfaces
/// cross the other way than the edge's faces do, taken in the same direction along the edge.
///
/// As the faces move, the edge moves with them, and the direction in which one passes through
/// the other can change only where the two become tangent, where the edge ends (it meets
/// another curve of the intersection there and both vanish). So a curve crossed the other way is
/// never the edge moved, however near it lies: it is where the first surface comes out of the
/// second again. Told at the middles; not told of an edge whose faces cross both ways along it,
/// or nearly touch, nor where the curve's direction along the edge is not known. Only a local
/// operation asks: in a shell or a thickening an edge may have shrunk past nothing, its offsets
/// crossing on, and the merge that follows takes such loops apart.
fn crosses_the_other_way<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    executive: &mut impl OffsetExecutive<O>,
    uses: [O; 2],
    curve: O,
    uvs: [O; 2],
    interval: &Extent1d,
    sine: f64,
) -> Result<bool> {
    if !executive.tells_directions() || brep.edgeuse_radial(uses[0])? != Some(uses[1]) {
        return Ok(false);
    }
    let edge = brep
        .edgeuse_edge(uses[0])?
        .ok_or(dangling("edge use without edge"))?;
    let base = brep
        .edge_curve(edge)?
        .ok_or(dangling("edge without curve"))?;
    let base_interval = brep.edge_interval(edge)?;
    // (the edge's own curve runs against an edge use of the opposite orientation)
    let along_use = if brep.edgeuse_orientation(uses[0])? == OrientType::Opposite {
        -1.0
    } else {
        1.0
    };
    let mut was = 0.0_f64;
    for at in [0.5, 0.25, 0.75] {
        let Some(crossing) = crossing_beside(k, brep, uses, at)? else {
            return Ok(false);
        };
        let own = if along_use < 0.0 { 1.0 - at } else { at };
        let d = curve_of(brep, base)?.evaluate(k, base_interval.evaluate(own), 1, true, true)?;
        let Some(Ok(tangent)) = d.get(1).map(|t| t.unitize()) else {
            return Ok(false);
        };
        let here = crossing.dot(tangent) * along_use;
        if here.abs() <= sine || here * was < 0.0 {
            return Ok(false);
        }
        if was == 0.0 {
            was = here;
        }
    }
    let middle = interval.evaluate(0.5);
    let tangent_at = |brep: &_, h: O, t: f64| -> Result<Option<Vec3>> {
        let d = curve_of(brep, h)?.evaluate(k, t, 1, true, true)?;
        Ok(d.get(1).and_then(|t| t.unitize().ok()))
    };
    let (Some(old), Some(new)) = (
        tangent_at(brep, base, base_interval.evaluate(0.5))?,
        tangent_at(brep, curve, middle)?,
    ) else {
        return Ok(false);
    };
    // the direction of the curve along the edge: round a closed edge, by the area it goes round
    let along = if brep.edge_is_closed(edge)? {
        let a = closed_curve_signed_area(k, curve_of(brep, base)?, &base_interval)?;
        let b = closed_curve_signed_area(k, curve_of(brep, curve)?, interval)?;
        match (a.unitize(), b.unitize()) {
            (Ok(a), Ok(b)) => a.dot(b),
            _ => return Ok(false),
        }
    } else {
        old.dot(new)
    };
    if along.abs() <= sine {
        return Ok(false);
    }
    let Some(crossing) = crossing_on(k, brep, executive, uses, uvs, middle)? else {
        return Ok(false);
    };
    let now = crossing.dot(new) * along.signum() * along_use;
    Ok(turned_over(was, now, sine))
}

/// `pEdgeuse->CreateUVTrimCurve(rdMaxDist, rpUVCurve, pdMaxDeviation = NULL,
/// pOptDropCurveFail = NULL)`: the largest distance and the new UV curve (stored, not
/// attached to the edge use: upstream's caller owns it).
fn edgeuse_create_uv_trim_curve<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    eu: O,
    want_max_deviation: bool,
    want_drop_curve_fail: bool,
) -> Result<(f64, O)> {
    let (max_dist, curve) =
        brep.edgeuse_create_uv_trim_curve(k, eu, want_max_deviation, want_drop_curve_fail)?;
    Ok((max_dist, store_curve(brep, curve)?))
}

/// `pEdge->GetBrep()->MateLaminaEdgeToSurface(pEdge, crSurface, dTolMult = 1.5,
/// dMaxTolMult = 10.0)` (both values passed explicitly upstream).
fn brep_mate_lamina_edge_to_surface<O>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    edge: O,
    surface: O,
    tol_mult: f64,
    max_tol_mult: f64,
) -> Result<()> {
    brep.brep_mate_lamina_edge_to_surface(k, edge, surface, tol_mult, max_tol_mult)
}

/// `pFace->GetBrep()->ReplaceSurface(pFace, pNewSurface, bAddToDeleteSurfaceList = FALSE,
/// rOptModifiedFaces = NULL, bOptCreateUVTrimCurves = TRUE)`.
fn brep_replace_surface<O>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    face: O,
    surface: O,
    add_to_delete_surface_list: bool,
    want_modified_faces: bool,
    create_uv_trim_curves: bool,
) -> Result<()> {
    // rOptModifiedFaces = NULL: the modified faces are not wanted
    let _ = want_modified_faces;
    brep.brep_replace_surface(
        k,
        face,
        surface,
        add_to_delete_surface_list,
        create_uv_trim_curves,
    )
}

/// `SmSurface::GlobalCurveIntersect(domain, curve, interval, tol, solutions)` of the
/// surface and curve behind the handles (unit `surface.surface_p8`).
struct OffsetSurfaceSolveContext<'a, B>(&'a mut B);

impl<O: ClassObject, B: OffsetBrep<O>> SurfaceSolveContext<O> for OffsetSurfaceSolveContext<'_, B> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCache<O>> {
        self.0.prepare_surface_solve_cache(k, surface, handle)
    }

    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCacheState<O>> {
        self.0.prepare_surface_state_cache(k, surface, handle)
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<O>> {
        self.0.prepared_face_queries()
    }
}

fn surface_global_curve_intersect<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &mut impl OffsetBrep<O>,
    surface: O,
    domain: &Extent2d,
    curve: O,
    interval: &Extent1d,
    tol: f64,
) -> Result<SolutionArray<O>> {
    let c = curve_of(geometry, curve)?.clone_for_evaluation()?;
    let source = surface_of(geometry, surface)?;
    let s = source.clone_for_evaluation()?;

    if geometry.is_new_support(surface)
        && s.owner().is_none()
        && s.face()?.is_none()
        && !s.has_trim_cache()
        && !s.trim_cache_in_use()
        && source
            .procedural_sweep()
            .is_some_and(|sweep| sweep.definition().normal_offset_source().is_some())
        && !c.is_degenerate(k, EFF_ZERO, Some(interval))?
    {
        if let Some(result) = net_cells::solve(
            k,
            source,
            &c,
            *domain,
            *interval,
            tol,
            [Some(curve), Some(surface)],
        )? {
            return Ok(result);
        }
    }
    // `GlobalCurveIntersect` reaches the surface's cache through
    // `smsurf_GetSurfaceCache` where it needs it: its degenerate-curve point solve and
    // coincidence check read the cache before its `GetTree` (the fast-drop face test
    // sees an unbuilt cache's state bits), so each step asks the context
    s.global_curve_intersect_with_context(
        k,
        [Some(curve), Some(surface)],
        None,
        &mut OffsetSurfaceSolveContext(geometry),
        domain,
        &c,
        interval,
        tol,
    )
}

/// Approximates a trimmed UV curve on a temporary offset surface, as
/// `SmCrvOnSurf::ApproximateCurve` in `EdgeuseOffset`. The opposite rail supplies
/// the breaks when present; otherwise the UV curve supplies them. Both temporary
/// curves stay owned here rather than being inserted into the caller's store.
fn offset_surface_rail<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    surface: O,
    uv_curve: Curve,
    signed_distance: f64,
    owns_surface: bool,
    knots_source: Option<&BSplineCurve>,
    tol: f64,
    approximation: ApproximateCurveFlags,
) -> Result<BSplineCurve> {
    let base = surface_of(geometry, surface)?.clone_for_evaluation()?;
    let offset = OffsetSurface::new(k, signed_distance, base, owns_surface, OFFSET_SS_UNKNOWN)?;
    let mut rail = crate::curve::crv_on_surf::CrvOnSurf::new(
        k,
        uv_curve,
        Surface::new(SurfaceKind::OffsetSurface(offset)),
        None,
        0,
    )?;
    let knots = match knots_source {
        Some(curve) => curve.knots(None)?.0,
        None => rail.uv_curve().knots(k, None)?.0,
    };
    // SmCrvOnSurf::ApproximateCurve explicitly ignores these two flags upstream.
    let _ = (
        approximation.create_analytics,
        approximation.just_copy_b_splines,
    );
    rail.approximate_curve(k, &knots, tol, approximation.match_parameterization)
        .map(|(curve, _)| curve)
}

/// The three trailing flags of `SmCurve::ApproximateCurve(.., bOptCreateAnalytics,
/// bOptMatchParameterization, bJustCopyBSplines)`.
#[derive(Debug, Clone, Copy)]
struct ApproximateCurveFlags {
    /// `bOptCreateAnalytics`.
    create_analytics: bool,
    /// `bOptMatchParameterization`.
    match_parameterization: bool,
    /// `bJustCopyBSplines`.
    just_copy_b_splines: bool,
}

/// `SmCircularCrossSectionFSG sFSG(bApproximateArcs = FALSE, dTolPercentRadius = 0.05,
/// bMirror = FALSE, bComplement = FALSE)` then `sFSG.CreateSurfaceFromCurves(ctx,
/// *pCenterLine, *pRail1, *pRail2, tol, bNeedG1Continuity = FALSE, NULL, NULL, NULL, NULL,
/// pNewSurface)`; the four NULLs are the optional surfaces and UV curves of the rails
/// (`blend.fillet_standard_solver_p1`'s generator takes none). The curves are non-const
/// upstream, so they are `&mut`; the centre line is passed as the curve itself, so its
/// virtuals dispatch on its kind (`rCenterLine` binds the `SmBSplineCurve` kinds).
fn circular_cross_section_surface(
    k: &Kernel,
    fsg: CircularCrossSectionFsg,
    center_line: &mut Curve,
    rail1: &mut BSplineCurve,
    rail2: &mut BSplineCurve,
    tol: f64,
    need_g1_continuity: bool,
) -> Result<BSplineSurface> {
    fsg.create_surface_from_curves(k, center_line, rail1, rail2, tol, need_g1_continuity)
}

// ---- helpers over handles -------------------------------------------------------------------

/// `SM_CAST_PTR(SmBSplineCurve, curve)` on the curve behind `h`: `None` when the cast
/// fails (the curve is not an `SmBSplineCurve` kind); otherwise the curve itself, whose
/// methods dispatch on its real kind (a line, a conic or a B-spline), as the virtual
/// calls through the `SmBSplineCurve *` do upstream.
fn b_spline_kind_of<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    h: O,
) -> Result<Option<&Curve>> {
    let c = curve_of(geometry, h)?;
    Ok(is_b_spline_kind(c).then_some(c))
}

/// The same cast through the vertex-only backend; concrete curve kinds stay intact.
fn vertex_b_spline_kind_of<O>(geometry: &impl VertexOffsetBrep<O>, h: O) -> Result<Option<&Curve>> {
    let c = geometry.curve(h)?;
    Ok(is_b_spline_kind(c).then_some(c))
}

/// Whether `SM_CAST_PTR(SmBSplineCurve, c)` succeeds: `c` is an `SmBSplineCurve` or one
/// of its derived kinds (line, ellipse, hyperbola, parabola).
fn is_b_spline_kind(c: &Curve) -> bool {
    matches!(
        c.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

/// The B-spline data of the curve behind `h` as a plain B-spline curve
/// ([`b_spline_part`]): `None` when it is not an `SmBSplineCurve` kind.
fn b_spline_of<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    h: O,
) -> Result<Option<BSplineCurve>> {
    b_spline_part(curve_of(geometry, h)?)
}

/// `SmBSplineCurve::Copy(crContext, SmBSplineCurve*&)`, the non-virtual overload a
/// call on an `SmBSplineCurve*` binds: `new SmBSplineCurve(*this)`, a plain B-spline
/// copy of the curve's B-spline part whatever its kind (an `SmLine` or conic loses
/// its analytic data; a NURB that is not made yet stays unmade, as the copy
/// constructor copies only an existing one). A curve that is not an `SmBSplineCurve`
/// cannot be behind such a pointer.
fn b_spline_overload_copy(c: &Curve) -> Result<Curve> {
    Ok(Curve::from(match c.kind() {
        CurveKind::BSpline(b) => b.clone(),
        CurveKind::Line(l) => l.base.clone(),
        CurveKind::Ellipse(e) => e.base().clone(),
        CurveKind::Hyperbola(h) => h.base().clone(),
        CurveKind::Parabola(p) => p.base().clone(),
        _ => return Err(dangling("UV trim curve is not a B-spline curve")),
    }))
}

/// Not upstream (#17514): `extended`, an extended UV curve of an edge use on `surface`,
/// moved onto the side of the edge's other use on the same surface, `this` and `other`
/// being the two uses' own UV trim curves: by the step from the middle of `this` to the
/// middle of `other`. Where the two run over one edge, their middles are one point of it:
/// across a seam the step is the surface's period, and along the edge it is nought. The
/// control points move as points, a 2D curve staying 2D (`CPoint::translate`), so the
/// result keeps `extended`'s parameters.
///
/// `None` where the step does not carry `this` onto the same points of `surface` (at its
/// two ends and its middle, within `tol`): the two curves then do not run over one edge
/// (a pole's row and a meridian of a sphere), the moved curve would lie elsewhere, and
/// the caller drops the lifted curve as upstream does.
///
/// # Errors
///
/// Those of the evaluations; `SM_ERR` without a NURB.
fn same_surface_twin(
    extended: &BSplineCurve,
    this: &Curve,
    other: &Curve,
    surface: &Surface,
    tol: f64,
    k: &Kernel,
) -> Result<Option<Curve>> {
    let this_ivl = this.natural_interval();
    let this_mid = this.evaluate_point(k, this_ivl.evaluate(0.5))?;
    let other_mid = other.evaluate_point(k, other.natural_interval().evaluate(0.5))?;
    let step = other_mid - this_mid;
    for t in [this_ivl.min(), this_ivl.evaluate(0.5), this_ivl.max()] {
        let p = this.evaluate_point(k, t)?;
        let here = surface.evaluate_point(k, Point2::new(p.x, p.y))?;
        let moved = p + step;
        let there = surface.evaluate_point(k, Point2::new(moved.x, moved.y))?;
        if (there - here).length() > tol {
            return Ok(None);
        }
    }
    let mut twin = extended.copy();
    for pw in twin.get_or_create_gw_nurb()?.cpts_mut() {
        *pw = pw.translate(step);
    }
    Ok(Some(Curve::from(twin)))
}

/// `new SmBSplineCurve(*pCurve)`, or the `SmBSplineCurve` data a static B-spline
/// routine reads: a plain B-spline copy of the NURB part of an `SmBSplineCurve` kind
/// (a line's NURB is made when it has none); `None` for the other kinds. Only for the
/// sites where upstream copies or reads the base object, never for the virtual calls.
fn b_spline_part(c: &Curve) -> Result<Option<BSplineCurve>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Some(b.clone()),
        CurveKind::Line(l) => Some(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Some(e.base().clone()),
        CurveKind::Hyperbola(h) => Some(h.base().clone()),
        CurveKind::Parabola(p) => Some(p.base().clone()),
        _ => None,
    })
}

/// Like [`b_spline_part`], materialising the rational NURB on a clone when an analytic
/// conic (`Ellipse`, `Hyperbola`, `Parabola`) has cleared its lazy NURB (e.g. after
/// [`Curve::trim`]).
pub(crate) fn b_spline_with_nurb(k: &Kernel, c: &Curve) -> Result<Option<BSplineCurve>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Some(b.clone()),
        CurveKind::Line(l) => Some(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) if e.base().gw_nurb().is_none() => {
            let mut made = e.clone();
            made.make_nurb(k)?;
            Some(made.base().clone())
        }
        CurveKind::Ellipse(e) => Some(e.base().clone()),
        CurveKind::Hyperbola(h) if h.base().gw_nurb().is_none() => {
            let mut made = h.clone();
            made.make_nurb(None)?;
            Some(made.base().clone())
        }
        CurveKind::Hyperbola(h) => Some(h.base().clone()),
        CurveKind::Parabola(p) if p.base().gw_nurb().is_none() => {
            let mut made = p.clone();
            made.make_nurb(None)?;
            Some(made.base().clone())
        }
        CurveKind::Parabola(p) => Some(p.base().clone()),
        _ => None,
    })
}

/// The NURB part of an `SmBSplineCurve` kind, in place: the static
/// `SmBSplineCurve::MakeCurvesCompatible` edits the NURB of whatever kind it is given
/// (a line's NURB is made first when it has none); `None` for the other kinds.
fn b_spline_part_mut(c: &mut Curve) -> Result<Option<&mut BSplineCurve>> {
    Ok(match c.kind_mut() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => {
            let made = match l.base_with_nurb()? {
                std::borrow::Cow::Owned(b) => Some(b),
                std::borrow::Cow::Borrowed(_) => None,
            };
            if let Some(b) = made {
                *l.base_mut() = b;
            }
            Some(l.base_mut())
        }
        CurveKind::Ellipse(e) => Some(e.base_mut()),
        CurveKind::Hyperbola(h) => Some(h.base_mut()),
        CurveKind::Parabola(p) => Some(p.base_mut()),
        _ => None,
    })
}

/// The curve behind `h` (a dereference upstream).
fn curve_of<O: ClassObject>(geometry: &impl ClassGeometry<O>, h: O) -> Result<&Curve> {
    geometry
        .curve(h)
        .ok_or(dangling("curve handle cannot be resolved"))
}

/// The other parameter of the point at `t` on `curve` when the curve is closed
/// ([`Curve::is_closed`] within `tol`) and the point is its seam (within `tol` of the end of
/// the curve's interval nearer `t`): the other end. `None` for an open curve or a point off
/// the seam, which have one parameter only.
///
/// # Errors
///
/// Those of [`Curve::is_closed`] and of the two evaluations.
fn seam_twin(k: &Kernel, curve: &Curve, t: f64, tol: f64) -> Result<Option<f64>> {
    let ivl = curve.natural_interval();
    if !curve.is_closed(k, &ivl, tol)? {
        return Ok(None);
    }
    let (near, far) = if t - ivl.min() <= ivl.max() - t {
        (ivl.min(), ivl.max())
    } else {
        (ivl.max(), ivl.min())
    };
    let on_seam = distance(curve.evaluate_point(k, t)?, curve.evaluate_point(k, near)?) <= tol;
    Ok(on_seam.then_some(far))
}

/// Not upstream: the candidates left of `passages` (parameters of `curve`: the solutions
/// of the vertex image `image` solved onto it) once the image counts once. The curve
/// passes the image where a solution lies within `same_tol` of it. A curve that is an
/// arc continued ten of its lengths each way (`ExtendTrimEdges`) runs round its circle
/// more than once, five times for a quarter circle, so it passes the image on every
/// turn. Those passages lie equally near `base_point`, the base vertex, but for
/// rounding, which then decided the one the search took; and an end taken on another
/// turn than the edge's other end gives the edge the rest of the circle, or the circle
/// several times over. Where the solution nearest the base vertex (the search's choice)
/// is a passage of the image, only the passage nearest `middle` along the curve stays:
/// `middle` is where the edge's middle drops onto the curve ([`middle_passage`]), and an
/// open edge's end is nearer its own middle than the same end a turn on. Both ends are
/// then taken on the middle's turn. Solutions that are no passage of the image (the
/// nearest points of a curve that misses it) stay as they are, and so do all of them
/// where the nearest the base vertex is one of those.
///
/// Returns the indices kept, in order; none for no solution.
///
/// # Errors
///
/// Those of the evaluations.
fn passages_on_one_turn(
    k: &Kernel,
    curve: &Curve,
    passages: &[f64],
    image: Point3,
    base_point: Point3,
    middle: f64,
    same_tol: f64,
) -> Result<Vec<usize>> {
    // which solutions are passages of the image, the one nearest the base vertex, and of
    // the passages the one nearest the edge's middle along the curve
    let mut at_image = Vec::new();
    let mut nearest: Option<(f64, bool)> = None;
    let mut on_turn: Option<(f64, usize)> = None;
    for (index, &t) in passages.iter().enumerate() {
        let point = curve.evaluate_point(k, t)?;
        let passes = distance(point, image) <= same_tol;
        at_image.push(passes);
        let off = distance(point, base_point);
        if nearest.is_none_or(|(least, _)| off < least) {
            nearest = Some((off, passes));
        }
        let away = (t - middle).abs();
        if passes && on_turn.is_none_or(|(least, _)| away < least) {
            on_turn = Some((away, index));
        }
    }
    let taken_is_passage = nearest.is_some_and(|(_, passes)| passes);
    let mut kept = Vec::new();
    for (index, &passes) in at_image.iter().enumerate() {
        if !(taken_is_passage && passes) || on_turn.is_some_and(|(_, at)| at == index) {
            kept.push(index);
        }
    }
    Ok(kept)
}

/// Not upstream: of `drops` (parameters of `curve`: the solutions of the point `middle`
/// dropped onto it), the parameter that stands for the edge's middle in
/// [`passages_on_one_turn`]. The nearest solution is the drop; a curve that runs round
/// more than once passes the drop's point on every turn (the solutions within
/// `same_tol` of it), and the one taken is the passage farthest from both ends of the
/// curve, nearest the middle of its interval: a turn cut short by an end of the curve
/// would lack one of the edge's ends. `ExtendTrimEdges` continues an edge as far each
/// way, so that passage is on the turn the edge itself is on. `None` without a solution.
///
/// # Errors
///
/// Those of the evaluations.
fn middle_passage(
    k: &Kernel,
    curve: &Curve,
    drops: &[f64],
    middle: Point3,
    same_tol: f64,
) -> Result<Option<f64>> {
    let mut points = Vec::new();
    let mut nearest: Option<(f64, Point3)> = None;
    for &t in drops {
        let point = curve.evaluate_point(k, t)?;
        points.push(point);
        let off = distance(point, middle);
        if nearest.is_none_or(|(least, _)| off < least) {
            nearest = Some((off, point));
        }
    }
    let Some((_, drop)) = nearest else {
        return Ok(None);
    };
    let centre = curve.natural_interval().evaluate(0.5);
    let mut taken: Option<(f64, f64)> = None;
    for (&t, &point) in drops.iter().zip(&points) {
        let away = (t - centre).abs();
        if distance(point, drop) <= same_tol && taken.is_none_or(|(least, _)| away < least) {
            taken = Some((away, t));
        }
    }
    Ok(taken.map(|(_, t)| t))
}

/// How close, relative to itself, [`way_along`] measures: what it decides between is a way of less than
/// half a turn and one of more, or the two cuts of one plane, so a thousandth is ample.
const WAY_ACCURACY: f64 = 1e-3;

/// How long `curve` is from its parameter `from` to `to`, whichever comes first.
///
/// # Errors
///
/// Those of [`Curve::length`].
fn way_along(k: &Kernel, curve: &Curve, from: f64, to: f64) -> Result<f64> {
    if from == to {
        return Ok(0.0);
    }
    let between = Extent1d::from_min_max(smos_min(from, to), smos_max(from, to));
    curve.length(k, &between, WAY_ACCURACY)
}

/// Not upstream (solidcraft#38616): where `curve` passes its point at `t`, a candidate for the end of
/// an open edge that it continues, on the edge's own turn: of every parameter where it passes the point,
/// within `same_tol`, the one nearest `own_end` along the curve. The edge itself runs over `own` and ends
/// at `own_end`. The point stays as it is; only the turn changes, and a `t` already on the edge's own
/// turn comes back as given, to the last digit: the solve's own rounding is no other turn.
///
/// A neighbour's surface cuts a continued circle once on every turn ([`passages_on_one_turn`] says why
/// it has several), at one point but for rounding. The solver gives all of those cuts, some or one of
/// them, as it takes them for one point, and the search, which goes by the distance from the base
/// vertex, took any it was given. With the two ends on different turns the edge came back as the rest of
/// its circle, or the circle several times over. So the passage wanted is solved for, not chosen from
/// the candidates.
///
/// On a circle the nearest is the edge's own. The cut that ends the edge moves with a face, parallel
/// to itself, and a plane's cut across a circle runs from the point where the plane first touches to
/// the one opposite, half of it round at the most, where the edge would have closed or come all the way
/// round. So an end moves by less than half a turn, and every other passage of the same point, whole
/// turns on, is more than half a turn away.
///
/// The curve is searched from `own_end` outwards, a piece as long as the edge each way at a time. An
/// open edge is shorter than a turn, so a point no farther than half the edge from its end is on its
/// own turn already, and no passage in a piece farther out is nearer than one found.
///
/// # Errors
///
/// Those of the evaluations, of the point solves and of [`way_along`].
fn on_own_turn(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    own: &Extent1d,
    own_end: f64,
    same_tol: f64,
) -> Result<f64> {
    let away = (t - own_end).abs();
    if away <= 0.5 * own.length() {
        return Ok(t);
    }
    let point = curve.evaluate_point(k, t)?;
    let whole = curve.natural_interval();
    // (an edge is continued by ten of its lengths each way, 21 in all; where a curve is longer than
    // that beside its edge, in no more than 64 pieces)
    let step = smos_max(own.length(), whole.length() / 64.0);
    if step <= 0.0 {
        return Ok(t);
    }
    let options = GlobalPointSolveOptions::<NoObject>::default();
    // (past the candidate itself there is nothing nearer)
    let mut from = 0.0;
    while from < away {
        let to = from + step;
        let mut found: Vec<f64> = Vec::new();
        for (low, high) in [
            (own_end + from, own_end + to),
            (own_end - to, own_end - from),
        ] {
            let (low, high) = (smos_max(low, whole.min()), smos_min(high, whole.max()));
            if low >= high {
                continue;
            }
            let feet = curve.global_point_solve(
                k,
                &Extent1d::from_min_max(low, high),
                SolverOperation::Minimize,
                point,
                same_tol,
                SolutionRequested::All,
                &options,
            )?;
            for foot in feet.as_slice() {
                let at = foot.start.param(0)?;
                if distance(curve.evaluate_point(k, at)?, point) <= same_tol {
                    found.push(at);
                }
            }
        }
        let mut nearest: Option<(f64, f64)> = None;
        for at in found {
            let way = way_along(k, curve, own_end, at)?;
            if nearest.is_none_or(|(least, _)| way < least) {
                nearest = Some((way, at));
            }
        }
        if let Some((_, at)) = nearest {
            // (the candidate itself, found again: no turn lies between the two)
            let itself = way_along(k, curve, at, t)? <= 2.0 * same_tol;
            return Ok(if itself { t } else { at });
        }
        from = to;
    }
    Ok(t)
}

/// Not upstream (WR-673, #2174): whether the point of `curve` at `t` is the first trim
/// point (at `t_first`) again, reached round a closed curve: the curve is closed over
/// its natural interval, and over the span from `t_first` to `t` its ends lie within
/// `tol` of each other while its middle does not (`SmCurve::IsClosed` on that span),
/// so the span runs round the curve back to its start. A short open edge whose second
/// point lies within `tol` of its first is no such span (its middle is near both ends,
/// or the curve is not closed): that point stays a candidate.
///
/// Such a span leaves out only a short arc across the curve's seam, between its ends.
/// Where the edge's own two ends lie within `tol` of each other (`ends_apart` false),
/// that short arc is where the edge runs, the mirror of a short span on one side of the
/// seam, and the point at `t` is a real second point, however near the first: only the
/// first point's own other parameter is passed over, the span then the whole natural
/// interval (the arc across the seam has no parameter length, [`are_same`], as a
/// candidate at `t_first` itself has none). Where the edge's ends are apart, its two
/// trim points cannot be one point, and every such span is the first point again.
///
/// # Errors
///
/// Those of [`Curve::is_closed`] and [`is_closed_base`].
pub fn is_first_point_again(
    k: &Kernel,
    curve: &Curve,
    t_first: f64,
    t: f64,
    tol: f64,
    ends_apart: bool,
) -> Result<bool> {
    let natural = curve.natural_interval();
    if !curve.is_closed(k, &natural, tol)? {
        return Ok(false);
    }
    let span = Extent1d::from_min_max(smos_min(t_first, t), smos_max(t_first, t));
    if !ends_apart && !are_same(span.length(), natural.length()) {
        return Ok(false);
    }
    is_closed_base(k, curve, &span, tol)
}

/// (#32275) Whether the candidate at `t` is the first trim point, at `t_first`, again though
/// the parameters are not the same ([`are_same`]): the piece of `curve` between them is a point
/// while the curve is not, both by [`Curve::is_degenerate`] at the scaled zero of the two
/// points' coordinates, `SM_EFF_ZERO * (1 + max |coord|)`. That is the rule [`are_same`] applies
/// to parameters, applied to the piece in space, and the kernel's own test of a point curve.
///
/// Far from the origin the solutions give an open edge's first trim point again a rounding of
/// the coordinates along its curve: the top of a 0.3 block at (100000, -200000, 50000), drafted
/// until it closes to a point, has each edge cut by both its neighbours at the apex at
/// parameters 7e-12 to 3.7e-11 past the first, over [`are_same`]'s 1e-12, on a line whose piece
/// between them is far shorter than the scaled zero there, 2e-7. Taken as the second end, the
/// edge was kept with no length instead of closing to the apex (#30176). A real second end
/// further off than the scaled zero stays a candidate, however short (WR-673). On a curve that
/// is itself a point every piece is a point and says nothing about where the edge ends: the
/// parameter test stays (`gen0051` of the offset geometry creation goldens, a 3D curve whose
/// every point is (0, 0, 5), trimmed from 0 to 22.96 of 0 to 30.61).
///
/// # Errors
///
/// Those of [`Curve::evaluate_point`] and [`Curve::is_degenerate`].
fn is_first_trim_point(k: &Kernel, curve: &Curve, t_first: f64, t: f64) -> Result<bool> {
    let first = curve.evaluate_point(k, t_first)?;
    let point = curve.evaluate_point(k, t)?;
    let zero = scaled_zero2(&first, &point);
    // (ends further apart than the scaled zero: no point, as is_degenerate would also say)
    if distance(first, point) > zero {
        return Ok(false);
    }
    let piece = Extent1d::from_min_max(smos_min(t_first, t), smos_max(t_first, t));
    Ok(curve.is_degenerate(k, zero, Some(&piece))? && !curve.is_degenerate(k, zero, None)?)
}

/// (not upstream, #29694) The closed B-spline `curve` started again at `start` inside its
/// natural interval `[a, b]`: its piece over `[start, b]` joined by its piece over
/// `[a, start]`, so that it runs over `[start, start + b - a]` and a parameter `t` of the
/// curve below `start` is `t + b - a` of it, at the same point. `None` when `start` is not
/// inside `[a, b]`, the pieces are not end to end (an open curve, or a UV curve closed only
/// round a periodic surface), or the joined interval is not that one.
///
/// # Errors
///
/// Those of the trims.
fn restarted_b_spline(k: &Kernel, curve: BSplineCurve, start: f64) -> Result<Option<BSplineCurve>> {
    let ivl = curve.natural_interval();
    if !(ivl.min() < start && start < ivl.max()) {
        return Ok(None);
    }
    let (mut after, mut before) = (curve.clone(), curve);
    after.trim(
        k,
        &mut Extent1d::from_raw(start, ivl.max()),
        TrimMode::Silent,
    )?;
    before.trim(
        k,
        &mut Extent1d::from_raw(ivl.min(), start),
        TrimMode::Silent,
    )?;
    let Ok(joined) = BSplineCurve::create_by_joining(&mut [after, before], None) else {
        return Ok(None);
    };
    let joined_ivl = joined.natural_interval();
    let same_tol = EFF_ZERO * (1.0 + ivl.max_dimension());
    if (joined_ivl.min() - start).abs() > same_tol
        || (joined_ivl.max() - (start + ivl.length())).abs() > same_tol
    {
        return Ok(None);
    }
    Ok(Some(joined))
}

/// Not upstream (SCX catalogue 229, #34027): the closed curves `curves` (an offset edge's 3D
/// curve and its UV curves, closed B-splines on one parametrisation) each started at the
/// parameter `at` instead of its old seam ([`restarted_b_spline`]), in their order. `None`
/// where `at` is at the old seam, a curve is no plain B-spline, a UV curve's interval is not
/// the 3D curve's, or any curve cannot be started again there (an open curve, a UV curve
/// closed only round a periodic surface, a trim that fails): all of them or none, so the 3D
/// curve never moves off its UV curves' parametrisation.
fn reseated_b_splines(k: &Kernel, curves: &[&Curve], at: f64) -> Option<Vec<BSplineCurve>> {
    let first = curves.first()?;
    let ivl = first.natural_interval();
    let tiny = EFF_ZERO_PARAM * (1.0 + ivl.max_dimension());
    if at - ivl.min() <= tiny || ivl.max() - at <= tiny {
        return None;
    }
    let mut restarted = Vec::new();
    for curve in curves {
        let CurveKind::BSpline(curve) = curve.kind() else {
            return None;
        };
        let own = curve.natural_interval();
        if (own.min() - ivl.min()).abs() > tiny || (own.max() - ivl.max()).abs() > tiny {
            return None;
        }
        // (a failed trim leaves the edge to the old path, not the mate in error)
        let Ok(Some(joined)) = restarted_b_spline(k, curve.clone(), at) else {
            return None;
        };
        restarted.push(joined);
    }
    Some(restarted)
}

/// [`reseated_b_splines`] of the curves behind the handles `curves` (the 3D curve first),
/// stored back together; their new natural interval. `None`, every curve as it was, where
/// they are not all started again: the edge's ends are then found as before.
///
/// # Errors
///
/// Those of the curve reads.
fn reseat_closed_curves<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    curves: &[O],
    at: f64,
) -> Result<Option<Extent1d>> {
    let read = curves
        .iter()
        .map(|&h| curve_of(brep, h))
        .collect::<Result<Vec<_>>>()?;
    let Some(restarted) = reseated_b_splines(k, &read, at) else {
        return Ok(None);
    };
    let Some(new_ivl) = restarted.first().map(BSplineCurve::natural_interval) else {
        return Ok(None);
    };
    for (&h, curve) in curves.iter().zip(restarted) {
        let stored = brep
            .curve_mut(h)
            .ok_or(dangling("curve handle cannot be resolved"))?;
        *stored = Curve::from(curve);
    }
    Ok(Some(new_ivl))
}

/// Not upstream (WR-673): whether an open edge's two vertices lie more than `tol` apart
/// (see [`is_first_point_again`]).
///
/// # Errors
///
/// Those of the topology queries.
fn open_edge_ends_apart<O: ClassObject>(
    brep: &impl OffsetBrep<O>,
    edge: O,
    tol: f64,
) -> Result<bool> {
    let v0 = brep
        .edge_vertex(edge)?
        .ok_or(dangling("edge without vertex"))?;
    let v1 = brep
        .edge_other_vertex(edge, v0)?
        .ok_or(dangling("edge without other vertex"))?;
    Ok(distance(brep.vertex_point(v0)?, brep.vertex_point(v1)?) > tol)
}

/// Not upstream (WR-530): whether a tangent edge's new curve, dropped onto the other
/// face's new surface, lands `max_drop_to_surf` from it, past `meet_tol`: the faces no
/// longer meet along the edge. A drop (or limit) that is not a number is no evidence that
/// they meet, so it is loose too: only a drop within the limit passes.
fn drop_is_loose(max_drop_to_surf: f64, meet_tol: f64) -> bool {
    // `!(max_drop_to_surf <= meet_tol)`, spelled without a negated partial comparison
    !matches!(
        max_drop_to_surf.partial_cmp(&meet_tol),
        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
    )
}

/// The surface behind `h` (a dereference upstream).
fn surface_of<O: ClassObject>(geometry: &impl ClassGeometry<O>, h: O) -> Result<&Surface> {
    geometry
        .surface(h)
        .ok_or(dangling("surface handle cannot be resolved"))
}

/// `SmBSplineCurve::MakeNonRational` (fork use, `CreateStepWall`): every weighted control
/// point divided through by its weight and made non-rational.
fn make_non_rational(curve: &mut BSplineCurve) -> Result<()> {
    let nurb = curve.nurb.as_mut().ok_or(dangling("curve without NURB"))?;
    for cp in nurb.cpts_mut() {
        if cp.w != NOW {
            let w = cp.w;
            cp.x /= w;
            cp.y /= w;
            if cp.z != NOZ {
                cp.z /= w;
            }
            cp.w = NOW;
        }
    }
    Ok(())
}

/// Stores `curve` and returns its handle.
fn store_curve<O: ClassObject>(brep: &mut impl OffsetBrep<O>, curve: Curve) -> Result<O> {
    brep.insert_curve(curve)
        .ok_or(dangling("curve store is full"))
}

/// Stores `surface` and returns its handle.
fn store_surface<O: ClassObject>(brep: &mut impl OffsetBrep<O>, surface: Surface) -> Result<O> {
    brep.insert_surface(surface)
        .ok_or(dangling("surface store is full"))
}

/// `SmPoint3d::DistanceBetween`.
fn distance(a: Point3, b: Point3) -> f64 {
    a.distance(b)
}

/// `smos_Max`: `a > b ? a : b`.
fn smos_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `smos_Min`: `a < b ? a : b`.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `MateEdges`' intersection of its two extended surfaces (`surfaces`, the second the
/// first itself where the faces share one surface) over their `domains`, marched at the
/// first of `tols` and 20 degrees with the surface edges, through `solver` (which builds
/// the caches the solve asks for), with its exact curves cut to both domains at the
/// second. A supplied exact thread section skips marching and is cut the same way.
///
/// Not upstream: an extension kept exactly keeps its analytic kind, so the
/// intersection may be an analytic special case's exact curve, over the whole
/// analytic surfaces and without UV curves, where upstream's fitted extensions give
/// marched pieces bounded by the domains, with their UV curves. Each such curve is
/// its pieces inside both extended domains, with their UV curves, proved on both.
/// Every failure of the cut is typed and passed on (never read as "unmated").
/// The drops run under the intersection's face-aware context: an extended surface
/// that is a face's own surface traces on its face's cache.
///
/// # Errors
///
/// Those of the intersection; [`OffsetFailure::ExactCurveUncut`] for a cut that fails.
fn mate_intersection<O: SolutionObject + Copy + PartialEq>(
    k: &Kernel,
    solver: &mut dyn SurfaceSolveContext<O>,
    handles: [Option<O>; 2],
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    tols: [f64; 2],
    section: Option<SurfaceIntersection>,
) -> Result<SurfaceIntersection> {
    let [s1, other] = surfaces;
    let [domain1, domain2] = domains;
    let [march_tol, ssi_tol] = tols;
    let mut ssi = match section {
        Some(section) => section,
        None => s1.global_surface_intersect_with_context(
            k,
            handles,
            &mut *solver,
            domain1,
            other,
            domain2,
            [true, true],
            Some(march_tol),
            Some(20.0_f64.to_radians()),
        )?,
    };
    ssi.clip_exact_curves_with_context(
        k,
        Some(SurfaceIntersectContext { solver, handles }),
        s1,
        domain1,
        other,
        domain2,
        ssi_tol,
    )
    .map_err(|e| {
        if e.is_unported_or_cancelled() {
            e
        } else {
            Failure::new(OP_MATE, OffsetFailure::ExactCurveUncut)
                .caused_by(e)
                .into_error()
        }
    })?;
    Ok(ssi)
}

/// `MateEdges`' exact pieces of its intersection `ssi` ([`mate_intersection`] of
/// `surfaces` over `domains`), then its curves through tangent points joined.
///
/// Not upstream (WR-495; tangency-labs/smlib@fddc366 and @98ab1b0, #1453/#1130):
/// two analytic surfaces meet on lines and conics. The marched intersection of
/// their B-spline extensions gives the pieces (bounded by the extended domains and
/// seams) and their UV curves; each piece that lies on both extended surfaces as
/// the exact curve between the same ends (within the analytic surfaces, not on a
/// tangent extension) is replaced by that curve, its UV curves dropped from it. The
/// `analytic` copies are those of the two faces' surfaces ([`create_analytic_extension`]).
///
/// Not upstream (#18922): the pieces that are already lines or conics (the exact
/// curves `clip_exact_curves_with_context` cut) keep their curves, and the exact
/// curves are sought only over the box of the marched pieces' UV curves on each
/// surface (`exact_search_domain`), a plane's copy cut to that box. A plane's copy
/// is as large as its surface's domain, which for a face given a new plane is
/// essentially infinite (`SM_INFINITE_PARAMETER`, 1.2e6): `IntersectWithPlane`
/// sizes its line by the planes' boxes, and the line's ends, that far along its
/// unit direction, are off the two planes by that size times the direction's
/// rounding (3.4e-11 in `a_tilted_box_top_meets_its_sides_at_the_exact_plane_meets`)
/// where the marched piece is on both to 1e-15.
///
/// (not upstream, #17210) Then the marched pieces are one curve through a tangent point of
/// the surfaces, at the edge's B-rep tolerance `tol` ([`join_through_tangent_points`]). The
/// exact arcs are joined by the mate, which knows where its edge ends
/// ([`whole_conics::join_conic_arcs`]).
///
/// # Errors
///
/// Those of the intersections, drops and joins.
#[allow(clippy::too_many_arguments)]
fn mate_exact_pieces(
    k: &Kernel,
    ssi: &mut SurfaceIntersection,
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    ssi_tol: f64,
    analytic: [Option<Surface>; 2],
    tol: f64,
    tangency_tol_radians: f64,
) -> Result<()> {
    let [analytic1, analytic2] = analytic;
    let marched_uv = [
        marched_uv_box(k, &ssi.curves_3d, &ssi.surface1_uv_curves)?,
        marched_uv_box(k, &ssi.curves_3d, &ssi.surface2_uv_curves)?,
    ];
    if let (Some(mut analytic1), Some(mut analytic2), [Some(box1), Some(box2)]) =
        (analytic1, analytic2, marched_uv)
    {
        let search1 = exact_search_domain(&box1, &analytic1.natural_uv_domain_with_nurb(k)?);
        let search2 = exact_search_domain(&box2, &analytic2.natural_uv_domain_with_nurb(k)?);
        if let (Some(search1), Some(search2)) = (search1, search2) {
            cut_plane_to(k, &mut analytic1, &search1)?;
            cut_plane_to(k, &mut analytic2, &search2)?;
            let exact = analytic1.global_surface_intersect(
                k,
                &search1,
                &analytic2,
                &search2,
                [true, true],
                Some(ssi_tol),
                Some(20.0_f64.to_radians()),
            )?;
            // (two planes: their line is also taken where the marched points are within
            // `tol` of both, `exact_piece`'s docs)
            let planes = match (analytic1.kind(), analytic2.kind()) {
                (SurfaceKind::Plane(p1), SurfaceKind::Plane(p2)) => {
                    let (o1, n1, _) = p1.is_planar();
                    let (o2, n2, _) = p2.is_planar();
                    Some([(o1, n1), (o2, n2)])
                }
                _ => None,
            };
            for ii in 0..ssi.curves_3d.len() {
                let marched = ssi.curves_3d.get(ii).ok_or(dangling("curve index"))?;
                if is_exact_kind(marched) || marched.is_degenerate(k, EFF_ZERO, None)? {
                    continue;
                }
                let Some(mut piece) = exact_piece(k, marched, &exact.curves_3d, tol, planes)?
                else {
                    continue;
                };
                // The piece runs as the marched one does: the trims below find the
                // edge's ends on it in its direction, and a closed piece run the other
                // way round from the marched start gives the arcs between them the
                // other way round too (shell_file_problemShell4_face2_extend).
                run_as(k, &mut piece, marched, OP_MATE)?;
                let piece = Curve::from(piece);
                let mut uv: [Option<Curve>; 2] = [None, None];
                for ((ext, dom), slot) in surfaces.into_iter().zip(domains).zip(uv.iter_mut()) {
                    let dropped = ext.drop_curve::<NoObject>(
                        k,
                        dom,
                        &piece,
                        &piece.natural_interval(),
                        ssi_tol,
                        true,
                        None,
                        true,
                    )?;
                    if dropped.uv_curves.len() == 1 && dropped.max_drop_to_surf <= tol {
                        *slot = dropped.uv_curves.into_iter().next();
                    }
                }
                let [Some(uv1), Some(uv2)] = uv else {
                    // The piece leaves an extended surface where it is a tangent
                    // (G1R) extension, not the analytic surface: there the marched
                    // piece is these surfaces' intersection.
                    continue;
                };
                if let Some(c) = ssi.curves_3d.get_mut(ii) {
                    *c = piece;
                }
                if let Some(c) = ssi.surface1_uv_curves.get_mut(ii) {
                    *c = Some(uv1);
                }
                if let Some(c) = ssi.surface2_uv_curves.get_mut(ii) {
                    *c = Some(uv2);
                }
            }
        }
    }
    // Joined first as the pieces are. Of a piece marched twice, the trace that is left may be the
    // one that is not found to continue the next piece, while the other one is: with the repeats
    // dropped before any join, an edge of a loft's 0.77 mm wall stayed in two at
    // the tangent point and was laid on the other branch (#34749, pinned by the engine's
    // `shell_keeps_to_the_seam_of_two_loft_sides`). A repeat that keeps a join from being made is
    // dropped then, and the rest is joined once more.
    join_through_tangent_points(k, ssi, surfaces, tol, tangency_tol_radians)?;
    let pieces = ssi.curves_3d.len();
    drop_repeated_pieces(k, ssi, surfaces, tol)?;
    if ssi.curves_3d.len() == pieces {
        return Ok(());
    }
    join_through_tangent_points(k, ssi, surfaces, tol, tangency_tol_radians)
}

/// Not upstream: a mate's intersection ([`mate_intersection`], then
/// [`mate_exact_pieces`]) worked out ahead on a worker
/// ([`solidcore_kernel::work_out_beside`]) from the two faces' extended surfaces as they
/// were then, each step's answer kept with the work it counted
/// ([`solidcore_kernel::count_apart`]). Each step reads only what it is given, so the mate
/// takes an answer only where its own inputs to that step read exactly as the worker's
/// did (their `Debug` text, which prints every `f64` so that it reads back to the same
/// bits): the extended surfaces as it holds them, whether they are one, their domains
/// and the intersection's tolerance for the first; the faces' analytic copies, the
/// B-rep tolerance and the tangency angle for the second, which it takes only after the
/// first. Anything else, and an answer that failed, it works out itself, as before.
pub struct MateSsiAhead {
    /// The first step's inputs as the worker read them.
    intersect_inputs: String,
    /// The first step's answer.
    intersected: Option<Beside<Result<SurfaceIntersection>>>,
    /// The second step's inputs as the worker read them.
    exact_inputs: String,
    /// The second step's answer, on the first's.
    finished: Option<Beside<Result<SurfaceIntersection>>>,
}

impl core::fmt::Debug for MateSsiAhead {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // (not the inputs: they can be large)
        f.debug_struct("MateSsiAhead")
            .field("intersected", &self.intersected.is_some())
            .field("finished", &self.finished.is_some())
            .finish_non_exhaustive()
    }
}

/// Writes the inputs of [`mate_intersection`] other than the solver to `w`, as
/// [`MateSsiAhead`] compares them.
fn write_intersect_inputs(
    w: &mut dyn core::fmt::Write,
    surfaces: [&Surface; 2],
    same: bool,
    domains: [&Extent2d; 2],
    tols: [f64; 2],
) -> core::fmt::Result {
    let [march_tol, ssi_tol] = tols;
    write!(
        w,
        "{surfaces:?} {same} {domains:?} {:x} {:x}",
        march_tol.to_bits(),
        ssi_tol.to_bits()
    )
}

/// Writes the inputs of [`mate_exact_pieces`] other than the first step's answer and the
/// extended surfaces to `w`, as [`MateSsiAhead`] compares them.
fn write_exact_inputs(
    w: &mut dyn core::fmt::Write,
    analytic: [&Option<Surface>; 2],
    tol: f64,
    tangency_tol_radians: f64,
) -> core::fmt::Result {
    write!(
        w,
        "{analytic:?} {:x} {:x}",
        tol.to_bits(),
        tangency_tol_radians.to_bits()
    )
}

/// A [`core::fmt::Write`] that only follows `rest`: whether what is written reads as it,
/// stopped at the first difference.
struct ReadsAs<'a> {
    rest: &'a str,
}

impl core::fmt::Write for ReadsAs<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        match self.rest.strip_prefix(s) {
            Some(rest) => {
                self.rest = rest;
                Ok(())
            }
            None => Err(core::fmt::Error),
        }
    }
}

/// Whether `write` writes exactly `text`.
fn reads_as(
    text: &str,
    write: impl FnOnce(&mut dyn core::fmt::Write) -> core::fmt::Result,
) -> bool {
    let mut reader = ReadsAs { rest: text };
    write(&mut reader).is_ok() && reader.rest.is_empty()
}

/// The solver of a mate's intersection worked out ahead: the caches of surfaces that no
/// face owns (the extended surfaces), as `smsurf_GetSurfaceCache` makes them for any
/// B-rep's solve ([`OffsetBrep::prepare_surface_solve_cache`]'s default), and no face
/// queries, which a solve asks only of a cache with a face. A cache with a face is
/// refused, so that an answer is never one a face's cache would have given otherwise;
/// the mate then works it out itself.
struct AheadSolveContext;

impl<O: Copy + PartialEq> SurfaceSolveContext<O> for AheadSolveContext {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCache<O>> {
        let mut cache = crate::surface::surface::p1::get_surface_cache(k, surface, handle)?;
        if cache.face()?.is_some() {
            return Err(SolidError::invalid_input(
                OP_MATE,
                "an intersection worked out ahead met a face's cache",
            ));
        }
        // the solve's GetTree: a reused cache whose tree is not built builds it now
        if cache.tree().is_none() {
            cache.get_tree(k)?;
        }
        Ok(cache)
    }

    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCacheState<O>> {
        let state = crate::surface::surface::p1::get_surface_cache(k, surface, handle)?.state()?;
        if state.face()?.is_some() {
            return Err(SolidError::invalid_input(
                OP_MATE,
                "an intersection worked out ahead met a face's cache",
            ));
        }
        Ok(state)
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<O>> {
        None
    }
}

impl MateSsiAhead {
    /// Works out the mate of the faces whose extended surfaces, as the mate will hold
    /// them, are `surfaces` (the second `None` where the faces share one) with their
    /// domains, marched and cut at `ssi_tol` (a quarter of the edge's B-rep tolerance
    /// `tol`; a thread's cap, marched finer, is not worked out ahead), named by
    /// `handles` in their caches; `faces` are the faces' own surfaces with the margins
    /// of their analytic copies. `None` where a face's surface is not given.
    #[allow(clippy::too_many_arguments)]
    pub fn work_out<O: SolutionObject + Copy + PartialEq>(
        k: &Kernel,
        handles: [Option<O>; 2],
        surfaces: [Option<&Surface>; 2],
        domains: [&Extent2d; 2],
        faces: [(&Surface, f64); 2],
        tol: f64,
        tangency_tol_radians: f64,
    ) -> Result<Self> {
        let [Some(stored1), stored2] = surfaces else {
            return Err(dangling("extended surface"));
        };
        let same = stored2.is_none();
        let stored2 = stored2.unwrap_or(stored1);
        let ssi_tol = tol / 4.0;
        let mut intersect_inputs = String::new();
        write_intersect_inputs(
            &mut intersect_inputs,
            [stored1, stored2],
            same,
            domains,
            [ssi_tol, ssi_tol],
        )
        .map_err(|_| dangling("inputs text"))?;
        let s1 = stored1.clone_for_evaluation()?;
        let s2 = stored2.clone_for_evaluation()?;
        let other = if same { &s1 } else { &s2 };
        let intersected = solidcore_kernel::count_apart(k, |k| {
            mate_intersection(
                k,
                &mut AheadSolveContext,
                handles,
                [&s1, other],
                domains,
                [ssi_tol, ssi_tol],
                None,
            )
        });
        let [(face1, margin1), (face2, margin2)] = faces;
        let analytic = [
            create_analytic_extension(k, face1, margin1)?,
            create_analytic_extension(k, face2, margin2)?,
        ];
        let mut exact_inputs = String::new();
        write_exact_inputs(
            &mut exact_inputs,
            [&analytic[0], &analytic[1]],
            tol,
            tangency_tol_radians,
        )
        .map_err(|_| dangling("inputs text"))?;
        let finished = match intersected.answer() {
            Ok(ssi) => {
                let mut ssi = ssi.clone();
                Some(solidcore_kernel::count_apart(k, |k| {
                    mate_exact_pieces(
                        k,
                        &mut ssi,
                        [&s1, other],
                        domains,
                        ssi_tol,
                        analytic,
                        tol,
                        tangency_tol_radians,
                    )
                    .map(|()| ssi)
                }))
            }
            Err(_) => None,
        };
        Ok(Self {
            intersect_inputs,
            intersected: Some(intersected),
            exact_inputs,
            finished,
        })
    }

    /// The first step's answer, its work counted on `k`, where the mate's inputs to it
    /// read as the worker's and it did not fail; taken once.
    fn take_intersection(
        &mut self,
        k: &Kernel,
        surfaces: [&Surface; 2],
        same: bool,
        domains: [&Extent2d; 2],
        tols: [f64; 2],
    ) -> Option<SurfaceIntersection> {
        if !reads_as(&self.intersect_inputs, |w| {
            write_intersect_inputs(w, surfaces, same, domains, tols)
        }) {
            return None;
        }
        match self.intersected.take()? {
            made if made.answer().is_ok() => made.take(k).ok(),
            _ => None,
        }
    }

    /// The second step's answer on the first's (taken by [`Self::take_intersection`]), its
    /// work counted on `k`, where the mate's inputs to it read as the worker's and it did
    /// not fail; taken once.
    fn take_finished(
        &mut self,
        k: &Kernel,
        analytic: [&Option<Surface>; 2],
        tol: f64,
        tangency_tol_radians: f64,
    ) -> Option<SurfaceIntersection> {
        if !reads_as(&self.exact_inputs, |w| {
            write_exact_inputs(w, analytic, tol, tangency_tol_radians)
        }) {
            return None;
        }
        match self.finished.take()? {
            made if made.answer().is_ok() => made.take(k).ok(),
            _ => None,
        }
    }
}

/// The fork's `sm_CreateAnalyticExtension` (tangency-labs/smlib@fddc366 with
/// @98ab1b0, WR-495): a
/// plane, cylinder, cone, sphere or torus copied and extended as itself where the
/// offset's extended surfaces (`GetCreateExtendedSurface`, tangent (G1R) B-spline
/// extensions) still are that surface: a plane all round, a cylinder or cone along its
/// rulings (a cone up to its apex), each side by `dist` (3D) unless it is a
/// singularity. Not round a turn, where the tangent extension leaves the surface.
/// `None` for any other surface.
fn create_analytic_extension(k: &Kernel, surface: &Surface, dist: f64) -> Result<Option<Surface>> {
    let ty = surface.type_code();
    let plane = ty == PLANE_TYPE;
    if !plane && ty != CYLINDER_TYPE && ty != CONE_TYPE && ty != SPHERE_TYPE && ty != TORUS_TYPE {
        return Ok(None);
    }

    let domain = surface.step_uv_domain();
    let max = if plane {
        domain
    } else {
        surface.max_analytic_domain(k)?
    };
    let (mut new_min, mut new_max) = (domain.min(), domain.max());
    for dir in 0..2 {
        // 0 = u, 1 = v
        if !plane && (dir == 0 || ty == SPHERE_TYPE || ty == TORUS_TYPE) {
            continue; // a turn: the faces' extensions are not the surface there
        }
        let lo = if dir == 0 {
            domain.min().x
        } else {
            domain.min().y
        };
        let hi = if dir == 0 {
            domain.max().x
        } else {
            domain.max().y
        };
        let mid = if dir == 0 {
            0.5 * (domain.min().y + domain.max().y)
        } else {
            0.5 * (domain.min().x + domain.max().x)
        };
        let mut grow = [0.0_f64, 0.0];
        for (side, g) in grow.iter_mut().enumerate() {
            let at = if side == 0 { lo } else { hi };
            let uv = if dir == 0 {
                Point2::new(at, mid)
            } else {
                Point2::new(mid, at)
            };
            let from = if side == 0 { Side::Left } else { Side::Right };
            let ders = surface.evaluate_step(
                k,
                uv,
                1,
                1,
                EvaluateFlags {
                    u_side: from,
                    v_side: from,
                    only_upper_half: false,
                    non_zero_tangents: true,
                },
            )?;
            // upstream's [D, Dv, Du, Duv]: Du is ders[1][0], Dv is ders[0][1]
            let der = if dir == 0 {
                ders.get(1).and_then(|r| r.first())
            } else {
                ders.first().and_then(|r| r.get(1))
            };
            let speed = der.ok_or(dangling("surface derivative"))?.length();
            if speed > EFF_ZERO {
                // no extension through a singularity
                *g = dist / speed;
            }
        }
        let [grow_lo, grow_hi] = grow;
        let mut new_lo = lo - grow_lo;
        let mut new_hi = hi + grow_hi;
        if !plane {
            // a cylinder's or cone's rulings, as far as the cone reaches (its apex)
            let (max_lo, max_hi) = (max.min().y, max.max().y);
            new_lo = smos_max(new_lo, smos_min(lo, max_lo));
            new_hi = smos_min(new_hi, smos_max(hi, max_hi));
        }
        if dir == 0 {
            new_min.x = new_lo;
            new_max.x = new_hi;
        } else {
            new_min.y = new_lo;
            new_max.y = new_hi;
        }
    }

    let mut copy = surface.copy(k)?;
    copy.adjust_step_uv_domain(k, &Extent2d::from_points(new_min, new_max))?;
    Ok(Some(copy))
}

/// One end of a piece of a surface/surface intersection ([`join_through_tangent_points`]):
/// the piece, which end (`true` its last), the point, the outward unit tangent and the UV
/// points on both surfaces.
#[derive(Clone, Copy)]
struct PieceEnd {
    piece: usize,
    last: bool,
    point: Point3,
    outward: Vec3,
    uv: [Point2; 2],
}

/// Whether the B-spline `c` is clamped at both ends (each end knot of multiplicity
/// `p + 1`): its end points are its end control points.
fn clamped(c: &BSplineCurve) -> Result<bool> {
    let order = c.degree()? + 1;
    let (_, multiplicities) = c.knots(None)?;
    Ok(multiplicities.first() == Some(&order) && multiplicities.last() == Some(&order))
}

/// The ends of piece `piece` of `ssi` whose three curves are B-splines clamped at both
/// ends ([`clamped`]; `None` for any other piece, which is left as it is).
fn piece_ends(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    piece: usize,
) -> Result<Option<[PieceEnd; 2]>> {
    let (Some(c3), Some(Some(uv1)), Some(Some(uv2))) = (
        ssi.curves_3d.get(piece),
        ssi.surface1_uv_curves.get(piece),
        ssi.surface2_uv_curves.get(piece),
    ) else {
        return Ok(None);
    };
    for c in [c3, uv1, uv2] {
        match c.kind() {
            CurveKind::BSpline(b) if clamped(b)? => {}
            _ => return Ok(None),
        }
    }
    ends_of_piece(k, ssi, piece)
}

/// The ends of piece `piece` of `ssi`; `None` for a piece without its UV curves, one that is a
/// point, or one with no tangent at an end.
fn ends_of_piece(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    piece: usize,
) -> Result<Option<[PieceEnd; 2]>> {
    let (Some(c3), Some(Some(uv1)), Some(Some(uv2))) = (
        ssi.curves_3d.get(piece),
        ssi.surface1_uv_curves.get(piece),
        ssi.surface2_uv_curves.get(piece),
    ) else {
        return Ok(None);
    };
    if c3.is_degenerate(k, EFF_ZERO, None)? {
        return Ok(None);
    }
    let ivl = c3.natural_interval();
    let mut ends = Vec::new();
    for last in [false, true] {
        let t = if last { ivl.max() } else { ivl.min() };
        let d = c3.evaluate(k, t, 1, last, true)?;
        let (Some(&point), Some(&tangent)) = (d.first(), d.get(1)) else {
            return Ok(None);
        };
        let Ok(unit) = tangent.unitize() else {
            return Ok(None);
        };
        let uv = |c: &Curve| -> Result<Point2> {
            let p = c.evaluate_point(k, t)?;
            Ok(Point2::new(p.x, p.y))
        };
        ends.push(PieceEnd {
            piece,
            last,
            point,
            outward: if last { unit } else { -unit },
            uv: [uv(uv1)?, uv(uv2)?],
        });
    }
    Ok(ends.try_into().ok())
}

/// Whether the ends `a` and `b` of two intersection pieces are one point of both surfaces
/// where the surfaces are tangent and the pieces continue each other: the points within
/// the intersection's tolerance `tol`, each surface's UV points within it at first order
/// (`|Δu| |S_u| + |Δv| |S_v|`, so a piece across a seam is not taken), the normals and the
/// pieces' outward tangents opposite, each within `sine` (the tangency tolerance's).
/// These decide the join only; the joined curve's deviation is proved where it is made
/// ([`join_through_tangent_points`]).
fn continues_through_tangent_point(
    k: &Kernel,
    surfaces: [&Surface; 2],
    a: &PieceEnd,
    b: &PieceEnd,
    tol: f64,
    sine: f64,
) -> Result<bool> {
    let gap = a.point.distance(b.point);
    if gap > tol || gap.is_nan() || a.outward.cross(-b.outward).length() > sine {
        return Ok(false);
    }
    if a.outward.dot(b.outward) >= 0.0 {
        return Ok(false);
    }
    let mut normals = [Vec3::ZERO; 2];
    for ((surface, normal), (ua, ub)) in surfaces
        .iter()
        .zip(normals.iter_mut())
        .zip(a.uv.iter().zip(b.uv.iter()))
    {
        let d = surface.evaluate(k, *ua, 1, 1, EvaluateFlags::default())?;
        let (Some(su), Some(sv)) = (
            d.get(1).and_then(|r| r.first()),
            d.first().and_then(|r| r.get(1)),
        ) else {
            return Ok(false);
        };
        let moved = (ua.x - ub.x).abs() * su.length() + (ua.y - ub.y).abs() * sv.length();
        if moved > tol || moved.is_nan() {
            return Ok(false);
        }
        *normal = surface.evaluate_normal(k, *ua, Side::Right, Side::Right)?;
    }
    let [n1, n2] = normals;
    Ok(n1.cross(n2).length() <= sine)
}

/// The stations at which a piece is held against another ([`lies_on_piece`]).
const PIECE_STATIONS: u32 = 32;

/// Whether piece `piece` of `ssi` lies on piece `on` within `tol` from end to end, read at
/// [`PIECE_STATIONS`] equal steps of its parameter: one branch of the intersection marched
/// twice.
///
/// # Errors
///
/// Those of the evaluations and of the drops.
fn lies_on_piece(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    piece: usize,
    on: usize,
    tol: f64,
) -> Result<bool> {
    let (Some(piece), Some(on)) = (ssi.curves_3d.get(piece), ssi.curves_3d.get(on)) else {
        return Ok(false);
    };
    let (ivl, whole) = (piece.natural_interval(), on.natural_interval());
    for i in 0..=PIECE_STATIONS {
        let at = ivl.evaluate(f64::from(i) / f64::from(PIECE_STATIONS));
        let point = piece.evaluate_point(k, at)?;
        let nearest =
            on.drop_point(k, &whole, point, None, tol, None, SolverOperation::Minimize)?;
        if !nearest.success {
            return Ok(false);
        }
        let gap = distance(on.evaluate_point(k, nearest.parameter)?, point);
        if gap > tol || gap.is_nan() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Piece `drop` of `ssi` taken out, with its UV curves, its type and its deviation.
fn drop_piece(ssi: &mut SurfaceIntersection, drop: usize) {
    drop_index(&mut ssi.surface1_uv_curves, drop);
    drop_index(&mut ssi.surface2_uv_curves, drop);
    drop_index(&mut ssi.curves_3d, drop);
    drop_index(&mut ssi.curve_types, drop);
    drop_index(&mut ssi.deviations, drop);
}

/// Not upstream (#17210): the pieces of the intersection of two surfaces that meet end to
/// end at a point where the surfaces are tangent, and continue each other there, joined
/// into one curve, with their UV curves. Marching stops at a tangent point of the
/// surfaces, where two branches of their intersection cross (two oblique cylinders
/// offset from one circle meet on that circle's offset and on a curve through it), so
/// one curve comes out as two pieces; an edge whose end lies past the tangent point
/// (its offset vertex on the far piece) found no trim on either. An end is joined only
/// to the one other end that continues it ([`continues_through_tangent_point`]); an
/// end with none, or more than one, is left. Two ends that continue the same one because
/// a branch was marched twice are not two ways on: the piece that lies wholly on the other
/// ([`lies_on_piece`]) is taken out first (solidcraft#37302: the lower half of the edge
/// between two sides of a loft came out twice, so its upper half was joined to neither, and
/// the edge was laid on the other branch from there). The three curves of the two pieces are
/// joined alike ([`BSplineCurve::create_by_joining`]: the first keeps its parameters,
/// the second follows on), so the joined 3D and UV curves keep one parameter. Before the
/// join, each of the second piece's three curves has its end control point at the joint
/// set to the first piece's there (both clamped, [`clamped`]: those are their end points),
/// so the two ends are one point, in 3D and in both UV domains, and the join drops nothing.
/// Moving one control point by `δ` (its weight kept) moves a curve by at most `δ`, its
/// basis being a partition of unity, so the joined 3D curve's deviation is the first
/// piece's, or the second's raised by that distance (enclosed in rounded interval
/// arithmetic), whichever is larger: a proved bound, with nothing estimated. Each joined
/// curve then loses the copies of its joint knot whose removal is exact to rounding in
/// all three curves ([`remove_exact_joint_knot_together`]); the 3D curve's deviation grows by that removal's
/// certified bound. The deviation is the 3D curve's only: the UV curves' move (their
/// joint knot's removal, like their end points set above) is not recorded.
///
/// # Errors
///
/// Those of the evaluations and of the joins.
fn join_through_tangent_points(
    k: &Kernel,
    ssi: &mut SurfaceIntersection,
    surfaces: [&Surface; 2],
    tol: f64,
    tangency_tol_radians: f64,
) -> Result<()> {
    let sine = det::sin(tangency_tol_radians.abs().min(PI / 2.0));
    // each step removes a piece: at most one fewer than the pieces
    for _ in 1..ssi.curves_3d.len() {
        let mut ends = Vec::new();
        for piece in 0..ssi.curves_3d.len() {
            if let Some(both) = piece_ends(k, ssi, piece)? {
                ends.extend(both);
            }
        }
        let mut join = None;
        // two pieces whose ends continue the same end
        let mut rivals = Vec::new();
        'ends: for a in &ends {
            let mut found: Option<PieceEnd> = None;
            for b in ends.iter().filter(|b| b.piece != a.piece) {
                if continues_through_tangent_point(k, surfaces, a, b, tol, sine)? {
                    if let Some(other) = found {
                        rivals.push([other.piece, b.piece]);
                        continue 'ends;
                    }
                    found = Some(*b);
                }
            }
            let Some(b) = found else {
                continue;
            };
            // and `a` is the only end that continues `b`
            for c in ends
                .iter()
                .filter(|c| c.piece != b.piece && (c.piece, c.last) != (a.piece, a.last))
            {
                if continues_through_tangent_point(k, surfaces, &b, c, tol, sine)? {
                    rivals.push([a.piece, c.piece]);
                    continue 'ends;
                }
            }
            join = Some((*a, b));
            break;
        }
        let Some((a, b)) = join else {
            // (a refused shell is made again with every piece, or by the rules for a touching
            // wall, which can end an edge there on a half of its own)
            if k.touching_wall_rules() || !k.contact_readings().keeps_edges_whole() {
                return Ok(());
            }
            let mut twice = None;
            for [a, b] in rivals {
                for [piece, on] in [[b, a], [a, b]] {
                    if a != b && twice.is_none() && lies_on_piece(k, ssi, piece, on, tol)? {
                        twice = Some(piece);
                    }
                }
            }
            let Some(twice) = twice else {
                return Ok(());
            };
            k.contact_readings().note_edge_kept_whole();
            drop_piece(ssi, twice);
            continue;
        };
        // the piece whose last end joins goes first; the other runs on from its joined end
        let (first, second) = if a.last { (a, b) } else { (b, a) };
        let senses = [true, !second.last];
        let mut joined: Vec<(BSplineCurve, f64)> = Vec::new();
        // how far the second piece's 3D curve moves, proved
        let mut moved = 0.0_f64;
        for (kind, curves) in [
            &ssi.curves_3d.iter().map(Some).collect::<Vec<_>>(),
            &ssi.surface1_uv_curves.iter().map(Option::as_ref).collect(),
            &ssi.surface2_uv_curves.iter().map(Option::as_ref).collect(),
        ]
        .into_iter()
        .enumerate()
        {
            let b_spline = |i: usize| match curves.get(i).copied().flatten().map(Curve::kind) {
                Some(CurveKind::BSpline(c)) => Ok(c.clone()),
                _ => Err(SolidError::port_invariant(
                    OP_MATE,
                    "a piece of the intersection to join is not a B-spline",
                )),
            };
            let mut segments = [b_spline(first.piece)?, b_spline(second.piece)?];
            let [head, tail] = &mut segments;
            let end_of = |c: &BSplineCurve, last: bool| -> Result<usize> {
                Ok(if last {
                    c.number_control_points()?.saturating_sub(1)
                } else {
                    0
                })
            };
            let at = (end_of(&*head, first.last)?, end_of(&*tail, second.last)?);
            let (joint, _) = head.control_point(ControlPointForm::EuclideanRational, at.0)?;
            let (old, weight) = tail.control_point(ControlPointForm::EuclideanRational, at.1)?;
            if tail.is_rational()? {
                tail.set_control_point(ControlPointForm::EuclideanRational, at.1, joint, weight)?;
            } else {
                tail.set_control_point(ControlPointForm::NonRational, at.1, joint, 1.0)?;
            }
            if kind == 0 {
                let d = |x: f64, y: f64| Ivl::from(x) - Ivl::from(y);
                let (dx, dy, dz) = (d(joint.x, old.x), d(joint.y, old.y), d(joint.z, old.z));
                moved = (dx * dx + dy * dy + dz * dz).sqrt().hi;
            }
            // with no last end at the joint, both first ends: the first runs reversed
            let senses = if first.last { senses } else { [false, true] };
            let (curve, breaks) =
                BSplineCurve::create_by_joining_with_breaks(&mut segments, Some(&senses))?;
            let at_joint = breaks.get(1).copied().ok_or_else(|| {
                SolidError::port_invariant(OP_MATE, "a join of two pieces has no joint")
            })?;
            joined.push((curve, at_joint));
        }
        let mut joined: [(BSplineCurve, f64); 3] = joined
            .try_into()
            .map_err(|_| SolidError::port_invariant(OP_MATE, "three joined curves"))?;
        // how far removing the joint knot moves the joined 3D curve, bounded
        let smoothed = remove_exact_joint_knot_together(&mut joined)?;
        let [c3, uv1, uv2] = joined.map(|(c, _)| Curve::from(c));
        let (keep, drop) = (first.piece.min(second.piece), first.piece.max(second.piece));
        if let Some(c) = ssi.curves_3d.get_mut(keep) {
            *c = c3;
        }
        if let Some(c) = ssi.surface1_uv_curves.get_mut(keep) {
            *c = Some(uv1);
        }
        if let Some(c) = ssi.surface2_uv_curves.get_mut(keep) {
            *c = Some(uv2);
        }
        let deviation = |i: usize| ssi.deviations.get(i).copied().unwrap_or(0.0);
        let worst = max2(deviation(first.piece), deviation(second.piece) + moved);
        // the joint knot's removal moves the whole joined curve by at most its bound
        let worst = if smoothed > 0.0 {
            (Ivl::from(worst) + Ivl::from(smoothed)).hi
        } else {
            worst
        };
        if let Some(d) = ssi.deviations.get_mut(keep) {
            *d = worst;
        }
        drop_piece(ssi, drop);
    }
    Ok(())
}

/// Not upstream: the joined 3D curve and its two UV curves, each with its joint knot,
/// without the copies of that knot that all three lose exactly
/// ([`remove_joint_copies`]), so they keep one knot vector (`docs/ssi.md` section 8,
/// invariant 5). Each curve is tried on its own (on a copy); the fewest copies any of
/// them loses, `n`, are then removed from each (again on copies), and the three results
/// are kept only when every one lost exactly `n`; otherwise, or when the three joints
/// are not at one parameter, all three keep their knot as joined. A joint where one
/// curve turns keeps its knot in all three: at the `HoodCorner` node of
/// `tests/issue_1502_thicken_rim_halves.rs` the 3D curve is smooth but the first UV
/// curve turns (one copy would come out only within `1e-8`, a second not within `1e-4`).
///
/// Returns the bound on how far the 3D curve (the first) moved; `0` when nothing is
/// removed.
///
/// # Errors
///
/// Those of [`remove_joint_copies`].
fn remove_exact_joint_knot_together(joined: &mut [(BSplineCurve, f64); 3]) -> Result<f64> {
    let [(_, at), (_, at_uv1), (_, at_uv2)] = &*joined;
    let at = *at;
    if at != *at_uv1 || at != *at_uv2 {
        return Ok(0.0);
    }
    let mut fewest = usize::MAX;
    for (curve, _) in joined.iter() {
        let mut trial = curve.clone_exact();
        fewest = fewest.min(remove_joint_copies(&mut trial, at, usize::MAX)?.0);
    }
    if fewest == 0 {
        return Ok(0.0);
    }
    let mut removed = Vec::new();
    for (curve, _) in joined.iter() {
        let mut candidate = curve.clone_exact();
        let (count, bound) = remove_joint_copies(&mut candidate, at, fewest)?;
        if count != fewest {
            return Ok(0.0);
        }
        removed.push((candidate, bound));
    }
    let mut bound_3d = 0.0;
    for (i, ((curve, _), (candidate, bound))) in joined.iter_mut().zip(removed).enumerate() {
        *curve = candidate;
        if i == 0 {
            bound_3d = bound;
        }
    }
    Ok(bound_3d)
}

/// Not upstream (#34749): `ssi` without the pieces that repeat another piece. Marching started
/// again on a curve it has traced already returns that curve again; at a tangent point of the
/// two surfaces, where several branches of their intersection meet and start points lie, the
/// 2.5 mm shell of #20595's test body returns one span of a mitre three times. Each repeat is
/// one more end at each end of the span, so [`join_through_tangent_points`] finds two or three
/// ends continuing the branch that runs on into it and joins none; the mate keeps that branch
/// alone, with its end at the tangent point dropped onto it, 0.65 mm from the offset vertex.
/// Marching methods that trace an intersection in pieces connect the pieces by matching their
/// ends (Krishnan's dissertation, 4.3.1); a repeated piece has to go first, or an end has more
/// than one match.
///
/// Two pieces are compared when their ends meet, either way round, within the intersection's
/// tolerance `tol` plus both pieces' deviations: each lies within its deviation of the surfaces'
/// intersection, so two traces of one curve end no farther apart than that. They are one curve
/// where that is proved over their whole length ([`repeats`]). Of the two, the one with the smaller
/// deviation stays (the earlier one on a tie). But one that stands for a dropped piece already stays
/// whatever its deviation: it was compared with that piece, and the other was not, which may lie
/// farther from it than two traces of one curve do. Of two that both stand for others neither is
/// dropped (#39522 review, `a_piece_that_stands_for_another_stays`). Only pieces whose ends meet are compared along their
/// length, so the cost is a few end distances per pair of pieces.
///
/// # Errors
///
/// Those of the evaluations and of the drops.
///
/// Pinned by the engine's `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`: the
/// loft's 3.8 and 4 mm walls were refused as an ambiguous bridge when one section came twice.
fn drop_repeated_pieces(
    k: &Kernel,
    ssi: &mut SurfaceIntersection,
    surfaces: [&Surface; 2],
    tol: f64,
) -> Result<()> {
    const OP: &str = "offset_geometry_creation::drop_repeated_pieces";
    let offset_edges = k.contact_readings().offset_edges();
    if offset_edges.are_as_traced() {
        return Ok(());
    }
    let mut later = 1;
    // whether a piece was dropped for each of them
    let mut stands = vec![false; ssi.curves_3d.len()];
    let stands_for = |stands: &[bool], i: usize| stands.get(i).copied().unwrap_or(false);
    while later < ssi.curves_3d.len() {
        let mut repeated = None;
        for earlier in 0..later {
            if stands_for(&stands, earlier) && stands_for(&stands, later) {
                continue;
            }
            // each comparison may solve along a piece: a long list stays cancellable
            k.check_cancelled(OP)?;
            if repeats(k, ssi, surfaces, [later, earlier], tol)? {
                repeated = Some(earlier);
                break;
            }
        }
        let Some(earlier) = repeated else {
            later += 1;
            continue;
        };
        offset_edges.note_changed();
        let deviation = |i: usize| ssi.deviations.get(i).copied().unwrap_or(f64::INFINITY);
        // the pieces after the dropped one move down by one. With the later piece dropped,
        // `later` names the next piece not yet compared; with the earlier one dropped, the
        // kept piece is now at `later - 1`, and is compared again with every piece before it
        // (those between the two included). Each drop shortens the list, so this ends.
        let keeps_later = if stands_for(&stands, earlier) || stands_for(&stands, later) {
            stands_for(&stands, later)
        } else {
            deviation(later) < deviation(earlier)
        };
        for i in [earlier, later] {
            if let Some(known) = stands.get_mut(i) {
                *known = true;
            }
        }
        let drop = if keeps_later {
            later = later.saturating_sub(1);
            earlier
        } else {
            later
        };
        drop_index(&mut stands, drop);
        drop_index(&mut ssi.surface1_uv_curves, drop);
        drop_index(&mut ssi.surface2_uv_curves, drop);
        drop_index(&mut ssi.curves_3d, drop);
        drop_index(&mut ssi.curve_types, drop);
        drop_index(&mut ssi.deviations, drop);
    }
    Ok(())
}

/// Whether pieces `a` and `b` of `ssi`, the intersection of `surfaces`, are one
/// curve ([`drop_repeated_pieces`]): their ends meet either way round, and over their whole length
/// the two are either nearer to each other than two edges of the body are told apart by, or
/// proved to be traces of one branch ([`one_band`]). `false` for a piece [`piece_ends`] leaves
/// alone, and wherever that cannot be proved: both pieces are then kept.
///
/// Nearer than that is the kernel's own rule for a second curve of an intersection beside an edge
/// between the same two vertices: every point of each within the sum of their tolerances of the
/// other, over their whole lengths, is that edge, and a lens between the two is no face
/// (docs/booleans.md, "One edge or two"; `find_edge_proved_along`). Both its conditions hold here:
/// - **The vertices.** No vertex is made of a piece's own end. The mate takes one piece as the curve
///   of an edge that is there already, with its two vertices, and cuts it at those
///   ([`OffsetGeometryCreation::trim_extended_edge_ends`], then `replace_edge_curves_in`). Whichever
///   of the two pieces it takes, the edge and its two vertices are the same ones. An end that is
///   joined to a branch that goes on is taken for one point with that one's within `tol` as well
///   ([`continues_through_tangent_point`]).
/// - **The tolerances.** `tol`, the B-rep's, alone: the sum is that of the face's or the curve's,
///   which is no less, and the edge's own.
///
/// It says nothing of branches: two that stay as near as that over all of their length, the ends
/// included, count as one.
fn repeats(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    surfaces: [&Surface; 2],
    [a, b]: [usize; 2],
    tol: f64,
) -> Result<bool> {
    let (Some([a0, a1]), Some([b0, b1])) = (piece_ends(k, ssi, a)?, piece_ends(k, ssi, b)?) else {
        return Ok(false);
    };
    let deviation = |i: usize| ssi.deviations.get(i).copied().unwrap_or(f64::INFINITY);
    let within = tol + deviation(a) + deviation(b);
    if !within.is_finite() {
        return Ok(false);
    }
    let meet = |p: Point3, q: Point3| p.distance(q) <= within;
    let same_way = meet(a0.point, b0.point) && meet(a1.point, b1.point);
    let other_way = meet(a0.point, b1.point) && meet(a1.point, b0.point);
    let (Some(ca), Some(cb)) = (ssi.curves_3d.get(a), ssi.curves_3d.get(b)) else {
        return Ok(false);
    };
    // each way round whose ends meet is tried: two traces of one closed curve from one point
    // meet both ways, and only the way they run proves them one curve (#34749 review)
    for (meets, reversed) in [(same_way, false), (other_way, true)] {
        if !meets {
            continue;
        }
        if same_curve_within(k, ca, cb, reversed, tol)? {
            return Ok(true);
        }
        let matched = matched_pieces(k, ca, cb, reversed, TRACE_SPREAD * within)?;
        if let Some(pieces) = matched {
            if one_band(k, ssi, surfaces, [a, b], (reversed, pieces), [tol, within])? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// How many times finer than the rest an edge is intersected that ends at a corner worked out
/// before the mating ([`OffsetExecutive::known_corner`]).
const KNOWN_CORNER_MARCH: f64 = 64.0;

/// How many times the tolerance apart two traces of one branch may lie ([`one_band`]). A trace
/// within `d` of two surfaces that meet at the angle `θ` is within `d / sin θ` of their
/// intersection, so where the surfaces are nearly tangent the traces part by many times `d`. The
/// two traces of a mitre of #25995's dome, shelled 2.999, 2.9999 and 4 mm thick, part by 4 to
/// 16 times it.
const TRACE_SPREAD: f64 = 64.0;

/// Not upstream (#34749): whether pieces `a` and `b` of `ssi` are proved to trace one curve of the
/// intersection of `surfaces`: wherever the two part by more than `near_by`, the surfaces meet in
/// one curve only over a box that holds both ([`OneBranch`]). How near the surfaces are to each
/// other between the two is no answer: two curves with next to nothing between them are two.
/// `pieces` are the pairs of pieces the two are matched by ([`matched_pieces`], `b` run the other
/// way round when `reversed`).
///
/// Each trace has its curve in the parameters of either surface, and the surface under it is
/// proved near the trace at every parameter ([`trim_same_parameter_gap_bound_within`]). So at a
/// point of a trace the two surfaces are no farther apart than the two gaps, and the control
/// points of both traces' pieces bound the box. A pair that is not proved is halved, at most
/// [`MAX_HALVINGS`] times in all, widest first. Nothing is read at samples; what is not proved
/// keeps both pieces.
///
/// The gaps cost by far the most, and the more the smaller they are asked to be shown. So the
/// boxes answer first, for a gap of next to nothing: a pair whose box holds more than one curve
/// even then is halved, and two branches part without a gap worked out. Each box that will do says
/// how wide a gap it does for ([`OneBranch::widest`]), and the gaps are shown to be within the
/// narrowest of those over all these pairs at once, or within its own over a pair alone. Asked for
/// to a hundredth of `within`, whatever the boxes needed, they were 43 % of the time of a shell of
/// #20595's loft.
///
/// Pinned by the engine's `the_dome_of_25995_shells` and `the_dome_of_25995_shells_at_every_wall`:
/// without it an edge of the 2.999 and 4 mm walls with the bottom open, and of the 2.9999 mm wall
/// with the wide end open, ends at the tangent point where its branch comes twice, and
/// those walls are refused. And by `two_curves_with_a_third_midway_between_them_stay_two`: with the
/// middles between them read at four points of each knot span, one of the two was dropped.
///
/// # Errors
///
/// Those of the bounds; a cancellation.
fn one_band(
    k: &Kernel,
    ssi: &SurfaceIntersection,
    surfaces: [&Surface; 2],
    [a, b]: [usize; 2],
    (reversed, pieces): (bool, Vec<[f64; 4]>),
    [near_by, within]: [f64; 2],
) -> Result<bool> {
    const OP: &str = "offset_geometry_creation::one_band";
    let (Some(ca), Some(cb)) = (ssi.curves_3d.get(a), ssi.curves_3d.get(b)) else {
        return Ok(false);
    };
    let (CurveKind::BSpline(na), CurveKind::BSpline(nb)) = (ca.kind(), cb.kind()) else {
        return Ok(false);
    };
    let (na, nb) = (na.nurb_ref()?, nb.nurb_ref()?);
    // the traces in either surface's parameters: as they are, and in a plane
    let (mut flat, mut trims) = (Vec::new(), Vec::new());
    for uvs in [&ssi.surface1_uv_curves, &ssi.surface2_uv_curves] {
        for i in [a, b] {
            let Some(uv) = uvs.get(i).and_then(Option::as_ref) else {
                return Ok(false);
            };
            let Some(plane) = in_a_plane(uv) else {
                return Ok(false);
            };
            flat.push(plane);
            trims.push(uv);
        }
    }
    let ([a1, b1, a2, b2], [ta1, tb1, ta2, tb2]) = (flat.as_slice(), trims.as_slice()) else {
        return Ok(false);
    };
    let [one, two] = surfaces;
    let sides = [
        ([(one, *ta1), (two, *ta2)], ca),
        ([(one, *tb1), (two, *tb2)], cb),
    ];
    // how far the two surfaces are from each other at most where a trace says they meet, over a
    // stretch of either trace, shown no closer than it takes to be within `room`; `None` where that
    // is not proved to be anywhere near it
    let apart = |stretches: [[f64; 2]; 2], room: f64| -> Result<Option<f64>> {
        let mut most = 0.0_f64;
        for ((on, curve), range) in sides.into_iter().zip(stretches) {
            let mut both = 0.0;
            for (surface, uv) in on {
                let ends = [0.5 * room, 4.0 * room];
                let gap = trim_same_parameter_gap_bound_within(
                    k,
                    surface,
                    curve,
                    uv,
                    range,
                    0.125 * room,
                    ends,
                    None,
                )?;
                let Some(gap) = gap.filter(|gap| gap.is_finite()) else {
                    return Ok(None);
                };
                // (rounded up, as a bound: #35649 review; two that meet exactly stay at nought)
                if gap > 0.0 {
                    both = (Ivl::from(both) + Ivl::from(gap)).hi;
                }
            }
            most = most.max(both);
        }
        Ok(Some(most))
    };
    let probe = |c: &crate::nurbs::crv_basic::Curve| -> Vec<Point2> {
        let first = c.cpts().first();
        first.map(|p| Point2::new(p.x, p.y)).into_iter().collect()
    };
    let Some(branch) = OneBranch::of(k, surfaces, [&probe(a1), &probe(a2)])? else {
        return Ok(false);
    };
    let mut todo: std::collections::VecDeque<[f64; 4]> = pieces.into();
    let mut halvings = 0_usize;
    // the two halves of a pair, `None` where no more are made
    let mut halved = |[t0, t1, s0, s1]: [f64; 4]| -> Option<[[f64; 4]; 2]> {
        let (tm, sm) = (t0 + 0.5 * (t1 - t0), s0 + 0.5 * (s1 - s0));
        let inside = t0 < tm && tm < t1 && (s0 < sm) == (sm < s1) && sm != s0 && sm != s1;
        halvings += 1;
        (halvings <= MAX_HALVINGS && inside).then_some([[t0, tm, s0, sm], [tm, t1, sm, s1]])
    };
    let over = |pair: &[f64; 4]| {
        let [t0, t1, s0, s1] = *pair;
        [[t0.min(t1), t0.max(t1)], [s0.min(s1), s0.max(s1)]]
    };
    while !todo.is_empty() {
        // the pairs whose boxes will do, each with its box and the widest gap it does for
        let mut boxed = Vec::new();
        while let Some(pair) = todo.pop_front() {
            k.check_cancelled(OP)?;
            let [t0, t1, s0, s1] = pair;
            let (t, s) = ([t0, t1], [s0, s1]);
            if piece_bound(na, nb, t, s, reversed)?.is_some_and(|far| far <= near_by) {
                continue;
            }
            let ends = [
                [ca.evaluate_point(k, t0)?, ca.evaluate_point(k, t1)?],
                [cb.evaluate_point(k, s0)?, cb.evaluate_point(k, s1)?],
            ];
            let [[from, to], _] = ends;
            let boxes = (
                box_of(common_pieces(a1, b1, t, s, reversed)?),
                box_of(common_pieces(a2, b2, t, s, reversed)?),
            );
            if let ((Some(one), Some(two)), Ok(along)) = (boxes, (to - from).unitize()) {
                // (from the first end of the trace, so that the rounding follows the traces' size)
                let ends = ends.map(|trace| trace.map(|p| (p - from).dot(along)));
                let (boxes, along) = ([one, two], (along, ends));
                if let Some(room) =
                    branch.widest(k, boxes, along, [2e-2 * within, 16.0 * within])?
                {
                    boxed.push((pair, boxes, along, room));
                    continue;
                }
            }
            let Some(halves) = halved(pair) else {
                return Ok(false);
            };
            todo.extend(halves);
        }
        // all of them at once
        let all = boxed.iter().map(|(pair, .., room)| (over(pair), *room));
        let all = all.reduce(|([t, s], room), ([t1, s1], room1)| {
            let hull = |[a, b]: [f64; 2], [c, d]: [f64; 2]| [a.min(c), b.max(d)];
            ([hull(t, t1), hull(s, s1)], room.min(room1))
        });
        let Some((stretches, narrowest)) = all else {
            return Ok(true);
        };
        if apart(stretches, narrowest)?.is_some_and(|gap| gap <= narrowest) {
            return Ok(true);
        }
        for (pair, boxes, along, room) in boxed {
            k.check_cancelled(OP)?;
            let proved = match apart(over(&pair), room)? {
                Some(gap) => gap <= room || branch.over(k, boxes, along, gap)?,
                None => false,
            };
            if !proved {
                let Some(halves) = halved(pair) else {
                    return Ok(false);
                };
                todo.extend(halves);
            }
        }
    }
    Ok(true)
}

/// The box of the control points of a pair of [`common_pieces`] in a surface's parameters, `None`
/// where there is no pair.
fn box_of(pieces: Option<([crate::nurbs::crv_basic::Curve; 2], f64)>) -> Option<[[f64; 2]; 2]> {
    let (pair, rounding) = pieces?;
    let none = [f64::INFINITY, f64::NEG_INFINITY];
    let mut all = [none; 2];
    for p in pair.iter().flat_map(crate::nurbs::crv_basic::Curve::cpts) {
        for ([lo, hi], x) in all.iter_mut().zip([p.x, p.y]) {
            (*lo, *hi) = (lo.min(x - rounding), hi.max(x + rounding));
        }
    }
    Some(all)
}

/// The curve `uv` in a surface's parameters as one in the plane `z = 0`, for [`common_pieces`].
/// `None` for one that is not a clamped polynomial B-spline.
fn in_a_plane(uv: &Curve) -> Option<crate::nurbs::crv_basic::Curve> {
    let CurveKind::BSpline(spline) = uv.kind() else {
        return None;
    };
    let mut curve = spline.nurb_ref().ok()?.clone();
    if curve.is_rational() || !is_clamped(curve.knots(), curve.degree()) {
        return None;
    }
    for p in curve.cpts_mut() {
        p.z = 0.0;
    }
    Some(curve)
}

/// Not upstream (#34749): whether curves `a` and `b` (`b` taken the other way round when
/// `reversed`) lie within `within` of each other over their whole length, proved on control
/// points. Two traces of one intersection curve need not share a parameterisation, so `b` is
/// matched to `a` piece by piece: each of `a`'s knot spans is cut in four, the cut points dropped
/// onto `b` give the matching parameters of `b` (with the ends matched to the ends), and each
/// pair of pieces is brought to one basis (common degree, the union of their knots, one interval:
/// [`make_compatible_exact`]). Then `a(t) − b(φ(t)) = Σ Nᵢ(t) (Pᵢ − Qᵢ)` with `Nᵢ ≥ 0` summing to
/// one, so the largest distance between paired control points, plus rounding, bounds the
/// distance at every `t`, where `φ` is the continuous, increasing map the pieces define. Every
/// point of either curve then has a point of the other within that bound. The drops only choose
/// `φ`: the bound holds for any such map, so a poor match can fail the proof but never pass a
/// wrong one. A pair of pieces whose bound is over `within` is halved at the middle of `a`'s
/// piece, matched by a drop, and each half proved on its own, at most [`MAX_HALVINGS`] times in
/// the whole proof: as the pieces shrink, their control points close on the curves and `φ` on
/// the true match, so curves that are within `within` of each other prove where the quarters
/// alone do not (#20595's loft shelled 4 mm thick: two copies of a bridge 9e-5 mm apart bounded
/// 2.9e-4 on the quarters against 2e-4, and the wall was refused; #34749). Not proved (`false`,
/// the caller keeps both pieces): a pair that is not two clamped, non-rational 3D B-splines, a
/// drop that fails, matching parameters that do not increase, or a piece still over `within`
/// when the halvings run out.
///
/// Pinned by `copies_of_a_bridge_parametrised_differently_are_one_piece` and
/// `a_bump_between_the_sample_points_keeps_two_bridge_pieces_apart` (`step_gaps`) and by the
/// engine's `shells_of_a_loft_with_nearly_tangent_sides_build_at_every_wall`: a one-pass proof
/// refused the 4 mm walls, and samples instead of control points passed a bump, so a change
/// here (fewer halvings, samples, a looser bound) runs all three first (#34749).
///
/// # Errors
///
/// A cancellation; those of the drops, the piece extraction and the reversal.
pub(crate) fn same_curve_within(
    k: &Kernel,
    ca: &Curve,
    cb: &Curve,
    reversed: bool,
    within: f64,
) -> Result<bool> {
    Ok(matched_pieces(k, ca, cb, reversed, within)?.is_some())
}

/// The pairs of pieces [`same_curve_within`] is proved on, `a` on `[t0, t1]` with `b` on
/// `[s0, s1]` each, in the order of `a`: `[t0, t1, s0, s1]`. `None` where it is not proved.
///
/// # Errors
///
/// Those of [`same_curve_within`].
fn matched_pieces(
    k: &Kernel,
    ca: &Curve,
    cb: &Curve,
    reversed: bool,
    within: f64,
) -> Result<Option<Vec<[f64; 4]>>> {
    const OP: &str = "offset_geometry_creation::same_curve_within";
    let (CurveKind::BSpline(a), CurveKind::BSpline(b)) = (ca.kind(), cb.kind()) else {
        return Ok(None);
    };
    let (Ok(a), Ok(b)) = (a.nurb_ref(), b.nurb_ref()) else {
        return Ok(None);
    };
    if [a, b]
        .iter()
        .any(|c| c.is_rational() || !c.is_3d() || !is_clamped(c.knots(), c.degree()))
    {
        return Ok(None);
    }
    // (#34749 review) the bound is taken in the curves' own frame, so that its rounding follows
    // their size and not their distance from the origin: both are moved by `a`'s first control
    // point once, here (each coordinate then rounds once, at the moved value's size: one
    // operation more in [`piece_bound`]); the drops below use the curves as they are
    let origin = a.cpts().first().map(|c| (c.x, c.y, c.z));
    let local = |c: &crate::nurbs::crv_basic::Curve| {
        let mut c = c.clone();
        if let Some((x, y, z)) = origin {
            for p in c.cpts_mut() {
                p.x -= x;
                p.y -= y;
                p.z -= z;
            }
        }
        c
    };
    let (a_local, b_local) = (local(a), local(b));
    let (ia, ib) = (ca.natural_interval(), cb.natural_interval());
    let mut cuts = vec![ia.min()];
    let inner = a
        .knots()
        .iter()
        .copied()
        .filter(|&t| ia.min() < t && t < ia.max());
    let mut breaks = vec![ia.min()];
    breaks.extend(inner);
    breaks.push(ia.max());
    breaks.dedup();
    for span in breaks.windows(2) {
        let &[lo, hi] = span else { continue };
        // three cuts inside the span, then the stored knot itself: `lo + 1.0 * (hi - lo)` can
        // round short of `hi`, and the proof would then leave that tail of `a` unchecked
        // (#34749 review)
        cuts.extend([0.25, 0.5, 0.75].map(|f| lo + f * (hi - lo)));
        cuts.push(hi);
    }
    // the matching parameters on `b`, in `a`'s direction
    let (b_start, b_end) = if reversed {
        (ib.max(), ib.min())
    } else {
        (ib.min(), ib.max())
    };
    let mut matched = Vec::new();
    let last = cuts.len().saturating_sub(1);
    let mut from = None;
    for (i, &t) in cuts.iter().enumerate() {
        // each drop and each piece below solves or refines: a long curve stays cancellable
        k.check_cancelled(OP)?;
        let s = if i == 0 {
            b_start
        } else if i == last {
            b_end
        } else {
            let p = ca.evaluate_point(k, t)?;
            let drop =
                |from| cb.drop_point(k, &ib, p, None, within, from, SolverOperation::Minimize);
            let on = |d: &DroppedPoint| d.success && d.distance <= within;
            // from where the point before it fell, then over the whole curve: a local solve
            // can settle on another branch of a long curve
            let mut d = drop(from)?;
            if !on(&d) {
                d = drop(None)?;
            }
            if !on(&d) {
                // a point of `a` farther than `within` from `b`: not one curve
                return Ok(None);
            }
            d.parameter
        };
        from = Some(s);
        matched.push(s);
    }
    // the pairs of pieces still to prove, `a` on `[t0, t1]` with `b` on `[s0, s1]`, next last
    let mut todo: Vec<[f64; 4]> = cuts
        .windows(2)
        .zip(matched.windows(2))
        .rev()
        .filter_map(|(t, s)| match (t, s) {
            (&[t0, t1], &[s0, s1]) => Some([t0, t1, s0, s1]),
            _ => None,
        })
        .collect();
    let mut proved = Vec::new();
    let mut halvings = 0usize;
    while let Some([t0, t1, s0, s1]) = todo.pop() {
        k.check_cancelled(OP)?;
        let rising = if reversed { s1 < s0 } else { s0 < s1 };
        if !(t0 < t1 && rising) {
            return Ok(None);
        }
        let Some(bound) = piece_bound(&a_local, &b_local, [t0, t1], [s0, s1], reversed)? else {
            return Ok(None);
        };
        if !bound.is_finite() {
            return Ok(None);
        }
        if bound <= within {
            proved.push([t0, t1, s0, s1]);
            continue;
        }
        if halvings >= MAX_HALVINGS {
            return Ok(None);
        }
        halvings += 1;
        // the middle of `a`'s piece, dropped onto `b` from the middle of `b`'s, then over the
        // whole curve; a match outside `b`'s piece fails the rising check of a half
        let tm = t0 + 0.5 * (t1 - t0);
        let p = ca.evaluate_point(k, tm)?;
        let drop = |from| cb.drop_point(k, &ib, p, None, within, from, SolverOperation::Minimize);
        let on = |d: &DroppedPoint| d.success && d.distance <= within;
        let mut d = drop(Some(s0 + 0.5 * (s1 - s0)))?;
        if !on(&d) {
            d = drop(None)?;
        }
        if !on(&d) {
            return Ok(None);
        }
        todo.push([tm, t1, d.parameter, s1]);
        todo.push([t0, tm, s0, d.parameter]);
    }
    Ok(Some(proved))
}

/// The most times [`same_curve_within`] halves a pair of pieces in one proof: each halving costs
/// a drop and a refinement, and two curves that part by about `within` would halve forever.
/// #20595's 4 mm walls prove with a few dozen; fewer refuse them again (#34749).
const MAX_HALVINGS: usize = 256;

/// [`same_curve_within`]'s bound on one pair of pieces: the largest distance between paired control
/// points of [`common_pieces`], plus their rounding. `None` where they cannot be brought to one
/// basis.
///
/// # Errors
///
/// Those of the extraction and the reversal.
fn piece_bound(
    a: &crate::nurbs::crv_basic::Curve,
    b: &crate::nurbs::crv_basic::Curve,
    t: [f64; 2],
    s: [f64; 2],
    reversed: bool,
) -> Result<Option<f64>> {
    let Some(([pa, pb], rounding)) = common_pieces(a, b, t, s, reversed)? else {
        return Ok(None);
    };
    let mut worst = 0.0_f64;
    for (p, q) in pa.cpts().iter().zip(pb.cpts()) {
        let (dx, dy, dz) = (p.x - q.x, p.y - q.y, p.z - q.z);
        worst = worst.max((dx * dx + dy * dy + dz * dz).sqrt());
    }
    Ok(Some(worst + rounding))
}

/// `a` on `[t0, t1]` and `b` on `[s0, s1]` (run the other way round when `reversed`) brought to one
/// basis ([`make_compatible_exact`]), and the rounding of the difference of two of their paired
/// control points: that of the move into the curves' own frame ([`same_curve_within`]), the
/// extraction, the refinement and the subtraction
/// (`γ` of `8 p + 17` operations plus four per inserted control point, of the coordinates' size
/// in that frame: the source curves' poles as well as the pieces', since the extraction and the
/// refinement round at the size of the poles they combine, which can be far larger than the
/// pieces they give, #34749 review). `None` where the two cannot be brought to one basis.
///
/// # Errors
///
/// Those of the extraction and the reversal.
fn common_pieces(
    a: &crate::nurbs::crv_basic::Curve,
    b: &crate::nurbs::crv_basic::Curve,
    [t0, t1]: [f64; 2],
    [s0, s1]: [f64; 2],
    reversed: bool,
) -> Result<Option<([crate::nurbs::crv_basic::Curve; 2], f64)>> {
    let piece_a = a.extract_seg(t0, t1)?;
    let piece_b = if reversed {
        b.extract_seg(s1, s0)?.reversed()?
    } else {
        b.extract_seg(s0, s1)?
    };
    let before = piece_a.cpts().len() + piece_b.cpts().len();
    let mut pair = [piece_a, piece_b];
    if crate::nurbs::crv_tool::p2::make_compatible_exact(&mut pair).is_err() {
        return Ok(None);
    }
    let [pa, pb] = &pair;
    if pa.cpts().len() != pb.cpts().len() {
        return Ok(None);
    }
    // each control point the refinement adds is a convex combination of two others, a few
    // roundings more on the points it moves (#34749 review)
    let inserted = (2 * pa.cpts().len()).saturating_sub(before);
    let ops = 8 * pa.degree() + 17 + 4 * inserted;
    let all = [a, b, pa, pb]
        .into_iter()
        .flat_map(crate::nurbs::crv_basic::Curve::cpts);
    let size = all.fold(0.0_f64, |m, p| {
        m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs())
    });
    let rounding = gamma(ops) * size;
    Ok(Some((pair, rounding)))
}

/// Not upstream (#34749): whether two rails of a cap run over one interval: their ends are the
/// same to the rounding of parameters of their size ([`are_same`]). Upstream asks for `1e-12`
/// whatever the size: the chamfer of a spline outline ran over 139 mm, its two rails' ends were cut
/// `1.2e-12` apart, 40 units in the last place, and its shell was refused. Nor are they further apart
/// than a millionth of the shorter one's length, which that rounding passes where a short interval starts
/// far from zero (#39522 review).
fn one_interval(a: &Extent1d, b: &Extent1d) -> bool {
    let most = 1e-6 * (a.max() - a.min()).min(b.max() - b.min());
    let same = |x: f64, y: f64| are_same(x, y) && (x - y).abs() <= most;
    same(a.min(), b.min()) && same(a.max(), b.max())
}

/// Removes the element at `index` when it exists; an out-of-range index leaves the list as is.
fn drop_index<T>(list: &mut Vec<T>, index: usize) {
    let mut at = 0usize;
    list.retain(|_| {
        let keep = at != index;
        at += 1;
        keep
    });
}

/// Not upstream (tangency-labs/solidcraft#16727): whether `old` on `old_ivl` lies on `new` on
/// `new_ivl`: its points a quarter, a half and three quarters of the way along its interval each
/// drop onto `new` within `tol` (a global drop, so the two curves' parameterisations need not
/// agree). Ends that agree prove nothing about the curve between them: a face turned about a hinge
/// through both ends of one of its edges keeps those ends while the edge between them moves. With
/// the two ends, these are five points: for a line or a conic (the exact class of a plane
/// face's edges), five points on another of the same plane determine it, so the old curve lies on
/// the new one exactly when they agree; for a freeform edge they are a check at the edge's
/// tolerance, not a proof.
///
/// Not upstream (#24961): nor do the five points say anything between them. The offsets of an
/// edge on two faces tangent there only within the tangency angle `θ` agree at both ends and
/// wherever the faces' normals do (a Form's patches at their shared stations, a quarter, a half
/// and three quarters among them), and lie up to `2 d sin(θ / 2)` apart between
/// ([`parts_between_breakpoints`]).
fn curve_lies_on(
    k: &Kernel,
    old: &Curve,
    old_ivl: &Extent1d,
    new: &Curve,
    new_ivl: &Extent1d,
    tol: f64,
) -> Result<bool> {
    for f in [0.25, 0.5, 0.75] {
        let p = old.evaluate_point(k, old_ivl.evaluate(f))?;
        let d = new.drop_point(k, new_ivl, p, None, tol, None, SolverOperation::Minimize)?;
        if !(d.success && d.distance <= tol) {
            return Ok(false);
        }
    }
    Ok(!parts_between_breakpoints(
        k, old, old_ivl, new, new_ivl, tol,
    )?)
}

/// The two offset copies of an edge, one moved with each of its faces, read at points the edge's
/// own offset has to pass near (`mate_edges`, not upstream, #34749).
///
/// Two offset sheets can cross more than once near an edge whose faces meet at a small angle `a`.
/// In a section across the edge, with `s` measured along one sheet from its own copy and `c` the
/// difference of the sheets' curvatures, they cross where `c s^2 / 2 + a s = d a^2 / 2` for an
/// offset by `d`. The root that goes over to the edge itself as `d` shrinks is always the one
/// nearer to the copy, by either sheet, so of two curves that run beside the copies the nearer
/// one is the edge's offset.
///
/// Pinned by `the_four_corners_of_a_lofted_shell_are_alike` (engine): without it, walls of 3.45,
/// 3.55, 3.75 and 4.9 mm in #20595's loft take the other root at one or two corners.
struct CopiesOfEdge {
    /// A quarter, half and three quarters along each copy: the ends are left out, since the
    /// neighbours' offsets cut the copies there.
    points: Vec<Point3>,
}

impl CopiesOfEdge {
    fn of<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        uses: [O; 2],
    ) -> Result<Self> {
        let mut points = Vec::new();
        for u in uses {
            for t in [0.25, 0.5, 0.75] {
                points.push(edgeuse_normalized_evaluate(
                    k, brep, u, t, false, false, true,
                )?);
            }
        }
        Ok(Self { points })
    }

    /// Whether `a` lies nearer to the copies than `b`, by the largest distance of the points that
    /// both curves pass beside. `None` where no point tells, as for two pieces of one curve, or
    /// where the two are as near within `tol`.
    ///
    /// Each curve is read over the interval the edge would keep of it: a curve can run on past its
    /// trims and come nearer to the copies there, and that part is cut away once it is chosen
    /// (#34749 review).
    ///
    /// Pinned by `a_curve_nearer_only_past_its_trims_is_not_the_nearer_one`.
    fn nearer(
        &self,
        k: &Kernel,
        (a, a_kept): (&Curve, &Extent1d),
        (b, b_kept): (&Curve, &Extent1d),
        tol: f64,
    ) -> Result<Option<bool>> {
        let mut far: Option<(f64, f64)> = None;
        for p in &self.points {
            let (Some(da), Some(db)) = (
                beside(k, a, a_kept, *p, tol)?,
                beside(k, b, b_kept, *p, tol)?,
            ) else {
                continue;
            };
            let (fa, fb) = far.unwrap_or((0.0, 0.0));
            far = Some((fa.max(da), fb.max(db)));
        }
        Ok(far.and_then(|(a, b)| ((a - b).abs() > tol).then_some(a < b)))
    }
}

/// The distance of `p` from `c` over `ivl` where its nearest point lies inside it; `None` at an end
/// of it, beyond which another piece of the same curve may go on.
fn beside(k: &Kernel, c: &Curve, ivl: &Extent1d, p: Point3, tol: f64) -> Result<Option<f64>> {
    let d = c.drop_point(k, ivl, p, None, tol, None, SolverOperation::Minimize)?;
    if !d.success {
        return Ok(None);
    }
    let foot = c.evaluate_point(k, d.parameter)?;
    for end in [ivl.min(), ivl.max()] {
        if distance(foot, c.evaluate_point(k, end)?) <= tol {
            return Ok(None);
        }
    }
    Ok(Some(d.distance))
}

/// Not upstream (#24961): whether `old` over `old_ivl` leaves `new` between its breakpoints: one
/// of four points inside each span is farther than `tol` from `new`. A drop that sees such a
/// point decides with "Certify geometry" off; with it on the distance must be proved
/// ([`bspline_curve_distance_lower_bound`]). `false` for a pair that is not two clamped,
/// non-rational 3D B-splines.
fn parts_between_breakpoints(
    k: &Kernel,
    old: &Curve,
    old_ivl: &Extent1d,
    new: &Curve,
    new_ivl: &Extent1d,
    tol: f64,
) -> Result<bool> {
    let (CurveKind::BSpline(a), CurveKind::BSpline(b)) = (old.kind(), new.kind()) else {
        return Ok(false);
    };
    let (Ok(a), Ok(b)) = (a.nurb_ref(), b.nurb_ref()) else {
        return Ok(false);
    };
    if [a, b]
        .iter()
        .any(|c| c.is_rational() || !c.is_3d() || !is_clamped(c.knots(), c.degree()))
    {
        return Ok(false);
    }
    // (with twice the rounding of evaluating a point of `old`: `γ_(12 p + 4)` of its size)
    let size = (a.cpts().iter().flat_map(|c| [c.x, c.y, c.z])).fold(0.0_f64, |m, x| m.max(x.abs()));
    let want = tol + 2.0 * gamma(12 * a.degree() + 4) * size;
    let inner = a.knots().iter().copied();
    let mut breaks = vec![old_ivl.min()];
    breaks.extend(inner.filter(|&t| old_ivl.min() < t && t < old_ivl.max()));
    breaks.push(old_ivl.max());
    breaks.dedup();
    let mut reached = None;
    for span in breaks.windows(2) {
        let &[lo, hi] = span else { continue };
        for f in [0.125, 0.375, 0.625, 0.875] {
            let p = old.evaluate_point(k, lo + f * (hi - lo))?;
            let drop =
                |from| new.drop_point(k, new_ivl, p, None, tol, from, SolverOperation::Minimize);
            let within = |d: &DroppedPoint| d.success && d.distance <= tol;
            // From where the point before it fell, then over the whole curve.
            let mut d = drop(reached)?;
            if reached.is_some() && !within(&d) {
                d = drop(None)?;
            }
            if within(&d) {
                reached = Some(d.parameter);
            } else if k.uncertified() || bspline_curve_distance_lower_bound(k, b, p, want)? >= want
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not upstream (#24961): the parameter at which the lifted curve `lifted` passes the point the
/// UV curve `uv` has at `t` on `surface`, `None` where it does not. A lift keeps its UV curve's
/// interval, not always its parameter: an iso curve runs at one speed, a UV curve continued past
/// its ends does not.
fn lifted_parameter_at(
    k: &Kernel,
    lifted: &Curve,
    surface: &Surface,
    uv: &Curve,
    t: f64,
    tol: f64,
) -> Result<Option<f64>> {
    let at = uv.evaluate_point(k, t)?;
    let on = surface.evaluate_point(k, Point2::new(at.x, at.y))?;
    if (lifted.evaluate_point(k, t)? - on).length() <= tol {
        return Ok(Some(t));
    }
    let nearest = lifted.drop_point(
        k,
        &lifted.natural_interval(),
        on,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    Ok(nearest.success.then_some(nearest.parameter))
}

/// Not upstream (#24961): whether the offsets of one edge on its two faces meet at both ends
/// within `tol`: `uv`'s on `surface` and `other_uv`'s on `other`, in either direction. They do
/// where the faces share a tangent plane at the edge's vertices.
fn offset_edges_meet(
    k: &Kernel,
    surface: &Surface,
    uv: &Curve,
    other: &Surface,
    other_uv: &Curve,
    tol: f64,
) -> Result<bool> {
    let ends = |surface: &Surface, uv: &Curve| -> Result<[Point3; 2]> {
        let over = uv.natural_interval();
        let at = |t: f64| -> Result<Point3> {
            let p = uv.evaluate_point(k, t)?;
            surface.evaluate_point(k, Point2::new(p.x, p.y))
        };
        Ok([at(over.min())?, at(over.max())?])
    };
    let [a, b] = ends(surface, uv)?;
    let [c, d] = ends(other, other_uv)?;
    let within = |p: Point3, q: Point3| (p - q).length() <= tol;
    Ok((within(a, c) && within(b, d)) || (within(a, d) && within(b, c)))
}

/// Whether `c` is a line or a conic, the kinds [`exact_piece`] gives (`IsKindOf(SmLine_TYPE)`
/// or `IsKindOf(SmEllipse_TYPE)`).
fn is_exact_kind(c: &Curve) -> bool {
    matches!(c.kind(), CurveKind::Line(_) | CurveKind::Ellipse(_))
}

/// Not upstream (#18922): the UV box, on one surface, of the UV curves of the pieces of an
/// intersection that [`exact_piece`] may replace (neither a line nor a conic): the union of
/// their certified boxes ([`Curve::certified_bounding_box`]). `None` when there is no such
/// piece, or a piece has no UV curve or no certified box.
fn marched_uv_box(k: &Kernel, curves: &[Curve], uv: &[Option<Curve>]) -> Result<Option<Extent2d>> {
    let mut out: Option<Extent2d> = None;
    for (c, uv) in curves.iter().zip(uv) {
        if is_exact_kind(c) {
            continue;
        }
        let Some(uv) = uv else {
            return Ok(None);
        };
        let Some(b) = uv.certified_bounding_box(k, &uv.natural_interval())? else {
            return Ok(None);
        };
        let b = Extent2d::from_points(
            Point2::new(b.min_at(0), b.min_at(1)),
            Point2::new(b.max_at(0), b.max_at(1)),
        );
        out = Some(match out {
            Some(o) => o.union(&b),
            None => b,
        });
    }
    Ok(out)
}

/// A plane `surface` cut to `domain` (its natural domain is its analytic one): its NURB,
/// whose box sizes `IntersectWithPlane`'s line, spans `domain` only. Any other surface is
/// left as it is.
fn cut_plane_to(k: &Kernel, surface: &mut Surface, domain: &Extent2d) -> Result<()> {
    if surface.type_code() == PLANE_TYPE {
        surface.adjust_step_uv_domain(k, domain)?;
    }
    Ok(())
}

/// Not upstream (#18922): where [`exact_piece`]'s candidates are sought on an analytic copy:
/// the marched pieces' UV box `marched` grown by a quarter of its larger side each way (the
/// ends of a piece well inside), within the copy's `domain`. A candidate need only run
/// through a piece's start, middle and end, which lie in `marched`; a line or conic built
/// over this box is exact to the box's size times the rounding unit, not the domain's.
/// `None` when the two are apart (no candidate).
fn exact_search_domain(marched: &Extent2d, domain: &Extent2d) -> Option<Extent2d> {
    let mut grown = *marched;
    let reach = 0.25 * marched.max_dimension();
    grown.expand_absolute(reach);
    domain.intersect(&grown).ok()
}

/// The fork's `sm_ExactPiece` (tangency-labs/smlib@fddc366, WR-495): the exact line or
/// conic of `exact` that `marched` (a marched intersection piece) approximates, as a
/// copy over the same span: from `marched`'s start point to its end point, the way
/// round through its middle (all of a closed conic for a closed piece). `None` when no
/// line or conic of `exact` runs through all three points within `tol`.
///
/// Not upstream (#21301): `planes` are the two surfaces' planes (origin, unit normal) when
/// both are planes. Their one line is then also taken where each point is within `tol` of
/// both planes ([`within_of_plane`]), as the B-rep holds an edge point on its faces, though
/// it is farther than `tol` from the line. That is where the planes meet at a small angle:
/// a point within `tol` of two planes whose normals make the angle `φ` is within
/// `tol / min(sin(φ/2), cos(φ/2))` of their line, and no closer bound holds (the point
/// `±tol` from each plane along the normals' difference or sum is that far). Between two
/// planes 10° apart the marched piece of their B-spline extensions, within 8.7e-7 of each,
/// is 1.0000000014e-5 from the line (`a_draft_moves_a_face`, away from the wall above). The
/// line is the planes' exact intersection whatever the angle; the three points only fix
/// its span, and the caller still drops the piece on both extended surfaces within `tol`.
fn exact_piece(
    k: &Kernel,
    marched: &Curve,
    exact: &[Curve],
    tol: f64,
    planes: Option<[(Point3, Vec3); 2]>,
) -> Result<Option<ExactPiece>> {
    let ivl = marched.natural_interval();
    // start, middle, end
    let p = [
        marched.evaluate_point(k, ivl.min())?,
        marched.evaluate_point(k, ivl.evaluate(0.5))?,
        marched.evaluate_point(k, ivl.max())?,
    ];
    for candidate in exact {
        // (a line or a conic: `IsKindOf(SmLine_TYPE)` or `IsKindOf(SmEllipse_TYPE)`, which
        // only those kinds answer)
        let (line, of_kind) = match candidate.kind() {
            CurveKind::Line(l) => (true, ExactKind::Line(l)),
            CurveKind::Ellipse(e) => (false, ExactKind::Conic(e)),
            _ => continue,
        };
        let mut t = [0.0_f64; 3];
        let mut on = true;
        for (tk, pk) in t.iter_mut().zip(p.iter()) {
            if !on {
                break;
            }
            *tk = candidate.step_inversion(k, *pk)?;
            let on_curve = candidate.evaluate_step_point(k, *tk)?;
            on = distance(on_curve, *pk) <= tol
                || (line
                    && planes.is_some_and(|planes| {
                        planes
                            .iter()
                            .all(|&(origin, normal)| within_of_plane(*pk, origin, normal, tol))
                    }));
        }
        if !on {
            continue;
        }
        let [t0, t1, t2] = t;
        let [p0, _, p2] = p;
        let span = if line {
            Extent1d::from_min_max(smos_min(t0, t2), smos_max(t0, t2))
        } else {
            // a conic: its STEP parameter is its angle in degrees
            let turn = 360.0;
            // `angle` moved into (from, from + turn]; the turns are counted so that a
            // parameter far outside a turn cannot loop without bound (the angles are
            // a conic's STEP parameters, within a few turns)
            let after = |mut angle: f64, from: f64| -> Result<f64> {
                let mut turns = 0_u32;
                while angle <= from {
                    angle += turn;
                    turns += 1;
                    if turns > MAX_EXACT_PIECE_TURNS {
                        return Err(SolidError::NotConverged {
                            operation: OP_EXACT_PIECE,
                            iterations: turns,
                        });
                    }
                }
                while angle > from + turn {
                    angle -= turn;
                    turns += 1;
                    if turns > MAX_EXACT_PIECE_TURNS {
                        return Err(SolidError::NotConverged {
                            operation: OP_EXACT_PIECE,
                            iterations: turns,
                        });
                    }
                }
                Ok(angle)
            };
            if distance(p0, p2) <= tol {
                Extent1d::from_min_max(t0, t0 + turn)
            } else if after(t1, t0)? < after(t2, t0)? {
                Extent1d::from_min_max(t0, after(t2, t0)?)
            } else {
                Extent1d::from_min_max(t2, after(t0, t2)?)
            }
        };
        // (the candidate's copy, as `Curve::copy` makes it, over the span)
        return Ok(Some(match of_kind {
            ExactKind::Line(l) => {
                let mut copy = l.copy();
                copy.adjust_step_interval(&span)?;
                ExactPiece::Line(copy)
            }
            ExactKind::Conic(e) => {
                let mut copy = e.copy(k)?;
                copy.adjust_step_interval(k, &span, None)?;
                ExactPiece::Conic(copy)
            }
        }));
    }
    Ok(None)
}

/// Not upstream (#21301): whether `p` is within `tol` of the plane through `origin` with the
/// unit normal `normal`, certified: the computed `|(p - origin) . normal|` with a bound on its
/// rounding, as [`crate::boolean`]'s coincident strip bounds it (the difference rounds by
/// `γ_1` and the dot by `γ_3` of `|p - origin|` per component, the normal is unit within
/// `γ_8`), is at most `tol`. A non-finite value is not within.
fn within_of_plane(p: Point3, origin: Point3, normal: Vec3, tol: f64) -> bool {
    let w = p - origin;
    let bound = (w.dot(normal).abs() * (1.0 + gamma(8))
        + 2.0 * (gamma(1) + gamma(3)) * w.length() * (1.0 + gamma(5)))
        * (1.0 + gamma(2));
    bound <= tol
}

/// `piece` ([`exact_piece`]) reversed where it runs against `curve`, the curve it was
/// found through: their tangents at their middles point apart. `exact_piece` gives a
/// line or conic in its own direction (a conic's angle increasing), from whichever of
/// `curve`'s ends that direction leaves; a closed `curve`'s piece starts at its start, so
/// both middles are the point half way round. `op` names the caller.
///
/// # Errors
///
/// Those of the evaluations and the reversal; a defect where an evaluation gives no
/// tangent.
fn run_as(k: &Kernel, piece: &mut ExactPiece, curve: &Curve, op: &'static str) -> Result<()> {
    let old = curve.evaluate(k, curve.natural_interval().evaluate(0.5), 1, true, true)?;
    let (new, piece_ivl) = {
        let probe = Curve::from(piece.clone());
        let ivl = probe.natural_interval();
        (probe.evaluate(k, ivl.evaluate(0.5), 1, true, true)?, ivl)
    };
    let (Some(old_tangent), Some(new_tangent)) = (old.get(1), new.get(1)) else {
        return Err(defect(op, NO_TANGENT, SM_ERR));
    };
    if old_tangent.dot(*new_tangent) < 0.0 {
        piece.reverse_parameterization(k, &piece_ivl)?;
    }
    Ok(())
}

/// The kind of a candidate of [`exact_piece`].
enum ExactKind<'a> {
    Line(&'a Line),
    Conic(&'a Ellipse),
}

/// An exact piece ([`exact_piece`]): a line or a conic.
#[derive(Debug, Clone)]
enum ExactPiece {
    Line(Line),
    Conic(Ellipse),
}

impl ExactPiece {
    /// `ReverseParameterization(ivl)` of the line or conic, as
    /// [`Curve::reverse_parameterization`] does it for a curve of its own (no owner).
    fn reverse_parameterization(&mut self, k: &Kernel, ivl: &Extent1d) -> Result<()> {
        match self {
            Self::Line(l) => {
                let _ = l.reverse_parameterization(ivl);
            }
            Self::Conic(e) => {
                e.reverse_parameterization(k, ivl, None)?;
            }
        }
        Ok(())
    }

    /// `AssertValid(NULL, SM_LEVEL_2, SM_NO_WALK)` of the line or conic.
    fn assert_valid(&mut self, k: &Kernel) -> Result<bool> {
        match self {
            Self::Line(l) => l.assert_valid(k, None, false, ObjectKey(0)),
            Self::Conic(c) => c.assert_valid(k, None, false, ObjectKey(0), ObjectKey(0)),
        }
    }
}

impl From<ExactPiece> for Curve {
    fn from(piece: ExactPiece) -> Self {
        match piece {
            ExactPiece::Line(l) => Self::from(l),
            ExactPiece::Conic(e) => Self::from(e),
        }
    }
}

/// A cone or cylinder copy grown along its axis by `margin` at each end of its STEP v
/// domain (its axial height), no farther than the cone reaches (its apex): for
/// [`make_edges_on_analytics_exact`]'s intersection of the faces' surfaces (#16587).
/// Other surfaces are left as they are. The growth and the snap of
/// [`crate::surface::cone::Cone`]'s plane intersection onto its domain's ends are both in
/// STEP v, which for a cone or cylinder is axial length (a point of the axis is
/// `origin + v·axis`), so `margin` compares directly with the snap distance.
fn grow_along_axis(k: &Kernel, s: &mut Surface, margin: f64) -> Result<()> {
    let ty = s.type_code();
    if ty != CYLINDER_TYPE && ty != CONE_TYPE {
        return Ok(());
    }
    let domain = s.step_uv_domain();
    let max = s.max_analytic_domain(k)?;
    let (lo, hi) = (domain.min().y, domain.max().y);
    let new_lo = smos_max(lo - margin, smos_min(lo, max.min().y));
    let new_hi = smos_min(hi + margin, smos_max(hi, max.max().y));
    if new_lo == lo && new_hi == hi {
        return Ok(());
    }
    s.adjust_step_uv_domain(
        k,
        &Extent2d::from_bounds(domain.min().x, new_lo, domain.max().x, new_hi),
    )
}

/// An edge [`make_edges_on_analytics_exact`] would give an exact curve.
struct ExactEdge {
    edge: EdgeId,
    piece: Curve,
    /// The piece's points at its start and end (its natural interval's ends).
    ends: [Point3; 2],
    faces: [FaceId; 2],
    /// Its start and end vertices.
    vertices: [Option<VertexId>; 2],
}

/// The ends at `v` of edge `e` as it will be: the exact piece's ends for a kept
/// [`ExactEdge`], else the ends of its curve over its interval (none without a curve).
fn edge_ends_at(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    exact: &[ExactEdge],
    kept: &[bool],
) -> Result<Vec<Point3>> {
    let mut out = Vec::new();
    if let Some(x) = exact
        .iter()
        .zip(kept)
        .find_map(|(x, &keep)| (keep && x.edge == e).then_some(x))
    {
        for (end, vertex) in x.ends.iter().zip(x.vertices) {
            if vertex == Some(v) {
                out.push(*end);
            }
        }
        return Ok(out);
    }
    let Some(curve) = topo_edge::curve(b, e)? else {
        return Ok(out);
    };
    let ivl = topo_edge::interval(b, e)?;
    let (start, end) = topo_edge::start_end_vertices(b, e)?;
    if start == Some(v) {
        out.push(curve.evaluate_point(k, ivl.min())?);
    }
    if end == Some(v) {
        out.push(curve.evaluate_point(k, ivl.max())?);
    }
    Ok(out)
}

/// Whether vertex `v` may move to `target`: by no more than the smallest of its own
/// tolerance and those of the edges it bounds, and every end at `v` of each of those
/// edges, as it will be ([`edge_ends_at`]), within that distance of `target`. A NaN
/// tolerance or distance does not fit.
fn vertex_move_fits(
    k: &Kernel,
    b: &Brep,
    v: VertexId,
    target: Point3,
    exact: &[ExactEdge],
    kept: &[bool],
) -> Result<bool> {
    let edges = crate::topology::vertex::edges(b, v, None)?;
    let mut tolerances = vec![crate::topology::vertex::tolerance(b, v)?];
    for &e in &edges {
        tolerances.push(topo_edge::tolerance(b, e)?);
    }
    let Some(allowed) = smallest_tolerance(&tolerances) else {
        return Ok(false);
    };
    if !move_within(distance(b.vertex(v)?.point, target), allowed) {
        return Ok(false);
    }
    for &e in &edges {
        for end in edge_ends_at(k, b, e, v, exact, kept)? {
            if !move_within(distance(end, target), allowed) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The smallest of `tolerances`, or `None` when any is NaN (`f64::min` would skip it) or
/// there are none.
fn smallest_tolerance(tolerances: &[f64]) -> Option<f64> {
    let mut smallest: Option<f64> = None;
    for &t in tolerances {
        if t.is_nan() {
            return None;
        }
        smallest = Some(smallest.map_or(t, |s| s.min(t)));
    }
    smallest
}

/// Whether the parameter range `[a, b]` (either order) of a coincident solution covers the
/// curve's natural interval `ivl`, each end within a scaled zero of the interval's.
fn covers_curve(a: f64, b: f64, ivl: &Extent1d) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() <= EFF_ZERO * (1.0 + y.abs());
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    (lo < ivl.min() || near(lo, ivl.min())) && (hi > ivl.max() || near(hi, ivl.max()))
}

/// Not upstream (solidcraft#41710): whether `curve` lies on the plane `surface` (over `domain`)
/// from one of `ends` (each a parameter and the surface's parameters there) to the other, within
/// `tol`, and each end is where the curve ends or where `domain` does. A plane goes on past its
/// domain, so such an end is no place where the plane cuts the curve or leaves it: how far the
/// neighbour's plane was carried on decides where it is. `false` for a surface of another kind.
///
/// # Errors
///
/// Those of the evaluations.
fn runs_along_plane(
    k: &Kernel,
    curve: &Curve,
    ends: [(f64, Point2); 2],
    surface: &Surface,
    domain: &Extent2d,
    tol: f64,
) -> Result<bool> {
    if !matches!(
        surface.kind(),
        SurfaceKind::Plane(_) | SurfaceKind::BSpline(_)
    ) || !surface.is_planar(k, tol)?.is_planar
    {
        return Ok(false);
    }
    let ivl = curve.natural_interval();
    for (t, uv) in ends {
        let at = curve.evaluate_point(k, t)?;
        let mut over = false;
        for end in [ivl.min(), ivl.max()] {
            over |= distance(at, curve.evaluate_point(k, end)?) <= tol;
        }
        for side in [
            Point2::new(domain.min().x, uv.y),
            Point2::new(domain.max().x, uv.y),
            Point2::new(uv.x, domain.min().y),
            Point2::new(uv.x, domain.max().y),
        ] {
            // the solver's end is up to `tol` past the domain
            over |= distance(at, surface.evaluate_point(k, side)?) <= 2.0 * tol;
        }
        if !over {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#40370): where `curve` touches `surface` (over `domain`) between `ends` (each a
/// parameter and the surface's parameters there), a stretch on which it stays within `tol` of
/// the surface: it comes up to the surface, or dips through it, and turns back. `None` where
/// it does not: it runs along the surface, crosses it and goes on, or dips past `tol`.
///
/// Along the curve, its height over the surface changes at the sine of the angle between them.
/// Where that sine has one sign at one end and the other at the other, it is zero between: the
/// curve is nearest the surface there, or deepest under it, and both ends stand off by more,
/// past the rounding of the heights ([`within_contact_tol`]).
///
/// # Errors
///
/// Those of the evaluations and the drops, and [`SolidError::Cancelled`].
fn touch_between(
    k: &Kernel,
    curve: &Curve,
    ends: [(f64, Point2); 2],
    surface: &Surface,
    domain: &Extent2d,
    tol: f64,
) -> Result<Option<Point3>> {
    const OP: &str = "offset_geometry_creation::touch_between";
    // the curve's point at `t`, its height over the surface and the sine there; `None` where
    // the point does not drop square onto the surface
    let measure =
        |t: f64, guess: Point2| -> Result<Option<(Point3, f64, f64)>> {
            let pv = curve.evaluate(k, t, 1, true, true)?;
            let [point, along, ..] = pv[..] else {
                return Err(defect(OP, SHORT_JET, SM_ERR));
            };
            let Ok(tangent) = along.unitize() else {
                return Ok(None);
            };
            let dropped = surface.drop_point::<NoObject>(
                k,
                point,
                domain,
                &DropPointOptions {
                    guess_uv: Some(guess),
                    ..DropPointOptions::default()
                },
            )?;
            if !dropped.success {
                return Ok(None);
            }
            let foot = surface.evaluate_point(k, dropped.result_uv)?;
            let normal = surface.evaluate_normal(k, dropped.result_uv, Side::Left, Side::Left)?;
            let away = point - foot;
            let height = away.dot(normal);
            Ok(((away - normal * height).length() <= tol)
                .then(|| (point, height, tangent.dot(normal))))
        };
    let [(mut lo, uv), (mut hi, uv_hi)] = ends;
    let (Some((p_lo, h_lo, mut s_lo)), Some((_, h_hi, mut s_hi))) =
        (measure(lo, uv)?, measure(hi, uv_hi)?)
    else {
        return Ok(None);
    };
    let turns = s_lo * s_hi < 0.0;
    if !turns {
        return Ok(None);
    }
    // the sine's zero, by false position; an end kept twice running has its sine halved
    // (the Illinois rule), so both close in
    let (mut kept, mut last) = (0, f64::NAN);
    for _ in 0..64 {
        k.check_cancelled(OP)?;
        let t = (lo * s_hi - hi * s_lo) / (s_hi - s_lo);
        let Some((point, height, sine)) = measure(t, uv)? else {
            return Ok(None);
        };
        let settled = (t - last).abs() <= 4.0 * f64::EPSILON * t.abs().max(1.0);
        last = t;
        let between = lo.min(hi) < t && t < lo.max(hi);
        if sine == 0.0 || settled || !between {
            // the two ends stand off to one side of it
            let size = p_lo.max_dimension();
            let off = |h: f64| !within_contact_tol((h - height).abs(), 0.0, size);
            let touch = (h_lo - height) * (h_hi - height) > 0.0
                && off(h_lo)
                && off(h_hi)
                && height.abs() <= tol;
            return Ok(touch.then_some(point));
        }
        if (sine > 0.0) == (s_hi > 0.0) {
            (hi, s_hi) = (t, sine);
            if kept == 1 {
                s_lo *= 0.5;
            }
            kept = 1;
        } else {
            (lo, s_lo) = (t, sine);
            if kept == -1 {
                s_hi *= 0.5;
            }
            kept = -1;
        }
    }
    Ok(None)
}

/// Not upstream (#40621): where `curve` touches `surface` beside its point at `t`, which drops
/// onto the surface at `uv`: one crossing of a dip, or a place the curve comes near and turns
/// back. The stretch about the point is doubled, from `tol` on, until it holds a touch
/// ([`touch_between`]). A side stops growing once the curve stands off by eight times `tol`
/// there: past the crossing of a dip `tol` deep, a bend that is even stands off by that much as
/// far on as twice the way to its bottom. `None` once both sides have stopped: the curve crosses
/// the surface there and goes on.
///
/// # Errors
///
/// Those of [`touch_between`] and of the evaluations.
fn touch_beside(
    k: &Kernel,
    curve: &Curve,
    (t, uv): (f64, Point2),
    surface: &Surface,
    domain: &Extent2d,
    tol: f64,
) -> Result<Option<Point3>> {
    const OP: &str = "offset_geometry_creation::touch_beside";
    let pv = curve.evaluate(k, t, 1, true, true)?;
    let speed = pv.get(1).map_or(0.0, |d| d.length());
    let whole = curve.natural_interval();
    // (none for a curve that stops, or a step too small to be one: the doubling ends)
    let mut half = tol / speed;
    let (mut ends, mut grows) = ([t, t], [true, true]);
    while half > 0.0 && half < whole.length() && grows.contains(&true) {
        k.check_cancelled(OP)?;
        for (end, (grows, half)) in ends.iter_mut().zip(grows.iter().zip([-half, half])) {
            if *grows {
                *end = (t + half).max(whole.min()).min(whole.max());
            }
        }
        let touch = touch_between(k, curve, ends.map(|t| (t, uv)), surface, domain, tol)?;
        if touch.is_some() {
            return Ok(touch);
        }
        for (end, grows) in ends.iter().zip(&mut grows) {
            let point = curve.evaluate_point(k, *end)?;
            let options = DropPointOptions {
                guess_uv: Some(uv),
                ..DropPointOptions::default()
            };
            let dropped = surface.drop_point::<NoObject>(k, point, domain, &options)?;
            *grows = *grows && dropped.success && dropped.gap <= 8.0 * tol;
        }
        half *= 2.0;
    }
    Ok(None)
}

/// Whether a move of `distance` stays within `allowed`: written so that a NaN on either
/// side refuses.
fn move_within(distance: f64, allowed: f64) -> bool {
    distance <= allowed
}

/// The fork's `SmOffsetGeometryCreation::MakeEdgesOnAnalyticsExact`
/// (tangency-labs/smlib@cd85d34; WR-545), run at the end of every shell: each edge
/// of `b` whose curve is not analytic (an intersection marched and approximated)
/// between two faces on analytic surfaces takes the exact line or conic the surfaces
/// meet on through its ends and middle (`exact_piece`), running as the edge did,
/// unless that curve fails its own validity check. The faces of the changed edges get
/// their UV trim curves made again. Notifications go through `stores`.
///
/// Not upstream (#16587):
/// * the faces' cone and cylinder copies are intersected grown along their axes by the
///   edges' tolerance plus twice the intersection's approximation tolerance
///   ([`grow_along_axis`]). A face's surface was shrunk to its UV trims, which end at the
///   marched intersection, within the edge tolerance of the exact one; so a plane square
///   to the axis cuts the grown copy more than the approximation tolerance from its
///   ends, where the cone's plane intersection gives the circle at the exact height
///   rather than the one at its domain's end;
/// * an edge's start and end vertices move to its exact curve's start and end, each
///   vertex once (to the first changed edge's end, in edge order), and only if the move
///   is within the smallest of its tolerance and those of its edges and every edge it
///   bounds ends within that of the new point ([`vertex_move_fits`]); otherwise every
///   changed edge at that vertex keeps its marched curve, and the check is made again
///   over the remaining ones;
/// * an edge whose exact curve cannot be found or checked keeps its marched curve rather
///   than fail the shell: a grown copy refused, the intersection failing, the edge's
///   trimmed curve not built, no line or conic through its three points, a conic that cannot
///   be cut to the edge, or the piece failing its validity check ([`exact_edge`]).
///
/// # Errors
///
/// Those of [`exact_edge`]; those of the vertex checks and moves, of the curve
/// replacement and of `CreateUVTrimCurves`.
pub fn make_edges_on_analytics_exact(
    k: &mut Kernel,
    b: &mut Brep,
    stores: &mut NotificationStores<'_>,
) -> Result<()> {
    let tol = b.tolerance();
    let ssi_tol = tol / 4.0;
    let deg20_rad = 20.0 * PI / 180.0;
    let margin = tol + 2.0 * approx_tol3d(k, ssi_tol);
    let mut exact_edges: Vec<ExactEdge> = Vec::new();
    for e in bp1::edges(b, None)? {
        if let Some(x) = exact_edge(k, b, e, tol, ssi_tol, deg20_rad, margin)? {
            exact_edges.push(x);
        }
    }

    // Not upstream (#16587): the vertices of the changed edges move onto their exact
    // ends where that fits every edge they bound; a changed edge with a vertex that cannot
    // move keeps its marched curve. Each pass drops at least one edge or ends.
    let mut kept = vec![true; exact_edges.len()];
    let moves = loop {
        let mut moves: Vec<(VertexId, Point3)> = Vec::new();
        for (x, _) in exact_edges.iter().zip(&kept).filter(|(_, &keep)| keep) {
            for (end, vertex) in x.ends.iter().zip(x.vertices) {
                if let Some(v) = vertex {
                    if !moves.iter().any(|(m, _)| *m == v) {
                        moves.push((v, *end));
                    }
                }
            }
        }
        let mut dropped = false;
        for &(v, target) in &moves {
            if !vertex_move_fits(k, b, v, target, &exact_edges, &kept)? {
                for (x, keep) in exact_edges.iter().zip(kept.iter_mut()) {
                    if *keep && x.vertices.contains(&Some(v)) {
                        *keep = false;
                        dropped = true;
                    }
                }
            }
        }
        if !dropped {
            break moves;
        }
    };

    let mut changed: Vec<FaceId> = Vec::new();
    for (x, keep) in exact_edges.into_iter().zip(kept) {
        if !keep {
            continue;
        }
        brep_p2::replace_curve(k, b, x.edge, x.piece, stores)?;
        for f in x.faces {
            if !changed.contains(&f) {
                changed.push(f);
            }
        }
    }
    for (v, target) in moves {
        let key_of = stores.key_of;
        crate::topology::vertex::set_point(
            b,
            v,
            target,
            &mut *stores.records,
            &mut *stores.attributes,
            None,
            key_of(EntityRef::Vertex(v)),
            &|vu| key_of(EntityRef::Vertexuse(vu)),
        )?;
    }
    for f in changed {
        create_uv_trim_curves(k, b, f, true, None)?;
    }
    Ok(())
}

/// The exact curve [`make_edges_on_analytics_exact`] gives the edge `e`, or `None` where it
/// keeps its marched curve: the edge is outside the pass, or its exact curve cannot be
/// found or checked (a grown copy refused, the intersection or the trimmed curve failing,
/// no line or conic through its three points, a conic that cannot be cut to the edge, the
/// piece failing its validity check).
///
/// # Errors
///
/// [`SolidError::Unported`] and [`SolidError::Cancelled`] from the growth, the
/// intersection and the trimmed curve; those of the topology reads, the surface copies
/// and domains and the evaluations; a defect where an evaluation gives no tangent.
/// `exact_piece`'s [`SolidError::NotConverged`] is its turn-count guard, not a failed
/// match: the STEP parameters it counts come from the conic's own inversion, within a
/// turn, so only a broken conic reaches it, and that propagates.
fn exact_edge(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    tol: f64,
    ssi_tol: f64,
    deg20_rad: f64,
    margin: f64,
) -> Result<Option<ExactEdge>> {
    let use_surface_edges = [false, false];
    let Some(curve) = topo_edge::curve(b, e)? else {
        return Ok(None);
    };
    if curve.is_analytic() {
        return Ok(None);
    }
    let faces = topo_edge::faces(b, e, None)?;
    let &[f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    if f0 == f1 {
        return Ok(None);
    }
    let (Some(s1), Some(s2)) = (b.face(f0)?.surface.as_ref(), b.face(f1)?.surface.as_ref()) else {
        return Ok(None);
    };
    if !s1.is_analytic()? || !s2.is_analytic()? {
        return Ok(None);
    }
    // The faces' own surfaces: the SSI reaches each one's cache through its face
    // (`SmSurface::GetFace`, a trimmed surface cache), so the evaluation copies
    // (same owner and cache slot) are intersected through the B-rep's face
    // services, the handles naming the two faces.
    let mut s1 = s1.clone_for_evaluation()?;
    let mut s2 = s2.clone_for_evaluation()?;
    // A copy that cannot be grown (its domain refused, e.g. rounding past the apex)
    // leaves the edge marched rather than fail the shell.
    match grow_along_axis(k, &mut s1, margin).and_then(|()| grow_along_axis(k, &mut s2, margin)) {
        Ok(()) => {}
        Err(
            err @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => return Err(err),
        Err(_) => return Ok(None),
    }
    let domain1 = s1.natural_uv_domain_with_nurb(k)?;
    let domain2 = s2.natural_uv_domain_with_nurb(k)?;
    // The surfaces' own intersection: none found (tangent surfaces) leaves the edge.
    let exact = match s1.global_surface_intersect_with_context(
        k,
        [
            Some(CacheObject::Surface(f0)),
            Some(CacheObject::Surface(f1)),
        ],
        &mut BrepFaceServices::new(&mut *b),
        &domain1,
        &s2,
        &domain2,
        use_surface_edges,
        Some(ssi_tol),
        Some(deg20_rad),
    ) {
        Ok(exact) => exact,
        Err(
            err @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => return Err(err),
        Err(_) => return Ok(None),
    };
    let trimmed = match topo_edge::create_trimmed_nurbs_curve(k, b, e) {
        Ok(Some(trimmed)) => trimmed,
        Err(
            err @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }),
        ) => return Err(err),
        Ok(None) | Err(_) => return Ok(None),
    };
    let mut found = match exact_piece(k, &trimmed, &exact.curves_3d, tol, None) {
        Ok(Some(found)) => found,
        Err(
            err @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::NotConverged { .. }),
        ) => return Err(err),
        // (solidcraft#42394) also where the conic cannot be cut to the edge: a plane that all but
        // runs along a cylinder's axis meets it in an ellipse hundreds of metres long, whose angles
        // don't resolve the ends of a short edge
        Ok(None) | Err(_) => return Ok(None),
    };
    // The piece runs as the edge does (exact_piece may give it end to start).
    run_as(k, &mut found, &trimmed, OP_ANALYTICS_EXACT)?;
    // A conic whose own parameters SMLib cannot hold consistently (its polar
    // conversion off by more than its own zero, far from the origin) fails its
    // validity check: the edge keeps its marched curve rather than take it.
    if !found.assert_valid(k)? {
        return Ok(None);
    }
    let piece = Curve::from(found);
    // The edge's curve becomes the piece over its natural interval (Replace3DCurve).
    let ivl = piece.natural_interval();
    let ends = [
        piece.evaluate_point(k, ivl.min())?,
        piece.evaluate_point(k, ivl.max())?,
    ];
    let (start, end) = topo_edge::start_end_vertices(b, e)?;
    Ok(Some(ExactEdge {
        edge: e,
        piece,
        ends,
        faces: [f0, f1],
        vertices: [start, end],
    }))
}

/// `pSur->CreateOffsetSurface(ctx, signed_distance, approx_tol_3d, rNewSurface)`: the
/// virtual call ([`Surface::create_offset_surface`] dispatches on the kind: the plane,
/// surface of revolution and offset surface overrides, else `SmSurface`'s, which
/// `SmBSplineSurface`'s calls: an `SmOffsetSurface` owning a copy). `None` is
/// upstream's success with `rNewSurface == NULL` (the `SmTorus` override, whose minor
/// radius vanishes, not reached: no [`SurfaceKind`] is a torus yet; the `SmCone`
/// override when both offset radii collapse).
fn create_offset_surface(
    k: &Kernel,
    s: &Surface,
    signed_distance: f64,
    approx_tol_3d: f64,
) -> Result<Option<Surface>> {
    s.create_offset_surface(k, signed_distance, approx_tol_3d)
}

/// `IsArc(samples, tol, ..)` of a plain B-spline curve (a rail or an arc this module
/// built).
fn is_arc(k: &Kernel, c: &BSplineCurve, num_samples: u64, tol: f64) -> Result<Option<ArcData>> {
    Curve::from(c.clone()).is_arc(k, num_samples, tol)
}

// ---- the geometry creation --------------------------------------------------------------------

/// The vertex edge use `eu` starts at.
fn start_of<O: ClassObject + SolutionObject>(brep: &impl OffsetBrep<O>, eu: O) -> Result<O> {
    brep.edgeuse_vertex(eu)?
        .ok_or(dangling("edge use without vertex"))
}

/// Not upstream (tangency-labs/solidcore#3411): whether the offset of original edge use `eu`
/// may meet `corner`, a vertex of `eu`'s edge, at its start and at its end
/// ([`MatchedEnds::at`]). Both, where that is not known: the uses were not matched, or `eu` has
/// `corner` at both its ends or at neither.
pub(crate) fn ends_at_corner<O: ClassObject + SolutionObject>(
    brep: &impl OffsetBrep<O>,
    executive: &impl OffsetExecutive<O>,
    eu: O,
    corner: Option<O>,
) -> Result<[bool; 2]> {
    let Some((ends, corner)) = executive.matched_ends(eu).zip(corner) else {
        return Ok([true; 2]);
    };
    let mate = brep
        .edgeuse_mate(eu)?
        .ok_or(dangling("edge use without mate"))?;
    let at_start = start_of(brep, eu)? == corner;
    let at_end = start_of(brep, mate)? == corner;
    Ok(if at_start == at_end {
        [true; 2]
    } else {
        ends.at(at_start)
    })
}

/// The face of edge use `eu`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without one.
fn face_of<O: ClassObject>(brep: &impl OffsetBrep<O>, eu: O) -> Result<O> {
    brep.edgeuse_face(eu)?
        .ok_or(dangling("edge use without face"))
}

/// Whether the offset face of original edge use `original` is a plane; `None` where the edge
/// use has no one offset.
///
/// # Errors
///
/// As [`face_of`], and for a face without a surface.
fn offset_is_plane<O: ClassObject>(
    brep: &impl OffsetBrep<O>,
    executive: &impl OffsetExecutive<O>,
    original: O,
) -> Result<Option<bool>> {
    let Some(off_eu) = executive.offset_edgeuse(original) else {
        return Ok(None);
    };
    let surface = brep
        .face_surface(face_of(brep, off_eu)?)?
        .ok_or(dangling("face without surface"))?;
    let plane = matches!(surface_of(brep, surface)?.kind(), SurfaceKind::Plane(_));
    Ok(Some(plane))
}

/// The normal curvature along the unit tangent `along` of a surface with the derivatives
/// `[Su, Sv, Suu, Suv, Svv]` and the unit normal `n` at a point; `None` where it has no
/// tangent plane there.
fn normal_curvature([du, dv, duu, duv, dvv]: [Vec3; 5], n: Vec3, along: Vec3) -> Option<f64> {
    // the tangent's components along du and dv
    let (e, f, g) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = e * g - f * f;
    if det <= EFF_ZERO * e * g {
        return None;
    }
    let (tu, tv) = (along.dot(du), along.dot(dv));
    let (a, b) = ((g * tu - f * tv) / det, (e * tv - f * tu) / det);
    Some(n.dot(duu) * a * a + 2.0 * n.dot(duv) * a * b + n.dot(dvv) * b * b)
}

/// (not upstream) Whether edge use `eu` lies on one of the faces `curve_faces` and its radial on
/// the other: an edge between the two faces whose offsets a curve is the meeting of.
fn between_faces<O: ClassObject + SolutionObject>(
    brep: &mut impl OffsetBrep<O>,
    eu: O,
    curve_faces: [Option<O>; 2],
) -> Result<bool> {
    let (Some(here), Some(radial)) = (brep.edgeuse_face(eu)?, brep.edgeuse_radial(eu)?) else {
        return Ok(false);
    };
    let Some(there) = brep.edgeuse_face(radial)? else {
        return Ok(false);
    };
    Ok(here != there && curve_faces.contains(&Some(here)) && curve_faces.contains(&Some(there)))
}

/// Whether `curve` at `t` passes through `surface` at `uv` (where they meet) by more than
/// `tol`. To second order in arc length s the curve's height over the surface is
/// `g1 s + g2 s^2 / 2`, `g1` the sine of the angle between them and `g2` the curve's
/// curvature towards the surface's normal less the surface's normal curvature along the
/// curve: it is back on the surface at `-2 g1 / g2` and between the two it reaches
/// `g1^2 / (2 |g2|)` from the surface. Within `tol` that is a touch: a curve exact to `tol`
/// that touches the surface meets it twice, close together, wherever the error leaves it.
///
/// Not upstream (solidcraft#22787): the depth is measured where it can be, not taken from the
/// model. The model puts the deepest point at `s = -g1 / g2`; the curve's point there (on its
/// natural interval) is dropped onto the surface over `domain`, from `uv`, and where it drops
/// square onto it (within `tol` of its normal there), its height on the side the curve dips
/// to is the depth. The model's own value is off by its third-order terms (3.6e-6 of a lens
/// 1e-5 deep, a boss's offset wall against its side's), and that decided a dip at the
/// tolerance either way. Where the point does not drop square (it falls past the surface's
/// extension: curves that bend apart barely, the model's deepest point far off), the model's
/// value stands. Where the point lies on the other side of the surface by more than `tol`
/// (solidcraft#16806), the curve has come back through the surface before the model's deepest
/// point: the point is not in the dip, and the model's depth is of no use. The crossing then
/// passes through only where a point of the curve between the crossing and that point is
/// measured under the surface by more than `tol` ([`dips_past`]: fixed points, closer and
/// closer to the crossing); that point is the witness. Without one the crossing reads as a
/// touch, as it did before the dip was measured: that is no proof that no dip is there, a dip
/// that falls between the points is not seen. The
/// offset edge along a loft's rim against the offset of the next wall, tangent to it at the
/// rim, crosses on a cubic, three times within 0.1: it is 2.4e-5 under the surface before it
/// comes back and runs on, 1e-4 past it where the model put a dip of 8e-5, and passes
/// through; read as a depth of zero, that crossing was a touch and the offset's loops stayed
/// open. A curve that comes back from 4e-6 under the surface touches it, however far over it
/// the curve is where the model put its dip. "Within" is read
/// as every contact site reads it ([`within_contact_tol`]), so a dip of exactly `tol` is a
/// touch: a boss overhanging its face's edge by the contact tolerance joins with one touching
/// vertex there, and the offsets of its wall and of the side dip into each other by that much.
///
/// # Errors
///
/// [`OffsetFailure::CrossingUndecided`] where the curve stops or the surface is singular (no
/// tangent plane); those of the evaluations and of the drop.
fn passes_through(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    surface: &Surface,
    domain: &Extent2d,
    uv: Point2,
    tol: f64,
) -> Result<bool> {
    const OP: &str = "offset_geometry_creation::passes_through";
    let short = || defect(OP, SHORT_JET, SM_ERR);
    let undecided = || failed(OP, OffsetFailure::CrossingUndecided);
    let undecided_by = |e: SolidError| {
        Failure::new(OP, OffsetFailure::CrossingUndecided)
            .caused_by(e)
            .into_error()
    };
    let pv = curve.evaluate(k, t, 2, true, true)?;
    let (d1, d2) = (*pv.get(1).ok_or_else(short)?, *pv.get(2).ok_or_else(short)?);
    // Only the total-order-two jet is used below. The full rectangle would also
    // request D(2, 2), beyond an implicit offset's derivative limit.
    let s = surface.evaluate(
        k,
        uv,
        2,
        2,
        EvaluateFlags {
            only_upper_half: true,
            ..EvaluateFlags::default()
        },
    )?;
    let at = |i: usize, j: usize| s.get(i).and_then(|r| r.get(j)).copied().ok_or_else(short);
    let (du, dv, duu, duv, dvv) = (at(1, 0)?, at(0, 1)?, at(2, 0)?, at(1, 1)?, at(0, 2)?);
    // (a zero normal or tangent: the surface has no tangent plane, the curve stops)
    let n = du.cross(dv).unitize().map_err(undecided_by)?;
    let speed2 = d1.length_squared();
    let tangent = d1.unitize().map_err(undecided_by)?;
    let bend = normal_curvature([du, dv, duu, duv, dvv], n, tangent).ok_or_else(undecided)?;
    let g1 = n.dot(tangent);
    let g2 = n.dot(d2 - tangent * d2.dot(tangent)) / speed2 - bend;
    // a curve along the surface dips nowhere; one that does not bend back passes through
    // however shallow
    if g1 == 0.0 {
        return Ok(false);
    }
    if g2 == 0.0 {
        return Ok(true);
    }
    // the deepest point, `s = -g1 / g2` along the curve, on the curve, dropped onto the
    // surface: where it drops square onto it (along the normal at its foot, within `tol`),
    // its height there on the side the curve dips to is the depth; where it does not (a curve
    // and surface that bend apart so little that the model puts the deepest point past the
    // surface's extension, its drop landing on the side of the domain), nothing measures it
    // and the model's value stands
    let ivl = curve.natural_interval();
    let t_dip = (t - g1 / (g2 * speed2.sqrt()))
        .max(ivl.min())
        .min(ivl.max());
    // the height of the curve's point at `at` under the surface: on the side `-g2` points to
    // along the crossing's normal, the side the curve dips to
    let under_at = |at: f64| -> Result<Option<f64>> {
        let point = curve.evaluate_point(k, at)?;
        let dropped = surface.drop_point::<NoObject>(
            k,
            point,
            domain,
            &DropPointOptions {
                guess_uv: Some(uv),
                ..DropPointOptions::default()
            },
        )?;
        if !dropped.success {
            return Ok(None);
        }
        let foot = surface.evaluate_point(k, dropped.result_uv)?;
        let normal = surface.evaluate_normal(k, dropped.result_uv, Side::Left, Side::Left)?;
        let away = point - foot;
        let height = away.dot(normal);
        Ok(((away - normal * height).length() <= tol).then(|| -g2.signum() * away.dot(n)))
    };
    let crossing = *pv.first().ok_or_else(short)?;
    let size = crossing.max_dimension();
    let mut depth = g1 * g1 / (2.0 * g2.abs());
    if let Some(under) = under_at(t_dip)? {
        if under >= -tol {
            depth = under.max(0.0);
        } else {
            // over the surface by more than `tol` where the model put the deepest point: the
            // curve is back through the surface before it, and the model's depth is of no
            // use. The crossing passes through where a point between is measured deeper than
            // `tol`; where none is, it reads as a touch, as it did before the dip was measured
            let shallow = |d: f64| within_contact_tol(d, tol, size);
            let near = |at: f64| -> Result<bool> {
                Ok(curve.evaluate_point(k, at)?.distance(crossing) <= tol)
            };
            depth = dips_past(k, t, t_dip, shallow, near, under_at)?.unwrap_or(0.0);
        }
    }
    Ok(!within_contact_tol(depth, tol, size))
}

/// The height of the first point past `shallow` under a surface that is measured between
/// `from` and `to`: `under` is a curve's height under the surface at a parameter (none where
/// nothing measures it), zero at `from`, where the curve crosses the surface towards `to`, and
/// below zero at `to`, where it is over the surface again. `near` says whether the curve's
/// point at a parameter is within the tolerance of its point at `from`.
///
/// The stretch is taken in pieces that halve towards `from`: the far half of it, then the far
/// half of what is left, and so on. Eight points, evenly spaced, the last at the far end of
/// the piece, are measured in each, from the far piece to the near one; a point that is not
/// measured is skipped. The first whose height is not `shallow` is the result: a dip that
/// deep is there, and how deep it gets no longer matters. The pieces stop once the next one
/// ends within the tolerance of `from` (a point there is no farther under the surface than it
/// is from the crossing), or after 52 halvings.
///
/// None where no point measured is deeper: that is not a proof that the curve does not dip
/// farther, a dip that falls between the points is not seen.
///
/// # Errors
///
/// Those of `under` and `near`, and [`SolidError::Cancelled`].
fn dips_past(
    k: &Kernel,
    from: f64,
    to: f64,
    shallow: impl Fn(f64) -> bool,
    near: impl Fn(f64) -> Result<bool>,
    under: impl Fn(f64) -> Result<Option<f64>>,
) -> Result<Option<f64>> {
    const OP: &str = "offset_geometry_creation::dips_past";
    let mut step = to - from;
    for _ in 0..52 {
        for i in 1..=8 {
            k.check_cancelled(OP)?;
            let at = from + step * (0.5 + 0.5 * f64::from(i) / 8.0);
            if let Some(height) = under(at)?.filter(|&height| !shallow(height)) {
                return Ok(Some(height));
            }
        }
        step *= 0.5;
        if near(from + step)? {
            break;
        }
    }
    Ok(None)
}

/// The offset geometry creator (`SmOffsetGeometryCreation`).
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetGeometryCreation {
    /// `m_dOffsetDistance`.
    offset_distance: f64,
    /// `m_dThisApproxTol3d`.
    this_approx_tol_3d: f64,
    /// `m_dTangencyTolRadians`.
    tangency_tol_radians: f64,
    /// `m_bMakeAnalytics`.
    make_analytics: bool,
}

/// Not upstream: bounds on how far a UV trim lies from its edge's line ([`line_trim_gap`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct TrimGap {
    /// Below the distance from the line of a point of the trim (an end of the UV curve on the
    /// plane): the trim is at least this far from the edge somewhere, however it is measured.
    below: f64,
    /// Above the distance between the trim and the line at the same fraction of their natural
    /// intervals, where that is proved: the UV curve a line.
    above: Option<f64>,
}

/// Neighbour across a collapsed face recorded while collecting edge trim candidates.
#[derive(Clone, Copy)]
pub(crate) struct CollapsedAcross<O> {
    /// Original edge use on the surviving face beyond the collapsed face.
    pub(crate) across: O,
    /// Offset edge use corresponding to `across`.
    pub(crate) off_across: O,
    /// Distance from the base vertex to the nearer original endpoint of `across`.
    pub(crate) span: f64,
}

/// Not upstream: bounds on how far the UV curve `uv` on the plane `surface` lies from the 3D line
/// `c3` ([`TrimGap`]); `None` where the surface is not a plane, `c3` is not a line, the line's ends
/// are not apart, or an evaluation is not finite. Each end of `uv` is put on the plane as the
/// plane evaluates it (`S(uv(a))`, `S(uv(b))`, clamped into its evaluation domain,
/// `Plane::evaluate_point`). `below` is the larger of their distances from the infinite line
/// through `c3`'s ends, less the rounding allowance: each is a distance from a point of the trim,
/// as evaluated, to the nearest point of the edge or nearer. `above` holds where `uv` is a line (a
/// [`CurveKind::Line`], or a B-spline of degree 1 with two control points, not rational) with both
/// ends inside the evaluation domain, so all of it (a rectangle is convex) and nothing clamps:
/// `S(uv(t)) - c3(t)` is then affine in `t` over the two curves' natural intervals, so its length
/// is largest at an end, and `above` is the larger end gap with the allowance.
///
/// The allowance is from the operands, not the results: the plane's point is
/// `O + u su X + v sv Y` (unit `X`, `Y`, `(u, v)` clamped), within a few units of rounding of
/// `|O| + |u su| + |v sv|` however small the sum, and the UV curve's and the line's ends, each a
/// degree 1 combination at its interval's end, within a few units of rounding of their own
/// magnitudes (the UV one carried onto the plane by `su`, `sv`, so within the same sum); the
/// distances taken from them add a few more of the larger of those. 64 units of rounding of the
/// largest covers them all.
///
/// # Errors
///
/// Those of the evaluations.
fn line_trim_gap(k: &Kernel, surface: &Surface, c3: &Curve, uv: &Curve) -> Result<Option<TrimGap>> {
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    if !matches!(c3.kind(), CurveKind::Line(_)) {
        return Ok(None);
    }
    let uv_is_line = match uv.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(b) => {
            b.degree()? == 1 && b.control_points()?.len() == 2 && !b.is_rational()?
        }
        _ => false,
    };
    let domain = plane.evaluation_domain();
    let origin = plane.position().origin().length();
    let scale = plane.uv_scale();
    let (c3_ivl, uv_ivl) = (c3.natural_interval(), uv.natural_interval());
    // each end of the trim on the plane with its operands' magnitude and whether it is inside the
    // evaluation domain, and the line's point at the same end
    let end = |t3: f64, tuv: f64| -> Result<(Point3, f64, bool, Point3)> {
        let p = uv.evaluate_point(k, tuv)?;
        let at = Point2::new(p.x, p.y);
        let inside = domain.is_none_or(|d| d.contains_point(at, 0.0));
        let evaluated = domain.filter(|_| !inside).map_or(at, |d| d.clamp_point(at));
        let operands = origin + (evaluated.x * scale.x).abs() + (evaluated.y * scale.y).abs();
        Ok((
            surface.evaluate_point(k, at)?,
            operands,
            inside,
            c3.evaluate_point(k, t3)?,
        ))
    };
    let (on0, m0, in0, at0) = end(c3_ivl.min(), uv_ivl.min())?;
    let (on1, m1, in1, at1) = end(c3_ivl.max(), uv_ivl.max())?;
    let size = [m0, m1, at0.length(), at1.length()]
        .into_iter()
        .fold(0.0_f64, f64::max);
    let rounding = 64.0 * f64::EPSILON * (1.0 + size);
    let along = at1 - at0;
    let length = along.length();
    if length.is_nan() || length <= rounding || !length.is_finite() {
        return Ok(None);
    }
    let from_line = |p: Point3| (p - at0).cross(along).length() / length;
    let below = from_line(on0).max(from_line(on1)) - rounding;
    let above =
        (uv_is_line && in0 && in1).then(|| on0.distance(at0).max(on1.distance(at1)) + rounding);
    if !below.is_finite() || above.is_some_and(|a| !a.is_finite()) {
        return Ok(None);
    }
    Ok(Some(TrimGap {
        below: below.max(0.0),
        above,
    }))
}

/// The largest angle in degrees between two faces' planes across a kept edge of a local operation
/// at which the edge gives the end of a moved edge that runs up to it, as a tangent edge does
/// (`end_on_kept_tangent_edge`; tangency-labs/solidcraft#36673). A crossing of two curves solved to
/// the approximation tolerance is that over the angle's sine off: 60 times it at 1 degree, twice at
/// 30. Moves were refused for it at angles up to 11 degrees.
const BLUNT_EDGE_DEG: f64 = 30.0;

impl OffsetGeometryCreation {
    /// `SmOffsetGeometryCreation(dOffsetDistance, dThisApproxTol3d)`: tangency
    /// tolerance 2 degrees, analytics made.
    #[must_use]
    pub fn new(offset_distance: f64, this_approx_tol_3d: f64) -> Self {
        Self {
            offset_distance,
            this_approx_tol_3d,
            tangency_tol_radians: 2.0 * PI / 180.0,
            make_analytics: true,
        }
    }

    /// The constructor's angular tolerance (`m_dTangencyTolRadians`): half a degree,
    /// `0.5 * PI / 180.0` (WR-666, the fork's tangency-labs/smlib@2e1bb8c), not upstream's
    /// two degrees, on the default path since #2981.
    #[must_use]
    pub fn default_tangency_tol_radians() -> f64 {
        0.5 * PI / 180.0
    }

    /// The same creator with the angular tolerance `tangency_tol_radians`, which an
    /// upstream creator subclass may override (`m_dTangencyTolRadians`).
    #[must_use]
    pub const fn with_tangency_tol_radians(mut self, tangency_tol_radians: f64) -> Self {
        self.tangency_tol_radians = tangency_tol_radians;
        self
    }

    /// `GetThisApproxTol3d` (`SM_ASSERT_TOL` only reports).
    #[must_use]
    pub const fn this_approx_tol_3d(&self) -> f64 {
        self.this_approx_tol_3d
    }

    /// `GetTangencyTolRadians`.
    #[must_use]
    pub const fn tangency_tol_radians(&self) -> f64 {
        self.tangency_tol_radians
    }

    /// `GetTangencyTolDegrees`.
    #[must_use]
    pub fn tangency_tol_degrees(&self) -> f64 {
        self.tangency_tol_radians * 180.0 / PI
    }

    /// The sine of [`Self::tangency_tol_radians`]: faces whose normals' sine is within it touch.
    fn tangency_sine(&self) -> f64 {
        det::sin(self.tangency_tol_radians.abs().min(PI / 2.0))
    }

    /// `GetOffsetDistance`.
    #[must_use]
    pub const fn offset_distance(&self) -> f64 {
        self.offset_distance
    }

    /// `m_bMakeAnalytics`.
    #[must_use]
    pub const fn make_analytics(&self) -> bool {
        self.make_analytics
    }

    /// `SetMakeAnalytics`.
    pub fn set_make_analytics(&mut self, make_analytics: bool) {
        self.make_analytics = make_analytics;
    }

    /// `SmOffsetGeometryCreation::FaceuseOffset`: the offset surface of the face use's
    /// face (offset against the surface normal for an opposite face use), made
    /// analytic when asked and possible, and, unless `skip_self_intersection`, its
    /// self-intersections. `None` when no offset surface was made.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] for the offset surface (`surface.offset_surface`);
    /// `SER` of the analytic copy and the self-intersection;
    /// [`SolidError::InvalidInput`] for a face use without face or surface.
    pub fn faceuse_offset<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        original_faceuse: O,
        skip_self_intersection: bool,
    ) -> Result<(Option<O>, SsiData<O>)> {
        self.faceuse_offset_with_backend(
            k,
            &mut OffsetFaceBrep(brep),
            original_faceuse,
            skip_self_intersection,
        )
    }

    /// Shared face-use algorithm for the full creator and owned executive adapter.
    pub(crate) fn faceuse_offset_with_backend<O: Copy>(
        &self,
        k: &Kernel,
        brep: &mut impl FaceOffsetBrep<O>,
        original_faceuse: O,
        skip_self_intersection: bool,
    ) -> Result<(Option<O>, SsiData<O>)> {
        // init output
        let mut self_intersections = SsiData::default();

        // locals
        let sign = if brep.faceuse_orientation(original_faceuse)? == OrientType::Opposite {
            -1.0
        } else {
            1.0
        };
        let face = brep
            .faceuse_face(original_faceuse)?
            .ok_or(dangling("face use without face"))?;
        let sur = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;

        // WR-464 (#1072; the fork's 758829c): an
        // offset that shrinks the surface onto its spine or past it is no surface, as the
        // surface says, asked before the offset is made (an exact offset that refuses to pass
        // its centre, a ball patch's, is never asked for); any other miss has failed.
        if brep.surface(sur)?.offset_collapses(
            k,
            sign * self.offset_distance,
            self.this_approx_tol_3d / 10.0,
        )? {
            return Ok((None, self_intersections));
        }

        // construct an offset surface from this surface
        // (SER_DELETE: the surface is deleted on failure; here its handle is simply not returned)
        let Some(offset) = create_offset_surface(
            k,
            brep.surface(sur)?,
            sign * self.offset_distance,
            self.this_approx_tol_3d / 10.0,
        )?
        else {
            return Err(defect(OP_FACEUSE, OFFSET_SURFACE_COLLAPSED_LATE, SM_ERR));
        };
        let offset_h = brep.insert_surface(offset)?;
        let mut new_surface: Option<O> = Some(offset_h);

        // when working with analytics - replace all current appropriate BSplineSurface
        // with analytic copies when the surface is properly represented
        if self.make_analytics {
            // skip surfaces which are already analytics
            if !brep.surface(offset_h)?.is_analytic()? {
                // see if this surface is secretly an analytic - Copy pS, when possible as an analytic surface
                let mut analytic = brep.surface(offset_h)?.copy_and_add_analytics(k)?;
                if let SurfaceKind::OffsetSurface(offset) = analytic.kind_mut() {
                    // SM_CAST_PTR(SmOffsetSurface, pAnalyticS)
                    offset.set_allow_extension(false);
                }
                // store the copy
                new_surface = Some(brep.insert_surface(analytic)?);
            }
        } // end m_bMakeAnalytics check

        // when only one offset surface was made and checking for self-intersections
        if let (Some(off), false) = (new_surface, skip_self_intersection) {
            // self-intersection locals
            let angle_tol = 20.0 * PI / 180.0;
            let use_surface_edges = [false, false];
            let uv_domain = brep.surface(off)?.natural_uv_domain_with_nurb(k)?;

            // find self intersections
            let ssi = {
                let s = brep.surface(off)?;
                s.global_surface_intersect(
                    k,
                    &uv_domain,
                    s,
                    &uv_domain,
                    use_surface_edges,
                    Some(self.this_approx_tol_3d),
                    Some(angle_tol),
                )?
            };
            for c in ssi.curves_3d {
                self_intersections.curves_3d.push(brep.insert_curve(c)?);
            }
            for c in ssi.surface1_uv_curves {
                let h = match c {
                    Some(c) => Some(brep.insert_curve(c)?),
                    None => None,
                };
                self_intersections.uv_curves1.push(h);
            }
            for c in ssi.surface2_uv_curves {
                let h = match c {
                    Some(c) => Some(brep.insert_curve(c)?),
                    None => None,
                };
                self_intersections.uv_curves2.push(h);
            }
            self_intersections.curve_types = ssi.curve_types;
            self_intersections.deviations = ssi.deviations;
        } // end self-intersection check

        // all done
        Ok((new_surface, self_intersections))
    }

    /// `VertexOffset(ctx, pOriginalVertex, rBoundingEdges, ..)`: the cap surface of a
    /// vertex of the offset from the offset edges bounding it. One bounding edge that
    /// is a seam, or two coincident bounding edges, need no cap (`None`); a vertex
    /// without exactly three bounding edges, or a lamina vertex, gets a sphere (of
    /// revolution of a half circle, or of the arc through a closed bounding arc);
    /// three bounding arcs get the sphere through them (`CreateSphereFromArcs`, with
    /// arcs that miss their neighbours' planes re-made between the circle/plane
    /// intersections), or, when shelling (an arc and two lines), the trimmed plane
    /// ruled between the arc and its centre.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a null vertex; `SM_ERR` when a bounding curve of a
    /// three-edge vertex is not an arc, when an arc/plane intersection is degenerate
    /// or too far, or when the sphere cannot be made; `SER` of the geometry calls;
    /// [`SolidError::InvalidInput`] for a bounding edge without curve or a non-B-spline
    /// curve cast as one.
    #[allow(clippy::too_many_lines)]
    pub fn vertex_offset<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        original_vertex: Option<O>,
        bounding_edges: &[O],
    ) -> Result<VertexOffsetGeometry<O>> {
        self.vertex_offset_with_backend(
            k,
            &mut OffsetVertexBrep(brep),
            original_vertex,
            bounding_edges,
        )
    }

    /// The shared vertex algorithm, also used by the executive's cross-arena adapter.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn vertex_offset_with_backend<O: Copy>(
        &self,
        k: &Kernel,
        brep: &mut impl VertexOffsetBrep<O>,
        original_vertex: Option<O>,
        bounding_edges: &[O],
    ) -> Result<VertexOffsetGeometry<O>> {
        // init output
        let original_vertex =
            original_vertex.ok_or_else(|| failed(OP_VERTEX, OffsetFailure::VertexNotGiven))?;
        let mut out = VertexOffsetGeometry {
            trimming_curves: Vec::new(),
            orients: Vec::new(),
            surface: None,
        };

        // locals
        let tolerance = brep.brep_tolerance(original_vertex)?;

        // If we have no bounding edges or don't have 3, just create a spherical surface
        // and hope that the merge will take care of the rest.
        if bounding_edges.len() == 1 {
            // Check for closed case
            let e = bounding_edges
                .first()
                .copied()
                .ok_or(dangling("edge list"))?;
            let faces = brep.edge_faces(e)?;
            let f = faces
                .first()
                .copied()
                .ok_or(dangling("edge without faces"))?;
            if brep.edge_is_seam_of_face_surface(k, e, f)? {
                // no need for a vertex cap Surface
                return Ok(out);
            }
        } // end just 1 BoundingEdge check

        // Check for case where bounding edges are coincident.
        if bounding_edges.len() == 2 {
            let (e0, e1) = (
                bounding_edges
                    .first()
                    .copied()
                    .ok_or(dangling("edge list"))?,
                bounding_edges
                    .get(1)
                    .copied()
                    .ok_or(dangling("edge list"))?,
            );
            let c1 = brep.edge_curve(e0)?.ok_or(dangling("edge without curve"))?;
            let c2 = brep.edge_curve(e1)?.ok_or(dangling("edge without curve"))?;
            let ivl0 = brep.edge_interval(e0)?;
            let ivl1 = brep.edge_interval(e1)?;
            let param2_start = ivl1.min();
            let param2_end = ivl1.max();
            let max_dist = brep
                .curve(c1)?
                .curve_max_distance_between(
                    k,
                    &ivl0,
                    brep.curve(c2)?,
                    param2_start,
                    param2_end,
                    10,
                    Some(tolerance),
                )?
                .distance;
            if max_dist < tolerance {
                // Don't need to do anything here just quit because they are the same geometric edges.
                return Ok(out);
            }

            // check to see if the curves have opposite parameterization
            let max_dist = brep
                .curve(c1)?
                .curve_max_distance_between(
                    k,
                    &ivl0,
                    brep.curve(c2)?,
                    param2_end,
                    param2_start,
                    10,
                    Some(tolerance),
                )?
                .distance;
            if max_dist < tolerance {
                // Don't need to do anything here just quit because they are the same geometric edges.
                return Ok(out);
            }
        } // end 2 coincident bounding curve checks

        // when vertex does not have 3 bounding edges (not upstream, #33152: or 4 arcs of the
        // vertex's ball, which bound its cap as three do) or is part of a lamina edge
        let whole_ball = match bounding_edges.len() {
            3 => brep.vertex_is_lamina(original_vertex)?,
            4 => {
                brep.vertex_is_lamina(original_vertex)?
                    || !self.bounded_by_arcs_of_its_ball(
                        k,
                        brep,
                        original_vertex,
                        bounding_edges,
                        tolerance,
                    )?
            }
            _ => true,
        };
        if whole_ball {
            let mut arc: Option<BSplineCurve> = None;
            let mut placement = Axis2Placement::IDENTITY;
            let vertex_point = brep.vertex_point(original_vertex)?;
            placement.translate(vertex_point);

            // when there is just 1 bounding edge
            if bounding_edges.len() == 1 {
                let e = bounding_edges
                    .first()
                    .copied()
                    .ok_or(dangling("edge list"))?;
                let c = brep.edge_curve(e)?.ok_or(dangling("edge without curve"))?;
                // SM_CAST_PTR(SmBSplineCurve, curve): the failed cast is dereferenced
                let blend = vertex_b_spline_kind_of(brep, c)?
                    .ok_or(dangling("bounding curve is not a B-spline curve"))?;
                let ivl = brep.edge_interval(e)?;
                if blend.is_closed(k, &ivl, 0.0)? {
                    let mut ref_frame = Axis2Placement::IDENTITY;
                    if let Some((frame, _arc_rad, _start_ang, _end_ang)) =
                        blend.is_arc(k, 10, tolerance)?
                    {
                        ref_frame = frame;
                        let mut z_axis = ref_frame.z_axis();
                        let center = vertex_point;
                        let vec_to_edge = ref_frame.origin() - center;
                        if vec_to_edge.dot(z_axis) < 0.0 {
                            z_axis = -z_axis;
                        }
                        let point1 = blend.evaluate_point(k, blend.natural_interval().min())?;
                        let point2 = center + self.offset_distance * z_axis;
                        arc = Some(BSplineCurve::create_arc_from_points(
                            center,
                            point1,
                            point2,
                            NurbCircleParam::Quadratic,
                        )?);
                    }
                    // SetCanonical's status is ignored upstream (fork 4803d6d: `SER`)
                    placement.set_canonical(
                        placement.origin(),
                        ref_frame.z_axis(),
                        ref_frame.x_axis(),
                    )?;
                }
            } // end 1 bounding edge check

            // create the vertex endCap surface
            let sphere = match arc {
                None => {
                    let arc = BSplineCurve::create_circle_segment(
                        3,
                        &placement,
                        self.offset_distance,
                        0.0,
                        180.0,
                        NurbCircleParam::Quadratic,
                    )?;
                    BSplineSurface::create_surf_of_revolution(
                        k,
                        &arc,
                        placement.origin(),
                        placement.x_axis(),
                        180.0,
                        false,
                        None,
                    )?
                }
                Some(arc) => BSplineSurface::create_surf_of_revolution(
                    k,
                    &arc,
                    placement.origin(),
                    placement.x_axis(),
                    360.0,
                    false,
                    None,
                )?,
            };
            out.surface = Some(brep.insert_surface(Surface::from(sphere))?);
        } else {
            // 3 boundary curves (or 4 arcs of the vertex's ball, #33152) none of which are lamina
            // In this simple case we will assume that we are doing a constant radius
            // offset and that all of the edges are arcs of the same radius
            // (SM_CAST_PTR(SmBSplineCurve, curve), NER: a missing curve or a failed cast is
            // SM_ERR_NULL_POINTER; the curves keep their kinds for the virtual calls below)
            let mut curves: Vec<Curve> = Vec::new();
            for &e in bounding_edges {
                let c = brep.edge_curve(e)?.ok_or_else(|| {
                    defect(OP_VERTEX, BOUNDING_EDGE_WITHOUT_CURVE, SM_ERR_NULL_POINTER)
                })?;
                // (an offset edge, named by no entity of the input)
                let bsc = vertex_b_spline_kind_of(brep, c)?.ok_or_else(|| {
                    let curve_type = brep.curve(c).map_or(0, Curve::type_code);
                    failed(
                        OP_VERTEX,
                        OffsetFailure::CurveKindUnsupported {
                            edge: None,
                            curve_type,
                        },
                    )
                })?;
                curves.push(bsc.clone());
            }

            // Please note that some of the arcs may not be complete - Check them
            // against the corresponding 3 planes and see if one of them needs to be extended.
            if curves.len() == 3 {
                // Check for shelling case
                {
                    let mut shell_arc: Option<usize> = None;
                    let mut line_count = 0usize;
                    let mut frame = Axis2Placement::IDENTITY;
                    for (jj, line) in curves.iter().enumerate() {
                        if let Some((f, _radius, _start, _end)) = line.is_arc(k, 10, tolerance)? {
                            frame = f;
                            shell_arc = Some(jj);
                        }
                        if line.is_line(k, 10, tolerance)?.is_some() {
                            line_count += 1;
                        }
                    }
                    if let (Some(arc_idx), 2) = (shell_arc, line_count) {
                        let point_curve = BSplineCurve::create_degenerate_curve(3, frame.origin())?;
                        // Now that we have the curves create the geometry for the surface.
                        // (`*pShellArc` as a `const SmBSplineCurve &`: the callee reads the
                        // ends and the NURB of an arc, which no kind overrides)
                        let shell_arc = curves.get(arc_idx).ok_or(dangling("arc index"))?;
                        let shell_arc = b_spline_part(shell_arc)?.ok_or(dangling("arc kind"))?;
                        let trimmed = BSplineSurface::create_trimmed_plane_from_ruled(
                            k,
                            &shell_arc,
                            &point_curve,
                        )?;
                        for c in trimmed.trimming_curves {
                            out.trimming_curves.push(brep.insert_curve(c)?);
                        }
                        out.orients = trimmed.trim_orientations;
                        out.surface = Some(brep.insert_surface(Surface::from(trimmed.plane))?);
                        return Ok(out);
                    }
                }

                // Create planes
                let tol = self.this_approx_tol_3d();
                let mut plane_points = [Point3::new(0.0, 0.0, 0.0); 3];
                let mut plane_normals = [Vec3::new(0.0, 0.0, 0.0); 3];
                for j in 0..curves.len() {
                    let arc = curves.get(j).ok_or(dangling("curve index"))?;
                    // If we have a line then we probably are shelling
                    let Some((frame, _radius, _start, _end)) = arc.is_arc(k, 10, tol)? else {
                        return Err(failed(OP_VERTEX, OffsetFailure::VertexCurveNotArc));
                    };
                    let next = (j + 1) % curves.len();
                    let other = curves.get(next).ok_or(dangling("curve index"))?;
                    let mid = other.evaluate_point(k, other.natural_interval().evaluate(0.5))?;
                    let pp = frame.origin();
                    let mut pn = frame.z_axis();
                    let vec = pp - mid;
                    if vec.dot(pn) < 0.0 {
                        pn = -pn;
                    }
                    if let (Some(p), Some(n)) = (plane_points.get_mut(j), plane_normals.get_mut(j))
                    {
                        *p = pp;
                        *n = pn;
                    }
                }

                // (bShelling is never set: its branch is empty upstream)

                // See if all arc points lie on 2 planes
                for kidx in 0..curves.len() {
                    // (upstream keeps pArc and its ends from before the kk loop: a replacement
                    // of sCurves[k] inside the loop does not change what the next kk reads)
                    let orig_arc = curves.get(kidx).ok_or(dangling("curve index"))?.clone();
                    let (start, end) = {
                        let ends = orig_arc.ends(k)?;
                        (ends.start, ends.end)
                    };
                    for kk in 0..curves.len() {
                        if kk == kidx {
                            continue;
                        }
                        let (pp, pn) = (
                            *plane_points.get(kk).ok_or(dangling("plane index"))?,
                            *plane_normals.get(kk).ok_or(dangling("plane index"))?,
                        );
                        let proj_point = point_project_to_plane(start, pp, pn);
                        let dist1 = distance(proj_point, start);
                        let proj_point2 = point_project_to_plane(end, pp, pn);
                        let dist2 = distance(proj_point2, end);
                        if dist1 > tol && dist2 > tol {
                            // Have a bad arc because at least one point needs to be on the plane.
                            let mut other = (kk + 1) % 3;
                            if other == kidx {
                                other = (other + 1) % 3;
                            }

                            let arc = &orig_arc;
                            // the status of IsArc is not checked here; a non-arc leaves the
                            // frame and radius uninitialised upstream
                            let Some((frame, radius, _, _)) = arc.is_arc(k, 10, tol)? else {
                                return Err(dangling("arc data of a non-arc read"));
                            };
                            let mid =
                                arc.evaluate_point(k, arc.natural_interval().evaluate(0.5))?;

                            let closest_pt1 =
                                Self::closest_circle_plane_point(tol, radius, &frame, pp, pn, mid)?;
                            let (op, on) = (
                                *plane_points.get(other).ok_or(dangling("plane index"))?,
                                *plane_normals.get(other).ok_or(dangling("plane index"))?,
                            );
                            let closest_pt2 =
                                Self::closest_circle_plane_point(tol, radius, &frame, op, on, mid)?;

                            // Make a new arc using the intersection points.
                            let p0 = *plane_points.first().ok_or(dangling("plane index"))?;
                            let new_arc = BSplineCurve::create_arc_from_points(
                                p0,
                                closest_pt1,
                                closest_pt2,
                                NurbCircleParam::Quadratic,
                            )?;
                            if let Some(slot) = curves.get_mut(kidx) {
                                *slot = Curve::from(new_arc);
                            }
                        }
                    }
                }
            } // end exactly 3 curves check

            // (any failure is SM_ERR, keeping the sphere's error as its cause, which decides
            // its class: the planes checked above do not prove the arcs of one sphere; an
            // unported callee stays unported)
            let sphere = match BSplineSurface::create_sphere_from_arcs(k, &curves, tolerance) {
                Ok(sphere) => sphere,
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                Err(e) => {
                    return Err(
                        Failure::new(OP_VERTEX, OffsetFailure::VertexArcsNotOneSphere)
                            .caused_by(e)
                            .into_error(),
                    )
                }
            };
            let trim_curves: Vec<Curve> = sphere
                .ccw_arcs
                .iter()
                .filter_map(|&i| curves.get(i).cloned())
                .collect();
            out.orients = sphere.orients;
            out.surface = Some(brep.insert_surface(Surface::from(sphere.sphere))?);
            for orig in trim_curves {
                // SM_CAST_PTR(SmBSplineCurve, curve), new SmBSplineCurve(*pOrig): a plain
                // B-spline copy of the curve's NURB part
                let copy = b_spline_part(&orig)?.ok_or(dangling("trim curve kind"))?;
                out.trimming_curves
                    .push(brep.insert_curve(Curve::from(copy))?);
            }
        } // end given 3 boundary curves (or 4 arcs) branch

        // all done
        Ok(out)
    }

    /// Whether every one of a vertex's bounding edges is an arc of the vertex's ball
    /// (#33152): a B-spline kind of curve that is an arc within `tolerance`, its centre at
    /// the vertex and its radius the offset distance, each within `tolerance`. Four such
    /// arcs bound the ball's cap; four edges of which one is not (a line of a shell, a curve
    /// of another kind) keep the whole ball.
    fn bounded_by_arcs_of_its_ball<O: Copy>(
        &self,
        k: &Kernel,
        brep: &impl VertexOffsetBrep<O>,
        vertex: O,
        bounding_edges: &[O],
        tolerance: f64,
    ) -> Result<bool> {
        let centre = brep.vertex_point(vertex)?;
        for &e in bounding_edges {
            let Some(c) = brep.edge_curve(e)? else {
                return Ok(false);
            };
            let Some(curve) = vertex_b_spline_kind_of(brep, c)? else {
                return Ok(false);
            };
            let Some((frame, radius, _start, _end)) = curve.is_arc(k, 10, tolerance)? else {
                return Ok(false);
            };
            if distance(frame.origin(), centre) > tolerance
                || (radius - self.offset_distance.abs()).abs() > tolerance
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The "find the closest point to the plane" blocks of `VertexOffset`: of the
    /// intersections of the arc's circle with a plane, the one closest to the arc's
    /// midpoint; `SM_ERR` for three intersections (impossible) or when the closest is
    /// farther than ten radii.
    fn closest_circle_plane_point(
        tol: f64,
        radius: f64,
        frame: &Axis2Placement,
        plane_point: Point3,
        plane_normal: Vec3,
        mid: Point3,
    ) -> Result<Point3> {
        let mut closest_dist = BIG_DOUBLE;
        let mut closest = Point3::new(0.0, 0.0, 0.0);
        let points = match circle_plane_intersect(
            tol,
            radius,
            frame.origin(),
            frame.z_axis(),
            plane_point,
            plane_normal,
        )? {
            CurveIntersection::Points(p) => p,
            CurveIntersection::Coincident => {
                return Err(failed(OP_VERTEX, OffsetFailure::VertexArcInPlane))
            }
        };
        for &p in points.iter().take(2) {
            let dist = distance(p, mid);
            if dist < closest_dist {
                closest_dist = dist;
                closest = p;
            }
        }
        if closest_dist > radius * 10.0 {
            return Err(failed(
                OP_VERTEX,
                OffsetFailure::VertexArcMissesPlane {
                    distance: closest_dist,
                    radius,
                },
            ));
        }
        Ok(closest)
    }

    /// `UpdateFaceSurfaceDomain(pFace, pExtendedSurface)`: sets the face's UV domain to
    /// that of its UV trim curves (snapped to the surface domain's edges within
    /// `SM_EFF_ZERO`), and replaces the face's surface by a copy of the extended one
    /// when the new domain is not inside the surface's.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the trim curve domain cannot be computed;
    /// [`SolidError::Unported`] from `SmFace::CalculateUVDomainFromUVTrimCurves`' callees
    /// (`CreateUVTrimCurves`, `topology.face_p3`); those of `SmBrep::ReplaceSurface`
    /// ([`OffsetBrep::brep_replace_surface`]).
    pub fn update_face_surface_domain<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        face: O,
        extended_surface: O,
    ) -> Result<()> {
        let domain_unresolved = |e: SolidError| {
            Failure::new(OP_UPDATE, OffsetFailure::FaceDomainUnresolved)
                .caused_by(e)
                .into_error()
        };
        let face_domain = match brep.face_uv_domain_from_uv_trim_curves(k, face) {
            Ok(d) => d,
            // `SmExtent2d::Intersect`'s `SM_ERR_INVALID_INPUT` (disjoint domains) is a real
            // status upstream, which `!= SM_SUCCESS` turns into `SM_ERR`; every other
            // `InvalidInput` is a null dereference upstream.
            // (each `SM_ERR`, keeping the error of the step that failed as its cause)
            Err(
                e @ SolidError::InvalidInput {
                    operation: "geom::extent2d::Extent2d::intersect",
                    ..
                },
            ) => return Err(domain_unresolved(e)),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }
                | SolidError::InvalidInput { .. }
                | SolidError::PortInvariant { .. }),
            ) => return Err(e),
            Err(e) => return Err(domain_unresolved(e)),
        };

        let sur = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let surf_domain = surface_of(brep, sur)?.natural_uv_domain_with_nurb(k)?;
        let mut min = face_domain.min();
        let mut max = face_domain.max();
        if (min.x - surf_domain.min().x).abs() < EFF_ZERO {
            min.x = surf_domain.min().x;
        }
        if (min.y - surf_domain.min().y).abs() < EFF_ZERO {
            min.y = surf_domain.min().y;
        }
        if (max.x - surf_domain.max().x).abs() < EFF_ZERO {
            max.x = surf_domain.max().x;
        }
        if (max.y - surf_domain.max().y).abs() < EFF_ZERO {
            max.y = surf_domain.max().y;
        }
        let new_domain = Extent2d::from_points(min, max);
        brep.set_face_uv_domain(face, new_domain)?;

        if new_domain.is_contained_by(&surf_domain, EFF_ZERO) {
            return Ok(()); // no extension surface needed
        }

        // Need to replace it with the extended surface
        let ext = surface_of(brep, extended_surface)?.copy(k)?;
        let ext_h = store_surface(brep, ext)?;
        brep_replace_surface(k, brep, face, ext_h, false, false, true)?;

        Ok(())
    }

    /// `ReplaceEdgeCurves(pEdgeuse, rp3DCurve, rpUVCurve, cpOptOrigEdgeuse, ..)`: when
    /// `curve_3d` is given and its ends differ from the edge curve's (in either order,
    /// beyond the edge tolerance), the curve (reversed when it runs against the edge
    /// use's, or the original edge use's, curve) becomes the edge's curve and interval;
    /// the UV curve becomes the edge use's trim curve in every case; with a new 3D curve
    /// the start and end vertices move to its ends. Returns whether the caller should
    /// delete the candidate curves (both, when the ends matched).
    ///
    /// # Errors
    ///
    /// `SER` of the evaluations (`SmEdgeuse::NormalizedEvaluate` included) and the
    /// vertex moves;
    /// [`SolidError::InvalidInput`] for an edge use without edge, an edge without
    /// curve, or a null UV curve where upstream dereferences it.
    pub fn replace_edge_curves<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        edgeuse: O,
        curve_3d: Option<O>,
        uv_curve: Option<O>,
        opt_orig_edgeuse: Option<O>,
    ) -> Result<ReplaceEdgeCurves> {
        Self::replace_edge_curves_oriented(
            k,
            brep,
            edgeuse,
            curve_3d,
            uv_curve,
            opt_orig_edgeuse,
            false,
            None,
        )
    }

    /// [`Self::replace_edge_curves`] for an edge whose offset may be inverted (not
    /// upstream, solidcraft#16983; see [`TrimmedEdge`]): an inverted edge's new curve runs
    /// against the edge use's (or the original edge use's) curve, from the image of the
    /// edge's start vertex to the image of its end vertex, and is set even where its ends
    /// are the edge curve's ends in reverse order. A curve whose ends match is kept as
    /// upstream keeps it ([`KeepOld::OnMatchingEnds`]).
    ///
    /// # Errors
    ///
    /// As [`Self::replace_edge_curves`].
    #[allow(clippy::too_many_arguments)]
    fn replace_edge_curves_oriented<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        edgeuse: O,
        curve_3d: Option<O>,
        uv_curve: Option<O>,
        opt_orig_edgeuse: Option<O>,
        inverted: bool,
        extended: Option<bool>,
    ) -> Result<ReplaceEdgeCurves> {
        Self::replace_edge_curves_in(
            k,
            brep,
            edgeuse,
            curve_3d,
            uv_curve,
            opt_orig_edgeuse,
            KeepOld::OnMatchingEnds,
            inverted,
            extended,
        )
    }

    /// Whether [`Self::replace_edge_curves_in`]'s shortcut would keep `edgeuse`'s edge
    /// against the candidate `curve_3d` in `MateEdges` (not upstream): its curve's ends match
    /// the candidate's within the edge tolerance (either way round) and it is proved within
    /// that tolerance of both `surfaces`
    /// ([`crate::offset::curve_on_surfaces::curve_on_surfaces`]).
    fn keeps_old_edge<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        edgeuse: O,
        curve_3d: O,
        surfaces: [&Surface; 2],
    ) -> Result<bool> {
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let eu_curve = brep
            .edge_curve(edge)?
            .ok_or(dangling("edge without curve"))?;
        let edge_ivl = brep.edge_interval(edge)?;
        let edge_tol = brep.edge_tolerance(edge)?;
        let old = curve_of(brep, eu_curve)?;
        let (s, e) = (
            old.evaluate_point(k, edge_ivl.min())?,
            old.evaluate_point(k, edge_ivl.max())?,
        );
        let new = curve_of(brep, curve_3d)?;
        let ivl = new.natural_interval();
        let (cs, ce) = (
            new.evaluate_point(k, ivl.min())?,
            new.evaluate_point(k, ivl.max())?,
        );
        let ends = (distance(s, cs) < edge_tol && distance(e, ce) < edge_tol)
            || (distance(s, ce) < edge_tol && distance(e, cs) < edge_tol);
        Ok(ends
            && crate::offset::curve_on_surfaces::curve_on_surfaces(
                k, old, edge_ivl, surfaces, edge_tol,
            )?)
    }

    /// [`Self::replace_edge_curves`], with `keep` choosing when a curve whose ends match the
    /// edge curve's leaves the edge as it is. Upstream always keeps it: that is sound where
    /// the candidate is the edge's own curve extended or trimmed (`ExtendTrimEdges`, the
    /// shell-tangent rails), as two such curves with the same ends are the same curve. Not
    /// upstream: `MateEdges`'s candidate is a different curve, the two surfaces'
    /// intersection, and matching ends say nothing about the old edge's interior: where the
    /// faces are tangent at both vertices and meet at an angle between them (a loft's ruling
    /// edge), each face's own offset edge ends at the intersection's ends but leaves it in
    /// between (by up to 0.032 for the hood corner sheet of
    /// `tests/issue_1502_thicken_rim_halves.rs` thickened by 2), and keeping them leaves the
    /// two offset faces apart along the edge. So `MateEdges` keeps each offset edge of the
    /// pair only where [`Self::keeps_old_edge`] holds for it (proved within its tolerance of
    /// both extended surfaces by [`crate::offset::curve_on_surfaces::curve_on_surfaces`]:
    /// closed form on planes and cones, interval bounds on B-spline nets and their
    /// offsets), and otherwise installs the intersection, upstream's own path for ends that
    /// do not match. Each use decides alone, as upstream, so one use of a pair can keep its
    /// old curve while the other installs the intersection. A kept edge is proved within
    /// its tolerance of both surfaces; an installed intersection is upstream's surface
    /// intersection and is not certified here. `inverted` is as for
    /// [`Self::replace_edge_curves_oriented`]: an inverted edge never takes the shortcut.
    #[allow(clippy::too_many_arguments)] // `ReplaceEdgeCurves`, the choice and the orientation
    fn replace_edge_curves_in<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        edgeuse: O,
        curve_3d: Option<O>,
        uv_curve: Option<O>,
        opt_orig_edgeuse: Option<O>,
        keep: KeepOld,
        inverted: bool,
        extended: Option<bool>,
    ) -> Result<ReplaceEdgeCurves> {
        // locals
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let eu_curve = brep.edge_curve(edge)?; // dereferenced only with a 3D curve

        let mut out = ReplaceEdgeCurves {
            delete_3d_curve: false,
            delete_uv_curve: false,
        };

        // when given a 3dCurve with a new shape - Update pEdge->Curve = rp3DCurve
        if let Some(c3) = curve_3d {
            // SM_ASSERT_MSG(rp3DCurve != pEUCurve) only reports
            let eu_curve = eu_curve.ok_or(dangling("edge without curve"))?;
            let edge_ivl = brep.edge_interval(edge)?;
            let edge_tol = brep.edge_tolerance(edge)?;

            // Edgesuse->Curve Start and End pts
            let edgeuse_start = curve_of(brep, eu_curve)?.evaluate_point(k, edge_ivl.min())?;
            let edgeuse_end = curve_of(brep, eu_curve)?.evaluate_point(k, edge_ivl.max())?;

            // input 3DCurve- Start and End pts
            let c3_ivl = curve_of(brep, c3)?.natural_interval();
            let curve_start = curve_of(brep, c3)?.evaluate_point(k, c3_ivl.min())?;
            let curve_end = curve_of(brep, c3)?.evaluate_point(k, c3_ivl.max())?;

            // Not upstream: ends that agree say "no change" only where the old curve lies on the
            // new one between them ([`curve_lies_on`]).
            let lies_on = |brep: &_| {
                curve_lies_on(
                    k,
                    curve_of(brep, eu_curve)?,
                    &edge_ivl,
                    curve_of(brep, c3)?,
                    &c3_ivl,
                    edge_tol,
                )
            };

            // (not upstream: where asked, the pair's joint decision, see `KeepOld`)
            let keep_old = |_: &mut _| -> Result<bool> {
                Ok(match keep {
                    KeepOld::OnMatchingEnds => true,
                    KeepOld::Decided(keep) => keep,
                })
            };

            // low work - Edgesuse->Curve and 3DCurve start and end Points are within tol
            if !inverted
                && distance(edgeuse_start, curve_start) < edge_tol
                && distance(edgeuse_end, curve_end) < edge_tol
                && lies_on(brep)?
                && keep_old(brep)?
            {
                // No change in ends of curve - don't bother using the inputs - delete them and get out.
                out.delete_3d_curve = true;
                out.delete_uv_curve = true;
                return Ok(out);
            }

            // low work - Edgeuse->Curve and 3DCurve start and end Points are within tol with reverse parameterization.
            if !inverted
                && distance(edgeuse_start, curve_end) < edge_tol
                && distance(edgeuse_end, curve_start) < edge_tol
                && lies_on(brep)?
                && keep_old(brep)?
            {
                // No change in ends of curve - just delete the curves and get out
                out.delete_3d_curve = true;
                out.delete_uv_curve = true;
                return Ok(out);
            }

            // Reference curve (use cpOptOrigEdgeuse if given)
            let (ref_curve_h, ref_ivl) = match opt_orig_edgeuse {
                None => (eu_curve, edge_ivl),
                Some(orig) => {
                    let orig_edge = brep
                        .edgeuse_edge(orig)?
                        .ok_or(dangling("edge use without edge"))?;
                    let orig_curve = brep
                        .edge_curve(orig_edge)?
                        .ok_or(dangling("edge without curve"))?;
                    (orig_curve, brep.edge_interval(orig_edge)?)
                }
            };

            // Determine whether input and existing edge curves run in opposite directions.
            // For a standalone closed base edge (`vertex_edges(v).len() == 1`) whose seam
            // phase is unpinned (solidcraft#32528), compare the signed loop-area vectors
            // rather than pointwise mid-parameter tangents: signed area is invariant to
            // both seam phase and rigid translation. Check `opt_orig_edgeuse` (in the base
            // B-rep) rather than the detached offset lamina `edgeuse`, so edges pinned by
            // a seam edge in the base B-rep (e.g. a revolved barrel or bore) keep the
            // mid-parameter tangent test and an inverted offset across an axis of
            // revolution is not silently un-inverted.
            let standalone_closed = match opt_orig_edgeuse {
                Some(orig) => is_standalone_closed_edge(brep, orig)?,
                None => false,
            };
            let opposite = {
                let ref_curve = curve_of(brep, ref_curve_h)?;
                let c3_curve = curve_of(brep, c3)?;
                let closed_sign = if standalone_closed
                    && ref_curve.is_closed(k, &ref_ivl, edge_tol)?
                    && c3_curve.is_closed(k, &c3_ivl, edge_tol)?
                {
                    let a1 = closed_curve_signed_area(k, ref_curve, &ref_ivl)?;
                    let a2 = closed_curve_signed_area(k, c3_curve, &c3_ivl)?;
                    let denom = (a1.length_squared() * a2.length_squared()).sqrt();
                    if denom > 0.0 && a1.dot(a2).abs() > 1e-6 * denom {
                        Some(a1.dot(a2) < 0.0)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(opp) = closed_sign {
                    opp
                } else {
                    let pv = ref_curve.evaluate(k, ref_ivl.evaluate(0.5), 1, true, true)?;
                    let pv2 = c3_curve.evaluate(k, c3_ivl.evaluate(0.5), 1, true, true)?;
                    let t1 = pv.get(1).copied().ok_or(dangling("tangent missing"))?;
                    let t2 = pv2.get(1).copied().ok_or(dangling("tangent missing"))?;
                    t1.dot(t2) < 0.0
                }
            };

            // when input and existing edge curves run in opposite directions - reverse 3DCurve and UVCurve
            // (not upstream) an inverted edge's curve runs the other way
            if opposite != inverted {
                // Opposite orientation - reverse 3DCurve and UVCurve (statuses ignored
                // upstream; passed on here, WR-658)
                let ivl = curve_of(brep, c3)?.natural_interval();
                let c = brep
                    .curve_mut(c3)
                    .ok_or(dangling("curve handle cannot be resolved"))?;
                c.reverse_parameterization(k, &ivl)?;
                let uv = uv_curve.ok_or(dangling("null UV curve reversed"))?;
                let ivl = curve_of(brep, uv)?.natural_interval();
                let c = brep
                    .curve_mut(uv)
                    .ok_or(dangling("curve handle cannot be resolved"))?;
                c.reverse_parameterization(k, &ivl)?;
            } // end Edge and Input curve running in opposite directions check

            // set input curves as Edge geometry (deleting the pre-existing curve and the
            // UV trim curves) and the edge interval
            brep.edge_set_curve(k, edge, c3)?;
            let natural = curve_of(brep, c3)?.natural_interval();
            brep.set_edge_interval(edge, natural)?;
        } // end rp3DCurve existence check

        // Update Edgeuse UVTrimCurve = rpUVCurve (TRUE = delete existing UVTrimCurve). Upstream
        // passes the edge's tolerance as the trim's distance from the surface, unmeasured, so
        // the edge is raised to twice its tolerance at every replacement. Not upstream: where
        // the new 3D curve is a line on a plane, the trim's distance from it is bounded
        // ([`line_trim_gap`]): a trim proved within the edge's tolerance passes its bound, so
        // an exact edge keeps its tolerance; a trim proved farther from the line than twice
        // the tolerance (the face's trim from before the move, put on with the new curve and
        // dropped again from it later, as `extend_result_faces_prefix` does) is not covered by
        // upstream's raise either, and raises nothing. Doubled, the edges of four sides drafted
        // until the top face is two tolerances wide had the corners across it glued into one
        // when the faces were stitched (a top face 0.00002 wide).
        let edge_tol = brep.edge_tolerance(edge)?;
        let mut gap = edge_tol;
        if let (Some(c3), Some(uv)) = (curve_3d, uv_curve) {
            let surface = match brep.edgeuse_face(edgeuse)? {
                Some(face) => brep.face_surface(face)?,
                None => None,
            };
            if let Some(surface) = surface {
                let bounds = line_trim_gap(
                    k,
                    surface_of(brep, surface)?,
                    curve_of(brep, c3)?,
                    curve_of(brep, uv)?,
                )?;
                if let Some(TrimGap { below, above }) = bounds {
                    if let Some(above) = above.filter(|&above| above < edge_tol) {
                        gap = above;
                    } else if below > 2.0 * edge_tol {
                        gap = 0.0;
                    }
                }
            }
        }
        // Not upstream (solidcraft#29727): nor is an edge raised past what the B-rep check accepts
        // for the body (its test #59) on that unmeasured distance. A loose edge, as where the
        // ends of a variable round meet, keeps its own tolerance; the body was refused for it.
        let limit = crate::geom::tol::LARGE_SMALL_SIZE_RATIO * brep.brep_tolerance(edge)?;
        if edge_tol < limit && 2.0 * gap >= limit {
            gap = 0.5 * edge_tol;
        }
        brep.edgeuse_set_uv_trim_curve(k, edgeuse, uv_curve, gap, extended)?;

        // when given a 3DCurve - Update pEdgeuse Start and End Vertex->Positions = rp3DCurve->Evals
        if curve_3d.is_some() {
            // Update the geometry of the start vertex.
            let v = brep
                .edgeuse_vertex(edgeuse)?
                .ok_or(dangling("edge use without vertex"))?;
            let pnt = edgeuse_normalized_evaluate(k, brep, edgeuse, 0.0, false, false, true)?; // FALSE = 3d Eval
            brep.set_vertex_point(k, v, pnt)?;

            // Update the geometry of the other vertex
            let mate = brep
                .edgeuse_mate(edgeuse)?
                .ok_or(dangling("edge use without mate"))?;
            let v = brep
                .edgeuse_vertex(mate)?
                .ok_or(dangling("edge use without vertex"))?;
            let pnt = edgeuse_normalized_evaluate(k, brep, edgeuse, 1.0, false, false, true)?;
            brep.set_vertex_point(k, v, pnt)?;
        } // end given 3DCurve check

        // all done
        Ok(out)
    }

    /// `TrimExtendedEdge(ctx, exec, pBaseEdgeuse, pOtherBaseEdgeuse, pOffsetEdgeuse,
    /// pOtherOffsetEdgeuse, p3DCurve, pUVCurveBase, pUVCurveOtherBase, ..)`: the trim
    /// interval of the extended intersection curve, found end by end (the start vertex
    /// of the base edge use first, then its end vertex) from candidate trim points: the
    /// offset vertices of a neighbouring tangent or lamina edge use that was already
    /// mated, else the intersection of the base UV curve with the neighbour's UV trim
    /// curve extended ten lengths each way; the intersections of the 3D curve with the
    /// extended surfaces of the offsets of non-tangent neighbours (non-grazing ones
    /// only; not upstream, #17514: a grazing one too at an end without a tangent
    /// neighbour, where it meets the curve at more than the tangency tolerance); or, without candidates, the drop of the base vertex onto the curve. The
    /// candidate closest to the base vertex (and not the start already chosen) wins.
    /// Not upstream: beside a neighbour already offset (marked) whose faces were tangent in
    /// the input and whose new surfaces cross in a local operation
    /// (`OffsetExecutive::crosses_at`), that neighbour's vertices on the curve are the only
    /// candidates (a lamina base edge still takes its vertex's image).
    /// `None` (`bGoodEdge == FALSE`) when an end has no candidate or the interval is
    /// zero length. `offset_edgeuse` and `other_offset_edgeuse` are `NotUsed`.
    ///
    /// # Errors
    ///
    /// [`OffsetFailure::TangentEndOffCurve`] where such a neighbour has no vertex on the
    /// curve and the corner there does not open into two; `SER` of the point solves,
    /// intersections and evaluations; [`SolidError::InvalidInput`] for null objects upstream
    /// dereferences. `SER` of `SmEdgeuse::CreateUVTrimCurve` is included.
    #[allow(clippy::too_many_arguments)]
    pub fn trim_extended_edge<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        base_edgeuse: O,
        other_base_edgeuse: Option<O>,
        offset_edgeuse: Option<O>,
        other_offset_edgeuse: Option<O>,
        curve_3d: O,
        uv_curve_base: Option<O>,
        uv_curve_other_base: Option<O>,
        mark: MarkType,
    ) -> Result<Option<Extent1d>> {
        let _ = (offset_edgeuse, other_offset_edgeuse);
        Ok(self
            .trim_extended_edge_ends(
                k,
                brep,
                executive,
                base_edgeuse,
                other_base_edgeuse,
                curve_3d,
                uv_curve_base,
                uv_curve_other_base,
                None,
                None,
                mark,
            )?
            .filter(|t| !t.across_seam)
            .map(|t| t.interval))
    }

    /// Whether an SSI component reaches a periodic seam's chart boundary. The line
    /// covers the complete extended chart, rather than the old seam's short trim.
    fn intersects_periodic_chart<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        seam: O,
        uv: O,
        active: &Extent1d,
    ) -> Result<bool> {
        let radial = brep
            .edgeuse_radial(seam)?
            .ok_or(dangling("seam without radial"))?;
        let a = edgeuse_normalized_evaluate(k, brep, seam, 0.5, true, false, true)?;
        let z = edgeuse_normalized_evaluate(k, brep, radial, 0.5, true, false, true)?;
        let face = brep
            .edgeuse_face(seam)?
            .ok_or(dangling("seam without face"))?;
        let surface = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let natural = surface_of(brep, surface)?.natural_uv_domain_with_nurb(k)?;
        let offset = executive
            .offset_edgeuse(seam)
            .ok_or(dangling("seam without offset"))?;
        let offset_face = brep
            .edgeuse_face(offset)?
            .ok_or(dangling("seam offset without face"))?;
        let offset_surface = brep
            .face_surface(offset_face)?
            .ok_or(dangling("face without surface"))?;
        let (_, domain) = executive.get_create_extended_surface(k, brep, offset_surface)?;
        let edge = brep
            .edgeuse_edge(seam)?
            .ok_or(dangling("seam without edge"))?;
        let tolerance = brep.edge_tolerance(edge)?.max(brep.brep_tolerance(edge)?);
        let uv_tolerance = crate::surface::surface::p1::map_to_2d(
            k,
            tolerance,
            Point2::new(a.x, a.y),
            surface_of(brep, offset_surface)?,
        )?;
        if !uv_tolerance.is_finite() || uv_tolerance < 0.0 {
            return Err(SolidError::invalid_input(
                OP_TRIM,
                "invalid chart tolerance",
            ));
        }
        // The two uses of a seam differ by its chart period. This identifies the
        // periodic coordinate without an angular or distance threshold.
        let (lo, hi) = if (a.x - z.x).abs() > (a.y - z.y).abs() {
            let x = if (a.x - natural.min().x).abs() <= (a.x - natural.max().x).abs() {
                natural.min().x
            } else {
                natural.max().x
            };
            (
                Point3::new(x, domain.min().y, 0.0),
                Point3::new(x, domain.max().y, 0.0),
            )
        } else {
            let y = if (a.y - natural.min().y).abs() <= (a.y - natural.max().y).abs() {
                natural.min().y
            } else {
                natural.max().y
            };
            (
                Point3::new(domain.min().x, y, 0.0),
                Point3::new(domain.max().x, y, 0.0),
            )
        };
        let chart_curve = Curve::from(BSplineCurve::create_line_segment(3, lo, hi)?);
        let candidate = curve_of(brep, uv)?;
        let roots: SolutionArray<O> = candidate.global_curve_intersect(
            k,
            active,
            &chart_curve,
            &chart_curve.natural_interval(),
            uv_tolerance,
            &CurveIntersectOptions {
                skip_global_coincidence_check: false,
                handles: [Some(uv), None],
                analytic_handles: [None, None],
            },
        )?;
        Ok(!roots.is_empty())
    }

    /// Genuine boundary uses reached at the far ends of connected same-face seams.
    /// The explicit visited list bounds the walk by the source topology's edge count.
    fn boundaries_beyond_seam<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        seam: O,
        vertex: O,
    ) -> Result<Vec<O>> {
        let face = brep
            .edgeuse_face(seam)?
            .ok_or(dangling("seam without face"))?;
        let faceuse = brep
            .edgeuse_faceuse(seam)?
            .ok_or(dangling("seam without face use"))?;
        let mut pending = vec![(seam, vertex)];
        let mut visited = Vec::new();
        let mut boundaries = Vec::new();
        while let Some((current, near)) = pending.pop() {
            k.check_cancelled(OP_TRIM)?;
            let edge = brep
                .edgeuse_edge(current)?
                .ok_or(dangling("seam without edge"))?;
            if visited.contains(&edge) {
                continue;
            }
            visited.push(edge);
            let Some(far) = brep.edge_other_vertex(edge, near)? else {
                continue;
            };
            for next in brep.vertex_edges(far)? {
                if next == edge {
                    continue;
                }
                for use_ in brep.edge_edgeuses(next)? {
                    if brep.edgeuse_faceuse(use_)? != Some(faceuse) {
                        continue;
                    }
                    let radial = brep
                        .edgeuse_radial(use_)?
                        .ok_or(dangling("edge use without radial"))?;
                    if brep.edgeuse_face(radial)? == Some(face)
                        && brep.edge_is_seam_of_face_surface(k, next, face)?
                    {
                        if !visited.contains(&next) {
                            pending.push((use_, far));
                        }
                    } else if !boundaries.contains(&use_) {
                        boundaries.push(use_);
                    }
                }
            }
        }
        Ok(boundaries)
    }

    /// The genuine third supports at the other end of an original intersection.
    /// Same-pair edges and periodic seams carry no additional material constraint.
    fn opposite_end_boundaries<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        edgeuse: O,
        vertex: O,
    ) -> Result<Vec<O>> {
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let Some(far) = brep.edge_other_vertex(edge, vertex)? else {
            return Ok(Vec::new());
        };
        let radial = brep
            .edgeuse_radial(edgeuse)?
            .ok_or(dangling("edge use without radial"))?;
        let faces = [brep.edgeuse_face(edgeuse)?, brep.edgeuse_face(radial)?];
        let faceuses = [
            brep.edgeuse_faceuse(edgeuse)?,
            brep.edgeuse_faceuse(radial)?,
        ];
        let mut boundaries = Vec::new();
        for other_edge in brep.vertex_edges(far)? {
            if other_edge == edge {
                continue;
            }
            for use_ in brep.edge_edgeuses(other_edge)? {
                if !faceuses.contains(&brep.edgeuse_faceuse(use_)?) {
                    continue;
                }
                let across = brep
                    .edgeuse_radial(use_)?
                    .ok_or(dangling("edge use without radial"))?;
                if faces.contains(&brep.edgeuse_face(across)?) {
                    continue;
                }
                let face = brep
                    .edgeuse_face(use_)?
                    .ok_or(dangling("edge use without face"))?;
                if !brep.edge_is_seam_of_face_surface(k, other_edge, face)?
                    && !boundaries.contains(&use_)
                {
                    boundaries.push(use_);
                }
            }
        }
        Ok(boundaries)
    }

    /// The edge use whose face bounds the offset beyond the genuine boundary `across`: its
    /// radial, or, where the radial's face collapsed (a round no larger than the wall) and
    /// one face is found behind it, the use on that face, whose offset the boundary is mated
    /// with ([`Self::edgeuse_across_collapsed_face`]). Behind a collapsed face with no such
    /// face the radial stands, and it has no offset.
    ///
    /// # Errors
    ///
    /// Those of [`Self::edgeuse_across_collapsed_face`].
    fn support_beyond<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        across: O,
    ) -> Result<O> {
        let radial = brep
            .edgeuse_radial(across)?
            .ok_or(dangling("boundary without radial"))?;
        let behind = self.edgeuse_across_collapsed_face(k, brep, executive, Some(radial), None)?;
        Ok(behind.unwrap_or(radial))
    }

    /// One reported root of a genuine boundary's displaced support
    /// ([`Self::support_beyond`]) on this SSI component. Distinct curve parameters do not
    /// establish endpoint ownership. (Not upstream) A limit root leaves it unresolved.
    fn unique_boundary_root<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        curve: O,
        across: O,
        tolerance: f64,
    ) -> Result<BoundaryRoot> {
        let beyond = self.support_beyond(k, brep, &*executive, across)?;
        let offset = executive
            .offset_edgeuse(beyond)
            .ok_or(dangling("boundary without offset"))?;
        let face = brep
            .edgeuse_face(offset)?
            .ok_or(dangling("offset boundary without face"))?;
        let surface = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let (extended, domain) = executive.get_create_extended_surface(k, brep, surface)?;
        let interval = curve_of(brep, curve)?.natural_interval();
        let roots = surface_global_curve_intersect(
            k, brep, extended, &domain, curve, &interval, tolerance,
        )?;
        let mut root: Option<(f64, Point3, Point2)> = None;
        for solution in roots.as_slice() {
            if solution.solution_type == SolutionType::RangeOfValues {
                let (lo, hi) = (solution.start.param(0)?, solution.end.param(0)?);
                if lo.min(hi) <= interval.min() && lo.max(hi) >= interval.max() {
                    return Ok(BoundaryRoot::Contains);
                }
                return Ok(BoundaryRoot::Unresolved);
            }
            // (not upstream) a limit root may be one of two crossings of a leaf whose
            // certified pass stopped at its limit, the other unreported: it does not show
            // the root unique
            if solution.limit_root {
                return Ok(BoundaryRoot::Unresolved);
            }
            let parameter = solution.start.param(0)?;
            let point = curve_of(brep, curve)?.evaluate_point(k, parameter)?;
            if !(parameter.is_finite()
                && point.x.is_finite()
                && point.y.is_finite()
                && point.z.is_finite())
            {
                return Ok(BoundaryRoot::Unresolved);
            }
            if let Some((previous_parameter, _, _)) = root {
                // The solver preserves reports across chart seams and closed
                // curve ends. Only identical parameters identify the same point
                // of this curve; spatial proximity cannot merge material roots.
                if parameter != previous_parameter {
                    return Ok(BoundaryRoot::Unresolved);
                }
            } else {
                let uv = Point2::new(solution.start.param(1)?, solution.start.param(2)?);
                root = Some((parameter, point, uv));
            }
        }
        Ok(match root {
            Some((t, point, uv)) => BoundaryRoot::One(t, point, uv),
            None => BoundaryRoot::NoCut,
        })
    }

    /// (#22792) Whether `point`, a root already on the mated offset of the far boundary
    /// `across` ([`Self::root_on_mated_boundary`]), is that offset's end at the far vertex
    /// `far`. A matched offset use may run either way along its original (`p1`'s face
    /// matching compares midpoints only), so which way it runs is read from the two uses'
    /// tangents at their curves' middles, each along its use: an offset runs parallel to
    /// its original, so the two point the same way, or opposite ways, within 60 degrees;
    /// the image of `far` is the offset use's start where the original use starts at `far`
    /// and they run the same way, and so on. `None` where a use's orientation is not
    /// known, the tangents are no nearer parallel than that, or a value is not finite: no
    /// corner is established.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for missing topology; those of the evaluation.
    #[allow(clippy::too_many_arguments)]
    fn root_at_mated_end<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        across: O,
        far: O,
        point: Point3,
        tolerance: f64,
    ) -> Result<Option<bool>> {
        let offset = executive
            .offset_edgeuse(across)
            .ok_or(dangling("boundary without offset"))?;
        // each use's edge, its direction along the use at its curve's middle, and whether
        // the use runs along its edge
        let mut along = Vec::with_capacity(2);
        for u in [across, offset] {
            let same = match brep.edgeuse_orientation(u) {
                Ok(OrientType::Same) => true,
                Ok(OrientType::Opposite) => false,
                _ => return Ok(None),
            };
            let e = brep
                .edgeuse_edge(u)?
                .ok_or(dangling("boundary use without edge"))?;
            let handle = brep
                .edge_curve(e)?
                .ok_or(dangling("boundary without curve"))?;
            let interval = brep.edge_interval(e)?;
            let derivatives =
                curve_of(brep, handle)?.evaluate(k, interval.evaluate(0.5), 1, true, true)?;
            let Some(&tangent) = derivatives.get(1) else {
                return Ok(None);
            };
            let tangent = if same { tangent } else { -tangent };
            along.push((handle, interval, same, tangent));
        }
        let [(_, _, _, original_tangent), (handle, interval, same, offset_tangent)] =
            along.as_slice()
        else {
            return Ok(None);
        };
        let dot = original_tangent.dot(*offset_tangent);
        let scale = original_tangent.length() * offset_tangent.length();
        // cos 60 degrees: parallel enough to tell the way
        if !(dot.is_finite() && scale.is_finite()) || dot.abs() < 0.5 * scale {
            return Ok(None);
        }
        let same_way = dot > 0.0;
        let starts_at_far = brep.edgeuse_vertex(across)? == Some(far);
        // the offset use's start (its edge's start where it runs along the edge) is the
        // image of `far` where the uses run the same way and the original starts there
        let at = if (starts_at_far == same_way) == *same {
            interval.min()
        } else {
            interval.max()
        };
        let gap = curve_of(brep, *handle)?
            .evaluate_point(k, at)?
            .distance(point);
        if !gap.is_finite() {
            return Ok(None);
        }
        Ok(Some(gap <= tolerance))
    }

    /// Whether an already constructed opposite boundary contains the support
    /// root. This identifies the source branch by incidence, without ranking
    /// unrelated SSI branches by their midpoints. None means it is not mated yet.
    #[allow(clippy::too_many_arguments)]
    fn root_on_mated_boundary<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        across: O,
        point: Point3,
        tolerance: f64,
    ) -> Result<Option<bool>> {
        let edge = brep
            .edgeuse_edge(across)?
            .ok_or(dangling("boundary without edge"))?;
        let mut mated = false;
        for use_ in brep.edge_edgeuses(edge)? {
            mated |= executive.has_mated_edgeuse(use_);
        }
        if !mated {
            return Ok(None);
        }
        let offset = executive
            .offset_edgeuse(across)
            .ok_or(dangling("boundary without offset"))?;
        let offset_edge = brep
            .edgeuse_edge(offset)?
            .ok_or(dangling("offset boundary without edge"))?;
        let handle = brep
            .edge_curve(offset_edge)?
            .ok_or(dangling("boundary without curve"))?;
        let interval = brep.edge_interval(offset_edge)?;
        let curve = curve_of(brep, handle)?;
        let solutions: SolutionArray<O> = curve.global_point_solve(
            k,
            &interval,
            SolverOperation::Minimize,
            point,
            tolerance,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::default(),
        )?;
        let Some(solution) = solutions.get(0) else {
            return Ok(Some(false));
        };
        let gap = curve
            .evaluate_point(k, solution.start.param(0)?)?
            .distance(point);
        Ok(Some(gap.is_finite() && gap <= tolerance))
    }

    /// Whether the candidate interval of `curve`, from its root `far_parameter` on the far
    /// support beyond `across` toward its rim root `parameter`, leaves that support to the
    /// side the original edge of `edgeuse` leaves it at its far vertex (the end that is not
    /// `vertex`). The edge's side is the sign of its tangent there, directed toward `vertex`,
    /// along the third face's surface normal (behind a collapsed face, the normal at the point
    /// of its rail nearest that vertex); the candidate's is the sign of its tangent at
    /// the far root, directed toward the rim root, along the normal of that face's
    /// displaced, extended surface at the root's `far_uv`. A regular offset keeps its
    /// base's parameters and orientation, so the two normals have one sense. `None` where
    /// either tangent lies in its support's tangent plane or a value is not finite: no side
    /// is established.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for missing topology; those of the evaluations.
    #[allow(clippy::too_many_arguments)]
    fn leaves_far_support_as_edge<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuse: O,
        vertex: O,
        curve: O,
        across: O,
        far_parameter: f64,
        parameter: f64,
        far_uv: Point2,
    ) -> Result<Option<bool>> {
        let base = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let base_curve = brep
            .edge_curve(base)?
            .ok_or(dangling("edge without curve"))?;
        let interval = brep.edge_interval(base)?;
        // A use along its edge starts at the interval's lower end.
        let at_start = brep.edgeuse_vertex(edgeuse)? == Some(vertex);
        let along = brep.edgeuse_orientation(edgeuse)? != OrientType::Opposite;
        let (far_at, toward_vertex) = if at_start == along {
            (interval.max(), -1.0)
        } else {
            (interval.min(), 1.0)
        };
        let edge_tangent = curve_of(brep, base_curve)?
            .evaluate(k, far_at, 1, true, true)?
            .get(1)
            .copied()
            .ok_or(dangling("tangent missing"))?
            * toward_vertex;
        let radial = brep
            .edgeuse_radial(across)?
            .ok_or(dangling("boundary without radial"))?;
        let beyond = self.support_beyond(k, brep, &*executive, across)?;
        let third = brep
            .edgeuse_face(beyond)?
            .ok_or(dangling("boundary without face"))?;
        let third_surface = brep
            .face_surface(third)?
            .ok_or(dangling("face without surface"))?;
        let far = brep
            .edge_other_vertex(base, vertex)?
            .ok_or(dangling("edge without other vertex"))?;
        let at = if beyond == radial {
            if brep.edgeuse_vertex(radial)? == Some(far) {
                0.0
            } else {
                1.0
            }
        } else {
            let rail = brep
                .edgeuse_edge(beyond)?
                .ok_or(dangling("edge use without edge"))?;
            let far_point = brep.vertex_point(far)?;
            let Some(nearest) = brep.edge_closest_point(k, rail, far_point)? else {
                return Ok(None);
            };
            let over = brep.edge_interval(rail)?;
            let along_rail = (nearest.parameter - over.min()) / (over.max() - over.min());
            if brep.edgeuse_orientation(beyond)? == OrientType::Opposite {
                1.0 - along_rail
            } else {
                along_rail
            }
        };
        let uv = edgeuse_normalized_evaluate(k, brep, beyond, at, true, false, true)?;
        let before = edge_tangent.dot(surface_of(brep, third_surface)?.evaluate_normal(
            k,
            Point2::new(uv.x, uv.y),
            Side::Left,
            Side::Left,
        )?);
        let offset = executive
            .offset_edgeuse(beyond)
            .ok_or(dangling("boundary without offset"))?;
        let face = brep
            .edgeuse_face(offset)?
            .ok_or(dangling("offset boundary without face"))?;
        let surface = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let (extended, _) = executive.get_create_extended_surface(k, brep, surface)?;
        let normal =
            surface_of(brep, extended)?.evaluate_normal(k, far_uv, Side::Left, Side::Left)?;
        let run = if parameter > far_parameter { 1.0 } else { -1.0 };
        let after = curve_of(brep, curve)?
            .evaluate(k, far_parameter, 1, true, true)?
            .get(1)
            .copied()
            .ok_or(dangling("tangent missing"))?
            .dot(normal)
            * run;
        if !(before.is_finite() && after.is_finite()) || before == 0.0 || after == 0.0 {
            return Ok(None);
        }
        Ok(Some((before > 0.0) == (after > 0.0)))
    }

    /// A disappearing chart seam is not a material constraint. The genuine
    /// supports at the opposite end and beyond the seam bound the active SSI
    /// interval. Chart crossings outside this interval do not retain the seam.
    /// The active interval must leave each far support as the edge does; a rim root
    /// behind the far end keeps the ordinary trim. Without genuine supports on both
    /// sides, a chart miss does not establish seam removal: ordinary endpoint trimming
    /// still supplies the constraint. A face that collapsed supports nothing; the one behind
    /// it does ([`Self::support_beyond`]).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn periodic_boundary_end<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuse: O,
        vertex: O,
        curve: O,
        neighbours: &[O],
        uvs: &[Option<O>],
    ) -> Result<PeriodicEnd<O>> {
        let base = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        // A closed edge's sole endpoint is its chart cut, not a material end to
        // replace by a third support. Its periodic trimming is unchanged.
        if brep.edge_is_closed(base)? {
            return Ok(PeriodicEnd::Ordinary);
        }
        let tolerance = brep.brep_tolerance(base)?;
        let mut events = Vec::new();
        let mut root: Option<(f64, Point3)> = None;
        let mut ordinary_end = false;
        let mut corner = Some(true);
        let far_vertex = brep.edge_other_vertex(base, vertex)?;
        'seams: for (index, &seam) in neighbours.iter().enumerate() {
            let e = brep
                .edgeuse_edge(seam)?
                .ok_or(dangling("edge use without edge"))?;
            let face = brep
                .edgeuse_face(seam)?
                .ok_or(dangling("edge use without face"))?;
            let radial = brep
                .edgeuse_radial(seam)?
                .ok_or(dangling("edge use without radial"))?;
            if brep.edgeuse_face(radial)? != Some(face)
                || !brep.edge_is_seam_of_face_surface(k, e, face)?
            {
                continue;
            }
            let boundaries = Self::boundaries_beyond_seam(k, brep, seam, vertex)?;
            let opposite = Self::opposite_end_boundaries(k, brep, edgeuse, vertex)?;
            if boundaries.is_empty() || opposite.is_empty() {
                // This seam-removal construction requires a support-bounded
                // interval. Its absence leaves the ordinary trim applicable,
                // including when the candidate misses this chart line. As for
                // a retained seam, it cannot also emit a replacement root.
                ordinary_end = true;
                continue;
            }
            let uv = uvs
                .get(index)
                .copied()
                .flatten()
                .ok_or(dangling("SSI without UV curve"))?;
            let mut seam_root: Option<(f64, Point3)> = None;
            for &across in &boundaries {
                let candidate = match self
                    .unique_boundary_root(k, brep, executive, curve, across, tolerance)?
                {
                    BoundaryRoot::One(t, p, _) => (t, p),
                    BoundaryRoot::NoCut => {
                        // This component never meets the rim support. It cannot
                        // undergo the seam/rim incidence change considered here;
                        // its chart crossing remains the trimming constraint.
                        let interval = curve_of(brep, curve)?.natural_interval();
                        if Self::intersects_periodic_chart(k, brep, executive, seam, uv, &interval)?
                        {
                            ordinary_end = true;
                            continue 'seams;
                        }
                        return Ok(PeriodicEnd::Unresolved);
                    }
                    BoundaryRoot::Contains => {
                        // No support bounds the component on this side of the seam: as
                        // where there is none, the construction does not apply and the
                        // ordinary trim does (T-1504).
                        ordinary_end = true;
                        continue 'seams;
                    }
                    BoundaryRoot::Unresolved => return Ok(PeriodicEnd::Unresolved),
                };
                if let Some((previous_parameter, _)) = seam_root {
                    if candidate.0 != previous_parameter {
                        return Ok(PeriodicEnd::Unresolved);
                    }
                } else {
                    seam_root = Some(candidate);
                }
            }
            let Some((parameter, point)) = seam_root else {
                return Ok(PeriodicEnd::Unresolved);
            };
            let mut far_root: Option<(f64, Point3)> = None;
            let mut far_boundary_roots = Vec::new();
            for across in opposite {
                let BoundaryRoot::One(t, p, far_uv) =
                    self.unique_boundary_root(k, brep, executive, curve, across, tolerance)?
                else {
                    return Ok(PeriodicEnd::Unresolved);
                };
                let candidate = (t, p);
                far_boundary_roots.push((across, p, far_uv));
                if let Some((previous_parameter, _)) = far_root {
                    if candidate.0 != previous_parameter {
                        return Ok(PeriodicEnd::Unresolved);
                    }
                } else {
                    far_root = Some(candidate);
                }
            }
            let Some((far_parameter, _)) = far_root else {
                return Ok(PeriodicEnd::Unresolved);
            };
            // The interval from the far root to the rim root is the edge's image only if it
            // leaves every far support to the side the edge does. A rim root behind the far
            // end bounds no part of this edge: the seam is not removed by it, and the
            // ordinary trim supplies the constraint (#19714).
            let mut leaves_as_edge = true;
            for &(across, _, far_uv) in &far_boundary_roots {
                match self.leaves_far_support_as_edge(
                    k,
                    brep,
                    executive,
                    edgeuse,
                    vertex,
                    curve,
                    across,
                    far_parameter,
                    parameter,
                    far_uv,
                )? {
                    Some(true) => {}
                    Some(false) => leaves_as_edge = false,
                    None => return Ok(PeriodicEnd::Unresolved),
                }
            }
            if !leaves_as_edge {
                ordinary_end = true;
                continue;
            }
            let active = Extent1d::from_min_max(parameter, far_parameter);
            if Self::intersects_periodic_chart(k, brep, executive, seam, uv, &active)? {
                ordinary_end = true;
                continue;
            }
            let mut owned_branch = false;
            for (across, point, _) in far_boundary_roots {
                match Self::root_on_mated_boundary(k, brep, executive, across, point, tolerance)? {
                    Some(true) => {
                        owned_branch = true;
                        let at_corner = match far_vertex {
                            Some(far) => Self::root_at_mated_end(
                                k, brep, executive, across, far, point, tolerance,
                            )?,
                            None => None,
                        };
                        corner = and_corner(corner, at_corner);
                    }
                    Some(false) => return Ok(PeriodicEnd::Unresolved),
                    // (#22792) a far boundary still unmated has not yet said whether the
                    // root is its end at the corner: the corner is not established
                    None => corner = and_corner(corner, None),
                }
            }
            if !owned_branch {
                // (#22792) every far boundary is still unmated: none of them refused the
                // root (that returns above), so the branch waits for them
                return Ok(PeriodicEnd::Pending);
            }
            if let Some((previous_parameter, _)) = root {
                if parameter != previous_parameter {
                    return Ok(PeriodicEnd::Unresolved);
                }
            } else {
                root = Some((parameter, point));
            }
            for across in boundaries {
                events.push(PeriodicBoundaryEnd {
                    edgeuse,
                    vertex,
                    seam,
                    across,
                    point,
                });
            }
        }
        if ordinary_end && root.is_some() {
            return Ok(PeriodicEnd::Unresolved);
        }
        match root {
            Some((parameter, _)) => Ok(PeriodicEnd::Root(parameter, events, corner)),
            None => Ok(PeriodicEnd::Ordinary),
        }
    }

    /// (not upstream, #29694) `curves` (an intersection's 3D curve and its two UV curves,
    /// closed B-splines on one parametrisation) each started again at `start` inside its
    /// natural interval `[a, b]`: its piece over `[start, b]` joined by its piece over
    /// `[a, start]`, so that it runs over `[start, start + b - a]` and a parameter `t` of the
    /// curve below `start` is `t + b - a` of it, at the same point. `None` when a curve is
    /// not a plain B-spline or its pieces are not end to end (a UV curve closed only round a
    /// periodic surface), or the joined interval is not that one.
    ///
    /// # Errors
    ///
    /// Those of the trims.
    fn restarted_curves<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        curves: [O; 3],
        start: f64,
    ) -> Result<Option<[O; 3]>> {
        let mut restarted = Vec::with_capacity(3);
        for h in curves {
            if !matches!(curve_of(brep, h)?.kind(), CurveKind::BSpline(_)) {
                return Ok(None);
            }
            let Some(curve) = b_spline_of(brep, h)? else {
                return Ok(None);
            };
            let Some(joined) = restarted_b_spline(k, curve, start)? else {
                return Ok(None);
            };
            restarted.push(joined);
        }
        let mut handles = [curves[0]; 3];
        for (slot, curve) in handles.iter_mut().zip(restarted) {
            *slot = store_curve(brep, Curve::from(curve))?;
        }
        Ok(Some(handles))
    }

    /// Not upstream (SCX catalogue 229, #34027): where the original vertex `vertex` of
    /// `base_edge` has one other edge whose two faces both keep their surfaces and meet within
    /// `tan_tol_deg` of tangentially along it, the parameter on `curve` (the base edge's offset curve) of its
    /// crossing with that edge's curve, run on by the distance from the vertex to the farther
    /// end of `curve` past both ends: the crossing nearest the vertex, within that run, of those
    /// the edge passes the way it did (solidcraft#39008: `runs` is [`runs_at`]'s at the vertex;
    /// through the kept faces, or, where it runs in them, across the kept edge; a sphere's seam
    /// carried on meets a pin's seam twice, once each way).
    /// `None` without exactly one such edge, without a crossing, or where the crossing is off
    /// the edge's faces' surfaces (the moved face steps off the edge, as a sphere's cap moved
    /// out over the sphere it was cut from, whose seam run on leaves the sphere: a step wall
    /// closes that).
    ///
    /// # Errors
    ///
    /// Those of the topology reads, the curve copies, the extension and the intersection.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn end_on_kept_tangent_edge<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        vertex: O,
        base_edge: O,
        curve: O,
        runs: Option<&(Vec3, Runs<O>)>,
        tan_tol_deg: f64,
    ) -> Result<Option<f64>> {
        let mut kept: Option<O> = None;
        for g in brep.vertex_edges(vertex)? {
            if g == base_edge {
                continue;
            }
            let faces = brep.edge_faces(g)?;
            if faces.is_empty() || faces.iter().any(|&f| executive.moves_face_surface(f)) {
                continue;
            }
            let Some(&eu) = brep.edge_edgeuses(g)?.first() else {
                continue;
            };
            if !brep.edgeuse_is_tangent_sector(k, eu, tan_tol_deg)? {
                continue;
            }
            if kept.replace(g).is_some() {
                return Ok(None);
            }
        }
        let Some(g) = kept else {
            return Ok(None);
        };
        let Some(gh) = brep.edge_create_trimmed_nurbs_curve(k, g)? else {
            return Ok(None);
        };
        let CurveKind::BSpline(g_curve) = curve_of(brep, gh)?.kind() else {
            return Ok(None);
        };
        let g_curve = g_curve.clone();
        let at = brep.vertex_point(vertex)?;
        // (#39008) the kept edge's direction at the vertex, one of its ends
        let g_own = Curve::from(g_curve.clone());
        let g_ivl = g_own.natural_interval();
        let (from, to) = (
            distance(g_own.evaluate_point(k, g_ivl.min())?, at),
            distance(g_own.evaluate_point(k, g_ivl.max())?, at),
        );
        let g_stood = if from <= to {
            g_own.evaluate(k, g_ivl.min(), 1, false, true)?
        } else {
            g_own.evaluate(k, g_ivl.max(), 1, true, true)?
        };
        let own = curve_of(brep, curve)?;
        let own_ivl = own.natural_interval();
        let reach = distance(own.evaluate_point(k, own_ivl.min())?, at)
            .max(distance(own.evaluate_point(k, own_ivl.max())?, at));
        if !(reach.is_finite() && reach > 0.0) {
            return Ok(None);
        }
        let mut run_on = g_curve;
        for end in [
            crate::nurbs::crv_adv::p1::CurveEnd::Start,
            crate::nurbs::crv_adv::p1::CurveEnd::End,
        ] {
            let Some(longer) =
                run_on.create_extended_curve_by_distance(reach, end, ContinuityType::G1)?
            else {
                return Ok(None);
            };
            run_on = longer;
        }
        let tol = max2(brep.edge_tolerance(base_edge)?, self.this_approx_tol_3d);
        let run_h = store_curve(brep, Curve::from(run_on))?;
        let run = curve_of(brep, run_h)?;
        let own = curve_of(brep, curve)?;
        let roots: SolutionArray<O> = own.global_curve_intersect(
            k,
            &own_ivl,
            run,
            &run.natural_interval(),
            tol,
            &CurveIntersectOptions {
                skip_global_coincidence_check: false,
                handles: [Some(curve), Some(run_h)],
                analytic_handles: [None, None],
            },
        )?;
        let mut met: Vec<(f64, Point3, f64, Option<Vec3>)> = Vec::new();
        for root in roots.as_slice() {
            if root.solution_type != SolutionType::SingleValue {
                continue;
            }
            let t = root.start.param(0)?;
            let point = own.evaluate_point(k, t)?;
            let along_g = run.evaluate(k, root.start.param(1)?, 1, true, true)?;
            met.push((t, point, distance(point, at), along_g.get(1).copied()));
        }
        met.sort_by(|a, b| a.2.total_cmp(&b.2));
        // (#39008) what the edge passes at the vertex: the kept faces, or in them the kept edge
        let side = |stood: Vec3, normal: Vec3, along_g: Option<&Vec3>, through: bool| {
            if through {
                Some(stood.dot(normal))
            } else {
                along_g
                    .and_then(|g| g.unitize().ok())
                    .map(|g| stood.cross(g).dot(normal))
            }
        };
        let sine = self.tangency_sine();
        let mut passed = None;
        if let (Some((stood, runs)), Some(&f)) = (runs, brep.edge_faces(g)?.first()) {
            if let Some(normal) = Self::normal_on_face_surface(k, brep, f, at, tol)? {
                let through = stood.dot(normal).abs() > sine;
                passed = side(*stood, normal, g_stood.get(1), through)
                    .map(|was| (was, through, f, runs));
            }
        }
        let mut best = None;
        for (t, point, _, along_g) in &met {
            if let Some((was, through, f, runs)) = passed {
                let now = runs_now(k, brep, executive, runs, curve, *t)?
                    .zip(Self::normal_on_face_surface(k, brep, f, *point, tol)?)
                    .and_then(|(now, normal)| side(now, normal, along_g.as_ref(), through));
                if now.is_some_and(|now| turned_over(was, now, sine)) {
                    continue;
                }
            }
            best = Some(*t);
            break;
        }
        let Some(t) = best else {
            return Ok(None);
        };
        // the faces stay, so the vertex is on both: a run past an end that leaves them (an
        // arc's tangent run on) is no place for it
        let point = curve_of(brep, curve)?.evaluate_point(k, t)?;
        for f in brep.edge_faces(g)? {
            if !Self::lies_on_face_surface(k, brep, f, point, tol)? {
                return Ok(None);
            }
        }
        Ok(Some(t))
    }

    /// Not upstream (#34027): whether `point` lies within `tol` of the surface of face `f`
    /// over the surface's whole natural domain. `false` for a face without a surface.
    ///
    /// # Errors
    ///
    /// Those of the point solve.
    fn lies_on_face_surface<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        f: O,
        point: Vec3,
        tol: f64,
    ) -> Result<bool> {
        Ok(Self::foot_on_face_surface(k, brep, f, point, tol)?.is_some())
    }

    /// (not upstream, #39008) The natural normal of the surface of face `f` at `point`, where
    /// the point lies on it ([`Self::lies_on_face_surface`]).
    fn normal_on_face_surface<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        f: O,
        point: Vec3,
        tol: f64,
    ) -> Result<Option<Vec3>> {
        let Some((handle, uv)) = Self::foot_on_face_surface(k, brep, f, point, tol)? else {
            return Ok(None);
        };
        ignore_soft(surface_of(brep, handle)?.evaluate_normal(k, uv, Side::Right, Side::Right))
    }

    /// The surface of face `f` and the parameters of `point` on it, where it lies within `tol`
    /// of the surface over its whole natural domain.
    fn foot_on_face_surface<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        f: O,
        point: Vec3,
        tol: f64,
    ) -> Result<Option<(O, Point2)>> {
        let Some(handle) = brep.face_surface(f)? else {
            return Ok(None);
        };
        let surface = surface_of(brep, handle)?;
        // (point testing off: the surface's whole domain, not its face's trims)
        let feet: SolutionArray<O> = surface.global_point_solve_point_test_off(
            k,
            Some(handle),
            &surface.natural_uv_domain_with_nurb(k)?,
            SolverOperation::Minimize,
            point,
            tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(foot) = feet.get(0) else {
            return Ok(None);
        };
        let uv = Point2::new(foot.start.param(0)?, foot.start.param(1)?);
        let gap = surface.evaluate_point(k, uv)?.distance(point);
        Ok((gap.is_finite() && gap <= tol).then_some((handle, uv)))
    }

    /// [`Self::trim_extended_edge`] with the order of its trim points: the trim interval,
    /// and whether the edge's offset is inverted (see [`TrimmedEdge`]). `own_span` is where
    /// the edge itself runs on `curve_3d`, where that is known: `ExtendTrimEdges` continues
    /// the edge's own UV curve past both ends of this interval, and the lifted curve keeps
    /// its parameters. `curved_side` is given for a straight edge that was tangent and whose new
    /// surfaces cross: a point of the edge and the direction across it to the side its offset
    /// lies on ([`Self::mate_edges`]).
    ///
    /// # Errors
    ///
    /// As [`Self::trim_extended_edge`]; those of the two tangent evaluations
    /// ([`Self::trim_points_inverted`]).
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn trim_extended_edge_ends<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        base_edgeuse: O,
        other_base_edgeuse: Option<O>,
        curve_3d: O,
        uv_curve_base: Option<O>,
        uv_curve_other_base: Option<O>,
        own_span: Option<Extent1d>,
        curved_side: Option<(Point3, Vec3)>,
        mark: MarkType,
    ) -> Result<Option<TrimmedEdge<O>>> {
        // locals
        let mut trim_ivl = Extent1d::new();
        let tan_tol_deg = self.tangency_tol_degrees();
        let sine = self.tangency_sine();
        let base_edge = brep
            .edgeuse_edge(base_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;

        // (not upstream, #24625) an edge whose two ends are both vertices of a lens on an
        // open face's plane whose offset is empty (`empty_lens::open_lens`), not an edge of
        // the lens: no neighbour's offset bounds its offset at either end, which runs on
        // across the lens and closes on itself, the whole of its closed curve
        if let Some(whole) =
            self.whole_across_open_lens(k, brep, executive, base_edgeuse, curve_3d)?
        {
            return Ok(Some(TrimmedEdge {
                interval: whole,
                inverted: false,
                unreached: false,
                periodic_ends: Vec::new(),
                periodic_corner: None,
                dropped: 0,
                dropped_vertices: Vec::new(),
                opened_vertices: Vec::new(),
                across_seam: false,
                ends: [whole.min(), whole.max()],
            }));
        }

        // A standalone closed edge whose single vertex meets no other edge has no neighbour
        // to pin its seam vertex; any closed candidate curve is kept whole over its natural
        // interval rather than failing when the old vertex drops away from the new curve's
        // seam (solidcraft#32528).
        if let Some(whole) = self.whole_standalone_closed_edge(
            k,
            brep,
            executive,
            base_edge,
            [
                (Some(base_edgeuse), uv_curve_base),
                (other_base_edgeuse, uv_curve_other_base),
            ],
            curve_3d,
        )? {
            return Ok(Some(TrimmedEdge {
                interval: whole,
                inverted: false,
                unreached: false,
                periodic_ends: Vec::new(),
                periodic_corner: None,
                dropped: 0,
                dropped_vertices: Vec::new(),
                opened_vertices: Vec::new(),
                across_seam: false,
                ends: [whole.min(), whole.max()],
            }));
        }

        // (not upstream) for a curve mated across a lens the offset eliminates (`empty_lens`),
        // the faces whose offsets the curve is the meeting of; none otherwise
        let across = match brep.edgeuse_radial(base_edgeuse)? {
            Some(radial) => brep
                .edgeuse_face(radial)?
                .is_some_and(|face| executive.is_eliminated_face(face)),
            None => false,
        };
        let curve_faces = match other_base_edgeuse {
            Some(other) if across => [brep.edgeuse_face(base_edgeuse)?, brep.edgeuse_face(other)?],
            _ => [None, None],
        };
        // (not upstream) the trim point of the base edge use's start vertex, then its end's
        let mut ends = [0.0_f64; 2];
        // (not upstream) whether each trim point is a cut by a neighbour's offset surface
        let mut cuts = [false; 2];
        // (not upstream) whether each trim point is the drop of its vertex, no candidate found
        let mut dropped = [false; 2];
        let mut dropped_vertices = Vec::new();
        let mut opened_vertices = Vec::new();
        let mut periodic_ends = Vec::new();
        let mut periodic_corner = Some(true);
        // (not upstream) where the base edge's middle drops onto the curve, once it is asked
        // for: one parameter for both ends. Where the edge's own span on the curve is known,
        // its middle is that span's (#38395): the drop's solve does not give every turn of a
        // curve that runs round more than once, and a middle on another turn than the edge
        // gave its two ends the rest of the circle between them.
        let mut edge_middle: Option<Option<f64>> = own_span.map(|own| Some(own.evaluate(0.5)));
        // (not upstream, #39008) the refusal of a curve that has only other corners at the first
        // end, held until the second is asked: at a seam it may wait or be undecided, and then the
        // edge is left open for a later step, as any such edge is
        let mut elsewhere: Option<SolidError> = None;
        // (not upstream, #39008) every place of the curve where it passes through a neighbour's
        // extended surface at either end
        let mut passes: Vec<f64> = Vec::new();
        // for two iterations - find a one 3DCurve trim point
        for i in 0..2 {
            let mut solutions: SolutionArray<O> = SolutionArray::with_capacity(16);

            // Let's first try to take care of start vertex of pBaseEdgeuse
            // the neighbours' offset edge uses, each with its original where it lies at the corner
            let mut off_adj_eus: Vec<(O, Option<O>)> = Vec::new();
            let mut collapsed_across: Vec<CollapsedAcross<O>> = Vec::new();
            // (not upstream, #40621) each of `off_adj_eus` with the edge use it lies across
            let mut crossed: Vec<(O, O)> = Vec::new();
            let mut tan_eus: Vec<O> = Vec::new(); // list of NextEdgeuses between tangent faces
            let mut tan_uvs: Vec<Option<O>> = Vec::new(); // list of BaseCurve UVTrimCurves when NextEdgeuse is a tangent sector
            let mut tan_corners: Vec<O> = Vec::new(); // (not upstream) the vertex each of them shares with its base edge use

            // the base vertex and the neighbours of each iteration
            let base_vertex: O;
            if i == 0 {
                // start at BaseEdgeuse->StartVertex
                base_vertex = brep
                    .edgeuse_vertex(base_edgeuse)?
                    .ok_or(dangling("edge use without vertex"))?;
                let bcw = brep
                    .edgeuse_cw(base_edgeuse)?
                    .ok_or(dangling("edge use without CW"))?;

                // See if base edgeuse is tangent and save it along with the curve on the
                // correct surface to be used during intersection.
                if bcw != base_edgeuse {
                    self.collect_neighbour(
                        k,
                        brep,
                        executive,
                        base_vertex,
                        base_vertex,
                        base_edge,
                        bcw,
                        base_vertex,
                        uv_curve_base,
                        tan_tol_deg,
                        curve_faces,
                        &mut tan_eus,
                        &mut tan_uvs,
                        &mut tan_corners,
                        &mut off_adj_eus,
                        &mut crossed,
                        &mut collapsed_across,
                    )?;
                }

                // See if otherBase edgeuse is tangent and save it along with the curve on the
                // correct surface to be used during intersection.
                if let Some(other_base) = other_base_edgeuse {
                    let obccw = brep
                        .edgeuse_ccw(other_base)?
                        .ok_or(dangling("edge use without CCW"))?;
                    if obccw != other_base {
                        let other_base_vertex = brep
                            .edge_other_vertex(base_edge, base_vertex)?
                            .ok_or(dangling("edge without other vertex"))?;
                        let other_base_edge = brep
                            .edgeuse_edge(other_base)?
                            .ok_or(dangling("edge use without edge"))?;
                        self.collect_neighbour(
                            k,
                            brep,
                            executive,
                            base_vertex,
                            other_base_vertex,
                            other_base_edge,
                            obccw,
                            start_of(brep, obccw)?,
                            uv_curve_other_base,
                            tan_tol_deg,
                            curve_faces,
                            &mut tan_eus,
                            &mut tan_uvs,
                            &mut tan_corners,
                            &mut off_adj_eus,
                            &mut crossed,
                            &mut collapsed_across,
                        )?;
                    }
                }
            } else {
                // 2nd iteration: start at BaseEdgeuse->EndVertex
                let mate = brep
                    .edgeuse_mate(base_edgeuse)?
                    .ok_or(dangling("edge use without mate"))?;
                base_vertex = brep
                    .edgeuse_vertex(mate)?
                    .ok_or(dangling("edge use without vertex"))?;
                let bccw = brep
                    .edgeuse_ccw(base_edgeuse)?
                    .ok_or(dangling("edge use without CCW"))?;

                // See if base edgeuse is tangent and save it along with the curve on the
                // correct surface to be used during intersection.
                if bccw != base_edgeuse {
                    self.collect_neighbour(
                        k,
                        brep,
                        executive,
                        base_vertex,
                        base_vertex,
                        base_edge,
                        bccw,
                        start_of(brep, bccw)?,
                        uv_curve_base,
                        tan_tol_deg,
                        curve_faces,
                        &mut tan_eus,
                        &mut tan_uvs,
                        &mut tan_corners,
                        &mut off_adj_eus,
                        &mut crossed,
                        &mut collapsed_across,
                    )?;
                }

                // See if otherBase edgeuse is tangent and save it along with the curve on the
                // correct surface to be used during intersection.
                if let Some(other_base) = other_base_edgeuse {
                    let obcw = brep
                        .edgeuse_cw(other_base)?
                        .ok_or(dangling("edge use without CW"))?;
                    if obcw != other_base {
                        let other_base_vertex = brep
                            .edge_other_vertex(base_edge, base_vertex)?
                            .ok_or(dangling("edge without other vertex"))?;
                        let other_base_edge = brep
                            .edgeuse_edge(other_base)?
                            .ok_or(dangling("edge use without edge"))?;
                        self.collect_neighbour(
                            k,
                            brep,
                            executive,
                            base_vertex,
                            other_base_vertex,
                            other_base_edge,
                            obcw,
                            start_of(brep, other_base)?,
                            uv_curve_other_base,
                            tan_tol_deg,
                            curve_faces,
                            &mut tan_eus,
                            &mut tan_uvs,
                            &mut tan_corners,
                            &mut off_adj_eus,
                            &mut crossed,
                            &mut collapsed_across,
                        )?;
                    }
                }
            } // end 2nd iteration branch

            // Not upstream (solidcraft#34749): the end of a strip's closed part
            // (`closing_strips`), where the offsets of the strip and of its two neighbours meet
            // at a fraction of a degree. Each edge there cut by the third offset would end
            // where the solve's tolerance let it, hundredths of a millimetre from the others;
            // the corner was worked out from the three surfaces, and every edge ends at it.
            if let Some(corner) = executive.known_corner(base_vertex) {
                let tol_3d = self.this_approx_tol_3d * 10.0;
                let feet = Self::point_solve(
                    k,
                    brep,
                    curve_3d,
                    SolverOperation::Minimize,
                    corner,
                    tol_3d,
                    Some(tol_3d),
                    SolutionRequested::All,
                )?;
                let nearest = feet
                    .as_slice()
                    .iter()
                    .min_by(|a, b| a.start.solution_value.total_cmp(&b.start.solution_value));
                if let Some(foot) = nearest {
                    let param = foot.start.param(0)?;
                    trim_ivl.add_value(param);
                    if let Some(end) = ends.get_mut(i) {
                        *end = param;
                    }
                    if let Some(cut) = cuts.get_mut(i) {
                        *cut = true;
                    }
                    continue;
                }
            }

            if executive.refines_thread_corners()
                && !executive.is_kept_pinch(base_vertex)
                && !brep.edge_is_closed(base_edge)?
            {
                let tolerance = brep.brep_tolerance(base_edge)?;
                let split_end = Self::split_land_end(
                    k,
                    brep,
                    executive,
                    base_edge,
                    base_vertex,
                    curve_3d,
                    tolerance,
                )?;
                let corner = if split_end.is_some() {
                    split_end
                } else {
                    let corner = match Self::thread_round_end_parameter(
                        k,
                        brep,
                        executive,
                        base_edge,
                        base_vertex,
                        curve_3d,
                        tolerance,
                    )? {
                        ThreadCornerEnd::Ordinary => None,
                        ThreadCornerEnd::BranchMissesCorner => return Ok(None),
                        ThreadCornerEnd::Parameter(parameter) => Some(parameter),
                    };
                    // Even an unsplit round ends where the offset flank meets its
                    // tangent land circle. Only the rejoined chart needs the
                    // original-turn and seam endpoint alternatives.
                    if corner.is_some() || !executive.refines_rounded_thread_corners() {
                        corner
                    } else if let Some(parameter) = Self::thread_land_end_on_original_turn(
                        k,
                        brep,
                        executive,
                        [Some(base_edgeuse), other_base_edgeuse],
                        base_vertex,
                        curve_3d,
                        tolerance,
                    )? {
                        Some(parameter)
                    } else {
                        match Self::thread_round_seam_end(
                            k,
                            brep,
                            executive,
                            [Some(base_edgeuse), other_base_edgeuse],
                            base_vertex,
                            curve_3d,
                            tolerance,
                        )? {
                            ThreadCornerEnd::Ordinary => None,
                            ThreadCornerEnd::BranchMissesCorner => return Ok(None),
                            ThreadCornerEnd::Parameter(parameter) => Some(parameter),
                        }
                    }
                };
                if let Some(param) = corner {
                    let same_tol = 10.0 * self.this_approx_tol_3d;
                    let repeats_first = i == 1
                        && elsewhere.is_none()
                        && is_first_point_again(
                            k,
                            curve_of(brep, curve_3d)?,
                            trim_ivl.min(),
                            param,
                            same_tol,
                            open_edge_ends_apart(brep, base_edge, same_tol)?,
                        )?;
                    if !repeats_first {
                        trim_ivl.add_value(param);
                        if let Some(end) = ends.get_mut(i) {
                            *end = param;
                        }
                        if let Some(cut) = cuts.get_mut(i) {
                            *cut = true;
                        }
                        continue;
                    }
                }
            }

            // (not upstream, #24992) at a vertex where a moved face's boundary touches itself
            // and the walls of both sides meet the face's new surface at one point (two pins
            // touching along their sides, or overlapping by so little that the boolean made
            // one touch of it, within the vertex's tolerance; `split_moved_face_pinches` keeps
            // the vertex whole), the neighbours across the touch are the other side's walls.
            // They cut the curve where the two sides cross beyond the touch (the corners of
            // the pins' lens, 8.4e-4 either side of the vertex for an overlap of 1e-5), not
            // at the vertex, which stands for both sides at that one point: the end is the
            // vertex's drop onto the curve, as for an end no neighbour cuts.
            if executive.is_kept_pinch(base_vertex) {
                tan_eus.clear();
                tan_uvs.clear();
                tan_corners.clear();
                off_adj_eus.clear();
                collapsed_across.clear();
            }

            let genuine_pair = match other_base_edgeuse {
                Some(other) => brep.edgeuse_face(base_edgeuse)? != brep.edgeuse_face(other)?,
                None => false,
            };
            if genuine_pair {
                match self.periodic_boundary_end(
                    k,
                    brep,
                    executive,
                    base_edgeuse,
                    base_vertex,
                    curve_3d,
                    &tan_eus,
                    &tan_uvs,
                )? {
                    PeriodicEnd::Ordinary => {}
                    PeriodicEnd::Unresolved => return Ok(None),
                    PeriodicEnd::Pending => {
                        executive.note_periodic_pending();
                        return Ok(None);
                    }
                    PeriodicEnd::Root(parameter, events, corner) => {
                        periodic_corner = and_corner(periodic_corner, corner);
                        trim_ivl.add_value(parameter);
                        if let Some(end) = ends.get_mut(i) {
                            *end = parameter;
                        }
                        if let Some(cut) = cuts.get_mut(i) {
                            *cut = true;
                        }
                        periodic_ends.extend(events);
                        continue;
                    }
                }
            }
            if let Some(refusal) = elsewhere.take() {
                return Err(refusal);
            }

            // Not upstream (SCX catalogue 229, #34027): in a local operation, a vertex on an
            // edge whose two faces stay and are tangent along it (a boss standing tangent to a
            // wall) stays on that edge: the edge keeps its curve, run on or cut back. Its
            // other two faces' meeting there is tangential, so the crossing of the curve with
            // a neighbour's offset is found only to the square root of the residual (0.076
            // off on a top turned 5 degrees over such a boss). The end is the curve's
            // crossing of that edge's curve, run on past its ends, which is transversal.
            if executive.is_local_operation() {
                let runs = runs_at(
                    k,
                    brep,
                    executive,
                    [Some(base_edgeuse), other_base_edgeuse],
                    [uv_curve_base, uv_curve_other_base],
                    own_span,
                    base_vertex,
                    i as f64,
                    sine,
                )?;
                let mut on_kept = self.end_on_kept_tangent_edge(
                    k,
                    brep,
                    executive,
                    base_vertex,
                    base_edge,
                    curve_3d,
                    runs.as_ref(),
                    tan_tol_deg,
                )?;
                // (tangency-labs/solidcraft#36673) two faces meeting at a very blunt edge (large
                // rounds that meet each other, about 1 degree) cut each other's curves only to
                // the solve's tolerance over the angle's sine: the ends of the two curves in
                // the corner came out up to 6.5e-5 apart, and the check refused the body at
                // some heights. That edge gives the end as a tangent one does; where it gives
                // none, the end is found as before.
                if on_kept.is_none()
                    && executive.exact_blunt_ends()
                    && !brep.edge_is_closed(base_edge)?
                {
                    on_kept = match self.end_on_kept_tangent_edge(
                        k,
                        brep,
                        executive,
                        base_vertex,
                        base_edge,
                        curve_3d,
                        runs.as_ref(),
                        BLUNT_EDGE_DEG,
                    ) {
                        Err(e) if !e.is_cancelled() => None,
                        r => r?,
                    };
                    if on_kept.is_some() {
                        executive.note_blunt_end();
                    }
                }
                if let Some(param) = on_kept {
                    if brep.edge_is_closed(base_edge)? {
                        // a closed edge's one vertex is both its ends: its curves are
                        // started there and kept whole (where they cannot all be, its ends
                        // are found as before)
                        if i == 0 {
                            let reseated: Vec<O> =
                                [Some(curve_3d), uv_curve_base, uv_curve_other_base]
                                    .into_iter()
                                    .flatten()
                                    .collect();
                            if let Some(whole) = reseat_closed_curves(k, brep, &reseated, param)? {
                                trim_ivl.add_value(whole.min());
                                trim_ivl.add_value(whole.max());
                                ends = [whole.min(), whole.max()];
                                cuts = [true, true];
                                break;
                            }
                        }
                    } else {
                        trim_ivl.add_value(param);
                        if let Some(end) = ends.get_mut(i) {
                            *end = param;
                        }
                        if let Some(cut) = cuts.get_mut(i) {
                            *cut = true;
                        }
                        continue;
                    }
                }
            }

            // (WR-736, #2611, #2769) a lamina edge's offset (the lifted curve, on its own face's offset) ends, at a vertex
            // whose next edge is lamina or a tangent sector, at the vertex's own image
            // `V + d n(V)`, where it passes nearest that image (a well-conditioned solve: the
            // curve runs through the image to the lift's tolerance). Neither the neighbour's
            // offset vertex, snapped to within ten tolerances, nor the crossing of the two
            // edges' UV trim curves is taken: the crossing's parameter is the UV curve's,
            // which the lifted curve does not keep, and between tangent edges the crossing
            // is ill-conditioned. A curve that passes the image more than once (an arc
            // continued round its circle) has it on every turn: an open edge takes it on
            // the turn its middle drops onto, the same for both ends
            // ([`passages_on_one_turn`]). A closed edge's one vertex is both its ends, and
            // its passages all stay candidates for the search below.
            // Not upstream: the same end candidate, for the same reason, where the base edge
            // runs between two planar faces on one plane (a face capped on another's plane)
            // and each tangent neighbour runs on between the same two faces. Both faces
            // offset onto one plane, which carries the vertex's image, and the edges' offsets
            // meet there; a neighbouring face's offset that cuts the curve still gives its
            // cuts below, and the nearest candidate is taken as ever. The crossing of the
            // extended UV curves has no point to give: the curves continue one another, and
            // where they lie on one circle (a capped footprint's circle, split where it
            // touches its face's rim) their extensions, each wound round the circle many
            // times, coincide and cross within the tolerance at thousands of points, each
            // then weighed for moving to a curve end.
            // Not upstream: the same end candidate at a smooth vertex, where every edge is a
            // tangent sector (a round's rail meeting the tangent edge between its support
            // and the next round: a drafted box's top round over its corner rounds), in an
            // offset that moves every face there by the one distance. Every face there has
            // one tangent plane, so every face's offset passes through the vertex's one
            // image, and each offset edge's end is that image. A neighbour's
            // offset meets the curve there tangentially: the crossing is found only to about
            // the square root of the residual along the curve (3e-5 mm at a 2 mm wall on an
            // R10 round), and an end placed there leaves the faces' trims a sliver past
            // their corner, which the validity check refuses as a cusp. A sheet's free edges
            // at the vertex change none of this (#23139: a cut of a lofted sheet that ends on
            // the sheet's border): they bound one face each and end at the image themselves.
            // In a local operation the offset distance is a length of the body's size, not how far
            // a face moves (solidcraft#38616): an image that far along the normal can lie past the
            // axis of a round the normal points to, nearest the far side of its arc. There the
            // vertex itself is dropped: a face's offset at `V` stands square to `V`'s normal, and a
            // face that stays holds `V`.
            let lamina = brep.edge_is_lamina(base_edge)?;
            let vertex_image = !tan_eus.is_empty()
                && (lamina
                    || Self::runs_on_between_planes(
                        brep,
                        base_edge,
                        base_edgeuse,
                        other_base_edgeuse,
                        &tan_eus,
                    )?
                    || self.smooth_vertex(k, brep, executive, base_vertex, tan_tol_deg)?);
            if vertex_image {
                let tol_3d = brep.brep_tolerance(base_edge)?;
                let image = if lamina && executive.is_local_operation() {
                    brep.vertex_point(base_vertex)?
                } else {
                    self.offset_vertex_image(k, brep, base_edgeuse, base_vertex)?
                };
                let on_curve = Self::point_solve(
                    k,
                    brep,
                    curve_3d,
                    SolverOperation::Minimize,
                    image,
                    tol_3d,
                    None,
                    SolutionRequested::All,
                )?;
                let same_tol = 10.0 * self.this_approx_tol_3d;
                let middle = if on_curve.len() > 1 && !brep.edge_is_closed(base_edge)? {
                    if let Some(middle) = edge_middle {
                        middle
                    } else {
                        let middle =
                            Self::edge_middle_passage(k, brep, base_edgeuse, curve_3d, same_tol)?;
                        edge_middle = Some(middle);
                        middle
                    }
                } else {
                    None
                };
                match middle {
                    Some(middle) => {
                        let passages = on_curve
                            .as_slice()
                            .iter()
                            .map(|passage| passage.start.param(0))
                            .collect::<Result<Vec<f64>>>()?;
                        let kept = passages_on_one_turn(
                            k,
                            curve_of(brep, curve_3d)?,
                            &passages,
                            image,
                            brep.vertex_point(base_vertex)?,
                            middle,
                            same_tol,
                        )?;
                        for index in kept {
                            if let Some(passage) = on_curve.get(index) {
                                solutions.add(passage);
                            }
                        }
                    }
                    None => {
                        solutions.append(&on_curve);
                    }
                }
            }
            // (not upstream) the points of the mated neighbours whose new surfaces cross
            let mut crossing_ends: Option<SolutionArray<O>> = None;
            // Tangent sector handling - extend parameter space and intersect it for one or two curves.
            for (itry, &tan_eu) in tan_eus.iter().enumerate() {
                if vertex_image {
                    break;
                }
                let tan_uv = tan_uvs.get(itry).copied().flatten();
                let corner = tan_corners.get(itry).copied();
                let mut uv_curve = brep.edgeuse_uv_trim_curve(tan_eu)?;

                // If this has already been mated then we should just grab the point of the vertex
                let mut found_3d_vertex = false;
                // (not upstream) whether it is mated and its new surfaces cross: its old UV
                // curve, run on, then says nothing about where this curve ends
                let mut crossing = false;
                // (not upstream) a neighbour between the curve's own two faces, mated before
                // any edge mated across a lens beside it (`empty_lens`): the end is where its
                // offset starts at the base vertex, where it lies nearest the curve (both are
                // the meeting of the same two offsets)
                if between_faces(brep, tan_eu, curve_faces)? {
                    let tan_edge = brep
                        .edgeuse_edge(tan_eu)?
                        .ok_or(dangling("edge use without edge"))?;
                    for eu in brep.edge_edgeuses(tan_edge)? {
                        if brep.edgeuse_vertex(eu)? != corner {
                            continue;
                        }
                        let Some(off_eu) = executive.offset_edgeuse(eu) else {
                            continue;
                        };
                        // where its offset's curve starts, or ends where the offset use runs
                        // the other way (its vertex may have been moved to the ends of the
                        // lens's own offset edges, which go)
                        let at = match ends_at_corner(brep, executive, eu, corner)? {
                            [true, _] => 0.0,
                            [false, true] => 1.0,
                            [false, false] => continue,
                        };
                        let point =
                            edgeuse_normalized_evaluate(k, brep, off_eu, at, false, false, true)?;
                        let sols2 = Self::point_solve(
                            k,
                            brep,
                            curve_3d,
                            SolverOperation::Minimize,
                            point,
                            self.this_approx_tol_3d * 10.0,
                            None,
                            SolutionRequested::All,
                        )?;
                        // the curve's point nearest the vertex, not another local nearest
                        if let Some(nearest) = sols2.as_slice().iter().min_by(|a, b| {
                            a.start.solution_value.total_cmp(&b.start.solution_value)
                        }) {
                            solutions.add(nearest);
                        }
                    }
                    continue;
                }
                // (the mate is dereferenced only when the edge use is marked)
                if brep.edgeuse_is_marked(k, tan_eu, mark)? && {
                    let tan_mate = brep
                        .edgeuse_mate(tan_eu)?
                        .ok_or(dangling("edge use without mate"))?;
                    brep.edgeuse_is_marked(k, tan_mate, mark)?
                } {
                    let tan_edge = brep
                        .edgeuse_edge(tan_eu)?
                        .ok_or(dangling("edge use without edge"))?;
                    crossing = executive.crosses_at(tan_eu);
                    if crossing && crossing_ends.is_none() {
                        crossing_ends = Some(SolutionArray::with_capacity(2));
                    }
                    let all_eus = brep.edge_edgeuses(tan_edge)?;
                    for eu in all_eus {
                        // skip
                        let Some(off_eu) = executive.offset_edgeuse(eu) else {
                            continue;
                        };
                        // (not upstream, tangency-labs/solidcore#3411) an end that stands for
                        // the neighbour's far corner is no end here, though it may lie on
                        // the curve: mating the edge at one end of a face whose offset is
                        // empty moves the corner it shares with this neighbour, and the far
                        // corner is then the one left on the curve. Beside an edge whose new
                        // surfaces cross, an end off the curve is a refusal (below), so both
                        // stay candidates.
                        let [starts, ends_there] = if crossing {
                            [true; 2]
                        } else {
                            ends_at_corner(brep, executive, eu, corner)?
                        };
                        let v = brep
                            .edgeuse_vertex(off_eu)?
                            .ok_or(dangling("edge use without vertex"))?;
                        let off_edge = brep
                            .edgeuse_edge(off_eu)?
                            .ok_or(dangling("edge use without edge"))?;
                        // (none for a closed curve)
                        let other_v = brep.edge_other_vertex(off_edge, v)?;

                        // get the points on 3DCurve closest to pOffEu->StartVertex and to
                        // pOffEd0->EndVertex
                        for v in [starts.then_some(v), other_v.filter(|_| ends_there)]
                            .into_iter()
                            .flatten()
                        {
                            let tol_3d = self.this_approx_tol_3d * 10.0;
                            let point = brep.vertex_point(v)?;
                            let sols2 = Self::point_solve(
                                k,
                                brep,
                                curve_3d,
                                SolverOperation::Minimize,
                                point,
                                tol_3d,
                                Some(tol_3d),
                                SolutionRequested::All,
                            )?;

                            // save solutions
                            if !sols2.is_empty() {
                                solutions.append(&sols2);
                                found_3d_vertex = true;
                                if let Some(ends) = crossing_ends.as_mut().filter(|_| crossing) {
                                    ends.append(&sols2);
                                }
                            }
                        }
                    }
                } // end pTanEu and its mate are marked checks

                // If we didn't find a 3D vertex from the offset close enough then we need to do
                // UV curve extension and intersections to solve for this tangency case.
                if let (false, Some(tan_uv)) = (found_3d_vertex || crossing, tan_uv) {
                    // get a temporary copy of the pTanEU->UVTrimCurve
                    let uv_copy: Curve = match uv_curve.take() {
                        None => {
                            let (_max_dist, h) =
                                edgeuse_create_uv_trim_curve(k, brep, tan_eu, false, false)?;
                            curve_of(brep, h)?.clone()
                        }
                        // (`pUVCurve->Copy(crContext, pUVCurve)` on an `SmBSplineCurve*`
                        // binds the non-virtual `SmBSplineCurve*&` overload: a plain
                        // B-spline copy, a line's analytic data is dropped)
                        Some(h) => b_spline_overload_copy(curve_of(brep, h)?)?,
                    };
                    // (SmBSplineCurve *pUVCurve = pTanEU->GetUVTrimCurve(): the NURB data of
                    // a B-spline kind, which CreateExtendedCurve reads)
                    let uv_bs = b_spline_part(&uv_copy)?
                        .ok_or(dangling("UV trim curve is not a B-spline curve"))?;

                    // set pUVCurve extension amounts
                    let curve_extension_factor = 10.0; // Curve Extension Factor
                    let ivl = uv_bs.natural_interval();
                    let extension_parameter = ivl.min() - curve_extension_factor * ivl.length();
                    let extension_parameter2 = ivl.max() + curve_extension_factor * ivl.length();

                    // extend both ends of pUVCurve (a null extension, of a zero-length
                    // interval, is dereferenced upstream)
                    let precise_extension = true; // Otherwise it adds another length of sIvl.
                    let curve_extended = uv_bs
                        .create_extended_curve(
                            extension_parameter,
                            ContinuityType::G1G2,
                            precise_extension,
                        )?
                        .ok_or(dangling("null extended curve"))?;
                    let mut curve_extended2 = curve_extended
                        .create_extended_curve(
                            extension_parameter2,
                            ContinuityType::G1G2,
                            precise_extension,
                        )?
                        .ok_or(dangling("null extended curve"))?;
                    curve_extended2.remove_extra_knots(EFF_ZERO_SQRT / 100.0)?;

                    // intersect pTanUV/Extended pTanEU->UVTrimCurve (the extended curve
                    // goes to the store: the solutions name it as their object, which
                    // the solver's comparisons dereference for its parameter interval)
                    let ext_h = store_curve(brep, Curve::from(curve_extended2))?;
                    let ext_curve = curve_of(brep, ext_h)?;
                    let ext_ivl = ext_curve.natural_interval();
                    let tan_curve = curve_of(brep, tan_uv)?;
                    let sols2: SolutionArray<O> = tan_curve.global_curve_intersect(
                        k,
                        &tan_curve.natural_interval(),
                        ext_curve,
                        &ext_ivl,
                        EFF_ZERO_SQRT,
                        &CurveIntersectOptions {
                            skip_global_coincidence_check: false,
                            handles: [Some(tan_uv), Some(ext_h)],
                            analytic_handles: [None, None],
                        },
                    )?;

                    // save solutions as possible trim Points
                    solutions.append(&sols2);
                }
            } // end iter every sTanEU/sTanUV pair of members

            // Now handle intersecting faces if there are any

            // for every sOffAdjEU - try letting trimPoint = OffAdjEu->ExtendedSurface/3DCurve intersection
            let mut last_face: Option<O> = None;
            // (WR-666) each adjacent face's candidates in `solutions`
            let mut face_solutions: Vec<(usize, usize)> = Vec::new();
            // (not upstream) the face of each
            let mut cut_faces: Vec<O> = Vec::new();
            let mut crossing_surfaces = Vec::new();
            // The adjacent faces' extended surfaces that cut the curve nowhere,
            // together with any span across a collapsed face to that neighbour.
            let mut uncut: Vec<(O, Extent2d, f64)> = Vec::new();
            // (not upstream, #39008) which way the edge runs at this corner
            let along = if off_adj_eus.is_empty() {
                None
            } else {
                runs_at(
                    k,
                    brep,
                    executive,
                    [Some(base_edgeuse), other_base_edgeuse],
                    [uv_curve_base, uv_curve_other_base],
                    own_span,
                    base_vertex,
                    i as f64,
                    sine,
                )?
            };
            // (not upstream, #39008) a cut was no candidate because it is another corner
            let mut other_corner = false;
            // (not upstream, #40370) the stretches of the curve within the tolerance of an
            // adjacent face's extended surface
            let mut stretches: Vec<Stretch<O>> = Vec::new();
            for &(off_adj_eu, adj_eu) in &off_adj_eus {
                let f = brep
                    .edgeuse_face(off_adj_eu)?
                    .ok_or(dangling("edge use without face"))?;

                // skip LastFace
                if Some(f) == last_face {
                    continue;
                }

                // Extend pF->Surface
                last_face = Some(f);
                let mut collapsed_span = 0.0_f64;
                for entry in &collapsed_across {
                    if brep.edgeuse_face(entry.off_across)? == Some(f) {
                        collapsed_span = collapsed_span.max(entry.span);
                    }
                }
                let tol_3d = brep.brep_tolerance(f)?;
                let f_surface = brep
                    .face_surface(f)?
                    .ok_or(dangling("face without surface"))?;
                let (ext_surface, ext_domain) =
                    executive.get_create_extended_surface(k, brep, f_surface)?;

                // intersect pF->ExtendedSurface with 3DCurve
                let crv_ivl = curve_of(brep, curve_3d)?.natural_interval();
                let Some(sols2) = ignore_soft(surface_global_curve_intersect(
                    k,
                    brep,
                    ext_surface,
                    &ext_domain,
                    curve_3d,
                    &crv_ivl,
                    tol_3d,
                ))?
                else {
                    uncut.push((ext_surface, ext_domain, collapsed_span));
                    continue;
                };

                // Not upstream (#39008): the sign of the volume `n1 x n2 . n3` of the three
                // faces' normals at the corner, on the sides of the faces the edge uses lie on.
                // As the faces move, the corner moves with them, and the sign can change only
                // where the edge becomes tangent to the third face: there the corner meets
                // another cut of the same curve and both vanish. So a cut of the other sign is
                // never the corner moved, however near the old vertex it lies: it is where the
                // curve comes out of the third face again (the far side of a round top's
                // cylinder, nearer than its near side once the top has moved past its axis).
                // Of a seam or a tangent edge it is the sign of `t . n3`, `t` its direction.
                let was = match (&along, adj_eu) {
                    (Some((stood, _)), Some(adj)) => {
                        let at = brep.vertex_point(base_vertex)?;
                        normal_beside(k, brep, adj, 0.0, at)?.map(|n| stood.dot(n))
                    }
                    _ => None,
                };
                let third_side = facing(brep, off_adj_eu)?;
                let mut turned_away = false;

                // Note that the adjacent surface intersection overrides tangent intersections
                // Test the solutions to see if they are not nearly tangent.
                face_solutions.push((solutions.len(), solutions.len()));
                cut_faces.push(f);
                let mut cuts_of_face = Vec::new();
                let mut grazes: Vec<(f64, Point2)> = Vec::new();
                let stretch = |ends| Stretch {
                    neighbour: off_adj_eu,
                    surface: ext_surface,
                    domain: ext_domain,
                    tol: tol_3d,
                    ends,
                };
                let mut runs_along = false;
                for sol in sols2.as_slice() {
                    // Not upstream (WR-495): a curve that lies on the surface all the way
                    // (the exact circle on a neighbour's offset plane, its one coincident
                    // range the whole curve) is not cut by it anywhere: the range's ends are
                    // the curve's own ends, wherever its seam is, not trim points. The end is
                    // then found as where no neighbour cuts the curve
                    // (shell_file_problemShell4_face2_extend).
                    if sol.solution_type == SolutionType::RangeOfValues
                        && covers_curve(sol.start.param(0)?, sol.end.param(0)?, &crv_ivl)
                    {
                        continue;
                    }
                    // Not upstream (#40370): the stretch may hold a touch (below)
                    if sol.solution_type == SolutionType::RangeOfValues {
                        let at = |end: &SolutionEnd| -> Result<(f64, Point2)> {
                            Ok((end.param(0)?, Point2::new(end.param(1)?, end.param(2)?)))
                        };
                        let ends = [at(&sol.start)?, at(&sol.end)?];
                        stretches.push(stretch(ends));
                        // Not upstream (solidcraft#41710): nor is a line that runs along a plane as
                        // far as both reach cut by it
                        if runs_along_plane(
                            k,
                            curve_of(brep, curve_3d)?,
                            ends,
                            surface_of(brep, ext_surface)?,
                            &ext_domain,
                            tol_3d,
                        )? {
                            runs_along = true;
                            continue;
                        }
                    }
                    // (neither status is checked upstream: a failed evaluation leaves its
                    // output at SmPoint3d's SM_UNDEF_DOUBLE default; passed on here, WR-658)
                    let undef = Vec3::new(UNDEF_DOUBLE, UNDEF_DOUBLE, UNDEF_DOUBLE);
                    let pv = curve_of(brep, curve_3d)?.evaluate(
                        k,
                        sol.start.param(0)?,
                        1,
                        true,
                        true,
                    )?;
                    let uv = Point2::new(sol.start.param(1)?, sol.start.param(2)?);
                    let normal = surface_of(brep, ext_surface)?.evaluate_normal(
                        k,
                        uv,
                        Side::Left,
                        Side::Left,
                    )?;
                    let tangent = pv.get(1).copied().unwrap_or(undef).unitize_or_z();
                    let angle_rad = tangent.angle_between(normal)?;
                    let angle_deg = angle_rad * 180.0 / PI;
                    // Four-face vertex splitting (WR-666, the fork's
                    // tangency-labs/smlib@2e1bb8c): a curve that crosses the surface at a
                    // shallow angle crosses it all the same (a trough's floor facets falling
                    // 1 degree, whose offsets cut the offset edges along the walls 0.6
                    // degrees off them): only a touch, the curve meeting the surface without
                    // passing through it, is no trim point. A curve exact to the tolerance
                    // that touches the surface (the drafted end of a round, cut where the
                    // round meets the top face tangentially) crosses it twice within the
                    // tolerance, so it crosses only where it passes through by more than
                    // the tolerance ([`passes_through`]).
                    // Not upstream (#17514): at an end with no tangent neighbour, a curve
                    // that meets the surface at more than the operation's tangency tolerance
                    // (`tan_tol_deg`, the angle by which `collect_neighbour` found no
                    // neighbour tangent here) is not tangent to it, so it passes through
                    // however shallow the angle, even where it comes back within the
                    // tolerance (a plane cutting a torus 2.09 degrees from its bottom circle:
                    // the offset seam meets the floor's offset 2.96 degrees off it and dips
                    // under it by less than the tolerance, which [`passes_through`] reads as
                    // a touch; the end then fell back to the old vertex's offset and the mate
                    // moved the vertex along the edge). A curve that meets the surface within
                    // that angle is weighed by [`passes_through`] as before: an offset edge
                    // tangent to a neighbour's offset away from the vertex is no cut.
                    let transversal = tan_eus.is_empty() && (angle_deg - 90.0).abs() > tan_tol_deg;
                    let crosses = !(angle_deg < 85.0 || angle_deg > 95.0)
                        && (transversal
                            || passes_through(
                                k,
                                curve_of(brep, curve_3d)?,
                                sol.start.param(0)?,
                                surface_of(brep, ext_surface)?,
                                &ext_domain,
                                uv,
                                tol_3d,
                            )?);
                    if angle_deg < 85.0 || angle_deg > 95.0 || crosses {
                        passes.push(sol.start.param(0)?);
                        if let (Some(was), Some(side), Some((_, runs))) = (was, third_side, &along)
                        {
                            let t = sol.start.param(0)?;
                            let now = runs_now(k, brep, executive, runs, curve_3d, t)?
                                .map(|along| along.dot(normal) * side);
                            if now.is_some_and(|now| turned_over(was, now, sine)) {
                                turned_away = true;
                                continue;
                            }
                        }
                        // save solution as possible trimPoint
                        cuts_of_face.push(sol);
                    } else if sol.solution_type == SolutionType::SingleValue {
                        grazes.push((sol.start.param(0)?, uv));
                    }
                }
                // Not upstream (solidcraft#38166): the edge of a plane and a round whose new
                // surfaces cross runs on the round's side of the old edge
                // ([`Self::mate_edges`]). One curve can hold both sides, as the hyperbola a
                // plane parallel to a cone's axis cuts it along: a neighbour's surface cuts it
                // once on each side, as far from the old vertex on the one as on the other,
                // and only the side tells the two apart.
                let mut on_side = Vec::new();
                if let Some((old, into_curved)) = curved_side {
                    for sol in &cuts_of_face {
                        let at = |t: f64| -> Result<bool> {
                            let cut = curve_of(brep, curve_3d)?.evaluate_point(k, t)?;
                            Ok((cut - old).dot(into_curved) > 0.0)
                        };
                        on_side.push(
                            at(sol.start.param(0)?)?
                                || sol.solution_type == SolutionType::RangeOfValues
                                    && at(sol.end.param(0)?)?,
                        );
                    }
                }
                let both_sides = on_side.contains(&true);
                for (index, sol) in cuts_of_face.into_iter().enumerate() {
                    if both_sides && on_side.get(index) == Some(&false) {
                        continue;
                    }
                    solutions.add(sol);
                    if let Some(range) = face_solutions.last_mut() {
                        range.1 = solutions.len();
                    }
                }
                // Not upstream (#41702): the two places where a dip within the tolerance crosses
                // the surface, each read as a touch above, hold one touch between them (below).
                // The solve may give that one too, between the two
                grazes.sort_by(|a, b| a.0.total_cmp(&b.0));
                for apart in [1, 2] {
                    let pairs = grazes.iter().zip(grazes.iter().skip(apart));
                    stretches.extend(pairs.map(|(&lo, &hi)| stretch([lo, hi])));
                }
                // Not upstream (#40621): a touch may lie beside a place too, where the solve gives
                // one of the two alone, or where the curve comes near without reaching the surface
                stretches.extend(grazes.iter().map(|&graze| stretch([graze, graze])));
                if let Some(&(lo, hi)) = face_solutions.last() {
                    if lo == hi {
                        other_corner |= turned_away;
                        // Not upstream (solidcraft#42524): a plane the curve lies in meets the
                        // edge's two faces in that whole line, so `grazing_end` has no one point
                        // to find there
                        if !runs_along && !turned_away {
                            uncut.push((ext_surface, ext_domain, collapsed_span));
                        }
                    } else {
                        crossing_surfaces.push((lo..hi, (ext_surface, ext_domain)));
                    }
                }
            } // end iter every sOffAdjEU

            // Not upstream (#40370): where nothing cuts the curve but the ends of such stretches,
            // and the curve touches a neighbour's extended surface where the edge's two faces
            // carry the vertex, that touch is the end. The end of a stretch, or a meeting of the
            // three surfaces near it, is one of the two places where a dip within the tolerance
            // crosses the surface, or where another neighbour's extension stops. Where the faces
            // carry it to none, as under a sloping top, the touch nearest the vertex is the end
            // (#40621)
            let mut touch = None;
            if !stretches.is_empty()
                && solutions
                    .as_slice()
                    .iter()
                    .all(|sol| sol.solution_type == SolutionType::RangeOfValues)
            {
                let mut touches = Vec::new();
                for stretch in stretches.iter().filter(|s| s.ends[0].0 != s.ends[1].0) {
                    touches.extend(touch_between(
                        k,
                        curve_of(brep, curve_3d)?,
                        stretch.ends,
                        surface_of(brep, stretch.surface)?,
                        &stretch.domain,
                        stretch.tol,
                    )?);
                }
                if !touches.is_empty() {
                    touch = Self::carried_onto(
                        k,
                        brep,
                        executive,
                        [Some(base_edgeuse), other_base_edgeuse],
                        brep.vertex_point(base_vertex)?,
                        &touches,
                        brep.brep_tolerance(base_edge)?,
                    )?;
                }
                if touch.is_none() {
                    // (a neighbour the curve's own face runs into smoothly here is none it touches)
                    let mut beside = Vec::new();
                    for stretch in stretches {
                        let across = crossed.iter().find(|&&(off, _)| off == stretch.neighbour);
                        let smooth = match across {
                            Some(&(_, eu)) => {
                                self.runs_on_smoothly(k, brep, eu, base_vertex, tan_tol_deg)?
                            }
                            None => false,
                        };
                        if !smooth {
                            beside.push(stretch);
                        }
                    }
                    touch = self.touch_at_vertex(
                        k,
                        brep,
                        curve_3d,
                        brep.vertex_point(base_vertex)?,
                        &beside,
                        brep.brep_tolerance(base_edge)?,
                    )?;
                }
            }
            if touch.is_some() {
                solutions = SolutionArray::new();
                face_solutions.clear();
                crossing_surfaces.clear();
                uncut.clear();
                // (#39008) the corner is found, whatever other cut was none
                other_corner = false;
            }

            // Not upstream: beside an edge tangent in the input whose new surfaces cross
            // (`OffsetExecutive::crosses_at`), already mated, the end is that edge's new
            // vertex where it lies on the curve. The cuts of the neighbours' extended
            // surfaces are not weighed against it: the plane beside a round cuts the new
            // round's curve on both sides of the old vertex, about as far on each (`√(2 r
            // δ)`), and the cut on the round's continuation gives an arc across the curve.
            // A mated vertex off the curve is refused, not replaced by a nearest cut, unless
            // the corner opens there into two ([`Self::opening_corner`]).
            let mut off_curve = false;
            if let Some(ends) = crossing_ends {
                if ends.is_empty() {
                    off_curve = true;
                } else {
                    solutions = ends;
                    face_solutions.clear();
                    crossing_surfaces.clear();
                }
            }

            // Not upstream (solidcraft#38166): where the corner opens, which of its two new
            // vertices this edge ends at says which one face's cuts are its trim points: of the
            // crossing edge and of the edge that shares its other face, those of the face the
            // crossing edge ends on; of the edge across the vertex, those of the crossing
            // edge's face the new edge runs along.
            if off_curve || tan_eus.is_empty() && face_solutions.len() == 2 {
                let only = self
                    .opening_corner(k, brep, executive, base_edgeuse, base_vertex)?
                    .and_then(|corner| {
                        let face = if base_edge == corner.across {
                            corner.along
                        } else {
                            corner.ends_on
                        };
                        let at = cut_faces.iter().position(|&f| f == face)?;
                        face_solutions.get(at).copied()
                    })
                    .filter(|&(lo, hi)| lo < hi);
                if let Some((lo, hi)) = only {
                    opened_vertices.push(base_vertex);
                    let mut cuts_of_face = SolutionArray::with_capacity(2);
                    for sol in solutions.as_slice().get(lo..hi).unwrap_or(&[]) {
                        cuts_of_face.add(sol);
                    }
                    solutions = cuts_of_face;
                    face_solutions = vec![(0, solutions.len())];
                    crossing_surfaces.clear();
                } else if off_curve {
                    return Err(
                        Failure::new(OP_TRIM, OffsetFailure::TangentEndOffCurve).into_error()
                    );
                }
            }

            // Not upstream: across a collapsed face, where the face beyond is tangent to one
            // of the curve's faces along an original edge (a chain of rounds thinner than the
            // wall running from one round onto the next), the end is where that edge's offset
            // crosses the curve (`tangent_seam_end`), whatever the beyond face's offset gave:
            // it only grazes the curve there, and a cut found at a grazing angle lies off the
            // corner by about the square root of the residual.
            if !collapsed_across.is_empty() {
                if let Some(met) = self.tangent_seam_end(
                    k,
                    brep,
                    executive,
                    base_vertex,
                    [Some(base_edgeuse), other_base_edgeuse],
                    curve_3d,
                    &collapsed_across,
                    brep.brep_tolerance(base_edge)?,
                )? {
                    solutions = met;
                    face_solutions.clear();
                    crossing_surfaces.clear();
                }
            }

            // Not upstream (#39008): a curve whose only cuts are other corners does not reach
            // this one. The vertex's drop onto it is no end either.
            if solutions.is_empty() && other_corner {
                let refusal = meets_elsewhere(brep, base_edgeuse, OP_TRIM)?;
                if i == 1 {
                    return Err(refusal);
                }
                elsewhere = Some(refusal);
                continue;
            }

            // Across a collapsed face whose rails are already mated, when the
            // face beyond meets this offset curve tangentially (no transversal
            // cut), use the mated rail's corner vertex where it lies on this
            // curve within tolerance.
            if solutions.is_empty() && !collapsed_across.is_empty() {
                self.mated_collapsed_rail_ends(
                    k,
                    brep,
                    curve_3d,
                    mark,
                    &collapsed_across,
                    &mut solutions,
                )?;
            }

            // Not upstream (#39008): an end no other face comes to (a sphere's pole, where its seam
            // ends) stays where it is on its own surface, whose parameters the move keeps. Nearest
            // the old point the curve has the other pole, once the sphere has moved past its radius.
            // The seam meets itself there, smoothly: it is no neighbour of its own.
            let mut alone = off_adj_eus.is_empty();
            for &eu in &tan_eus {
                alone &= brep.edgeuse_edge(eu)? == Some(base_edge);
            }
            if solutions.is_empty()
                && alone
                && executive.tells_directions()
                && collapsed_across.is_empty()
            {
                if let Some(t) = Self::own_end(
                    k,
                    brep,
                    [Some(base_edgeuse), other_base_edgeuse],
                    [uv_curve_base, uv_curve_other_base],
                    own_span,
                    base_vertex,
                )?
                .filter(|t| i == 0 || !are_same(*t, trim_ivl.min()))
                {
                    trim_ivl.add_value(t);
                    if let Some(end) = ends.get_mut(i) {
                        *end = t;
                    }
                    if let Some(d) = dropped.get_mut(i) {
                        *d = true;
                    }
                    dropped_vertices.push(base_vertex);
                    continue;
                }
            }

            let mut found = false;
            let mut found_dist = BIG_DOUBLE;
            let mut found_param = 0.0;

            // Not upstream (solidcraft#33240): an end worked out ahead, where it is on the curve.
            // Where the neighbours cut the curve there and nowhere else, their cuts stand (a cut
            // along a stretch of the curve is there with both its ends).
            let mut known_end = executive.known_end(base_vertex);
            if let (Some(point), false) = (known_end, solutions.is_empty()) {
                let tol_3d = self.this_approx_tol_3d * 10.0;
                let mut cut_there = true;
                for sol in solutions.as_slice() {
                    let at = curve_of(brep, curve_3d)?.evaluate_point(k, sol.start.param(0)?)?;
                    cut_there = cut_there && distance(at, point) <= tol_3d;
                    if sol.solution_type == SolutionType::RangeOfValues {
                        let at = curve_of(brep, curve_3d)?.evaluate_point(k, sol.end.param(0)?)?;
                        cut_there = cut_there && distance(at, point) <= tol_3d;
                    }
                }
                if cut_there {
                    known_end = None;
                }
            }
            if let Some(point) = known_end {
                let tol_3d = self.this_approx_tol_3d * 10.0;
                let known = Self::point_solve(
                    k,
                    brep,
                    curve_3d,
                    SolverOperation::Minimize,
                    point,
                    tol_3d,
                    Some(tol_3d),
                    SolutionRequested::All,
                )?;
                if !known.is_empty() {
                    solutions = known;
                    face_solutions.clear();
                    crossing_surfaces.clear();
                }
            }

            // If we have no candidate TrimPoints found by intersecting the 3DCurve with other
            // geometry, get a candidate TrimPoint by dropping the Vertex->Point onto the 3DCurve
            if solutions.is_empty() {
                let tol_3d = brep.brep_tolerance(base_edge)?;
                let point = if let Some(touch) = touch {
                    // (#40370) a neighbour bounds this end, so it is no dropped one
                    touch
                } else {
                    if let Some(d) = dropped.get_mut(i) {
                        *d = true;
                    }
                    dropped_vertices.push(base_vertex);
                    brep.vertex_point(base_vertex)?
                };
                solutions = Self::point_solve(
                    k,
                    brep,
                    curve_3d,
                    SolverOperation::Minimize,
                    point,
                    tol_3d,
                    None,
                    SolutionRequested::All,
                )?;
                // (not upstream, #3495) where a neighbour's offset meets the curve at so
                // shallow an angle that its cut is taken for a touch, the end is where the
                // three surfaces meet, not the vertex's drop
                if let Some(met) = self.grazing_end(
                    k,
                    brep,
                    executive,
                    [Some(base_edgeuse), other_base_edgeuse],
                    curve_3d,
                    &uncut,
                    &solutions,
                    tol_3d,
                )? {
                    solutions = met;
                }
            }

            // Not upstream (solidcraft#38616): in a local operation on an open sheet an open edge's end
            // stays on the edge's own turn of a curve that comes round ([`on_own_turn`]). The curve
            // runs the way the edge does, so the edge use starts at the span's upper end where it runs
            // against its edge. (A range of values is a piece of curve, not a point.) Only there:
            // applied to every offset, it refused the shell of a block whose variable round narrows to
            // near the wall's thickness.
            let own_end = match own_span {
                Some(own) if executive.moves_open_sheet() && !brep.edge_is_closed(base_edge)? => {
                    let along = brep.edgeuse_orientation(base_edgeuse)? != OrientType::Opposite;
                    Some(if (i == 0) == along {
                        own.min()
                    } else {
                        own.max()
                    })
                }
                _ => None,
            };
            if let (Some(own), Some(own_end)) = (own_span, own_end) {
                let same_tol = 10.0 * self.this_approx_tol_3d;
                let curve = curve_of(brep, curve_3d)?;
                for sol in solutions.as_mut_slice() {
                    if sol.solution_type != SolutionType::RangeOfValues {
                        let t = sol.start.param(0)?;
                        sol.start.parameters[0] =
                            on_own_turn(k, curve, t, &own, own_end, same_tol)?;
                    }
                }
            }

            // search every solution for the one closest to the BaseVertex to use as the trimPoint
            let base_point = brep.vertex_point(base_vertex)?;
            // Not upstream (solidcraft#38616): for a free edge in a local operation the closest is
            // the one nearest the edge's own end along the curve. An ellipse cut off its axes
            // continues as its mirror image, not as itself, so its cut a turn on is another point and
            // can lie nearer the base vertex in space than its own does, but not along the curve, a
            // turn away. Of the two cuts a plane makes on one turn the own one is nearest too: as
            // the plane moves they part, or run towards each other, by the same angle each. (Any
            // other edge keeps the distance: two faces say where it ends, or its vertex moves too.)
            let from_own_end = own_end.filter(|_| lamina);
            let moved = |t: f64, point: Point3| -> Result<f64> {
                match from_own_end {
                    Some(own_end) => way_along(k, curve_of(brep, curve_3d)?, own_end, t),
                    None => Ok(distance(point, base_point)),
                }
            };
            // Not upstream (WR-673, #2174; the fork's
            // tangency-labs/smlib@7ee0876): an open edge's second trim point is where its
            // other vertex goes, never the first trim point again reached round a closed 3D
            // curve. On a closed 3D curve (the whole offset circle lifted for half a sphere
            // cap's rim) the first point's twin across the curve's seam is another parameter
            // but the same point: taken, it gave the half edge the whole circle and the loop
            // a gap. Only that twin is passed over ([`is_first_point_again`]): an open edge
            // that is short now keeps its real second point, however near the first, on
            // either side of the seam.
            let open_second = i == 1 && !brep.edge_is_closed(base_edge)?;
            let same_tol = 10.0 * self.this_approx_tol_3d;
            let ends_apart = open_second && open_edge_ends_apart(brep, base_edge, same_tol)?;
            let first_again = |t: f64| -> Result<bool> {
                if !open_second {
                    return Ok(false);
                }
                is_first_point_again(
                    k,
                    curve_of(brep, curve_3d)?,
                    trim_ivl.min(),
                    t,
                    same_tol,
                    ends_apart,
                )
            };
            // (#32275) a candidate at the first trim point: its parameter, or for an open edge's
            // second end in a local operation the piece of curve between them a point
            // ([`is_first_trim_point`]). A local operation closes such an edge to that point
            // (#26099, #30176, below); elsewhere the parameter test stays, as before. A closed
            // edge's second end is the seam's other end, the first point again in space, and
            // keeps the parameter test.
            let in_space = open_second && executive.is_local_operation();
            let at_first = |t: f64| -> Result<bool> {
                Ok(are_same(t, trim_ivl.min())
                    || (in_space
                        && is_first_trim_point(k, curve_of(brep, curve_3d)?, trim_ivl.min(), t)?))
            };
            // (not upstream, #14062) a closed edge's second trim point is its one vertex
            // again: where that point is the seam of a closed 3D curve (a loft's floor circle
            // offset, its seam at the vertex) it has the curve's two ends as parameters, and
            // the edge runs all the way round from one to the other. The solutions may give
            // only one of them, the first trim point, which `are_same` below excludes: its
            // twin is the second, taken within the tolerance that decides "the same point"
            // for an open edge (`first_again`).
            let closed_second = i == 1 && brep.edge_is_closed(base_edge)?;
            let mut found_at = None;
            let mut found_twin = false;
            // (#26099) the distance from the base vertex of the nearest candidate passed over
            // as the first trim point again
            let mut again_dist = BIG_DOUBLE;
            // (not upstream, #29948) the first trim point, for a closed edge
            let first_point = if closed_second {
                Some(curve_of(brep, curve_3d)?.evaluate_point(k, trim_ivl.min())?)
            } else {
                None
            };
            for (ix, sol) in solutions.as_slice().iter().enumerate() {
                let t = sol.start.param(0)?;
                let twin = if closed_second {
                    seam_twin(k, curve_of(brep, curve_3d)?, t, same_tol)?
                } else {
                    None
                };
                for (t, is_twin) in std::iter::once((t, false)).chain(twin.map(|t| (t, true))) {
                    let pnt = curve_of(brep, curve_3d)?.evaluate_point(k, t)?;
                    // (not upstream, #29948) a closed edge's second trim point on the curve's
                    // seam that is the first one again is taken only as its twin, the seam's
                    // other end: the edge runs the whole turn. The solutions can give the
                    // first point a second time a few parameter roundings along the curve
                    // (1.7e-12 on a closed intersection curve 119 380 mm round, a 20 m
                    // cylinder's chamfered rim shelled 2000 mm): `are_same` keeps it, as a
                    // parameter apart, and taken first, its twin no nearer the base vertex,
                    // it left the edge a sliver of the curve with no tangent. Where the twin is
                    // the first trim point itself, the solution is the seam's other end already.
                    if !is_twin
                        && twin.is_some_and(|twin| !are_same(twin, trim_ivl.min()))
                        && first_point.is_some_and(|first| distance(pnt, first) <= same_tol)
                    {
                        continue;
                    }

                    // search for the best solution
                    let dist_moved = moved(t, pnt)?;
                    if open_second && dist_moved < again_dist && (at_first(t)? || first_again(t)?) {
                        again_dist = dist_moved;
                    }
                    if dist_moved < found_dist && !at_first(t)? && !first_again(t)? {
                        found_param = t;
                        found_dist = dist_moved;
                        found = true;
                        found_at = Some(ix);
                        found_twin = is_twin;
                    }
                }

                // If solution is a range, e.g. coincident curves, check m_vEnd
                if sol.solution_type == SolutionType::RangeOfValues {
                    let t = sol.end.param(0)?;
                    let pnt = curve_of(brep, curve_3d)?.evaluate_point(k, t)?;
                    let dist_moved = moved(t, pnt)?;

                    if dist_moved < found_dist && !at_first(t)? && !first_again(t)? {
                        found_param = t;
                        found_dist = dist_moved;
                        found = true;
                        found_at = Some(ix);
                        found_twin = false;
                    }
                }
            }
            let mut cut = found_at
                .is_some_and(|ix| face_solutions.iter().any(|&(lo, hi)| lo <= ix && ix < hi));

            // Not upstream (solidcraft#37302): a neighbour's offset that all but touches this
            // edge's face there cuts the curve more than once near the vertex (the rims of two
            // sides of a loft that meet tangentially at its opening cross three times within a
            // wall of each other). The corner is where the edge between the two faces ends, so
            // once that edge is mated the cut at its end is taken, not the one nearest the old
            // vertex: the rims ended at another cut than the edge did, and the corner's vertex
            // needed a tolerance the check refuses.
            let several = found_at.filter(|_| k.contact_readings().keeps_edges_whole());
            let several = several.and_then(|ix| {
                let &(lo, hi) = face_solutions
                    .iter()
                    .find(|&&(lo, hi)| lo <= ix && ix < hi)?;
                (hi - lo > 1 && !found_twin).then_some(lo..hi)
            });
            if let Some(cuts) = several {
                let mut open_cuts = Vec::new();
                for sol in cuts.filter_map(|ix| solutions.get(ix)) {
                    let t = sol.start.param(0)?;
                    if !at_first(t)? && !first_again(t)? {
                        open_cuts.push((t, curve_of(brep, curve_3d)?.evaluate_point(k, t)?));
                    }
                }
                let ends = Self::mated_ends(k, brep, &*executive, base_edge, base_vertex)?;
                let at_end = open_cuts
                    .iter()
                    .find(|(_, point)| ends.iter().any(|&end| distance(end, *point) <= same_tol));
                if let Some(&(t, _)) = at_end.filter(|&&(t, _)| t != found_param) {
                    k.contact_readings().note_edge_kept_whole();
                    found_param = t;
                }
            }

            // Four-face vertex splitting (WR-666, the fork's
            // tangency-labs/smlib@2e1bb8c): where more than three faces meet at the vertex,
            // the faces on either side of the edge's ends there are different faces, and
            // their offsets cut the edge's offset at two points: four offset planes do not
            // meet in one point. The offset vertex is two vertices joined by a new edge,
            // and where every edge at the vertex is convex (or every one concave) the edge
            // ends at the one of the two cuts its offset reaches first coming from its
            // other end. Of four edges with one unlike the rest (#10333), the edge across
            // the vertex from that one ends at the cut it reaches last, the others at the
            // first. With other mixes the nearest point stays.
            if found && face_solutions.len() == 2 {
                if let Some(param) = self.first_cut_from_far_end(
                    k,
                    brep,
                    base_edgeuse,
                    base_edge,
                    base_vertex,
                    curve_3d,
                    i,
                    &trim_ivl,
                    &solutions,
                    &face_solutions,
                    tan_tol_deg,
                )? {
                    found_param = param;
                    found_twin = false;
                    cut = true;
                }
            }

            // Not upstream (#26099): in a local operation, an open edge whose second end is
            // nearest the first trim point (the candidate passed over above) closes to that
            // point: a face moved to just where a short edge beside it shrinks to nothing (a
            // wall moved onto the corner of a notch, which both of the edge's neighbours cut
            // there). The candidate taken instead lies elsewhere on the curve (a closed curve's
            // other crossing with the same neighbours, on the far side of the face), and an
            // edge to it would run across the face. The edge is not mated: it is noted, and
            // the gap search squeezes it out where it stands (`squeeze_edges_closed_at_points`).
            // (#30176) So is one whose second end has no other candidate, where the second
            // end's neighbours cut it only at the first trim point (a block's top, its four
            // sides drafted to meet at an apex, each edge of the top cut by both its
            // neighbours there). Left unmated, every edge of such a face keeps its old curve
            // and the face its old loop, which no gap shows; squeezed, the face is left with
            // no edge and closes to nothing. A candidate that is only the base vertex dropped
            // onto the curve (no neighbour cuts it: a piece raised off a coplanar twin) says
            // nothing about where the edge ends, and the edge stays unmated as before.
            if open_second
                && executive.is_local_operation()
                && again_dist < found_dist
                && (found || dropped.get(i) != Some(&true))
            {
                let point = curve_of(brep, curve_3d)?.evaluate_point(k, trim_ivl.min())?;
                executive.note_closed_edgeuse(base_edgeuse, point);
                return Ok(None);
            }
            // BadEdge when no trim point was found for this iteration
            if !found {
                return Ok(None);
            }

            // A shallow crossing puts the end as far off the common corner as
            // the curve's fit error divided by the crossing angle's sine.
            let crossing = found_at.and_then(|index| {
                let solution = solutions.get(index)?;
                let (_, third) = crossing_surfaces
                    .iter()
                    .find(|(range, _)| range.contains(&index))?;
                (solution.solution_type != SolutionType::RangeOfValues)
                    .then_some((solution, *third))
            });
            if let (true, Some((solution, third))) =
                (executive.refines_thread_corners() && !found_twin, crossing)
            {
                if solution.start.param(0)? == found_param {
                    let tolerance = brep.brep_tolerance(base_edge)?;
                    if let Some(param) = Self::screw_corner_parameter(
                        k,
                        brep,
                        executive,
                        [Some(base_edgeuse), other_base_edgeuse],
                        third,
                        curve_3d,
                        found_param,
                        tolerance,
                    )? {
                        let repeats_first = open_second
                            && is_first_point_again(
                                k,
                                curve_of(brep, curve_3d)?,
                                trim_ivl.min(),
                                param,
                                same_tol,
                                ends_apart,
                            )?;
                        let param_is_first = are_same(param, trim_ivl.min())
                            || (in_space
                                && is_first_trim_point(
                                    k,
                                    curve_of(brep, curve_3d)?,
                                    trim_ivl.min(),
                                    param,
                                )?);
                        if !param_is_first && !repeats_first {
                            found_param = param;
                        }
                    }
                }
            }

            // else set Interval
            trim_ivl.add_value(found_param);
            if let Some(end) = ends.get_mut(i) {
                *end = found_param;
            }
            if let Some(c) = cuts.get_mut(i) {
                *c = cut;
            }
            // (#14062) the second trim point is the first one's twin: the edge is the whole
            // curve, end to end, not from a first point the solutions give within their
            // tolerance of the seam, which would leave that bit of the turn out
            if found_twin {
                trim_ivl = curve_of(brep, curve_3d)?.natural_interval();
            }
        } // end iter twice
        if let Some(refusal) = elsewhere {
            return Err(refusal);
        }

        // (not upstream) whether the trim points come in the base edge use's order: an
        // open edge only (a closed curve's two arcs are chosen below), whose two ends are
        // both cuts by its neighbours' offsets (they crossed over it); an end dropped from
        // its vertex or taken from a mated neighbour's vertex says nothing of a crossing.
        // Only in an inward shell with faces opened (a rib thinner than two walls), at an
        // edge between two faces, where the faces that turn inside out with it are
        // resolved before the merge (`resolve_crossing_loops`, which drops their inverted
        // regions); elsewhere (a solid offset, a sheet's thickening, a lamina edge) an edge
        // whose vertex moves past its other end is refused as vanishing, as before.
        let inverted = executive.inset()
            && !executive.shell_faces().is_empty()
            && other_base_edgeuse.is_some()
            && cuts == [true, true]
            && !brep.edge_is_closed(base_edge)?
            && Self::trim_points_inverted(k, brep, base_edgeuse, curve_3d, &trim_ivl, ends)?;

        // (WR-463, #403): on a closed curve the two trim points bound two arcs and the
        // interval between them is only one of them. The edge takes the arc that runs where
        // the base edge does; when a trim point lies on the curve's seam the other arc is an
        // interval too, else the edge is not trimmed. A trim point at the seam has two
        // parameters at one point, so which of them the search above found is a matter of
        // rounding: without this the edge can take the whole other arc. A closed base edge
        // runs all the way round, so it has no arc to choose.
        let mut across_seam = false;
        if !brep.edge_is_closed(base_edge)? {
            let nat_ivl = curve_of(brep, curve_3d)?.natural_interval();
            let seam_tol = EFF_ZERO * (1.0 + nat_ivl.max_dimension());
            let tol = self.this_approx_tol_3d;
            if trim_ivl.length() > seam_tol
                && curve_of(brep, curve_3d)?.is_closed(k, &nat_ivl, tol)?
            {
                let base_mid =
                    edgeuse_normalized_evaluate(k, brep, base_edgeuse, 0.5, false, false, true)?;
                let curve = curve_of(brep, curve_3d)?;
                let in_mid = curve.evaluate_point(k, trim_ivl.evaluate(0.5))?;
                let mut out_param = trim_ivl.max() + 0.5 * (nat_ivl.length() - trim_ivl.length());
                if out_param > nat_ivl.max() {
                    out_param -= nat_ivl.length();
                }
                let out_mid = curve.evaluate_point(k, out_param)?;
                let lo = curve.evaluate_point(k, trim_ivl.min())?;
                let hi = curve.evaluate_point(k, trim_ivl.max())?;
                // two trim points at one place with the whole curve between them bound no
                // other arc: its middle is at its ends. Unless the base edge's own ends are
                // at one place too (within the "same point" tolerance of the search above,
                // the follow-up to #17806): then the trim points are its two ends, the
                // other arc, short as it is, is an arc as long as it has a parameter
                // length, and which arc the edge runs is left to its middle below. The
                // test is on the base edge, so it holds at any offset distance.
                let other_len = nat_ivl.length() - trim_ivl.length();
                let other_arc = distance(out_mid, hi) > tol
                    || (other_len > seam_tol
                        && !open_edge_ends_apart(brep, base_edge, 10.0 * tol)?);
                // Not upstream (#39008): the edge leaves its start the way it did, against the
                // direction its faces cross in ([`crosses_the_other_way`]), which names the arc
                // however far the edge has moved. A seam or a tangent edge, whose faces touch, is
                // its own UV curve carried on: it runs on from its start the way that curve does.
                // An edge found inverted runs against its order, and of any other nothing is told:
                // there the arc whose middle is nearer the edge's is taken.
                let onward = match (other_base_edgeuse, uv_curve_base, uv_curve_other_base) {
                    (Some(other), Some(uv), Some(other_uv)) if !inverted => Self::runs_onward(
                        k,
                        brep,
                        executive,
                        [base_edgeuse, other],
                        curve_3d,
                        [uv, other_uv],
                        ends[0],
                        sine,
                    )?,
                    _ => None,
                };
                let onward = match (onward, own_span) {
                    (None, Some(own)) if !inverted && executive.tells_directions() => {
                        match brep.edgeuse_vertex(base_edgeuse)? {
                            Some(start) => Self::own_end(
                                k,
                                brep,
                                [Some(base_edgeuse), other_base_edgeuse],
                                [uv_curve_base, uv_curve_other_base],
                                own_span,
                                start,
                            )?
                            .map(|t| t <= own.min()),
                            None => None,
                        }
                    }
                    (told, _) => told,
                };
                // An arc that passes through a neighbour of one of its ends on its way is not the
                // edge: it stops at the first. Then the edge has closed to nothing, as one that ends
                // at a chart's seam can while the body stays whole, and which of its ends comes
                // first is a matter of rounding: it is the short arc between them, not the way round.
                let told = match onward.map(|onward| onward != (ends[0] <= ends[1])) {
                    Some(outer) => {
                        let curve = curve_of(brep, curve_3d)?;
                        let mut stopped = false;
                        for &t in &passes {
                            let inner = trim_ivl.min() < t && t < trim_ivl.max();
                            let at = curve.evaluate_point(k, t)?;
                            stopped |= inner != outer
                                && distance(at, lo) > 10.0 * tol
                                && distance(at, hi) > 10.0 * tol;
                        }
                        (!stopped).then_some(outer)
                    }
                    None => None,
                };
                let outside = told
                    .unwrap_or_else(|| distance(out_mid, base_mid) < distance(in_mid, base_mid));
                if other_arc && outside {
                    let curve = curve_of(brep, curve_3d)?;
                    let seam = curve.evaluate_point(k, nat_ivl.min())?;
                    if distance(lo, seam) <= tol {
                        trim_ivl = Extent1d::from_raw(trim_ivl.max(), nat_ivl.max());
                    } else if distance(hi, seam) <= tol {
                        trim_ivl = Extent1d::from_raw(nat_ivl.min(), trim_ivl.min());
                    } else {
                        // the arc runs across the seam: no interval of this curve gives it,
                        // only of the curve started again inside the other arc (#29694)
                        trim_ivl =
                            Extent1d::from_raw(trim_ivl.max(), trim_ivl.min() + nat_ivl.length());
                        across_seam = true;
                    }
                }
            }
        }

        // cull zero length curves
        let scaled_zero = EFF_ZERO * (1.0 + trim_ivl.max_dimension());
        if trim_ivl.length() > scaled_zero {
            Ok(Some(TrimmedEdge {
                interval: trim_ivl,
                inverted,
                unreached: dropped == [true, true],
                periodic_corner: if periodic_ends.is_empty() {
                    None
                } else {
                    periodic_corner
                },
                periodic_ends,
                dropped: dropped.iter().filter(|&&d| d).count(),
                dropped_vertices,
                opened_vertices,
                across_seam,
                ends,
            }))
        } else {
            Ok(None)
        }
    }

    /// (not upstream, #39008) The parameter at which the edge of `uses` has its end `vertex` on the
    /// UV curves `uvs` of its offset ([`stood_along`]), `own_span` the edge's own part of them;
    /// `None` where it is not told.
    ///
    /// # Errors
    ///
    /// Those of [`stood_along`].
    fn own_end<O: ClassObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        uses: [Option<O>; 2],
        uvs: [Option<O>; 2],
        own_span: Option<Extent1d>,
        vertex: O,
    ) -> Result<Option<f64>> {
        let (Some(own), Some(first)) = (own_span, uses[0]) else {
            return Ok(None);
        };
        let edge = brep
            .edgeuse_edge(first)?
            .ok_or(dangling("edge use without edge"))?;
        let point = brep.vertex_point(vertex)?;
        let tolerance = brep.brep_tolerance(edge)?;
        for (of, uv) in uses.into_iter().zip(uvs) {
            if let (Some(of), Some(uv)) = (of, uv) {
                if let Some((t, _)) = stood_along(k, brep, of, uv, &own, point, tolerance)? {
                    return Ok(Some(t));
                }
            }
        }
        Ok(None)
    }

    /// (not upstream, #39008) Whether the edge of `uses` runs from its start, at `start` on
    /// `curve` (with its UV curves `uvs`), towards the curve's larger parameters: its faces cross
    /// in one direction, along the edge or against it, and keep it as they move
    /// ([`crosses_the_other_way`]). `None` where the faces touch or a direction is missing.
    ///
    /// # Errors
    ///
    /// Those of the evaluations.
    #[allow(clippy::too_many_arguments)]
    fn runs_onward<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        uses: [O; 2],
        curve: O,
        uvs: [O; 2],
        start: f64,
        sine: f64,
    ) -> Result<Option<bool>> {
        if !executive.tells_directions() || brep.edgeuse_radial(uses[0])? != Some(uses[1]) {
            return Ok(None);
        }
        let edge = brep
            .edgeuse_edge(uses[0])?
            .ok_or(dangling("edge use without edge"))?;
        let base = brep
            .edge_curve(edge)?
            .ok_or(dangling("edge without curve"))?;
        let interval = brep.edge_interval(edge)?;
        // (the edge use's start on the edge's own curve, and which way it leaves it)
        let (at, leaving) = if brep.edgeuse_orientation(uses[0])? == OrientType::Opposite {
            (interval.max(), -1.0)
        } else {
            (interval.min(), 1.0)
        };
        let Some(was) = crossing_beside(k, brep, uses, 0.0)? else {
            return Ok(None);
        };
        let Some(now) = crossing_on(k, brep, executive, uses, uvs, start)? else {
            return Ok(None);
        };
        let along = |brep: &_, h: O, t: f64, left: bool, crossing: Vec3| -> Result<Option<f64>> {
            let d = curve_of(brep, h)?.evaluate(k, t, 1, left, true)?;
            Ok(d.get(1)
                .and_then(|t| t.unitize().ok())
                .map(|t| t.dot(crossing)))
        };
        let (Some(was), Some(now)) = (
            along(brep, base, at, leaving < 0.0, was)?,
            along(brep, curve, start, true, now)?,
        ) else {
            return Ok(None);
        };
        let was = was * leaving;
        Ok((was.abs() > sine && now.abs() > sine).then_some((was < 0.0) == (now < 0.0)))
    }

    /// (not upstream, #24625) The natural interval of `curve_3d`, the offset of base edge use
    /// `base_edgeuse`'s edge, where both its ends are vertices of a lens on an open face's
    /// plane whose offset is empty, it is not an edge of the lens, and the curve is closed;
    /// `None` otherwise.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a dangling edge use; those of the closure test.
    fn whole_across_open_lens<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        base_edgeuse: O,
        curve_3d: O,
    ) -> Result<Option<Extent1d>> {
        let start = brep
            .edgeuse_vertex(base_edgeuse)?
            .ok_or(dangling("edge use without vertex"))?;
        let mate = brep
            .edgeuse_mate(base_edgeuse)?
            .ok_or(dangling("edge use without mate"))?;
        let end = brep
            .edgeuse_vertex(mate)?
            .ok_or(dangling("edge use without vertex"))?;
        if start == end
            || !executive.is_open_lens_vertex(start)
            || !executive.is_open_lens_vertex(end)
        {
            return Ok(None);
        }
        let curve = curve_of(brep, curve_3d)?;
        let whole = curve.natural_interval();
        if !curve.is_closed(k, &whole, self.this_approx_tol_3d)? {
            return Ok(None);
        }
        Ok(Some(whole))
    }

    /// Whole natural interval of a closed candidate curve when `base_edge` is a standalone
    /// closed edge whose single vertex has no other incident edges (solidcraft#32528), and the
    /// curve runs round the same side of each face's UV space as the edge (`sides`: the edge's
    /// uses with the curve on the offset of each one's face). A rim moved past a pole of its
    /// sphere runs round the other side: the face gains or loses a pole, and needs a seam it
    /// does not have, or has one it must lose (solidcraft#31454), so it is not the edge whole.
    fn whole_standalone_closed_edge<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edge: O,
        sides: [(Option<O>, Option<O>); 2],
        curve_3d: O,
    ) -> Result<Option<Extent1d>> {
        if !brep.edge_is_closed(base_edge)? {
            return Ok(None);
        }
        let vertex = brep
            .edge_vertex(base_edge)?
            .ok_or(dangling("edge without vertex"))?;
        if executive.is_kept_pinch(vertex) || brep.vertex_edges(vertex)?.len() != 1 {
            return Ok(None);
        }
        let curve = curve_of(brep, curve_3d)?;
        let whole = curve.natural_interval();
        if !curve.is_closed(k, &whole, self.this_approx_tol_3d)? {
            return Ok(None);
        }
        for side in sides {
            if let (Some(edgeuse), Some(uv)) = side {
                if !runs_round_same_side(k, brep, edgeuse, curve_3d, uv)? {
                    return Ok(None);
                }
            }
        }
        Ok(Some(whole))
    }

    /// (not upstream) Whether each end of `curve`, one of the pieces `pieces` an intersection
    /// was found in, is an end of another of them too (within the "same point" tolerance of
    /// [`Self::trim_extended_edge`]).
    ///
    /// # Errors
    ///
    /// Those of the end points' evaluations.
    fn goes_on_at_both_ends<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        pieces: &[O],
        curve: O,
    ) -> Result<bool> {
        let ends_of = |h: O| -> Result<[Point3; 2]> {
            let c = curve_of(brep, h)?;
            let ivl = c.natural_interval();
            Ok([
                c.evaluate_point(k, ivl.min())?,
                c.evaluate_point(k, ivl.max())?,
            ])
        };
        if pieces.len() < 2 {
            return Ok(false);
        }
        let mut open = ends_of(curve)?.to_vec();
        for &piece in pieces {
            if piece != curve {
                let others = ends_of(piece)?;
                open.retain(|p| {
                    others
                        .iter()
                        .all(|q| distance(*p, *q) > 10.0 * self.this_approx_tol_3d)
                });
            }
        }
        Ok(open.is_empty())
    }

    /// (not upstream, solidcraft#36869) Whether `interval` of `curve`, one of the pieces `pieces`
    /// an intersection was found in, stops where the curve does and another of them goes on
    /// ("the same point" as in [`Self::goes_on_at_both_ends`]).
    ///
    /// # Errors
    ///
    /// Those of the end points' evaluations.
    fn stops_where_another_goes_on<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        pieces: &[O],
        curve: O,
        interval: &Extent1d,
    ) -> Result<bool> {
        let same = |a: Point3, b: Point3| distance(a, b) <= 10.0 * self.this_approx_tol_3d;
        let c = curve_of(brep, curve)?;
        let whole = c.natural_interval();
        for (stop, end) in [(interval.min(), whole.min()), (interval.max(), whole.max())] {
            let end = c.evaluate_point(k, end)?;
            if !same(c.evaluate_point(k, stop)?, end) {
                continue;
            }
            for &piece in pieces.iter().filter(|&&p| p != curve) {
                let other = curve_of(brep, piece)?;
                let ivl = other.natural_interval();
                if same(other.evaluate_point(k, ivl.min())?, end)
                    || same(other.evaluate_point(k, ivl.max())?, end)
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// (not upstream) Whether the piece of `curve_3d` between the trim points `ends` (of the
    /// base edge use's start vertex and of its end vertex) is the other of the two arcs they
    /// bound on a closed curve: going from the first to the second, it leaves the one and
    /// reaches the other against the edge use. An edge whose trim points passed one another
    /// runs against the edge use at its ends too, but also in its middle
    /// ([`Self::trim_points_inverted`]), and is not meant here.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a base edge use without edge or curve; those of
    /// the evaluations.
    fn runs_the_other_arc<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        base_edgeuse: O,
        curve_3d: O,
        trim_ivl: &Extent1d,
        ends: [f64; 2],
    ) -> Result<bool> {
        let base_edge = brep
            .edgeuse_edge(base_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        // a closed edge runs all the way round: it has no arc to choose
        if brep.edge_is_closed(base_edge)? {
            return Ok(false);
        }
        let base_curve = brep
            .edge_curve(base_edge)?
            .ok_or(dangling("edge without curve"))?;
        let base_ivl = brep.edge_interval(base_edge)?;
        let same = brep.edgeuse_orientation(base_edgeuse)? != OrientType::Opposite;
        let forward = ends[0] < ends[1];
        for (i, end) in ends.into_iter().enumerate() {
            let at_min = (i == 0) == same;
            let t = if at_min {
                base_ivl.min()
            } else {
                base_ivl.max()
            };
            let base = curve_of(brep, base_curve)?.evaluate(k, t, 1, !at_min, true)?;
            let from_left = (i == 0) != forward;
            let curve = curve_of(brep, curve_3d)?.evaluate(k, end, 1, from_left, true)?;
            let base = base.get(1).copied().ok_or(dangling("tangent missing"))?;
            let curve = curve.get(1).copied().ok_or(dangling("tangent missing"))?;
            let along = curve.dot(base);
            if (along >= 0.0) == (forward == same) {
                return Ok(false);
            }
        }
        Ok(!Self::trim_points_inverted(
            k,
            brep,
            base_edgeuse,
            curve_3d,
            trim_ivl,
            ends,
        )?)
    }

    /// (not upstream, solidcraft#16983) Whether the trim points `ends` (on `curve_3d`, of
    /// the base edge use's start vertex and of its end vertex) run against the base edge
    /// use: going from the first to the second, the curve runs the other way to the edge
    /// use. Its direction along the edge use is the sign of the product of the two
    /// tangents at their middles (the curve's at the middle of `trim_ivl`), the test
    /// [`Self::replace_edge_curves`] orients the curve by; tangents square to each other
    /// give no direction, and the trim points are taken in order.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a base edge use without edge or curve; those of
    /// the two evaluations.
    fn trim_points_inverted<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        base_edgeuse: O,
        curve_3d: O,
        trim_ivl: &Extent1d,
        ends: [f64; 2],
    ) -> Result<bool> {
        let [start, end] = ends;
        if start == end {
            return Ok(false);
        }
        let base_edge = brep
            .edgeuse_edge(base_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let base_curve = brep
            .edge_curve(base_edge)?
            .ok_or(dangling("edge without curve"))?;
        let base_mid = brep.edge_interval(base_edge)?.evaluate(0.5);
        let base = curve_of(brep, base_curve)?.evaluate(k, base_mid, 1, true, true)?;
        let curve = curve_of(brep, curve_3d)?.evaluate(k, trim_ivl.evaluate(0.5), 1, true, true)?;
        let base_tangent = base.get(1).copied().ok_or(dangling("tangent missing"))?;
        let curve_tangent = curve.get(1).copied().ok_or(dangling("tangent missing"))?;
        let mut along = curve_tangent.dot(base_tangent);
        if brep.edgeuse_orientation(base_edgeuse)? == OrientType::Opposite {
            along = -along;
        }
        Ok((end - start) * along < 0.0)
    }

    /// Not upstream (solidcraft#38166): how the vertex `base_vertex` opens into two in a local
    /// operation, where its four faces meet at a straight tangent edge whose new surfaces, a
    /// plane and a curved one, cross ([`OffsetExecutive::crosses_at`]); `None` at any other
    /// vertex. It is read from the input alone, so every edge at the vertex gets one answer.
    ///
    /// Four surfaces do not meet in one point once two of them cross that touched before: a
    /// rib as long as the flat it stands on ends on the lines where the flat runs into the
    /// rounds, and with the flat kept and a round grown, the two meet past the rib's end.
    /// The vertex becomes two: the crossing edge ends on the face beside the plane (the rib's
    /// side), and the new edge runs from there along that face and the curved one to the face
    /// beside the curved one (the rib's end).
    ///
    /// Both corners go back to the vertex as the move goes to nothing. The two surfaces cross at
    /// a distance d to the curved side of the old edge that goes with the root of the move,
    /// while the other faces move with the move itself. A face with normal n through the vertex
    /// then cuts the crossing edge `d |n.w| / |n.t|` along the old edge from the vertex, w
    /// across that edge and t along it: the crossing edge ends on the face that cuts it nearer.
    /// Where that is the face beside the curved one, or neither, the vertex does not open this
    /// way.
    ///
    /// The body has that corner where the crossing edge and the edge across the vertex are both
    /// convex and the other two concave, or the other way round. With a groove in the rib's
    /// place the face the crossing edge ends on would have to cover the step between the two
    /// corners from its other side. The plane runs on over the curved side, so the crossing edge
    /// is convex where the curved face bends away from it there.
    ///
    /// # Errors
    ///
    /// Those of the point solves, the evaluations and the convexity tests;
    /// [`SolidError::InvalidInput`] for dangling topology.
    fn opening_corner<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edgeuse: O,
        base_vertex: O,
    ) -> Result<Option<OpeningCorner<O>>> {
        if !executive.is_local_operation() {
            return Ok(None);
        }
        let edges = brep.vertex_edges(base_vertex)?;
        if edges.len() != 4 {
            return Ok(None);
        }
        let base_faceuse = brep
            .edgeuse_faceuse(base_edgeuse)?
            .ok_or(dangling("edge use without face use"))?;
        let shell = brep.faceuse_shell(base_faceuse)?;
        // each edge's two uses on the base edge use's side of the body
        let mut crossing: Option<(O, [O; 2])> = None;
        let mut others: Vec<(O, [O; 2])> = Vec::new();
        for e in edges {
            let mut uses = Vec::new();
            for eu in brep.edge_edgeuses(e)? {
                if let Some(fu) = brep.edgeuse_faceuse(eu)? {
                    if brep.faceuse_shell(fu)? == shell {
                        uses.push(eu);
                    }
                }
            }
            let [one, two] = uses[..] else {
                return Ok(None);
            };
            // (`crosses_at` holds too for an edge whose faces meet at an angle)
            if !executive.crosses_at(one)
                || !brep.edgeuse_is_tangent_sector(k, one, self.tangency_tol_degrees())?
            {
                others.push((e, [one, two]));
            } else if crossing.replace((e, [one, two])).is_some() {
                return Ok(None);
            }
        }
        let Some((crossing, [one, two])) = crossing else {
            return Ok(None);
        };
        // the crossing edge's use on the plane, and the one on the curved face
        let (flat, curved) = match (
            offset_is_plane(&*brep, executive, one)?,
            offset_is_plane(&*brep, executive, two)?,
        ) {
            (Some(true), Some(false)) => (one, two),
            (Some(false), Some(true)) => (two, one),
            _ => return Ok(None),
        };
        let own = [brep.edgeuse_face(flat)?, brep.edgeuse_face(curved)?];

        // the use on the far face of the edge beside each of them, and the edge across
        let mut beside: [Option<O>; 2] = [None; 2];
        let mut across = None;
        for &(e, [one, two]) in &others {
            let faces = [brep.edgeuse_face(one)?, brep.edgeuse_face(two)?];
            let mut shares = false;
            for (face, far) in [(faces[0], two), (faces[1], one)] {
                for (slot, own) in beside.iter_mut().zip(own) {
                    if face == own {
                        if shares || slot.replace(far).is_some() {
                            return Ok(None);
                        }
                        shares = true;
                    }
                }
            }
            if !shares && across.replace(e).is_some() {
                return Ok(None);
            }
        }
        let ([Some(by_flat), Some(by_curved)], Some(across)) = (beside, across) else {
            return Ok(None);
        };

        // straight, so that one direction across it holds along the whole edge
        let curve = brep
            .edge_curve(crossing)?
            .ok_or(dangling("edge without curve"))?;
        let tol = brep.brep_tolerance(crossing)?;
        if !curve_of(brep, curve)?.is_linear(k, tol, false)?.linear {
            return Ok(None);
        }
        let Some(far_end) = brep.edge_other_vertex(crossing, base_vertex)? else {
            return Ok(None);
        };
        let vertex = brep.vertex_point(base_vertex)?;
        let along_edge = (brep.vertex_point(far_end)? - vertex).unitize_or_z();
        let into_curved = brep.edgeuse_middle_binormal(k, curved)?;

        // how far along the old edge each face cuts the crossing one, as a fraction
        let mut slopes = [(0.0, 0.0); 2];
        for (slope, u) in slopes.iter_mut().zip([by_flat, by_curved]) {
            let Some((normal, _)) = Self::normal_and_bend(k, brep, u, vertex, into_curved, tol)?
            else {
                return Ok(None);
            };
            *slope = (normal.dot(into_curved).abs(), normal.dot(along_edge).abs());
        }
        let [(n0, d0), (n1, d1)] = slopes;
        if n1 * d0 - n0 * d1 <= EFF_ZERO_SQRT {
            return Ok(None);
        }

        let Some((_, bend)) = Self::normal_and_bend(k, brep, curved, vertex, into_curved, tol)?
        else {
            return Ok(None);
        };
        let faceuse = brep
            .edgeuse_faceuse(curved)?
            .ok_or(dangling("edge use without face use"))?;
        let outward = brep.faceuse_orientation(faceuse)? != OrientType::Opposite;
        let convex = (bend < 0.0) == outward;
        for (e, [one, _]) in others {
            if brep.edgeuse_is_tangent_sector(k, one, self.tangency_tol_degrees())?
                || (brep.edgeuse_is_convex_radial_sector(k, one, 10)? == convex) != (e == across)
            {
                return Ok(None);
            }
        }
        let (Some(ends_on), Some(along)) = (
            executive.offset_edgeuse(by_flat),
            executive.offset_edgeuse(curved),
        ) else {
            return Ok(None);
        };
        Ok(Some(OpeningCorner {
            across,
            ends_on: face_of(&*brep, ends_on)?,
            along: face_of(&*brep, along)?,
        }))
    }

    /// The unit normal of the surface of edge use `eu`'s face at its point nearest `point`, and
    /// the surface's normal curvature there along the unit tangent `along`; `None` where that
    /// point is farther than `tol` or the surface has no tangent plane.
    ///
    /// # Errors
    ///
    /// Those of the point solve and the evaluations; [`SolidError::InvalidInput`] for dangling
    /// topology.
    fn normal_and_bend<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        eu: O,
        point: Point3,
        along: Vec3,
        tol: f64,
    ) -> Result<Option<(Vec3, f64)>> {
        let surface = brep
            .face_surface(face_of(brep, eu)?)?
            .ok_or(dangling("face without surface"))?;
        let surface = surface_of(brep, surface)?;
        let nearest: SolutionArray<O> = surface.global_point_solve_point_test_off(
            k,
            None,
            &surface.natural_uv_domain_with_nurb(k)?,
            SolverOperation::Minimize,
            point,
            tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(nearest) = nearest.get(0) else {
            return Ok(None);
        };
        let uv = Point2::new(nearest.start.param(0)?, nearest.start.param(1)?);
        let gap = surface.evaluate_point(k, uv)?.distance(point);
        if !gap.is_finite() || gap > tol {
            return Ok(None);
        }
        let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        let flags = EvaluateFlags {
            only_upper_half: true,
            ..EvaluateFlags::default()
        };
        let s = surface.evaluate(k, uv, 2, 2, flags)?;
        let mut jet = [Vec3::new(0.0, 0.0, 0.0); 5];
        for (d, (i, j)) in jet.iter_mut().zip([(1, 0), (0, 1), (2, 0), (1, 1), (0, 2)]) {
            *d = s
                .get(i)
                .and_then(|row| row.get(j))
                .copied()
                .ok_or_else(|| defect(OP_TRIM, SHORT_JET, SM_ERR))?;
        }
        Ok(normal_curvature(jet, normal, along).map(|bend| (normal, bend)))
    }

    /// `TrimExtendedEdge`'s choice at a vertex of more than three faces under WR-666
    /// (the fork's tangency-labs/smlib@2e1bb8c; the split is the only path since
    /// #2981): when every edge at `base_vertex` is convex (or every
    /// one concave; a lamina, tangent or shell-less edge counts as neither), or four edges
    /// meet there and one is unlike the other three (#10333), and each of
    /// the two adjacent faces (`face_solutions`, ranges of `solutions`) has a cut nearest
    /// the vertex (not the start already chosen, nor, on an open edge's second end, the
    /// first trim point again round a closed curve, [`is_first_point_again`]), and the two
    /// cuts are apart, the one nearer along the
    /// curve to where the base edge's middle drops onto it; for the edge across the vertex
    /// from the unlike one, the other. `None` keeps the nearest.
    #[allow(clippy::too_many_arguments)]
    fn first_cut_from_far_end<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        base_edgeuse: O,
        base_edge: O,
        base_vertex: O,
        curve_3d: O,
        i: usize,
        trim_ivl: &Extent1d,
        solutions: &SolutionArray<O>,
        face_solutions: &[(usize, usize)],
        tan_tol_deg: f64,
    ) -> Result<Option<f64>> {
        // an open edge's second trim point is never the first one again reached round a
        // closed 3D curve (WR-673, [`is_first_point_again`], as in `trim_extended_edge_ends`)
        let open_second = i == 1 && !brep.edge_is_closed(base_edge)?;
        let same_tol = 10.0 * self.this_approx_tol_3d;
        let ends_apart = open_second && open_edge_ends_apart(brep, base_edge, same_tol)?;

        // Each edge at the vertex: convex or not, and whether it bounds one of the base
        // edge's faces (the one edge that does not is across the vertex from it).
        let v_edges = brep.vertex_edges(base_vertex)?;
        let base_fu = brep
            .edgeuse_faceuse(base_edgeuse)?
            .ok_or(dangling("edge use without face use"))?;
        let shell = brep.faceuse_shell(base_fu)?;
        let mut base_faces = Vec::new();
        for eu in brep.edge_edgeuses(base_edge)? {
            if let Some(fu) = brep.edgeuse_faceuse(eu)? {
                base_faces.extend(brep.faceuse_face(fu)?);
            }
        }
        let mut kinds: Vec<(bool, bool)> = Vec::new();
        let mut sided = true;
        for &e in &v_edges {
            let mut side: Option<O> = None;
            let mut touches = false;
            for eu in brep.edge_edgeuses(e)? {
                if let Some(fu) = brep.edgeuse_faceuse(eu)? {
                    if side.is_none() && brep.faceuse_shell(fu)? == shell {
                        side = Some(eu);
                    }
                    if let Some(f) = brep.faceuse_face(fu)? {
                        touches |= base_faces.contains(&f);
                    }
                }
            }
            let Some(side) = side else {
                sided = false;
                break;
            };
            if brep.edgeuse_radial(side)? == Some(side)
                || brep.edgeuse_is_tangent_sector(k, side, tan_tol_deg)?
            {
                sided = false;
                break;
            }
            kinds.push((brep.edgeuse_is_convex_radial_sector(k, side, 10)?, touches));
        }
        // Whether the edge ends at the cut its offset reaches last from its other end:
        // with every edge convex (or every one concave) the first. Of four edges with one
        // unlike the rest (#10333), the offset solid there is the intersection (or union)
        // of the two faces away from the odd edge with the union (intersection) of the
        // two at it: an edge whose faces both meet the odd edge only on the far side has
        // its offset bounded by the union (intersection) and ends at the last cut, every
        // other edge at the first. Other mixes keep the nearest.
        let convex_count = kinds.iter().filter(|&&(convex, _)| convex).count();
        let last = if !sided {
            None
        } else if convex_count == 0 || convex_count == kinds.len() {
            Some(false)
        } else if kinds.len() == 4 && (convex_count == 1 || convex_count == 3) {
            let odd = convex_count == 1;
            kinds
                .iter()
                .find(|&&(convex, _)| convex == odd)
                .map(|&(_, touches)| !touches)
        } else {
            None
        };

        // Each face's cut nearest the vertex, and which comes first from the edge's other
        // end: the cut nearer, along the curve, to the base edge's middle.
        let mut face_param = [0.0, 0.0];
        let mut face_found = [false, false];
        let base_point = brep.vertex_point(base_vertex)?;
        for ff in 0..2 {
            if last.is_none() {
                break;
            }
            let &(lo, hi) = face_solutions
                .get(ff)
                .ok_or(dangling("adjacent face candidates"))?;
            let mut best = BIG_DOUBLE;
            for sol in solutions.as_slice().get(lo..hi).unwrap_or(&[]) {
                let t = sol.start.param(0)?;
                let pnt = curve_of(brep, curve_3d)?.evaluate_point(k, t)?;
                let dist = distance(pnt, base_point);
                if dist < best
                    && !are_same(t, trim_ivl.min())
                    && !(open_second
                        && is_first_point_again(
                            k,
                            curve_of(brep, curve_3d)?,
                            trim_ivl.min(),
                            t,
                            same_tol,
                            ends_apart,
                        )?)
                {
                    best = dist;
                    if let (Some(p), Some(f)) = (face_param.get_mut(ff), face_found.get_mut(ff)) {
                        *p = t;
                        *f = true;
                    }
                }
            }
        }
        let [p0, p1] = face_param;
        let [found0, found1] = face_found;
        if !(found0 && found1) {
            return Ok(None);
        }
        let curve = curve_of(brep, curve_3d)?;
        let cut0 = curve.evaluate_point(k, p0)?;
        let cut1 = curve.evaluate_point(k, p1)?;
        if distance(cut0, cut1) <= same_tol {
            return Ok(None);
        }
        let mid = edgeuse_normalized_evaluate(k, brep, base_edgeuse, 0.5, false, false, true)?; // FALSE = 3d Eval
        let tol = brep.brep_tolerance(base_edge)?;
        let m_solutions = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            mid,
            tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(first_sol) = m_solutions.as_slice().first() else {
            return Ok(None);
        };
        let d_mid = first_sol.start.param(0)?;
        let p0_first = (p0 - d_mid).abs() <= (p1 - d_mid).abs();
        Ok(Some(if p0_first == (last == Some(true)) {
            p1
        } else {
            p0
        }))
    }

    /// Not upstream: where the middle of `base_edgeuse`'s edge drops onto `curve_3d`, for a
    /// curve that may pass that point on more than one turn ([`middle_passage`]): every
    /// solution of the edge's point half way along it is asked for.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and the point solve; [`SolidError::InvalidInput`] for an
    /// edge use without an edge.
    fn edge_middle_passage<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        base_edgeuse: O,
        curve_3d: O,
        same_tol: f64,
    ) -> Result<Option<f64>> {
        let base_edge = brep
            .edgeuse_edge(base_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let mid = edgeuse_normalized_evaluate(k, brep, base_edgeuse, 0.5, false, false, true)?; // FALSE = 3d Eval
        let tol = brep.brep_tolerance(base_edge)?;
        let drops = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            mid,
            tol,
            None,
            SolutionRequested::All,
        )?
        .as_slice()
        .iter()
        .map(|drop| drop.start.param(0))
        .collect::<Result<Vec<f64>>>()?;
        middle_passage(k, curve_of(brep, curve_3d)?, &drops, mid, same_tol)
    }

    /// Not upstream: whether `edge` (its edge use `edgeuse`, and `other` on its other face)
    /// runs between two faces that both lie on planes, and each of the edge uses `next`
    /// (its tangent neighbours at a vertex) lies on an edge between the same two faces.
    /// `false` without `other` (a lamina edge) or without neighbours.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for dangling topology.
    fn runs_on_between_planes<O: ClassObject + SolutionObject>(
        brep: &impl OffsetBrep<O>,
        edge: O,
        edgeuse: O,
        other: Option<O>,
        next: &[O],
    ) -> Result<bool> {
        let Some(other) = other else {
            return Ok(false);
        };
        let faces = brep.edge_faces(edge)?;
        if next.is_empty() || faces.len() != 2 {
            return Ok(false);
        }
        for &eu in next {
            let next_edge = brep
                .edgeuse_edge(eu)?
                .ok_or(dangling("edge use without edge"))?;
            let next_faces = brep.edge_faces(next_edge)?;
            if next_faces.len() != 2 || !next_faces.iter().all(|f| faces.contains(f)) {
                return Ok(false);
            }
        }
        for eu in [edgeuse, other] {
            let face = brep
                .edgeuse_face(eu)?
                .ok_or(dangling("edge use without face"))?;
            let sur = brep
                .face_surface(face)?
                .ok_or(dangling("face without surface"))?;
            if !matches!(surface_of(brep, sur)?.kind(), SurfaceKind::Plane(_)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Not upstream (#40370): the one of `places` the offsets of `edgeuses`' two faces carry the
    /// old vertex `point` to, within `tol`: each moves it to its foot on that offset, and both
    /// moves together lead to the new corner where the faces stand square to each other. Where
    /// they do not, or the edge runs at a slant to the neighbour, the corner lies elsewhere, and
    /// `None` leaves the end to the cuts. `None` too where the edge has no offset on both its
    /// faces.
    ///
    /// # Errors
    ///
    /// Those of the drops.
    fn carried_onto<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuses: [Option<O>; 2],
        point: Point3,
        places: &[Point3],
        tol: f64,
    ) -> Result<Option<Point3>> {
        let mut corner = point;
        for eu in edgeuses {
            let Some(off_eu) = eu.and_then(|eu| executive.offset_edgeuse(eu)) else {
                return Ok(None);
            };
            let Some(face) = brep.edgeuse_face(off_eu)? else {
                return Ok(None);
            };
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(None);
            };
            let (ext, domain) = executive.get_create_extended_surface(k, brep, surface)?;
            let ext = surface_of(brep, ext)?;
            let dropped =
                ext.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
            if !dropped.success {
                return Ok(None);
            }
            corner += ext.evaluate_point(k, dropped.result_uv)? - point;
        }
        Ok(places
            .iter()
            .copied()
            .find(|&place| distance(corner, place) <= tol))
    }

    /// Not upstream (#40621): whether the two faces across `edgeuse` run into each other smoothly
    /// at `vertex`, an end of its edge: their offsets carry the vertex to one place, within the
    /// distance `tan_tol_deg` moves it. The edge itself may be a crease farther on, as between
    /// two lofts that part from a common tangent plane: their offsets part there too, on a curve
    /// through the corner, which is where the three surfaces meet and no touch. `true` too where
    /// that cannot be measured.
    ///
    /// # Errors
    ///
    /// An unported or cancelled evaluation.
    fn runs_on_smoothly<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        edgeuse: O,
        vertex: O,
        tan_tol_deg: f64,
    ) -> Result<bool> {
        let images = (|| -> Result<_> {
            let radial = brep
                .edgeuse_radial(edgeuse)?
                .ok_or(dangling("edge use without radial"))?;
            Ok([
                self.offset_vertex_image(k, brep, edgeuse, vertex)?,
                self.offset_vertex_image(k, brep, radial, vertex)?,
            ])
        })();
        match images {
            Ok([a, b]) => {
                let apart = self.offset_distance().abs() * (tan_tol_deg * PI / 180.0);
                // (a distance that is no number tells nothing apart)
                let parted = distance(a, b) > apart;
                Ok(!parted)
            }
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(true),
        }
    }

    /// Not upstream (#40621): the place where `curve_3d` touches one of the neighbours' offsets
    /// that `stretches` name, nearest to the drop of the old vertex `point` onto the curve. An
    /// edge that touches a neighbour at its vertex has an offset that touches the neighbour's
    /// offset beside it: at the drop where the edge's two faces stand square, and by the distance
    /// times the tangent of their slant along the curve where they do not. `None` where that is
    /// farther than the offset distance ([`Self::grazing_end`]'s bound), at a slant of more than 45
    /// degrees: the end is then found as without a touch.
    ///
    /// The touch lies on a stretch ([`touch_between`]) or, where a neighbour's stretches hold none,
    /// beside one of the places the solve gives for it, which come after them ([`touch_beside`]).
    /// Where a touch beside a place is the drop itself, within `tol`, the end is the drop.
    ///
    /// # Errors
    ///
    /// Those of the drop onto the curve, and an unported or cancelled search.
    fn touch_at_vertex<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        curve_3d: O,
        point: Point3,
        stretches: &[Stretch<O>],
        tol: f64,
    ) -> Result<Option<Point3>> {
        let mut touches = Vec::new();
        // (the neighbour a touch is found on already: no place is looked beside for it)
        let mut held = None;
        for stretch in stretches {
            let alone = stretch.ends[0].0 == stretch.ends[1].0;
            if alone && held == Some(stretch.neighbour) {
                continue;
            }
            let curve = curve_of(brep, curve_3d)?;
            let surface = surface_of(brep, stretch.surface)?;
            let (domain, near) = (&stretch.domain, stretch.tol);
            let [from, to] = stretch.ends;
            let found = if alone {
                touch_beside(k, curve, from, surface, domain, near)
            } else {
                touch_between(k, curve, [from, to], surface, domain, near)
            };
            // (a search that fails finds none: the end is found as without it)
            let found = match found {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                found => found.ok().flatten(),
            };
            if let Some(touch) = found {
                touches.push((touch, alone));
                held = Some(stretch.neighbour);
            }
        }
        if touches.is_empty() {
            return Ok(None);
        }
        let drops = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            point,
            tol,
            None,
            SolutionRequested::All,
        )?;
        let mut best: Option<(f64, Point3)> = None;
        for drop in drops.as_slice() {
            let from = curve_of(brep, curve_3d)?.evaluate_point(k, drop.start.param(0)?)?;
            for &(touch, alone) in &touches {
                let moved = distance(touch, from);
                let nearer = best.is_none_or(|(least, ..)| moved < least);
                if moved <= self.offset_distance().abs() && nearer {
                    // (the drop is exact on the curve, where a touch found beside a single place
                    // is only as sure along it as the root of the solve's error)
                    let at_drop = alone && moved <= tol;
                    best = Some((moved, if at_drop { from } else { touch }));
                }
            }
        }
        Ok(best.map(|(_, touch)| touch))
    }

    /// Not upstream (#3495): the end of an offset edge's curve `curve_3d` at a vertex where
    /// no neighbour's offset cuts it, but where a neighbour's offset meets it at a shallow
    /// angle (`uncut`: the neighbours' extended surfaces and domains whose cuts were taken for
    /// touches, or that gave none). `drops` are the vertex's drops onto the curve, the end
    /// otherwise taken.
    ///
    /// The vertex lies where the curve's two offset surfaces (those of `edgeuses`' faces)
    /// meet the neighbour's. Where the neighbour's offset is all but tangent to one of the
    /// curve's own, the curve runs into it at a shallow angle: a cut found to the tolerance
    /// is fixed along the curve only to the tolerance over that angle's sine, and the drop of
    /// the old vertex is not the meeting at all. At a loft from a circle to a rectangle, the
    /// faces either side of a ruling from a corner are tangent at the circle and cross along
    /// the rest: the offsets of the two meet the floor's plane 3.2e-4 either side of their
    /// meeting, and the loops gained slivers there that the validity check refused as
    /// cusps. The three surfaces' common point, solved on the surfaces themselves
    /// ([`Surface::local_surface_surface_intersect_xyz`]) from the drop nearest the
    /// vertex, is fixed to rounding over that sine.
    ///
    /// Returns the curve's points nearest that common point, taken where the solve meets all
    /// three surfaces within `tol` (the edge's tolerance), the point lies on the curve within
    /// it, and it lies no farther from the drop than the offset distance (an offset vertex
    /// moves no farther from its edge's offset); `None` otherwise (the drops stand), and
    /// where the edge has no offset on both its faces.
    ///
    /// # Errors
    ///
    /// Those of the evaluations and solves.
    #[allow(clippy::too_many_arguments)]
    fn grazing_end<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuses: [Option<O>; 2],
        curve_3d: O,
        uncut: &[(O, Extent2d, f64)],
        drops: &SolutionArray<O>,
        tol: f64,
    ) -> Result<Option<SolutionArray<O>>> {
        if uncut.is_empty() {
            return Ok(None);
        }
        let Some(drop) = drops
            .as_slice()
            .iter()
            .min_by(|a, b| a.start.solution_value.total_cmp(&b.start.solution_value))
        else {
            return Ok(None);
        };
        let from = curve_of(brep, curve_3d)?.evaluate_point(k, drop.start.param(0)?)?;
        // the curve's two offset surfaces, extended
        let mut own: Vec<(Surface, Extent2d)> = Vec::with_capacity(2);
        for eu in edgeuses {
            let Some(off_eu) = eu.and_then(|eu| executive.offset_edgeuse(eu)) else {
                return Ok(None);
            };
            let Some(face) = brep.edgeuse_face(off_eu)? else {
                return Ok(None);
            };
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(None);
            };
            let (ext, domain) = executive.get_create_extended_surface(k, brep, surface)?;
            own.push((surface_of(brep, ext)?.clone(), domain));
        }
        let [(s1, d1), (s2, d2)] = &own[..] else {
            return Ok(None);
        };
        let base_reach = self.offset_distance().abs();
        let mut best: Option<(f64, Point3)> = None;
        for (ext, domain, collapsed_span) in uncut {
            let s3 = surface_of(brep, *ext)?.clone();
            let (found, sss) = s1.local_surface_surface_intersect_xyz::<NoObject>(
                k, d1, s2, d2, &s3, domain, from, None,
            )?;
            if !found || sss.start.solution_value.is_nan() || sss.start.solution_value > tol {
                continue;
            }
            let at = s1.evaluate_point(k, Point2::new(sss.start.param(0)?, sss.start.param(1)?))?;
            let moved = distance(at, from);
            if moved <= base_reach + *collapsed_span && best.is_none_or(|(d, _)| moved < d) {
                best = Some((moved, at));
            }
        }
        let Some((_, at)) = best else {
            return Ok(None);
        };
        let on_curve = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            at,
            tol,
            None,
            SolutionRequested::All,
        )?;
        Ok((!on_curve.is_empty()).then_some(on_curve))
    }

    /// Refine a cut by solving the common point of a screw flank and both
    /// neighbouring supports. The curve still owns the edge. Its new endpoint
    /// must be within a quarter of the body tolerance of the common point.
    #[allow(clippy::too_many_arguments)]
    fn screw_corner_parameter<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuses: [Option<O>; 2],
        third: (O, Extent2d),
        curve: O,
        parameter: f64,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        use crate::surface::procedural_blend::NetScope;

        let [Some(a), Some(b)] = edgeuses.map(|eu| eu.and_then(|eu| executive.offset_edgeuse(eu)))
        else {
            return Ok(None);
        };
        let mut first_two = Vec::with_capacity(2);
        for edgeuse in [a, b] {
            let face = brep
                .edgeuse_face(edgeuse)?
                .ok_or(dangling("edge use without face"))?;
            let surface = brep
                .face_surface(face)?
                .ok_or(dangling("face without surface"))?;
            first_two.push(executive.get_create_extended_surface(k, brep, surface)?);
        }
        let [(a, da), (b, db)] = &first_two[..] else {
            return Ok(None);
        };
        let a = surface_of(brep, *a)?;
        let b = surface_of(brep, *b)?;
        let c = surface_of(brep, third.0)?;
        let Some(wall) = [a, b, c].into_iter().find_map(|surface| {
            surface
                .kept_sweep()
                .filter(|sweep| sweep.normal_offset_source().is_some())
        }) else {
            return Ok(None);
        };
        let guess = curve_of(brep, curve)?.evaluate_point(k, parameter)?;
        let cylinder = [a, b, c]
            .into_iter()
            .find_map(|surface| match surface.kind() {
                SurfaceKind::Cone(cone) if cone.is_cylinder() => Some(cone),
                _ => None,
            });
        let cap = [a, b, c]
            .into_iter()
            .find_map(|surface| match surface.kind() {
                SurfaceKind::Plane(plane) => Some(plane.position()),
                _ => None,
            });
        let section_corner = if let (Some(cylinder), Some(cap)) = (cylinder, cap) {
            ignore_soft(
                crate::surface::procedural_sweep::section_order::thread_cap_corner(
                    k,
                    wall,
                    cylinder,
                    cap,
                    tolerance / 64.0,
                ),
            )?
            .flatten()
        } else {
            None
        };
        let solve_corner = |seed| -> Result<Option<Point3>> {
            let _exact = NetScope::exact(k);
            let (found, solved) = a.local_surface_surface_intersect_xyz::<NoObject>(
                k, da, b, db, c, &third.1, seed, None,
            )?;
            if !found {
                return Ok(None);
            }
            let mut points = [Vec3::ZERO; 3];
            for (i, ((surface, domain), point)) in [a, b, c]
                .into_iter()
                .zip([da, db, &third.1])
                .zip(&mut points)
                .enumerate()
            {
                let uv = Point2::new(solved.start.param(2 * i)?, solved.start.param(2 * i + 1)?);
                if !domain.contains_point(uv, 0.0) {
                    return Ok(None);
                }
                *point = surface.evaluate_point(k, uv)?;
            }
            let [a, b, c] = points;
            let gap = tolerance / 64.0;
            Ok((distance(a, b) <= gap
                && distance(a, c) <= gap
                && distance(a, guess) <= 10.0 * tolerance)
                .then_some(a))
        };
        let curve = curve_of(brep, curve)?;
        let domain = curve.natural_interval();
        let speed = curve
            .evaluate(k, parameter, 1, true, true)?
            .get(1)
            .map_or(0.0, |tangent| tangent.length());
        if !speed.is_finite() || speed <= 0.0 {
            return Ok(None);
        }
        // Stay in the neighborhood of the original crossing, inside the same
        // natural interval. A precise end that would cross the seam is ambiguous here.
        let window = (20.0 * tolerance / speed).min(domain.length() / 16.0);
        let bracket = Extent1d::from_min_max(
            (parameter - window).max(domain.min()),
            (parameter + window).min(domain.max()),
        );
        if !(bracket.min() < parameter && parameter < bracket.max()) {
            return Ok(None);
        }
        let project = |at| -> Result<Option<f64>> {
            let feet: SolutionArray<O> = curve.global_point_solve(
                k,
                &bracket,
                SolverOperation::Minimize,
                at,
                tolerance,
                SolutionRequested::All,
                &GlobalPointSolveOptions::default(),
            )?;
            let parameter_tol = 64.0 * f64::EPSILON * (1.0 + parameter.abs());
            let mut best: Option<(f64, f64)> = None;
            for solution in feet.as_slice() {
                let t = solution.start.param(0)?;
                if solution.solution_type == SolutionType::RangeOfValues {
                    return Ok(None);
                }
                if !(bracket.min() < t && t < bracket.max()) {
                    continue;
                }
                let point = curve.evaluate_point(k, t)?;
                let gap = distance(point, at);
                if gap <= tolerance / 4.0 {
                    if let Some((prior, _)) = best {
                        if (t - prior).abs() > parameter_tol {
                            return Ok(None);
                        }
                    }
                    if best.is_none_or(|(_, prior_gap)| gap < prior_gap) {
                        best = Some((t, gap));
                    }
                }
            }
            Ok(best.map(|(t, _)| t))
        };
        if let Some(seed) =
            section_corner.filter(|corner| distance(*corner, guess) <= 10.0 * tolerance)
        {
            let candidate = solve_corner(seed).and_then(|at| at.map_or(Ok(None), project));
            if let Some(Some(t)) = ignore_soft(candidate)? {
                return Ok(Some(t));
            }
        }
        solve_corner(guess)?.map_or(Ok(None), project)
    }

    /// Not upstream: whether `vertex` is smooth and every face at it moves by the one
    /// distance to the one point: it has edges, it joins two faces or more
    /// (a vertex of one face only, a sphere's pole or a seam's end, has no neighbour's offset
    /// to graze), every use of each edge that is no sheet's free (lamina) edge is a tangent
    /// sector within `tol_deg` (a free edge bounds one face, so a cut of a sheet that ends on
    /// the sheet's border is smooth there too, #23139), the operation is no local operation (whose faces move by
    /// their own distances, or not at all), no face at it is one the shell keeps unmoved,
    /// and every face's own image of it, `V + d n(V)` with that face's normal
    /// ([`Self::offset_vertex_image`]), lies within the body's tolerance at the vertex of
    /// the first. Faces tangent only within `tol_deg` have images up to about `d` times
    /// the angle apart, no one point for the offset edges to end at; only where the images
    /// meet is that image the end of each offset edge at the vertex.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the tangent sector test and the images.
    fn smooth_vertex<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        vertex: O,
        tol_deg: f64,
    ) -> Result<bool> {
        if executive.is_local_operation() {
            return Ok(false);
        }
        let edges = brep.vertex_edges(vertex)?;
        if edges.is_empty() {
            return Ok(false);
        }
        let shell_faces = executive.shell_faces();
        let mut uses = Vec::new();
        for edge in edges {
            // a sheet's free edge bounds one face and has no sector to be tangent; its own
            // offset ends at the vertex's image as it is
            let lamina = brep.edge_is_lamina(edge)?;
            for eu in brep.edge_edgeuses(edge)? {
                let unmoved = brep
                    .edgeuse_face(eu)?
                    .is_some_and(|face| contains(&shell_faces, &face));
                if unmoved || !(lamina || brep.edgeuse_is_tangent_sector(k, eu, tol_deg)?) {
                    return Ok(false);
                }
                // the uses the offset carries (a face's other use, below it, has the image
                // on the other side)
                if executive.offset_edgeuse(eu).is_some() {
                    uses.push(eu);
                }
            }
        }
        // a vertex of one face only (a sphere's pole, a seam's end) has no two faces whose
        // offsets could graze each other there
        let mut faces: Vec<O> = Vec::new();
        for &eu in &uses {
            if let Some(face) = brep.edgeuse_face(eu)? {
                if !contains(&faces, &face) {
                    faces.push(face);
                }
            }
        }
        if faces.len() < 2 {
            return Ok(false);
        }
        let tol = brep.brep_tolerance(vertex)?;
        let mut first: Option<Point3> = None;
        for eu in uses {
            let image = self.offset_vertex_image(k, brep, eu, vertex)?;
            match first {
                None => first = Some(image),
                Some(p) if p.distance(image) > tol => return Ok(false),
                Some(_) => {}
            }
        }
        Ok(true)
    }

    /// Not upstream (WR-736, #2611, #2769): the
    /// image of `vertex` on the offset of `edgeuse`'s face, `V + sign d n(V)`: the unit
    /// normal of the face's surface at the vertex, `sign` that of the face use's
    /// orientation, as [`Self::faceuse_offset`] offsets the surface. The vertex lies on
    /// the surface, so its parameters are a well-conditioned point solve.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for dangling topology or no solution; those of the
    /// point solve and the normal evaluation.
    fn offset_vertex_image<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        edgeuse: O,
        vertex: O,
    ) -> Result<Point3> {
        let faceuse = brep
            .edgeuse_faceuse(edgeuse)?
            .ok_or(dangling("edge use without face use"))?;
        let sign = if brep.faceuse_orientation(faceuse)? == OrientType::Opposite {
            -1.0
        } else {
            1.0
        };
        let face = brep
            .edgeuse_face(edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let sur = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let mut surface = surface_of(brep, sur)?.clone_for_evaluation()?;
        surface.set_owner(None);
        let point = brep.vertex_point(vertex)?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        // (a copy free of its face: the vertex, on the face's boundary, needs no test
        // against the face's trims)
        let sols: SolutionArray<O> = surface.global_point_solve(
            k,
            None,
            &domain,
            SolverOperation::Minimize,
            point,
            brep.brep_tolerance(vertex)?,
            None,
            SolutionRequested::Single,
        )?;
        let sol = sols
            .get(0)
            .ok_or(dangling("vertex off its face's surface"))?;
        let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
        let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        Ok(point + normal * (sign * self.offset_distance))
    }

    /// The neighbour classification of `TrimExtendedEdge` (repeated for each end of
    /// each base edge use): a lamina or tangent neighbour goes to the tangent lists
    /// with the base UV curve; otherwise, when the base edge and the neighbour's edge
    /// are not tangent at the vertex, the offset of the neighbour's radial edge use
    /// goes to the adjacent list. (Not upstream, WR-346: a neighbour whose radial lies
    /// on a collapsed face gives the offset of the edge use across that face, seen from
    /// `base_vertex`, instead.) `corner` is the vertex the neighbour shares with the edge use
    /// it is the neighbour of. It goes with it into the tangent lists: `base_vertex` on the base
    /// edge, but a vertex of the other edge where the curve is mated across a face between two.
    #[allow(clippy::too_many_arguments)]
    fn collect_neighbour<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        base_vertex: O,
        vertex: O,
        base_edge: O,
        neighbour: O,
        corner: O,
        base_uv: Option<O>,
        tan_tol_deg: f64,
        curve_faces: [Option<O>; 2],
        tan_eus: &mut Vec<O>,
        tan_uvs: &mut Vec<Option<O>>,
        tan_corners: &mut Vec<O>,
        off_adj_eus: &mut Vec<(O, Option<O>)>,
        crossed: &mut Vec<(O, O)>,
        collapsed_across: &mut Vec<CollapsedAcross<O>>,
    ) -> Result<()> {
        // Not upstream (WR-346): across a collapsed face, trim to the extended surface
        // of the face beyond it.
        if executive.has_collapsed_faces() {
            let radial = brep.edgeuse_radial(neighbour)?;
            if let Some(across) =
                self.edgeuse_across_collapsed_face(k, brep, &*executive, radial, Some(base_vertex))?
            {
                if let Some(off_across) = executive.offset_edgeuse(across) {
                    let span = Self::collapsed_across_span(brep, base_vertex, across)?;
                    off_adj_eus.push((off_across, None));
                    collapsed_across.push(CollapsedAcross {
                        across,
                        off_across,
                        span,
                    });
                }
                return Ok(());
            }
        }
        // (not upstream) a neighbour between the curve's own two faces (an edge beside a lens
        // its two neighbours are mated across, `empty_lens`): its offset lies on the two
        // surfaces the curve does, so their cuts of the curve are no trim points; its offset
        // vertices are, as a mated tangent neighbour's are (and nothing else: no UV curve)
        if between_faces(brep, neighbour, curve_faces)? {
            tan_eus.push(neighbour);
            tan_uvs.push(None);
            tan_corners.push(corner);
            return Ok(());
        }
        let n_edge = brep
            .edgeuse_edge(neighbour)?
            .ok_or(dangling("edge use without edge"))?;
        // When next edgeuse is either a tangentSector or lamina
        // (not upstream, solidcraft#39735: or an edge closed with a round, whose image on
        // this face's offset is the round's rail, as a tangent edge's is)
        if brep.edge_is_lamina(n_edge)?
            || executive.is_parted(n_edge)
            || brep.edgeuse_is_tangent_sector(k, neighbour, tan_tol_deg)?
        {
            // save it and this baseEdgeuse in the Tan lists
            tan_eus.push(neighbour);
            tan_uvs.push(base_uv);
            tan_corners.push(corner);
        } else {
            // Look for intersecting surface
            if !brep.vertex_are_edges_tangent(vertex, base_edge, n_edge, 1.0)? {
                let adj_eu = brep
                    .edgeuse_radial(neighbour)?
                    .ok_or(dangling("edge use without radial"))?;
                if let Some(off_adj_eu) = executive.offset_edgeuse(adj_eu) {
                    off_adj_eus.push((off_adj_eu, Some(adj_eu)));
                    crossed.push((off_adj_eu, neighbour));
                }
            }
        }
        Ok(())
    }

    /// Both ends of the offset of every edge at `vertex`, but `edge`, that is mated already.
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the evaluations.
    fn mated_ends<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edge: O,
        vertex: O,
    ) -> Result<Vec<Point3>> {
        let mut ends = Vec::new();
        for other in brep.vertex_edges(vertex)? {
            if other == edge {
                continue;
            }
            for eu in brep.edge_edgeuses(other)? {
                if !executive.has_mated_edgeuse(eu) {
                    continue;
                }
                let Some(offset) = executive.offset_edgeuse(eu) else {
                    continue;
                };
                for t in [0.0, 1.0] {
                    ends.push(edgeuse_normalized_evaluate(
                        k, brep, offset, t, false, false, true,
                    )?);
                }
                break;
            }
        }
        Ok(ends)
    }

    /// Distance from `base_vertex` to the nearer original endpoint of `across`, the
    /// surviving rail on the far side of a collapsed face.
    pub(crate) fn collapsed_across_span<O: ClassObject + SolutionObject>(
        brep: &impl OffsetBrep<O>,
        base_vertex: O,
        across: O,
    ) -> Result<f64> {
        let base_pt = brep.vertex_point(base_vertex)?;
        let Some(v0) = brep.edgeuse_vertex(across)? else {
            return Ok(0.0);
        };
        let mut span = distance(base_pt, brep.vertex_point(v0)?);
        if let Some(edge) = brep.edgeuse_edge(across)? {
            if let Some(v1) = brep.edge_other_vertex(edge, v0)? {
                let d1 = distance(base_pt, brep.vertex_point(v1)?);
                if d1 < span {
                    span = d1;
                }
            }
        }
        Ok(span)
    }

    /// When a face beyond a collapsed face meets `curve_3d` tangentially with no
    /// transversal cut, checks whether the already-mated offset rail across that
    /// collapsed face has an endpoint lying on `curve_3d` within tolerance.
    pub(crate) fn mated_collapsed_rail_ends<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        curve_3d: O,
        mark: MarkType,
        collapsed_across: &[CollapsedAcross<O>],
        solutions: &mut SolutionArray<O>,
    ) -> Result<()> {
        let tol_3d = self.this_approx_tol_3d * 10.0;
        let mut seen_edges: Vec<O> = Vec::new();
        for entry in collapsed_across {
            if !brep.edgeuse_is_marked(k, entry.across, mark)? {
                continue;
            }
            let across_mate = brep
                .edgeuse_mate(entry.across)?
                .ok_or(dangling("edge use without mate"))?;
            if !brep.edgeuse_is_marked(k, across_mate, mark)? {
                continue;
            }
            let off_edge = brep
                .edgeuse_edge(entry.off_across)?
                .ok_or(dangling("edge use without edge"))?;
            if seen_edges.contains(&off_edge) {
                continue;
            }
            seen_edges.push(off_edge);
            let v0 = brep
                .edgeuse_vertex(entry.off_across)?
                .ok_or(dangling("edge use without vertex"))?;
            let v1 = brep.edge_other_vertex(off_edge, v0)?;
            for v in [Some(v0), v1].into_iter().flatten() {
                let point = brep.vertex_point(v)?;
                let sols2 = Self::point_solve(
                    k,
                    brep,
                    curve_3d,
                    SolverOperation::Minimize,
                    point,
                    tol_3d,
                    Some(tol_3d),
                    SolutionRequested::All,
                )?;
                if !sols2.is_empty() {
                    solutions.append(&sols2);
                }
            }
        }
        Ok(())
    }

    /// Not upstream: the end of `curve_3d`, the meeting of the offsets of the faces of
    /// `edgeuses` (the base edge use and the other one), at a corner where a collapsed face
    /// leads to a face D beyond it that is tangent to one of the curve's faces, X, along an
    /// original edge T (a round's rail running on into the next round of a chain of rounds
    /// thinner than the wall). X's and D's offsets are tangent along T's offset, so D's offset
    /// meets the curve there only tangentially: its cut is found only to about the square root
    /// of the residual along the curve, and three surfaces two of which are tangent fix no
    /// point. The corner is where T's offset, which crosses the curve's other face Y's offset
    /// transversally, meets it: that point lies on all three offsets. T is an edge of the
    /// vertex where `across` (the rail of the collapsed face on D) starts, nearest
    /// `base_vertex`; of T's offset's crossings of Y's offset, the one nearest the base vertex
    /// is taken (the corner moves farther than the wall: 1.17 at a wall of 1 where rounds of
    /// 0.5 meet). Returns the curve's points nearest that corner where it lies on the curve
    /// within `tol`; `None` where there is no such edge, its offset has no curve yet, Y's offset
    /// does not cut it, or the crossing is off the curve.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, evaluations and solves.
    #[allow(clippy::too_many_arguments)]
    fn tangent_seam_end<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        base_vertex: O,
        edgeuses: [Option<O>; 2],
        curve_3d: O,
        collapsed_across: &[CollapsedAcross<O>],
        tol: f64,
    ) -> Result<Option<SolutionArray<O>>> {
        // the curve's two original faces, each with its offset's surface
        let mut own: Vec<(O, O)> = Vec::with_capacity(2);
        for eu in edgeuses {
            let Some(eu) = eu else {
                return Ok(None);
            };
            let (Some(face), Some(off_eu)) = (brep.edgeuse_face(eu)?, executive.offset_edgeuse(eu))
            else {
                return Ok(None);
            };
            let Some(off_face) = brep.edgeuse_face(off_eu)? else {
                return Ok(None);
            };
            let Some(surface) = brep.face_surface(off_face)? else {
                return Ok(None);
            };
            own.push((face, surface));
        }
        let [(f0, s0), (f1, s1)] = own[..] else {
            return Ok(None);
        };
        let tan_tol_deg = self.tangency_tol_degrees();
        let base_point = brep.vertex_point(base_vertex)?;
        let mut best: Option<(f64, Point3)> = None;
        for entry in collapsed_across {
            let Some(beyond) = brep.edgeuse_face(entry.across)? else {
                continue;
            };
            // the vertex of `across` nearer the base vertex: where the collapsed faces' end
            // edges meet T
            let Some(v0) = brep.edgeuse_vertex(entry.across)? else {
                continue;
            };
            let Some(across_edge) = brep.edgeuse_edge(entry.across)? else {
                continue;
            };
            let corner = match brep.edge_other_vertex(across_edge, v0)? {
                Some(v1)
                    if distance(brep.vertex_point(v1)?, base_point)
                        < distance(brep.vertex_point(v0)?, base_point) =>
                {
                    v1
                }
                _ => v0,
            };
            for edge in brep.vertex_edges(corner)? {
                let uses = brep.edge_edgeuses(edge)?;
                // T runs between one of the curve's faces (X) and D; Y is the curve's other.
                // (each face has two face uses: an edge has a use on each side of each face)
                let mut faces = Vec::with_capacity(2);
                for &u in &uses {
                    if let Some(f) = brep.edgeuse_face(u)? {
                        if !faces.contains(&f) {
                            faces.push(f);
                        }
                    }
                }
                let x = match faces[..] {
                    [a, b] if a == beyond && (b == f0 || b == f1) => b,
                    [a, b] if b == beyond && (a == f0 || a == f1) => a,
                    _ => continue,
                };
                let y_off = if x == f0 { s1 } else { s0 };
                let mut x_use = None;
                for &u in &uses {
                    if brep.edgeuse_face(u)? == Some(x) && executive.offset_edgeuse(u).is_some() {
                        x_use = Some(u);
                        break;
                    }
                }
                let Some(x_use) = x_use else {
                    continue;
                };
                if !brep.edgeuse_is_tangent_sector(k, x_use, tan_tol_deg)? {
                    continue;
                }
                // T's offset curve, and Y's offset extended
                let Some(off_t) = executive.offset_edgeuse(x_use) else {
                    continue;
                };
                let Some(seam_curve) = brep
                    .edgeuse_edge(off_t)?
                    .map(|e| brep.edge_curve(e))
                    .transpose()?
                    .flatten()
                else {
                    continue;
                };
                let (ext, domain) = executive.get_create_extended_surface(k, brep, y_off)?;
                let interval = curve_of(brep, seam_curve)?.natural_interval();
                let Some(cuts) = ignore_soft(surface_global_curve_intersect(
                    k, brep, ext, &domain, seam_curve, &interval, tol,
                ))?
                else {
                    continue;
                };
                for cut in cuts.as_slice() {
                    let at = curve_of(brep, seam_curve)?.evaluate_point(k, cut.start.param(0)?)?;
                    let moved = distance(at, base_point);
                    if best.is_none_or(|(d, _)| moved < d) {
                        best = Some((moved, at));
                    }
                }
            }
        }
        let Some((_, at)) = best else {
            return Ok(None);
        };
        let on_curve = Self::point_solve(
            k,
            brep,
            curve_3d,
            SolverOperation::Minimize,
            at,
            tol,
            Some(tol),
            SolutionRequested::All,
        )?;
        Ok((!on_curve.is_empty()).then_some(on_curve))
    }

    /// Not upstream: whether original edge use `edgeuse`, on a collapsed face, is one of
    /// the face's rails, the edges its neighbours' offsets are mated across: a recorded
    /// rail of a plane strip ([`OffsetExecutive::strip_rails`]), else a tangent edge.
    fn collapsed_rail<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuse: O,
        tan_tol_deg: f64,
    ) -> Result<bool> {
        if brep
            .edgeuse_edge(edgeuse)?
            .is_some_and(|e| executive.band_opposite(e).is_some())
        {
            return Ok(true);
        }
        if brep
            .edgeuse_face(edgeuse)?
            .is_some_and(|f| executive.in_round_end(f))
        {
            return Ok(executive.round_end_rail(edgeuse).is_some());
        }
        if let Some(rails) = brep
            .edgeuse_face(edgeuse)?
            .and_then(|f| executive.strip_rails(f))
        {
            return Ok(brep
                .edgeuse_edge(edgeuse)?
                .is_some_and(|e| rails.contains(&e)));
        }
        brep.edgeuse_is_tangent_sector(k, edgeuse, tan_tol_deg)
    }

    /// Not upstream (solidcraft#19904): where original edge use `edgeuse` is a rail with
    /// a recorded opposite ([`OffsetExecutive::band_opposite`]), the opposite rail's use on
    /// the same face use; `None` for any other edge use.
    fn other_band_rail<O: ClassObject + SolutionObject>(
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuse: O,
    ) -> Result<Option<O>> {
        let Some(other) = brep
            .edgeuse_edge(edgeuse)?
            .and_then(|e| executive.band_opposite(e))
        else {
            return Ok(None);
        };
        let faceuse = brep.edgeuse_faceuse(edgeuse)?;
        for u in brep.edge_edgeuses(other)? {
            if brep.edgeuse_faceuse(u)? == faceuse {
                return Ok(Some(u));
            }
        }
        Ok(None)
    }

    /// Not upstream (WR-346, `SmOffsetExecutive::GetEdgeuseAcrossCollapsedFace`): the
    /// original edge use beyond a collapsed face, seen from its edge use `edgeuse`.
    /// Across a rail (a tangent edge of a four-sided round) it is the radial of the
    /// opposite rail; across an end edge, seen from `from` (one of that edge's
    /// vertices), the radial of the rail at the edge's other vertex. A round of more or
    /// fewer sides (one that meets another round at a corner, or ends on a sliver of a
    /// third face) has its rails told from its ends by what they bound: across a rail it
    /// is the radial of the loop's one other tangent edge onto a face that keeps an
    /// offset. `None` when the edge use's face did not collapse, the face across collapsed
    /// too, or the face has another shape. The four-sided test walks the loop's CCW edge
    /// uses; the end edge's two vertices are `GetVertex` / `GetOtherVertex`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for dangling topology; those of the tangency test.
    pub fn edgeuse_across_collapsed_face<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuse: Option<O>,
        from: Option<O>,
    ) -> Result<Option<O>> {
        let Some(edgeuse) = edgeuse else {
            return Ok(None);
        };
        match brep.edgeuse_face(edgeuse)? {
            Some(face) if executive.in_round_end(face) => {
                if let Some(across) = executive.round_end_rail(edgeuse) {
                    return Ok(Some(across));
                }
                let (Some([(v, over_v), (w, over_w)]), Some(from)) =
                    (executive.round_end_side(edgeuse), from)
                else {
                    return Ok(None);
                };
                let from = brep.vertex_point(from)?;
                let nearer =
                    brep.vertex_point(v)?.distance(from) <= brep.vertex_point(w)?.distance(from);
                return Ok(Some(if nearer { over_v } else { over_w }));
            }
            Some(face) if executive.is_collapsed_face(face) => {}
            _ => return Ok(None),
        }
        let tan_tol_deg = self.tangency_tol_degrees();
        let next = if let Some(other) = Self::other_band_rail(brep, executive, edgeuse)? {
            // recorded opposites lie on the face's two loops
            Some(other)
        } else if Self::collapsed_rail(k, brep, executive, edgeuse, tan_tol_deg)? {
            // a four-sided loop (bounded walk: a fifth step means more sides)
            let mut sides = 1;
            let mut cur = brep
                .edgeuse_ccw(edgeuse)?
                .ok_or(dangling("edge use without CCW"))?;
            while cur != edgeuse && sides <= 4 {
                sides += 1;
                cur = brep
                    .edgeuse_ccw(cur)?
                    .ok_or(dangling("edge use without CCW"))?;
            }
            if sides == 4 {
                let ccw = brep
                    .edgeuse_ccw(edgeuse)?
                    .ok_or(dangling("edge use without CCW"))?;
                brep.edgeuse_ccw(ccw)?
            } else {
                // a round of more or fewer sides (one that meets another round at a
                // corner, or ends on a sliver of a third face): its other rail is the
                // loop's one other tangent edge onto a face that keeps an offset (bounded
                // walk of the loop)
                let mut rails = Vec::new();
                let mut cur = brep
                    .edgeuse_ccw(edgeuse)?
                    .ok_or(dangling("edge use without CCW"))?;
                let mut steps = 0;
                while cur != edgeuse {
                    steps += 1;
                    if steps > MAX_COLLAPSED_ROUND_SIDES {
                        return Ok(None);
                    }
                    if Self::collapsed_rail(k, brep, executive, cur, tan_tol_deg)? {
                        let beyond = match brep.edgeuse_radial(cur)? {
                            Some(r) if r != cur => brep.edgeuse_face(r)?,
                            _ => None,
                        };
                        if beyond.is_some_and(|f| !executive.is_collapsed_face(f)) {
                            rails.push(cur);
                        }
                    }
                    cur = brep
                        .edgeuse_ccw(cur)?
                        .ok_or(dangling("edge use without CCW"))?;
                }
                match rails.as_slice() {
                    [rail] => Some(*rail),
                    _ => None,
                }
            }
        } else {
            let Some(from) = from else {
                return Ok(None);
            };
            // the end edge's vertex away from `from` (by position: `from` may be a
            // vertex of the rail beside it)
            let end_edge = brep
                .edgeuse_edge(edgeuse)?
                .ok_or(dangling("edge use without edge"))?;
            let v0 = brep
                .edge_vertex(end_edge)?
                .ok_or(dangling("edge without vertex"))?;
            let v1 = brep
                .edge_other_vertex(end_edge, v0)?
                .ok_or(dangling("edge without other vertex"))?;
            let from_point = brep.vertex_point(from)?;
            let far = if brep.vertex_point(v0)?.distance(from_point)
                > brep.vertex_point(v1)?.distance(from_point)
            {
                v0
            } else {
                v1
            };
            let sides = [
                brep.edgeuse_cw(edgeuse)?
                    .ok_or(dangling("edge use without CW"))?,
                brep.edgeuse_ccw(edgeuse)?
                    .ok_or(dangling("edge use without CCW"))?,
            ];
            let mut found = None;
            for side in sides {
                if side == edgeuse {
                    continue;
                }
                let side_edge = brep
                    .edgeuse_edge(side)?
                    .ok_or(dangling("edge use without edge"))?;
                let s0 = brep.edge_vertex(side_edge)?;
                let s1 = match s0 {
                    Some(s0) => brep.edge_other_vertex(side_edge, s0)?,
                    None => None,
                };
                if s0 == Some(far) || s1 == Some(far) {
                    found = Some(side);
                    break;
                }
            }
            found
        };
        let Some(next) = next else {
            return Ok(None);
        };
        let Some(across) = brep.edgeuse_radial(next)? else {
            return Ok(None);
        };
        if across == next {
            return Ok(None);
        }
        match brep.edgeuse_face(across)? {
            Some(face) if executive.is_collapsed_face(face) => Ok(None),
            _ => Ok(Some(across)),
        }
    }

    /// `GlobalPointSolve(interval, op, point, tol, target, NULL, requested, solutions)`
    /// of the curve behind `curve` over its natural interval.
    fn point_solve<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        curve: O,
        op: SolverOperation,
        point: Point3,
        dist_tol: f64,
        target_distance: Option<f64>,
        requested: SolutionRequested,
    ) -> Result<SolutionArray<O>> {
        let c = curve_of(brep, curve)?;
        c.global_point_solve(
            k,
            &c.natural_interval(),
            op,
            point,
            dist_tol,
            requested,
            &GlobalPointSolveOptions {
                target_distance,
                opt_vectors: None,
                handle: Some(curve),
                analytic_handle: None,
                zone_tol_3d: None,
            },
        )
    }

    /// `ExtendTrimEdges(ctx, exec, pEdgeuse, pOtherEdgeuse, pOffsetEdgeuse,
    /// pOtherOffsetEdgeuse, eMarkType)`: extends or trims a lamina or tangent edge of
    /// the offset. The more iso-parametric of the edge use's and its radial's UV trim
    /// curves (the radial's only with an other offset edge use) is extended ten lengths
    /// each way, trimmed to the extended offset surface's domain and lifted to 3D; on a
    /// non-lamina edge that curve is dropped onto the other extended surface for the
    /// second UV curve (the piece closest to the other UV curve's midpoint, or a copy
    /// of the original UV curve when the drop fails; not upstream, #17514: with both edge
    /// uses on one surface and their UV curves a period apart, the extended UV curve moved
    /// onto the other use's side, `same_surface_twin`). `TrimExtendedEdge` finds the trim
    /// interval; the three curves are trimmed to it and become the offset edge uses'
    /// geometry (`ReplaceEdgeCurves`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when no trim interval is found or the second UV curve is missing;
    /// [`OffsetFailure::ExtendedCurveOffDomain`] (`SM_ERR`, not upstream, #21743) when
    /// the kept piece of the extended UV curve lies outside the extended surface's domain;
    /// `SER` of the geometry calls (`GetCreateExtendedSurface` included);
    /// [`SolidError::Unported`] for the callees of `TrimExtendedEdge` /
    /// `ReplaceEdgeCurves`;
    /// [`SolidError::InvalidInput`] for null objects upstream dereferences.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn extend_trim_edges<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuse: O,
        other_edgeuse: Option<O>,
        offset_edgeuse: Option<O>,
        other_offset_edgeuse: Option<O>,
        mark: MarkType,
    ) -> Result<()> {
        // locals
        let mut uv_curve = brep
            .edgeuse_uv_trim_curve(edgeuse)?
            .ok_or(dangling("edge use without UV trim curve"))?;
        let mut other_uv_curve: Option<O> = None;
        let mut use_rad_uv = false;
        let mut other_mid = Point3::new(0.0, 0.0, 0.0);
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;

        // (not upstream, solidcraft#39735: a parted edge's offset on each of its two faces runs
        // on its own, as a lamina edge's does)
        let alone = brep.edge_is_lamina(edge)? || executive.is_parted(edge);

        // Let's first decide if edgeuse or radial UVTrimCurve is optimal TrimCurve to take.
        // We like ISO curves the best.

        let mut shifted_rail_tolerance = None;
        // when Edgeuse is not lamina - pick the best UVTrimCurve on Edgeuse and RadialEdgeuse
        if !alone {
            let radial = brep
                .edgeuse_radial(edgeuse)?
                .ok_or(dangling("edge use without radial"))?;
            let uv_rad = brep
                .edgeuse_uv_trim_curve(radial)?
                .ok_or(dangling("radial edge use without UV trim curve"))?;

            // Edgeuse and RadialEdgeuse UVCurve bounding boxes and sizes (virtual calls:
            // a UV line's box is its segment's, not clamped to the natural interval)
            let uv = curve_of(brep, uv_curve)?;
            let uv_ivl = uv.natural_interval();
            let req = BoundingBoxRequest {
                normal: true,
                ..BoundingBoxRequest::default()
            };
            let uv_bbox = uv
                .calculate_bounding_box(k, &uv_ivl, req, true)?
                .normal
                .ok_or(dangling("no box"))?;
            // (upstream passes the edge use curve's interval to the radial's box too)
            let uv_rad_bbox = curve_of(brep, uv_rad)?
                .calculate_bounding_box(k, &uv_ivl, req, true)?
                .normal
                .ok_or(dangling("no box"))?;
            let uv_size = uv_bbox.size();
            let uv_rad_size = uv_rad_bbox.size();

            let min_uv = min2(uv_size.x, uv_size.y);
            let min_rad_uv = min2(uv_rad_size.x, uv_rad_size.y);

            // let pUVCurve be the Edgeuse or RadialEdgeuse curve that's the most isoparameter like.
            // But: if we use the radial uv curve, then we have to have pOtherOffsetEdgeuse,
            // otherwise pExtSurf will not get created (see below). [B473]
            let shifted_rail = if executive.refines_thread_corners() {
                Self::shifted_thread_rail_uses_radial(
                    brep,
                    edge,
                    [edgeuse, radial],
                    [offset_edgeuse, other_offset_edgeuse],
                )?
            } else {
                None
            };
            let default_radial = min_rad_uv < min_uv - EFF_ZERO && other_offset_edgeuse.is_some();
            if shifted_rail.is_some() {
                shifted_rail_tolerance = Some(brep.brep_tolerance(edge)?);
            }
            if shifted_rail.unwrap_or(default_radial) {
                other_uv_curve = Some(uv_curve);
                uv_curve = uv_rad;
                use_rad_uv = true;
            } else {
                other_uv_curve = Some(uv_rad);
            }
            // refresh locals
            let other = other_uv_curve.ok_or(dangling("other UV curve"))?;
            let orig_ivl = curve_of(brep, other)?.natural_interval();
            other_mid = curve_of(brep, other)?.evaluate_point(k, orig_ivl.evaluate(0.5))?;
        } // end edgeuse is not lamina check

        // Create a greatly extended curve and trim it to the bounding box of the extended surface.
        let uv_bs = b_spline_of(brep, uv_curve)?
            .ok_or(dangling("UV trim curve is not a B-spline curve"))?;
        let ivl = uv_bs.natural_interval();
        let new_min = ivl.min() - 10.0 * ivl.length();
        let new_max = ivl.max() + 10.0 * ivl.length();
        let precise_extension = true; // Otherwise it adds another length of sIvl.

        // pCurveExtended = Extend the UVCurve to the NewMin parameter value (a null
        // extension, of a zero-length interval, is dereferenced upstream)
        let curve_extended = uv_bs
            .create_extended_curve(new_min, ContinuityType::G1G2, precise_extension)?
            .ok_or(dangling("null extended curve"))?;

        // pUVCurveExtended = ReExtend the Extended Curve to the NewMax parameter value
        let mut uv_curve_extended = curve_extended
            .create_extended_curve(new_max, ContinuityType::G1G2, precise_extension)?
            .ok_or(dangling("null extended curve"))?;

        // Clean up extended curve pUVCurveExtended
        let mut ext_ivl = uv_curve_extended.natural_interval();
        uv_curve_extended.remove_extra_knots(EFF_ZERO_SQRT / 100.0)?;

        // locals for surface extension
        let mut ext_surf: Option<(O, Extent2d)> = None;
        let mut other_ext_surf: Option<(O, Extent2d)> = None;

        // when using the Edgeuse UVTrimCurve (else branch) or the RadialEdgeuse UVTrimCurve
        if use_rad_uv {
            // when using the RadialEdgeuse UVTrimCurve
            if let Some(off) = offset_edgeuse {
                let off_face = brep
                    .edgeuse_face(off)?
                    .ok_or(dangling("edge use without face"))?;
                let surf = brep
                    .face_surface(off_face)?
                    .ok_or(dangling("face without surface"))?;
                other_ext_surf = Some(executive.get_create_extended_surface(k, brep, surf)?);
            }
            if let Some(other_off) = other_offset_edgeuse {
                let face2 = brep
                    .edgeuse_face(other_off)?
                    .ok_or(dangling("edge use without face"))?;
                let surf2 = brep
                    .face_surface(face2)?
                    .ok_or(dangling("face without surface"))?;
                ext_surf = Some(executive.get_create_extended_surface(k, brep, surf2)?);
            }
        } else {
            // extend the surface (pOffsetEdgeuse is dereferenced: null is undefined)
            let off_face = brep
                .edgeuse_face(offset_edgeuse.ok_or(dangling("null offset edge use"))?)?
                .ok_or(dangling("edge use without face"))?;
            let surf = brep
                .face_surface(off_face)?
                .ok_or(dangling("face without surface"))?;
            ext_surf = Some(executive.get_create_extended_surface(k, brep, surf)?);

            if !alone {
                if let Some(other_off) = other_offset_edgeuse {
                    let face2 = brep
                        .edgeuse_face(other_off)?
                        .ok_or(dangling("edge use without face"))?;
                    let surf2 = brep
                        .face_surface(face2)?
                        .ok_or(dangling("face without surface"))?;
                    other_ext_surf = Some(executive.get_create_extended_surface(k, brep, surf2)?);
                }
            }
        }

        // Trim extended UVTrimCurve to pExtDomain
        let (ext_surf_h, ext_domain) = ext_surf.ok_or(dangling("no extended surface"))?;
        let ext_curve = Curve::from(uv_curve_extended);
        let trim_extended = crate::surface::surface::p1::find_uv_curve_ivl_in_domain::<O>(
            k,
            &ext_curve,
            &ext_ivl,
            ivl.evaluate(0.5),
            &ext_domain,
        )?;
        // Not upstream (#21743): the piece holds the original curve's midpoint and runs
        // between two crossings of the domain's boundary (or to the curve's ends), so it lies
        // wholly inside the domain or wholly outside it, as that midpoint does (a piece just
        // outside, its midpoint within the tolerance below, is still wholly outside: the
        // whole kept piece is checked after the trim, `uv_piece_in_domain`). Outside, the
        // UV curve is not in the extended surface's parameters (an edge use whose curve is
        // on another surface): the surface clamps there, and the lift would run along its
        // boundary, not over the curve. No piece of the curve is on the extended surface, so
        // there is nothing to extend the edge along. "Inside" allows the kernel's UV point
        // tolerance (`EFF_ZERO_SQRT * (1 + |uv|)`, `MapEdgeuses`' UV tolerance): it covers the
        // knot removal above (`EFF_ZERO_SQRT / 100`) and the fitting noise of a trim that runs
        // along the domain's boundary (a seam's), where the clamp moves the lift by no more.
        let mid_uv = ext_curve.evaluate_point(k, ivl.evaluate(0.5))?;
        let (inside, outside) = ext_domain.contains_point_dist(
            Point2::new(mid_uv.x, mid_uv.y),
            EFF_ZERO_SQRT * (1.0 + mid_uv.max_dimension()),
        );
        if !inside {
            let edge = match brep.topology_entity(edge) {
                Some((_, EntityRef::Edge(e))) => Some(e),
                _ => None,
            };
            return Err(failed(
                OP_EXTEND,
                OffsetFailure::ExtendedCurveOffDomain { edge, outside },
            ));
        }
        let CurveKind::BSpline(mut uv_curve_extended) = ext_curve.into_kind() else {
            return Err(dangling("extended curve kind"));
        };
        let mut trim_extended = trim_extended;
        uv_curve_extended.trim(k, &mut trim_extended, TrimMode::Notify)?; // may snap sIvl by tol to existing knots

        // Not upstream (#21743): the midpoint test above settles a piece that is clearly
        // outside, but a midpoint within the tolerance does not bound the rest of the
        // piece: one that stays just outside the boundary, never crossing it, has no
        // crossing to cut it, and its ends can lie far outside. The kept piece, as it will
        // be lifted, must lie inside the domain at every point, within the same
        // tolerance ([`uv_piece_in_domain`]). One that does not is refused as above; an
        // undecided one (within its bounds) is lifted, as before.
        if let PieceInDomain::Outside(outside) =
            uv_piece_in_domain(&uv_curve_extended, &ext_domain)?
        {
            let edge = match brep.topology_entity(edge) {
                Some((_, EntityRef::Edge(e))) => Some(e),
                _ => None,
            };
            return Err(failed(
                OP_EXTEND,
                OffsetFailure::ExtendedCurveOffDomain { edge, outside },
            ));
        }

        // refresh sExtIvl to trimmed Ivl
        ext_ivl = uv_curve_extended.natural_interval();

        // Set pLiftedCurve = pUVCurveExtended projected through pExtSurf.
        // Match `uv_curve_extended`'s parameterisation so the lifted 3D curve and the UV trim
        // curve stay paired within tolerance at equal parameters (needed both when trimming at
        // UV-space tangent intersections and when trimming both curves to `common_trim_interval`).
        let edge_tol = brep.edge_tolerance(edge)?;
        let ext_surface = surface_of(brep, ext_surf_h)?.clone_for_evaluation()?;
        // Not upstream (#33282): the fit broken at the edge's own ends, where the extension
        // starts and where an edge that ends on its face's side runs onto the surface's
        // extension: a span across either was fitted only to the fit's shortest span, up to
        // 1.2e-4 mm off there, and its end missed the vertex's offset.
        let lifted = ext_surface
            .lift_curve_matching_parameterization_breaking_at(
                k,
                &ext_domain,
                &Curve::from(uv_curve_extended.clone()),
                &ext_ivl,
                thread_corner::rail_lift_tolerance(edge_tol, shifted_rail_tolerance),
                false,
                &[ivl.min(), ivl.max()],
            )?
            .curve;
        let lifted_curve = lifted;

        // When the Edgeuse is not lamina - build the 2nd UVTrimCurve on the other Surface
        let mut uv_curve_extended_h: Option<O> = None;
        // pOtherUVCurve: the edge use's or radial's own UV trim curve until the drop below
        // replaces it (cpp:1452/1458); without an other extended surface it reaches
        // TrimExtendedEdge and is trimmed in place (cpp:1694)
        let mut other_uv_h: Option<O> = other_uv_curve;
        // (not upstream, #24961: whether the second UV curve is a stand-in, where the two offset
        // edges meet at their ends)
        let mut extended: Option<bool> = None;
        if let Some((other_ext_h, other_ext_domain)) = other_ext_surf {
            // Not upstream (#17514): both edge uses on one surface (a seam, the other side
            // of a closed face's period) take the lifted curve back on that surface. Where
            // the step between the two edge uses' own UV curves (a whole period across a
            // seam) carries the first onto the same points of the surface, within the
            // edge's tolerance (`same_surface_twin`), the second UV curve is the extended
            // UV curve itself moved by that step: the same parameters, exactly. Dropping
            // the lifted curve instead gives a piece on each side of the seam, and a piece
            // cut short (a tube's extension turning past a whole turn) left the trim
            // interval outside it. Two UV curves that do not run over one edge (a step
            // that is not a period) are dropped as upstream does.
            let twin = if other_ext_h == ext_surf_h {
                let other = other_uv_curve.ok_or(dangling("null other UV curve"))?;
                same_surface_twin(
                    &uv_curve_extended,
                    curve_of(brep, uv_curve)?,
                    curve_of(brep, other)?,
                    &ext_surface,
                    edge_tol,
                    k,
                )?
            } else {
                None
            };
            let candidate_h = if let Some(twin) = twin {
                store_curve(brep, twin)?
            } else {
                // (pOffsetEdgeuse->GetEdge()->GetTolerance(): null is undefined)
                let off_edge = brep
                    .edgeuse_edge(offset_edgeuse.ok_or(dangling("null offset edge use"))?)?
                    .ok_or(dangling("edge use without edge"))?;
                let off_tol = brep.edge_tolerance(off_edge)?;

                // Drop Lifted Curve onto other extended surface to make 2nd UVTrimCurve
                // (the drop's trace gets the surface's cache, `smsurf_GetSurfaceCache`: the
                // face's trimmed cache when a face owns the extended surface)
                let other_ext = surface_of(brep, other_ext_h)?.clone_for_evaluation()?;
                let mut face_cache = if other_ext.face()?.is_some() {
                    Some(brep.prepare_surface_solve_cache(k, &other_ext, Some(other_ext_h))?)
                } else {
                    None
                };
                let dropped = other_ext.drop_and_trim_curve_in::<O, O>(
                    k,
                    face_cache.as_mut(),
                    &other_ext_domain,
                    &lifted_curve,
                    &lifted_curve.natural_interval(),
                    off_tol / 3.0,
                    true,
                    true,
                    None,
                )?;
                // Not upstream (WR-530, #402; the fork's tangency-labs/smlib@23c5b0a): the edge is
                // lifted onto one face's new surface and dropped onto the other's. Faces offset
                // alike stay tangent, so the drop lands on the edge; when only one of them got a
                // new surface (a local operation moving a face beside a blend, or one piece of a
                // split face), the drop crosses the gap between them and the faces no longer
                // meet there
                if executive.is_local_operation() {
                    let meet_tol = 10.0 * smos_max(off_tol, self.this_approx_tol_3d());
                    let max_drop_to_surf = dropped.max_drop_to_surf;
                    if drop_is_loose(max_drop_to_surf, meet_tol) {
                        // the edge of the input, named for the refusal where the handle names
                        // one (error context only)
                        let edge = match brep.topology_entity(edge) {
                            Some((_, EntityRef::Edge(e))) => Some(e),
                            _ => None,
                        };
                        let reason = OffsetFailure::LooseTangentEdge {
                            edge,
                            max_drop_to_surf,
                            meet_tol,
                        };
                        return Err(Failure::new(OP_EXTEND, reason).into_error());
                    }
                }
                // Not upstream (#24961): where the two offset edges part at a vertex, only an edge
                // raised to the second UV curve's own distance spans the gap there. Where they
                // meet, the edge's middle is on both faces, and only a dropped piece that holds it
                // is the edge's trim: the trace stops where the curve leaves the surface it started
                // on, so a lifted curve along that surface's side can end a piece before the edge
                // begins.
                let mut uv_curves = dropped.uv_curves;
                let other = other_uv_curve.ok_or(dangling("null other UV curve"))?;
                if offset_edges_meet(
                    k,
                    &ext_surface,
                    curve_of(brep, uv_curve)?,
                    &other_ext,
                    curve_of(brep, other)?,
                    edge_tol,
                )? {
                    if let Some(middle) = lifted_parameter_at(
                        k,
                        &lifted_curve,
                        &ext_surface,
                        &Curve::from(uv_curve_extended.clone()),
                        ivl.evaluate(0.5),
                        edge_tol,
                    )? {
                        uv_curves.retain(|piece| {
                            let over = piece.natural_interval();
                            over.min() <= middle && middle <= over.max()
                        });
                    }
                    extended = Some(uv_curves.is_empty());
                }
                let mut closest_idx = 0usize;

                // the candidate for the 2nd UVTrimCurve
                if uv_curves.is_empty() {
                    // LiftedCurve failed to Drop to OtherExtSurf - Unable to do dropping - just use
                    // original UV and copy it (the status of the copy is ignored)
                    // (`pOtherUVCurve->Copy(crContext, pOtherUVCurve)` on an
                    // `SmBSplineCurve*` binds the non-virtual `SmBSplineCurve*&` overload:
                    // a plain B-spline copy, a line's analytic data is dropped)
                    let copy = b_spline_overload_copy(curve_of(brep, other)?)?;
                    store_curve(brep, copy)?
                } else {
                    // When Lifted Curve dropped to OtherExtSurf

                    // When LiftedCurve dropped in more than 1 piece to OtherExtSurf
                    if uv_curves.len() > 1 {
                        // Find the UVTrimCurve closest to the original - assume curve dropped to a seam
                        let mut min_dist = BIG_DOUBLE;
                        for (j, test) in uv_curves.iter().enumerate() {
                            let tc = test.clone();
                            let sols2: SolutionArray<O> = tc.global_point_solve(
                                k,
                                &tc.natural_interval(),
                                SolverOperation::Minimize,
                                other_mid,
                                EFF_ZERO_SQRT,
                                SolutionRequested::Single,
                                &GlobalPointSolveOptions::default(),
                            )?;
                            let sol2 = sols2
                                .get(0)
                                .ok_or(dangling("point solve without solution"))?;

                            // save the UVTrimCurve with the shortest drop
                            if sol2.start.solution_value < min_dist {
                                closest_idx = j;
                                min_dist = sol2.start.solution_value;
                            }
                        } // end iter every DropCurve candidate - looking for best to use
                    } // end LiftedCurve dropped in more than 1 piece check

                    // Set pOtherUVCurve to best LiftedCurve dropped to OtherExtSurf UVTrimCurve
                    let best = uv_curves
                        .get(closest_idx)
                        .ok_or(dangling("drop curve index"))?
                        .clone();
                    store_curve(brep, best)?
                } // end LiftedCurve failed to drop to OtherExtSurf branch
            };

            // When using the RadialEdgeuse - swap the extended UVTrimCurves
            if use_rad_uv {
                // Swap them back
                other_uv_h = Some(store_curve(brep, Curve::from(uv_curve_extended.clone()))?);
                uv_curve_extended_h = Some(candidate_h);
            } else {
                other_uv_h = Some(candidate_h);
            }
        } // end pOtherExtSurf existence check - working with a nonLamina edge (assumes manifold edge)

        // the extended UV curve as a handle when it was not swapped in above
        let uv_curve_extended_h = match uv_curve_extended_h {
            Some(h) => h,
            None => store_curve(brep, Curve::from(uv_curve_extended.clone()))?,
        };

        // Now that we have created one or two UV curves and a 3D curve find trimming
        // interval and if we find a good one replace the geometry.
        let lifted_h = store_curve(brep, lifted_curve.clone())?;
        let trimmed = self.trim_extended_edge_ends(
            k,
            brep,
            executive,
            edgeuse,
            other_edgeuse,
            lifted_h,
            Some(uv_curve_extended_h),
            other_uv_h,
            Some(ivl),
            None,
            mark,
        )?;

        // when TrimExtendedEdge() call worked
        let Some(TrimmedEdge {
            interval: trim_ivl,
            inverted,
            unreached,
            periodic_ends,
            dropped_vertices,
            ..
        }) = trimmed.filter(|t| !t.across_seam)
        else {
            // TrimExtendedEdge() call did not work: a search that found no cut
            return Err(failed(OP_EXTEND, OffsetFailure::ExtendedEdgeUntrimmed));
        };

        // Trim the curves to the common interval so the 3D curve and its UV curves end together
        let c_lifted = curve_of(brep, lifted_h)?;
        let c_uv = curve_of(brep, uv_curve_extended_h)?;
        let mut curves_to_trim = vec![c_lifted, c_uv];
        if let Some(other) = other_uv_h {
            curves_to_trim.push(curve_of(brep, other)?);
        }
        let ti = crate::surface::surface::exact_pieces::common_trim_interval(
            k,
            &curves_to_trim,
            trim_ivl,
            OP_EXTEND,
        )?;
        let mut handles = vec![lifted_h, uv_curve_extended_h];
        if let Some(other) = other_uv_h {
            handles.push(other);
        }
        for h in handles {
            let c = brep
                .curve_mut(h)
                .ok_or(dangling("curve handle cannot be resolved"))?;
            crate::surface::surface::exact_pieces::trim_unsnapped(k, c, ti, OP_EXTEND)?;
        }

        let lifted_copy = curve_of(brep, lifted_h)?.copy(k)?;
        let lifted_copy_h = store_curve(brep, lifted_copy)?;
        // (the second UV curve is this edge use's with `use_rad_uv`: swapped above)

        // change the pOffsetEdgeuse geometry (ReplaceEdgeCurves dereferences it: null is
        // undefined)
        let r = Self::replace_edge_curves_oriented(
            k,
            brep,
            offset_edgeuse.ok_or(dangling("null offset edge use"))?,
            Some(lifted_h),
            Some(uv_curve_extended_h),
            None,
            inverted,
            extended.filter(|_| use_rad_uv),
        );
        // (the rbDelete* flags only free the candidates upstream)
        r?;
        if inverted {
            for off in [offset_edgeuse, other_offset_edgeuse].into_iter().flatten() {
                if let Some(face) = brep.edgeuse_face(off)? {
                    executive.note_inverted_face(face);
                }
            }
        }

        // when appropriate - change the pOtherOffsetEdgeuse geometry
        if let Some(other_off) = other_offset_edgeuse {
            // Not Lamina
            // (only a lamina edge, which has no other side, has no second UV curve)
            let Some(other) = other_uv_h else {
                return Err(failed(OP_EXTEND, OffsetFailure::LaminaEdgeOtherSide));
            };
            // GWC:BUG?? These two Edgeuses point to the same edge - these two calls should
            //           have the same 3DCurve
            Self::replace_edge_curves_oriented(
                k,
                brep,
                other_off,
                Some(lifted_copy_h),
                Some(other),
                None,
                inverted,
                extended.filter(|_| !use_rad_uv),
            )?;
        } // end pOtherOffsetEdgeuse existence check

        executive.note_mated_edgeuse(edgeuse)?;
        if let Some(other) = other_edgeuse {
            executive.note_mated_edgeuse(other)?;
        }
        if unreached {
            executive.note_unreached_edgeuse(edgeuse);
            if let Some(other) = other_edgeuse {
                executive.note_unreached_edgeuse(other);
            }
        }
        for v in dropped_vertices {
            executive.note_dropped_end(edgeuse, v);
        }
        for event in periodic_ends {
            executive.note_periodic_boundary_end(event)?;
        }

        // all done
        Ok(())
    }

    /// (solidcore#3710) Of two edge uses whose faces' supports were two cylinders on parallel
    /// axes touching along the edge and whose new supports cross, the use of the face a local
    /// operation keeps on its support, where the two new meeting rulings are proved to lie one
    /// on each side of the edge ([`reach::cylinders_cross_apart`]): the cut on that face's
    /// side, so the kept round is not continued past its old edge, and the moved one runs on
    /// past its own to meet it. `None` where neither or both faces moved, nothing is proved, or
    /// a step of the proof fails (the mate is then refused with its reason), but for a
    /// cancelled or unported call.
    ///
    /// [`reach::cylinders_cross_apart`]: super::offset_executive::reach::cylinders_cross_apart
    fn kept_cylinder_use<O: ClassObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edge: O,
        uses: [O; 2],
        after: [O; 2],
    ) -> Result<Option<O>> {
        let mut proof = || -> Result<Option<O>> {
            let [first, second] = uses;
            let faces = [brep.edgeuse_face(first)?, brep.edgeuse_face(second)?];
            let [Some(first_face), Some(second_face)] = faces else {
                return Ok(None);
            };
            let kept = match (
                executive.moves_face_surface(first_face),
                executive.moves_face_surface(second_face),
            ) {
                (false, true) => first,
                (true, false) => second,
                _ => return Ok(None),
            };
            let (Some(first_before), Some(second_before)) = (
                brep.face_surface(first_face)?,
                brep.face_surface(second_face)?,
            ) else {
                return Ok(None);
            };
            let at = edgeuse_normalized_evaluate(k, brep, first, 0.5, false, false, true)?;
            let across = brep.edgeuse_middle_binormal(k, kept)?;
            let tolerance = brep.edge_tolerance(edge)?.max(brep.brep_tolerance(edge)?);
            let apart = super::offset_executive::reach::cylinders_cross_apart(
                k,
                [
                    surface_of(brep, first_before)?,
                    surface_of(brep, second_before)?,
                ],
                [surface_of(brep, after[0])?, surface_of(brep, after[1])?],
                at,
                across,
                tolerance,
            )?;
            Ok(apart.then_some(kept))
        };
        match proof() {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
            found => found,
        }
    }

    /// `MateEdges(ctx, exec, pEdgeuse, pOtherEdgeuse, pOffsetEdgeuse,
    /// pOtherOffsetEdgeuse, eMarkType)`: mates two offset edge uses by extending their
    /// faces' surfaces and intersecting them (at a quarter of the B-rep tolerance, 20
    /// degrees, using the surface edges); of the non-degenerate intersection curves
    /// that `TrimExtendedEdge` can trim and along which the new surfaces cross the way the
    /// edge's faces do ([`crosses_the_other_way`], not upstream), the one whose trimmed
    /// midpoint is closest to the original edge use's midpoint (the only one, when alone) is
    /// trimmed with its UV curves and becomes the geometry of both offset edge uses
    /// (`ReplaceEdgeCurves`, oriented by the original edge uses). Not upstream: at an edge
    /// whose faces were tangent in the input and whose new surfaces, a plane and a curved
    /// surface, cross in a local operation (`OffsetExecutive::crosses_at`), only the curves
    /// on the curved face's side of the edge are candidates; where they are two cylinders on
    /// parallel axes, one of them moved, those on the kept face's side
    /// ([`Self::kept_cylinder_use`]).
    /// A disappearing periodic seam instead requires the unique branch incident
    /// to its already mated opposite boundary; midpoint distance does not select it.
    ///
    /// Not upstream (WR-495, the SolidCraft fork's tangency-labs/smlib@fddc366 and
    /// @98ab1b0): each marched intersection
    /// piece that lies on an exact line or conic of analytic copies of the two face
    /// surfaces is first replaced by that curve, with UV curves dropped from it.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a null edge use or a missing UV curve; `SM_ERR`
    /// [`OffsetFailure::TangentBranchUncertified`] where tangent curved neighbours now cross
    /// without a proof of the retained intersection branch or a unique physical circle, or
    /// where the only curves that can be trimmed stop at a node short of the edge's end
    /// ([`Self::stops_where_another_goes_on`]) or bend the other way than the edge
    /// ([`bends_the_other_way`]);
    /// [`OffsetFailure::FacesApart`] where a local operation's new surfaces meet only along curves
    /// they cross the other way in, or that end only at other corners;
    /// [`OffsetFailure::PeriodicBranchAmbiguous`] where multiple SSI branches claim
    /// the same periodic boundary event;
    /// when no intersection curve can be trimmed ([`OffsetFailure::TangentEndOffCurve`]
    /// where a curve was refused for it); `SER` of the geometry calls
    /// (`GetCreateExtendedSurface` included); [`SolidError::Unported`] for the callees
    /// of `TrimExtendedEdge` / `ReplaceEdgeCurves`.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn mate_edges<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        edgeuse: Option<O>,
        other_edgeuse: Option<O>,
        offset_edgeuse: Option<O>,
        other_offset_edgeuse: Option<O>,
        mark: MarkType,
    ) -> Result<()> {
        // These can't be Null (the caller's arguments: `edgeuse_offset` mates no edge without
        // them, and the executive passes all four):
        let missing = || failed(OP_MATE, OffsetFailure::EdgeuseNotGiven);
        let edgeuse = edgeuse.ok_or_else(missing)?;
        let other_edgeuse = other_edgeuse.ok_or_else(missing)?;
        let offset_edgeuse = offset_edgeuse.ok_or_else(missing)?;
        let other_offset_edgeuse = other_offset_edgeuse.ok_or_else(missing)?;
        let _ = executive.take_periodic_pending();

        // Extend Surfaces of faces connected to current edge.
        let face1 = brep
            .edgeuse_face(offset_edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let surf1 = brep
            .face_surface(face1)?
            .ok_or(dangling("face without surface"))?;
        let face2 = brep
            .edgeuse_face(other_offset_edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let surf2 = brep
            .face_surface(face2)?
            .ok_or(dangling("face without surface"))?;
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        // Not upstream: where faces tangent in the input cross in a local operation
        // (`OffsetExecutive::crosses_at`), the plane cuts the curved surface on both sides of
        // the old edge, about as far on each (`√(2 r δ)` for a round of radius `r` moved
        // `δ`), so the nearest midpoint decides nothing. The edge is the cut on the curved
        // face's own side, where the plane is extended past its edge; the other lies on the
        // curved surface's continuation past its old tangent line.
        //
        // Not upstream (solidcraft#13704): where a shell's wall offset crosses the open
        // face it was tangent to, the edge is the cut on the open face's own side of the
        // old edge, certified to exist there (`reach::opening_crossing`); a cut on the
        // other side lies on the open face's continuation, inside the wall's own offset.
        // Also applies where a plane meets a curved face at a zero-thickness knife-edge
        // tangency (`edgeuse_is_coincident_tangent_sector`, solidcraft#32413): moving the
        // plane into the curved face again produces two symmetric cuts on opposite sides of
        // the old edge, and only the cut on the curved face's binormal side lies on the face.
        let crossing_tangent = executive.crosses_at(edgeuse)
            && (brep.edgeuse_is_tangent_sector(k, edgeuse, self.tangency_tol_degrees())?
                || brep.edgeuse_is_coincident_tangent_sector(
                    k,
                    edgeuse,
                    self.tangency_tol_degrees(),
                )?);
        let open_use = if crossing_tangent {
            let shell_faces = executive.shell_faces();
            let mut open_use = None;
            for u in [edgeuse, other_edgeuse] {
                if brep
                    .edgeuse_face(u)?
                    .is_some_and(|f| contains(&shell_faces, &f))
                {
                    open_use = Some(u);
                }
            }
            open_use
        } else {
            None
        };
        let curved_use = if open_use.is_some() {
            open_use
        } else if crossing_tangent {
            let plane = |h: O| -> Result<bool> {
                Ok(matches!(surface_of(brep, h)?.kind(), SurfaceKind::Plane(_)))
            };
            match (plane(surf1)?, plane(surf2)?) {
                (true, false) => Some(other_edgeuse),
                (false, true) => Some(edgeuse),
                (false, false)
                    if unique_cone_meeting(
                        k,
                        surface_of(brep, surf1)?,
                        surface_of(brep, surf2)?,
                    )? =>
                {
                    None
                }
                // (solidcore#3480) a sphere and a cylinder on one axis line meet on two
                // circles, one on each side of their old tangent one: the cut on the
                // sphere's side, where the cylinder runs on along its rulings past its edge,
                // as a plane does beside a curved face
                (false, false) => match sphere_beside_cylinder(
                    k,
                    surface_of(brep, surf1)?,
                    surface_of(brep, surf2)?,
                )? {
                    Some(true) => Some(edgeuse),
                    Some(false) => Some(other_edgeuse),
                    // (solidcore#3710) two cylinders on parallel axes, as two rounds
                    // tangent across an S-bend, one of them moved: the cut on the kept
                    // face's side
                    None => match Self::kept_cylinder_use(
                        k,
                        brep,
                        executive,
                        edge,
                        [edgeuse, other_edgeuse],
                        [surf1, surf2],
                    )? {
                        Some(kept) => Some(kept),
                        // The nearest circle can lie on a curved face's continuation past
                        // the old edge. Unlike a plane/curved pair, neither face supplies
                        // the existing one-sided construction; distance proves no branch.
                        None => {
                            return Err(Failure::new(
                                OP_MATE,
                                OffsetFailure::TangentBranchUncertified,
                            )
                            .into_error())
                        }
                    },
                },
                (true, true) => None,
            }
        } else {
            None
        };
        let curved_side = match curved_use {
            Some(curved) => Some((
                edgeuse_normalized_evaluate(k, brep, edgeuse, 0.5, false, false, true)?,
                brep.edgeuse_middle_binormal(k, curved)?,
            )),
            None => None,
        };

        // (solidcraft#38166) the same side for the ends' cuts, where one direction across the
        // edge holds along all of it
        let straight_side = match (curved_side, brep.edge_curve(edge)?) {
            (Some(side), Some(curve)) => curve_of(brep, curve)?
                .is_linear(k, brep.edge_tolerance(edge)?, false)?
                .linear
                .then_some(side),
            _ => None,
        };

        let (ext_surface1, domain1) = executive.get_create_extended_surface(k, brep, surf1)?;
        let (ext_surface2, domain2) = executive.get_create_extended_surface(k, brep, surf2)?;

        // locals for surf/surf intersection
        let ssi_tol = brep.brep_tolerance(edge)? / 4.0;
        let mut march_tol = ssi_tol;
        // Not upstream (solidcraft#34749): at a corner worked out before the mating the two
        // surfaces cross at a fraction of a degree, so a curve within the tolerance of both can
        // lie many times that beside their intersection, and end off the corner
        let vertices = [
            brep.edgeuse_vertex(edgeuse)?,
            match brep.edgeuse_mate(edgeuse)? {
                Some(mate) => brep.edgeuse_vertex(mate)?,
                None => None,
            },
        ];
        if vertices
            .into_iter()
            .flatten()
            .any(|v| executive.known_corner(v).is_some())
        {
            march_tol = ssi_tol / KNOWN_CORNER_MARCH;
        }
        if executive.refines_thread_corners() {
            let supports = [surface_of(brep, surf1)?, surface_of(brep, surf2)?];
            if supports.iter().any(|surface| {
                surface
                    .kept_sweep()
                    .is_some_and(|sweep| sweep.normal_offset_source().is_some())
            }) {
                // The trim at a cap or a round may lie on a shallow intersection.
                // Leave enough of the edge's tolerance for closing the end of the trim.
                if supports
                    .iter()
                    .any(|surface| matches!(surface.kind(), SurfaceKind::Plane(_)))
                {
                    march_tol = ssi_tol / 64.0;
                } else if supports.iter().filter_map(|s| s.procedural_blend()).any(|blend| {
                    use crate::surface::procedural_blend::{exact::ExactClass, BlendRef};
                    executive.refines_rounded_thread_corners()
                        || matches!(blend, BlendRef::Exact { round, .. } if round.class() == ExactClass::Circle)
                }) {
                    // A circular round also meets the land and flank on an unsplit chart.
                    // Leave room for all three edge ends to share the tangent-circle corner.
                    march_tol = ssi_tol / 16.0;
                }
            }
        }

        // Intersect extended surfaces. The evaluation copies cannot be passed for
        // both when the two faces share one surface (`SmSurfaceIntersector` records
        // `doing_self_intersection` from pointer identity, and the C++ call passes
        // the same surface pointer twice).
        let extension1 = surface_of(brep, ext_surface1)?;
        let extension2 = surface_of(brep, ext_surface2)?;
        let s1 = extension1.clone_for_evaluation()?;
        let s2 = extension2.clone_for_evaluation()?;
        let same = ext_surface1 == ext_surface2;
        let other = if same { &s1 } else { &s2 };
        // The exact section uses the live wall definition. An evaluation copy of
        // a screw carries only its label, which cannot certify a normal offset.
        let section = if executive.refines_thread_corners() && ssi_tol == march_tol {
            if extension1.kept_sweep().is_some() {
                executive.thread_cylinder_section(
                    k,
                    (surf1, extension1, &domain1),
                    (surface_of(brep, surf2)?, other, &domain2),
                    ssi_tol,
                    true,
                )?
            } else {
                executive.thread_cylinder_section(
                    k,
                    (surf2, extension2, &domain2),
                    (surface_of(brep, surf1)?, &s1, &domain1),
                    ssi_tol,
                    false,
                )?
            }
        } else {
            None
        };
        // Not upstream: the executive may have worked this intersection out ahead, on a
        // worker, from these faces' extended surfaces as they were then
        // ([`MateSsiAhead`]); it is taken only where the mate's own inputs read exactly
        // as those it was worked out from, else it is worked out here as always.
        let mut ahead = executive.take_mate_ssi_ahead(surf1, surf2);
        let made = match ahead.as_mut() {
            Some(a) if section.is_none() => a.take_intersection(
                k,
                [
                    surface_of(brep, ext_surface1)?,
                    surface_of(brep, ext_surface2)?,
                ],
                same,
                [&domain1, &domain2],
                [march_tol, ssi_tol],
            ),
            _ => None,
        };
        let from_ahead = made.is_some();
        let mut ssi = match made {
            Some(ssi) => ssi,
            None => mate_intersection(
                k,
                &mut OffsetSurfaceSolveContext(brep),
                [Some(ext_surface1), Some(ext_surface2)],
                [&s1, other],
                [&domain1, &domain2],
                [march_tol, ssi_tol],
                section,
            )?,
        };

        // Not upstream (WR-495; tangency-labs/smlib@fddc366 and @98ab1b0, #1453/#1130):
        // the analytic copies of the two face surfaces whose exact curves replace the
        // marched pieces ([`mate_exact_pieces`]).
        let upstream = self.offset_distance().abs() * 5.0;
        let margin1 = executive.analytic_extension_margin(surf1, upstream);
        let margin2 = executive.analytic_extension_margin(surf2, upstream);
        let analytic1 = create_analytic_extension(k, surface_of(brep, surf1)?, margin1)?;
        let analytic2 = create_analytic_extension(k, surface_of(brep, surf2)?, margin2)?;
        let tol = brep.brep_tolerance(edge)?;
        let tangency = self.tangency_tol_radians();
        let finished = match ahead.as_mut() {
            Some(a) if from_ahead => a.take_finished(k, [&analytic1, &analytic2], tol, tangency),
            _ => None,
        };
        match finished {
            Some(finished) => ssi = finished,
            None => mate_exact_pieces(
                k,
                &mut ssi,
                [&s1, other],
                [&domain1, &domain2],
                ssi_tol,
                [analytic1, analytic2],
                tol,
                tangency,
            )?,
        }

        // (not upstream, #40910) the exact arcs of one conic through a point where the offsets
        // touch are one arc where the edge itself runs on through its faces' touching point.
        let shared = whole_conics::shared_ends(k, &ssi, tol)?;
        let through = self.contacts_along(k, brep, &*executive, edge, &shared, tol)?;
        if !through.is_empty() {
            let mate = whole_conics::Mate {
                surfaces: [&s1, other],
                domains: [&domain1, &domain2],
                drop_tol: ssi_tol,
                tol,
                sine: det::sin(tangency.abs().min(PI / 2.0)),
                through,
            };
            whole_conics::join_conic_arcs(k, &mut ssi, &mate)?;
        }

        // (not upstream, solidcore#3776) where the edge's two faces touch at an end of it, so do
        // their offsets, and their intersection's branches cross there: the marched curves,
        // which can turn from one branch onto the other, run through that point. Where a step of
        // that fails, the intersection stays as it is. Only by the rules of a shell's second try.
        let contacts = if k.touching_wall_rules() {
            let ends = [edgeuse, other_edgeuse];
            let found = self.contacts_at_ends(k, brep, &*executive, ends, tol);
            contact_branches::as_found_unless_defect(found)?.unwrap_or_default()
        } else {
            Vec::new()
        };
        if !contacts.is_empty() {
            let through = contact_branches::run_through_contacts(
                k,
                &ssi,
                [(&s1, &domain1), (other, &domain2)],
                &contacts,
                tol,
                tangency,
            );
            if let Some(Some(through)) = contact_branches::as_found_unless_defect(through)? {
                ssi = through;
            }
        }

        let mut curves_3d: Vec<O> = Vec::new();
        let mut surface1_uv_curves: Vec<Option<O>> = Vec::new();
        let mut surface2_uv_curves: Vec<Option<O>> = Vec::new();
        for c in ssi.curves_3d {
            curves_3d.push(store_curve(brep, c)?);
        }
        for c in ssi.surface1_uv_curves {
            surface1_uv_curves.push(match c {
                Some(c) => Some(store_curve(brep, c)?),
                None => None,
            });
        }
        for c in ssi.surface2_uv_curves {
            surface2_uv_curves.push(match c {
                Some(c) => Some(store_curve(brep, c)?),
                None => None,
            });
        }

        // Now see if we have an intersection curve that has proper trimming
        let mut off_curve: Option<SolidError> = None;
        // (#36869) a curve was no candidate because it is on another branch, or half of one
        let mut other_branch = false;
        // (#39008) a curve was no candidate because the faces cross the other way along it
        let mut other_way = false;
        // (#44991) how near the old edge the nearest such curve lies, measured as the
        // candidates are ([`distance_from_old_middle`]), and how near the old edge's curve the
        // nearest piece of no length the intersection gave, which is no candidate either
        let mut other_way_dist = BIG_DOUBLE;
        let mut no_length_dist = BIG_DOUBLE;
        let mut min_dist = BIG_DOUBLE;
        // (not upstream) the chosen curve's trim points that no neighbour gave
        let mut min_dropped = usize::MAX;
        // (the chosen curve with its two UV curves, which every candidate has)
        let mut min_curve: Option<(O, O, O)> = None;
        let mut trim_ivl = Extent1d::new();
        let mut inverted = false;
        let mut unreached = false;
        let mut dropped_vertices = Vec::new();
        let mut opened_vertices = Vec::new();
        let mut periodic_ends = Vec::new();
        let mut periodic_curve = None;
        // (not upstream, #34749) read once there is a curve to compare with another
        let mut copies: Option<CopiesOfEdge> = None;
        // (#22792) the branches that reach a material boundary through a seam that disappears
        let mut periodic_claims: Vec<PeriodicClaim<O>> = Vec::new();

        // for every intersection solution
        for ii in 0..curves_3d.len() {
            let c3 = *curves_3d.get(ii).ok_or(dangling("curve index"))?;

            // skip degenerate curve solutions
            let piece = curve_of(brep, c3)?;
            if piece.is_degenerate(k, EFF_ZERO, None)? {
                // (#44991) where it lies: its point from the nearest of the old edge, not from
                // the edge's middle (beside a whole circle a piece near the seam is far from
                // the middle). A piece the edge gives no nearest point for counts as on it.
                let at = piece.evaluate_point(k, piece.natural_interval().evaluate(0.5))?;
                let from_edge = brep
                    .edge_closest_point(k, edge, at)?
                    .map_or(0.0, |nearest| nearest.distance);
                no_length_dist = min2(no_length_dist, from_edge);
                continue;
            }

            // get iith XSect 3D and UVTrim Curves (null UVTrimCurves are an error; not
            // upstream: a port invariant, every curve the intersection gives here has
            // both, so it is passed on, never taken for an edge that cannot be mated)
            let missing_uv = || {
                SolidError::port_invariant(
                    OP_MATE,
                    "an intersection curve of the extended surfaces has no UV curve",
                )
            };
            let uv1 = surface1_uv_curves
                .get(ii)
                .copied()
                .flatten()
                .ok_or_else(missing_uv)?;
            let uv2 = surface2_uv_curves
                .get(ii)
                .copied()
                .flatten()
                .ok_or_else(missing_uv)?;
            if !is_b_spline_kind(curve_of(brep, uv1)?) || !is_b_spline_kind(curve_of(brep, uv2)?) {
                return Err(defect(OP_MATE, SSI_UV_CURVE_KIND, SM_ERR_NULL_POINTER));
            }

            // Trim the extended Surf/Surf intersection (not upstream: a curve that does not
            // end at a crossing tangent neighbour's vertex is no candidate, and is the
            // refusal when no curve is one)
            let my_trim = match self.trim_extended_edge_ends(
                k,
                brep,
                executive,
                edgeuse,
                Some(other_edgeuse),
                c3,
                Some(uv1),
                Some(uv2),
                None,
                straight_side,
                mark,
            ) {
                Err(e) if is_tangent_end_off_curve(&e) || is_faces_apart(&e) => {
                    off_curve = Some(e);
                    None
                }
                r => r?,
            };
            // (not upstream) a closed section that runs across a surface's seam is found cut
            // there: its longest piece is open and can hold both trim points with the arc
            // the edge does not run on between them, while the edge's own arc crosses the
            // seam and is on no one piece. Such a piece goes on in others at both its ends.
            let my_trim = match my_trim {
                Some(t)
                    if self.goes_on_at_both_ends(k, brep, &curves_3d, c3)?
                        && Self::runs_the_other_arc(k, brep, edgeuse, c3, &t.interval, t.ends)? =>
                {
                    None
                }
                t => t,
            };

            // (not upstream) a cut on the curved surface's continuation is no candidate
            // (#29694) an arc across the seam of the closed curve: the three curves started
            // again in the middle of the other arc, where its interval is theirs; the arc is
            // not taken where they cannot be
            let (my_trim, (c3, uv1, uv2)) = match my_trim {
                Some(t) if t.across_seam => {
                    let period = curve_of(brep, c3)?.natural_interval().length();
                    let start = 0.5 * (t.interval.min() + t.interval.max() - period);
                    match Self::restarted_curves(k, brep, [c3, uv1, uv2], start)? {
                        Some([c3, uv1, uv2]) => (
                            Some(TrimmedEdge {
                                across_seam: false,
                                ..t
                            }),
                            (c3, uv1, uv2),
                        ),
                        None => (None, (c3, uv1, uv2)),
                    }
                }
                t => (t, (c3, uv1, uv2)),
            };
            let my_trim = match (my_trim, curved_side) {
                (Some(my_trim), Some((orig_mid, into_curved))) => {
                    let curve = curve_of(brep, c3)?;
                    let sample_pnt = if curve.is_closed(k, &my_trim.interval, ssi_tol)? {
                        let dropped = curve.drop_point(
                            k,
                            &my_trim.interval,
                            orig_mid,
                            None,
                            ssi_tol,
                            None,
                            SolverOperation::Minimize,
                        )?;
                        if dropped.success {
                            curve.evaluate_point(k, dropped.parameter)?
                        } else {
                            curve.evaluate_point(k, my_trim.interval.evaluate(0.5))?
                        }
                    } else {
                        curve.evaluate_point(k, my_trim.interval.evaluate(0.5))?
                    };
                    ((sample_pnt - orig_mid).dot(into_curved) > 0.0).then_some(my_trim)
                }
                (my_trim, _) => my_trim,
            };
            // (#36869) Where the ends at nodes are drawn so that branches crossing there can be
            // joined, nor is a piece that was not joined there and leaves an end of the edge
            // unreached (what closes the gap knows no branch), nor a curve that bends the other
            // way than the edge.
            let my_trim = match my_trim {
                Some(t)
                    if k.contact_readings().node_ends() == NodeEnds::Paired
                        && (t.dropped > 0
                            && self.stops_where_another_goes_on(
                                k,
                                brep,
                                &curves_3d,
                                c3,
                                &t.interval,
                            )?
                            || bends_the_other_way(
                                k,
                                brep,
                                [edgeuse, other_edgeuse],
                                [c3, uv1, uv2],
                                [&s1, other],
                                &t.interval,
                                self.tangency_sine(),
                            )?) =>
                {
                    other_branch = true;
                    None
                }
                t => t,
            };

            // (#39008) nor is a curve along which the new surfaces cross the other way than the
            // edge's faces do
            let my_trim = match my_trim {
                Some(t)
                    if crosses_the_other_way(
                        k,
                        brep,
                        executive,
                        [edgeuse, other_edgeuse],
                        c3,
                        [uv1, uv2],
                        &t.interval,
                        self.tangency_sine(),
                    )? =>
                {
                    other_way = true;
                    // (#44991) measured by the rule the candidates are below
                    let dist =
                        distance_from_old_middle(k, brep, edgeuse, c3, &t.interval, ssi_tol)?;
                    other_way_dist = min2(other_way_dist, dist);
                    None
                }
                t => t,
            };

            // when intersection was successfully trimmed
            if let Some(TrimmedEdge {
                interval: my_trim,
                inverted: my_inverted,
                unreached: my_unreached,
                periodic_ends: my_periodic_ends,
                periodic_corner: my_periodic_corner,
                dropped: my_dropped,
                dropped_vertices: my_dropped_vertices,
                opened_vertices: my_opened_vertices,
                across_seam: _,
                ends: _,
            }) = my_trim
            {
                if !my_periodic_ends.is_empty() {
                    periodic_claims.push(PeriodicClaim {
                        curve: (c3, uv1, uv2),
                        interval: my_trim,
                        inverted: my_inverted,
                        unreached: my_unreached,
                        dropped_vertices: my_dropped_vertices,
                        ends: my_periodic_ends,
                        corner: my_periodic_corner,
                    });
                    periodic_curve = Some(ii);
                    continue;
                }
                if periodic_curve.is_some() {
                    continue;
                }
                // when there is more than 1 intersection curve to check
                if curves_3d.len() > 1 {
                    // save the trimmed XSectCurve that has the smallest change from the original 3DCurve.
                    // (one rule for every curve measured: [`distance_from_old_middle`])
                    let dist = distance_from_old_middle(k, brep, edgeuse, c3, &my_trim, ssi_tol)?;

                    // Not upstream: a curve the neighbours' offsets bound at more of its ends
                    // comes first. An end no neighbour bounds is the base vertex dropped onto
                    // the curve; where another curve is cut there, the dropped one ends
                    // nowhere the offset's vertices are (a piece of the intersection split off
                    // by a periodic chart's seam, past the neighbours' offsets), so it is not
                    // the edge's offset, however near its middle lies. The midpoint decides
                    // between curves bounded alike, as upstream.
                    //
                    // Before both (not upstream, #34749): of two curves that run beside the
                    // edge's own two offset copies, the nearer one is its offset
                    // ([`CopiesOfEdge`]). Where curves branch off each other, the stretch
                    // before the branch point belongs to all of them and the intersector gives
                    // it to any one, so which of them a neighbour bounds tells nothing.
                    let nearer = match min_curve {
                        Some((best, _, _))
                            if !k.contact_readings().offset_edges().are_as_traced() =>
                        {
                            let uses = [offset_edgeuse, other_offset_edgeuse];
                            let copies = match &copies {
                                Some(c) => c,
                                None => copies.insert(CopiesOfEdge::of(k, brep, uses)?),
                            };
                            copies.nearer(
                                k,
                                (curve_of(brep, c3)?, &my_trim),
                                (curve_of(brep, best)?, &trim_ivl),
                                tol,
                            )?
                        }
                        _ => None,
                    };
                    // (an operation refused with this is done again without it)
                    let as_bounded = (my_dropped, dist) < (min_dropped, min_dist);
                    if nearer.is_some_and(|nearer| nearer != as_bounded) {
                        k.contact_readings().offset_edges().note_changed();
                    }
                    if nearer.unwrap_or(as_bounded) {
                        min_curve = Some((c3, uv1, uv2));
                        min_dropped = my_dropped;
                        min_dist = dist;
                        trim_ivl = my_trim;
                        inverted = my_inverted;
                        unreached = my_unreached;
                        dropped_vertices = my_dropped_vertices;
                        opened_vertices = my_opened_vertices;
                        periodic_ends = my_periodic_ends;
                    }
                } else {
                    // only 1 curve to check branch - use this curve
                    trim_ivl = my_trim;
                    inverted = my_inverted;
                    unreached = my_unreached;
                    dropped_vertices = my_dropped_vertices;
                    opened_vertices = my_opened_vertices;
                    min_curve = Some((c3, uv1, uv2));
                    periodic_ends = my_periodic_ends;
                }
            }
        } // end iter every extended Surf/Surf intersection

        // (not upstream, solidcraft#44991) Where the curve chosen lies farther from the old edge
        // than one left out because the surfaces cross the other way along it, and the
        // intersection also gave a piece of no length nearer the old edge than the curve chosen,
        // the edge is not mated to it. The two curves are measured by one rule
        // ([`distance_from_old_middle`]), the piece by its point from the old edge. The surfaces
        // cross in turn one way and the other, so a meeting the right way lies nearer than the
        // one left out: here it is the piece that came out without length (the wall of a turned
        // part moved out by less than its groove beside a flat end is deep), and the curve chosen
        // is the next one out, past all that lies between (the crest beside the groove, cut
        // away). Without the piece of no length, or with one that lies past the curve chosen, the
        // nearest curve the right way is the edge's, however far (a round top moved up past its
        // axis). The edge is refused as one is whose curves all cross the other way.
        if no_length_dist < min_dist
            && curves_3d.len() > 1
            && periodic_claims.is_empty()
            && min_curve.is_some()
            && min_dist > other_way_dist
        {
            min_curve = None;
        }

        // (not upstream, solidcraft#39735) where the insets of an inside edge's faces only touch
        // along the curve chosen, a shell refused with it is tried with the edge round
        if let (false, Some((c3, uv1, uv2))) = (k.parted_edges.rounded(), &min_curve) {
            let uvs = [curve_of(brep, *uv1)?, curve_of(brep, *uv2)?];
            let curve = curve_of(brep, *c3)?;
            if touch_along(k, curve, trim_ivl, [&s1, other], uvs, tangency)?
                && Self::closes_with_round(k, brep, executive, edgeuse, Some(other_edgeuse))?
            {
                k.parted_edges.note();
            }
        }

        // A branch that reaches a material boundary through a seam that disappears is the
        // edge's offset. Where two branches do, only one of them can close the loop at the
        // edge's own far corner (its far roots the ends of the mated far boundaries there,
        // [`PeriodicClaim::corner`]); without exactly one such branch, the branch through
        // that event is ambiguous (#22792).
        let claim = match periodic_claims.len() {
            0 => None,
            // (#39008) the one branch left by the way the faces cross is the edge's, but where it
            // ends at a boundary not mated yet, it waits for that as two branches do: mated first,
            // its end came to lie off the boundary's own offset
            1 if (other_way || off_curve.as_ref().is_some_and(is_faces_apart))
                && periodic_claims.iter().all(|c| c.corner.is_none())
                && executive.waits_for_far_corner() =>
            {
                executive.take_periodic_pending();
                executive.note_pending_periodic_mate(edgeuse, other_edgeuse);
                return Err(failed(OP_MATE, OffsetFailure::ExtendedEdgeUntrimmed));
            }
            1 => periodic_claims.pop(),
            _ => {
                // (#22792) a branch whose corner is not yet established (a far boundary
                // still unmated) may still be the one: with at most one branch proved at
                // the corner, the choice waits, as a pending seam end does
                let undecided = periodic_claims.iter().any(|c| c.corner.is_none());
                let mut at_corner: Vec<PeriodicClaim<O>> = periodic_claims
                    .into_iter()
                    .filter(|c| c.corner == Some(true))
                    .collect();
                if undecided && at_corner.len() <= 1 {
                    // not cut by any other curve meanwhile: mated again once every other
                    // edge is (the pending flag a seam end may have raised is this edge's:
                    // cleared)
                    executive.take_periodic_pending();
                    executive.note_pending_periodic_mate(edgeuse, other_edgeuse);
                    return Err(failed(OP_MATE, OffsetFailure::ExtendedEdgeUntrimmed));
                }
                if at_corner.len() != 1 {
                    return Err(SolidError::offset(
                        OP_MATE,
                        OffsetFailure::PeriodicBranchAmbiguous,
                    ));
                }
                at_corner.pop()
            }
        };
        // (#22792) no branch was cut because a seam end waits for the boundaries at the
        // edge's far corner: the edge is mated again once every other edge is
        let pending = claim.is_none() && min_curve.is_none() && executive.take_periodic_pending();
        if pending {
            executive.note_pending_periodic_mate(edgeuse, other_edgeuse);
        }
        if let Some(claim) = claim {
            min_curve = Some(claim.curve);
            trim_ivl = claim.interval;
            inverted = claim.inverted;
            unreached = claim.unreached;
            dropped_vertices = claim.dropped_vertices;
            opened_vertices = Vec::new();
            periodic_ends = claim.ends;
        }

        // Error Exit - no XSectCurve found: no curve was cut at the edge's ends
        let Some((curve_3d_found, uv_curve1_found, uv_curve2_found)) = min_curve else {
            if other_branch {
                return Err(failed(OP_MATE, OffsetFailure::TangentBranchUncertified));
            }
            // (an edge that waits is not refused before it is mated again)
            if pending && (other_way || off_curve.as_ref().is_some_and(is_faces_apart)) {
                return Err(failed(OP_MATE, OffsetFailure::ExtendedEdgeUntrimmed));
            }
            if other_way {
                return Err(meets_elsewhere(brep, edgeuse, OP_MATE)?);
            }
            return Err(
                off_curve.unwrap_or_else(|| failed(OP_MATE, OffsetFailure::ExtendedEdgeUntrimmed))
            );
        };

        // arrive here after finding the XSectCurve result whose midpoint that is closest
        // to the pEdgeuse->Curve->midPoint (its UV curves are the candidate's, which the loop
        // above required)

        // (the found curves are removed from the arrays upstream so that they are not deleted)

        // Trim bound best XSectCurves to sTrimIvl (may snap sIvl by tol to existing knots).
        // Not upstream: upstream trims them in turn, the interval snapped by each trim
        // given to the next, so a curve trimmed before a later snap ends at the unsnapped
        // parameter: the edge's interval (its 3D curve's, `replace_edge_curves`) is then
        // not its UV curves'. Upstream's marched curves share their knots and snap alike;
        // an exact curve's piece (`clip_exact_curves`, a conic snapping onto its NURB's
        // knots) and its dropped UV curves do not. All three are trimmed to the one
        // interval none of their trims snaps.
        let ti = crate::surface::surface::exact_pieces::common_trim_interval(
            k,
            &[
                curve_of(brep, curve_3d_found)?,
                curve_of(brep, uv_curve1_found)?,
                curve_of(brep, uv_curve2_found)?,
            ],
            trim_ivl,
            OP_MATE,
        )?;
        for h in [curve_3d_found, uv_curve1_found, uv_curve2_found] {
            let c = brep
                .curve_mut(h)
                .ok_or(dangling("curve handle cannot be resolved"))?;
            crate::surface::surface::exact_pieces::trim_unsnapped(k, c, ti, OP_MATE)?;
        }

        // Replace Curve of edge and set its new domain.
        let copy_3d = curve_of(brep, curve_3d_found)?.copy(k)?;
        let copy_3d_h = store_curve(brep, copy_3d)?;

        // when appropriate - change the pOffsetEdgeuse geometry (not upstream: an offset
        // edge whose ends match is kept only when proved on both extended surfaces, see
        // `replace_edge_curves_in`; an inverted edge never keeps its curve, so it is not
        // checked)
        let keep = KeepOld::Decided(
            !inverted && Self::keeps_old_edge(k, brep, offset_edgeuse, curve_3d_found, [&s1, &s2])?,
        );
        // (not upstream, #34749 review) both decisions are taken before either edge changes:
        // the other offset edge is read as it is now, which the first replacement does not
        // touch (the two do not share an edge yet, see below)
        let other_keep = KeepOld::Decided(
            !inverted
                && Self::keeps_old_edge(k, brep, other_offset_edgeuse, copy_3d_h, [&s1, &s2])?,
        );
        // (not upstream, #34749 review) a replacement can fail after it has set the edge's
        // curve (its interval, tolerance and trim follow), and a caller that takes a failed mate
        // as "no curve" would go on to extend and trim the half-replaced edges: a failure of
        // either replacement is refused with its own reason ([`half_replaced`]), which every
        // caller passes on whatever its class ([`mating_result`]); a stop is passed on as it
        // is. The replacement's error is chained as its cause, so its reason, class and
        // status stay readable there; the offset routines read no status number themselves
        // (#34749 review). An unported call is passed on as it is too: it
        // names the missing port, not the mate.
        let whole = |why: &'static str| {
            move |e: SolidError| match e {
                SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. } => e,
                e if e.is_defect() || e.is_unported_or_cancelled() => e,
                e => Failure::new(OP_MATE, OffsetFailure::Defect { why })
                    .with_status(SM_ERR)
                    .caused_by(e)
                    .into_error(),
            }
        };
        Self::replace_edge_curves_in(
            k,
            brep,
            offset_edgeuse,
            Some(curve_3d_found),
            Some(uv_curve1_found),
            Some(edgeuse),
            keep,
            inverted,
            None,
        )
        .map_err(whole(FIRST_UNMATED))?;

        // when appropriate - change the pOtherOffsetEdgeuse geometry
        // GWC:BUG?? These two Edgeuses point to the same edge - these two calls should
        //           have the same 3DCurve. It's ok: At this point they do not (yet) point to the same edge.
        // (once the first edge is replaced, a failure here leaves the pair half mated: `whole`)
        Self::replace_edge_curves_in(
            k,
            brep,
            other_offset_edgeuse,
            Some(copy_3d_h),
            Some(uv_curve2_found),
            Some(other_edgeuse),
            other_keep,
            inverted,
            None,
        )
        .map_err(whole(HALF_MATED))?;
        if inverted {
            for off in [offset_edgeuse, other_offset_edgeuse] {
                if let Some(face) = brep.edgeuse_face(off)? {
                    executive.note_inverted_face(face);
                }
            }
        }

        executive.note_mated_edgeuse(edgeuse)?;
        executive.note_mated_edgeuse(other_edgeuse)?;
        if unreached {
            executive.note_unreached_edgeuse(edgeuse);
            executive.note_unreached_edgeuse(other_edgeuse);
        }
        for v in dropped_vertices {
            executive.note_dropped_end(edgeuse, v);
        }
        for v in opened_vertices {
            executive.note_opened_corner(v);
        }
        for event in periodic_ends {
            executive.note_periodic_boundary_end(event)?;
        }

        // all done
        Ok(())
    }

    /// Whether the edges of offset edge uses `a` and `b`, one tangent edge offset by each of its
    /// faces, part by more than half the B-rep's tolerance somewhere ([`curve_lies_on`] at a
    /// quarter, half and three quarters, and each curve's two ends, both ways round) (not
    /// upstream, #34749; the ends, #34749 review). The stitch
    /// joins two such copies by widening the kept edge's tolerance to twice their gap, so
    /// beyond half the B-rep's tolerance the joined edge would no longer fit it; nearer
    /// copies are left to extend and trim as before.
    fn copies_part<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        a: O,
        b: O,
    ) -> Result<bool> {
        let ea = brep
            .edgeuse_edge(a)?
            .ok_or(dangling("edge use without edge"))?;
        let eb = brep
            .edgeuse_edge(b)?
            .ok_or(dangling("edge use without edge"))?;
        let ca = brep.edge_curve(ea)?.ok_or(dangling("edge without curve"))?;
        let cb = brep.edge_curve(eb)?.ok_or(dangling("edge without curve"))?;
        let half = brep.brep_tolerance(ea)? / 2.0;
        let (ia, ib) = (brep.edge_interval(ea)?, brep.edge_interval(eb)?);
        let (ca, cb) = (curve_of(brep, ca)?, curve_of(brep, cb)?);
        // the ends too: copies that agree between their ends may part at one
        for (c, i, o, oi) in [(ca, &ia, cb, &ib), (cb, &ib, ca, &ia)] {
            for t in [i.min(), i.max()] {
                let p = c.evaluate_point(k, t)?;
                let d = o.drop_point(k, oi, p, None, half, None, SolverOperation::Minimize)?;
                if !(d.success && d.distance <= half) {
                    return Ok(true);
                }
            }
        }
        Ok(!(curve_lies_on(k, ca, &ia, cb, &ib, half)?
            && curve_lies_on(k, cb, &ib, ca, &ia, half)?))
    }

    /// `HaveTangentGaps(lNumSamples, cpOffsetEdgeuse, cpOtherOffsetEdgeuse)`: whether
    /// any of `num_samples + 1` points along the other offset edge use is farther from
    /// the offset edge use's edge than its tolerance (a closest point was found).
    ///
    /// # Errors
    ///
    /// Evaluation and closest-point statuses are ignored (`Unported` aside); a sample
    /// that cannot be evaluated is skipped (fork 4803d6d). A successful closest-point
    /// query without a solution does not establish a gap.
    /// [`SolidError::InvalidInput`] for an edge use without edge.
    pub fn have_tangent_gaps<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        num_samples: u64,
        offset_edgeuse: O,
        other_offset_edgeuse: O,
    ) -> Result<bool> {
        let edge = brep
            .edgeuse_edge(offset_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let tol = brep.edge_tolerance(edge)?;

        tangent_gap_samples(
            k,
            brep,
            num_samples,
            tol,
            |k, b, t| {
                edgeuse_normalized_evaluate(k, b, other_offset_edgeuse, t, false, false, true)
            },
            |k, b, p| {
                b.edge_closest_point(k, edge, p)
                    .map(|cp| cp.map(|cp| cp.distance))
            },
        )
    }

    /// Not upstream (`IsStepAcrossEdge`, fork tangency-labs/smlib 5d428ae, the WR-530
    /// addendum's step walls): whether the faces of two offset edge
    /// uses of one tangent edge stayed parallel across it but apart. At each of 11 samples
    /// along the first edge use the nearest point of the other's edge must lie farther
    /// than the edges meet within (`10 * max(edge tolerances, this_approx_tol_3d)`) and the
    /// gap must run along both faces' normals within that distance. A face that turned
    /// instead (a draft) leaves its gap off its normal and is no step.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, the closest point and the normals (`SER`);
    /// [`SolidError::InvalidInput`] for missing topology or geometry (`NER`).
    pub fn is_step_across_edge<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        offset_edgeuse: O,
        other_offset_edgeuse: O,
    ) -> Result<bool> {
        // The fork's sample count: 11 points along the edge use.
        const NUM_SAMPLES: u32 = 10;
        let edge = brep
            .edgeuse_edge(offset_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let other_edge = brep
            .edgeuse_edge(other_offset_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let face = brep
            .edgeuse_face(offset_edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let other_face = brep
            .edgeuse_face(other_offset_edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let surf = brep
            .face_surface(face)?
            .ok_or(dangling("face without surface"))?;
        let other_surf = brep
            .face_surface(other_face)?
            .ok_or(dangling("face without surface"))?;
        if edge == other_edge {
            return Ok(false);
        }

        // The distance the two edges meet within (as ExtendTrimEdges judges a drop).
        let meet_tol = 10.0
            * max2(
                max2(brep.edge_tolerance(edge)?, brep.edge_tolerance(other_edge)?),
                self.this_approx_tol_3d,
            );
        let other_ivl = brep.edge_interval(other_edge)?;
        let other_len = other_ivl.length();
        let positive = other_len > 0.0;
        if !positive {
            return Ok(false);
        }
        let other_opposite =
            brep.edgeuse_orientation(other_offset_edgeuse)? == OrientType::Opposite;

        for ii in 0..=NUM_SAMPLES {
            let t = f64::from(ii) / f64::from(NUM_SAMPLES);
            let pnt = edgeuse_normalized_evaluate(k, brep, offset_edgeuse, t, false, false, true)?;
            let uv = edgeuse_normalized_evaluate(k, brep, offset_edgeuse, t, true, false, true)?;

            let Some(cp) = brep.edge_closest_point(k, other_edge, pnt)? else {
                return Ok(false);
            };
            let apart = cp.distance > meet_tol;
            if !apart {
                return Ok(false);
            }
            let mut other_t = (cp.parameter - other_ivl.min()) / other_len;
            if other_opposite {
                other_t = 1.0 - other_t;
            }
            other_t = min2(1.0, max2(0.0, other_t));
            let other_pnt = edgeuse_normalized_evaluate(
                k,
                brep,
                other_offset_edgeuse,
                other_t,
                false,
                false,
                true,
            )?;
            let other_uv = edgeuse_normalized_evaluate(
                k,
                brep,
                other_offset_edgeuse,
                other_t,
                true,
                false,
                true,
            )?;

            let normal = surface_of(brep, surf)?.evaluate_normal(
                k,
                Point2::new(uv.x, uv.y),
                Side::Right,
                Side::Right,
            )?;
            let other_normal = surface_of(brep, other_surf)?.evaluate_normal(
                k,
                Point2::new(other_uv.x, other_uv.y),
                Side::Right,
                Side::Right,
            )?;

            // The gap runs along both unit normals: what lies across each is within the
            // meet distance.
            let gap = other_pnt - pnt;
            let along = gap.project_to_plane(normal).length() <= meet_tol
                && gap.project_to_plane(other_normal).length() <= meet_tol;
            if !along {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Not upstream (`CreateStepWall`, fork tangency-labs/smlib 5d428ae and 90aabff,
    /// the WR-530 addendum's step walls): the ruled wall between two
    /// offset edge uses whose faces lie apart ([`Self::is_step_across_edge`]), stored and
    /// returned as a handle. The rails are the two edges' trimmed NURBS curves; a rail
    /// whose weights are all one value (to `SM_EFF_ZERO` relative) is made non-rational
    /// first (`MakeNonRational`), so two lines stored with different weights rule a
    /// bilinear wall. The second rail is reversed when its points at a quarter, half and
    /// three quarters along lie nearer the first's reversed (interior points: a closed
    /// rail starts where it ends).
    ///
    /// # Errors
    ///
    /// Those of the curve copies, evaluations, reversal and `CreateRuledSurface` (`SER`);
    /// [`SolidError::InvalidInput`] for missing curves (`NER`).
    pub fn create_step_wall<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        offset_edgeuse: O,
        other_offset_edgeuse: O,
        original: Option<(O, &dyn Fn(O) -> bool)>,
    ) -> Result<O> {
        let mut rails = Vec::with_capacity(2);
        for eu in [offset_edgeuse, other_offset_edgeuse] {
            let edge = brep
                .edgeuse_edge(eu)?
                .ok_or(dangling("edge use without edge"))?;
            let h = brep
                .edge_create_trimmed_nurbs_curve(k, edge)?
                .ok_or(dangling("edge without NURBS curve"))?;
            let rail = match curve_of(brep, h)?.kind() {
                CurveKind::BSpline(b) => b.clone(),
                _ => return Err(dangling("trimmed NURBS curve is not a B-spline")),
            };
            let rail = match original {
                Some((orig_edge, moves)) => {
                    self.fit_rail_ends(k, brep, orig_edge, moves, edge, rail)?
                }
                None => rail,
            };
            rails.push(rail);
        }
        let [mut rail1, mut rail2]: [BSplineCurve; 2] = rails
            .try_into()
            .map_err(|_| dangling("two rails expected"))?;
        for rail in [&mut rail1, &mut rail2] {
            if !rail.is_rational()? {
                continue;
            }
            let (_, first) = rail.control_point(ControlPointForm::EuclideanRational, 0)?;
            let mut equal = true;
            let count = rail.number_control_points()?;
            let mut kk = 1;
            while kk < count && equal {
                let (_, w) = rail.control_point(ControlPointForm::EuclideanRational, kk)?;
                equal = (w - first).abs() <= EFF_ZERO * first.abs();
                kk += 1;
            }
            if equal {
                make_non_rational(rail)?;
            }
        }

        // The second rail runs the way the first does when its interior points lie nearer
        // the first's than the reversed ones do.
        let ivl1 = rail1.natural_interval();
        let ivl2 = rail2.natural_interval();
        let mut same = 0.0;
        let mut reversed = 0.0;
        for kk in 1..=3 {
            let t = 0.25 * f64::from(kk);
            let p1 = rail1.evaluate_point(ivl1.evaluate(t))?;
            let p2 = rail2.evaluate_point(ivl2.evaluate(t))?;
            let p2_reversed = rail2.evaluate_point(ivl2.evaluate(1.0 - t))?;
            same += distance(p1, p2);
            reversed += distance(p1, p2_reversed);
        }
        if reversed < same {
            rail2.reverse_parameterization(&ivl2)?;
        }

        let wall = BSplineSurface::create_ruled_surface(&rail1, &rail2, SurfParamType::U)?;
        store_surface(brep, Surface::from(wall))
    }

    /// Not upstream (SCX catalogue 237, #34024): `rail`, the curve of a step wall's edge
    /// `edge` (of face `face`), with each end moved along the curve onto the surface of the
    /// face beside the edge's vertex there. The edge's curve is the moved face's edge lifted
    /// along the face's normal, so its end lies on the moved face's new surface but, where
    /// the normal leans along the edge (a split cone face's edge reaching its top), not on
    /// the face it ends at: the wall would rise past that face. Each end whose vertex has
    /// one other face (beside its other edges) with an analytic surface, and lies off that
    /// surface by more than the edge's tolerance, is moved to the curve's crossing of the
    /// surface nearest it, within a stretch past the end of four times the offset distance
    /// and the end's own distance from the surface (the curve extended there, `G1`); an end
    /// with no such crossing, or no such face, stays.
    ///
    /// # Errors
    ///
    /// Those of the topology reads, the evaluations, the extension and the trim.
    fn fit_rail_ends<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        orig_edge: O,
        moves: &dyn Fn(O) -> bool,
        edge: O,
        rail: BSplineCurve,
    ) -> Result<BSplineCurve> {
        use crate::nurbs::crv_adv::p1::CurveEnd;
        /// The steps a rail's crossing of a neighbour's surface is looked for in.
        const STEPS: u32 = 256;
        let tol = max2(brep.edge_tolerance(edge)?, self.this_approx_tol_3d);
        let Some(start) = brep.edge_vertex(edge)? else {
            return Ok(rail);
        };
        let end = brep.edge_other_vertex(edge, start)?;
        // the original edge's vertices, each paired with the end of this edge it became
        let Some(o_start) = brep.edge_vertex(orig_edge)? else {
            return Ok(rail);
        };
        let o_end = brep.edge_other_vertex(orig_edge, o_start)?;
        let own_faces = brep.edge_faces(orig_edge)?;
        let mut rail = rail;
        let mut moved: Vec<(O, Point3)> = Vec::new();
        for vertex in [Some(start), end].into_iter().flatten() {
            let at = brep.vertex_point(vertex)?;
            let orig_vertex = match o_end {
                Some(oe) => {
                    let d0 = distance(brep.vertex_point(o_start)?, at);
                    let d1 = distance(brep.vertex_point(oe)?, at);
                    if d0 <= d1 {
                        o_start
                    } else {
                        oe
                    }
                }
                None => o_start,
            };
            // the one analytic surface of the faces at the original vertex beside the
            // edge's own: faces the operation keeps on their surfaces
            let mut beside: Option<Implicit> = None;
            let mut several = false;
            for other in brep.vertex_edges(orig_vertex)? {
                if other == orig_edge {
                    continue;
                }
                for f in brep.edge_faces(other)? {
                    if own_faces.contains(&f) {
                        continue;
                    }
                    let Some(sh) = brep.face_surface(f)? else {
                        continue;
                    };
                    let support = if moves(f) {
                        None
                    } else {
                        AnalyticSupport::of(surface_of(brep, sh)?)
                    };
                    let Some(support) = support else {
                        several = true;
                        continue;
                    };
                    let implicit = support.implicit();
                    match beside {
                        Some(b) if b != implicit => several = true,
                        _ => beside = Some(implicit),
                    }
                }
            }
            let Some(surface) = beside.filter(|_| !several) else {
                continue;
            };
            let ivl = rail.natural_interval();
            let (p0, p1) = (
                rail.evaluate_point(ivl.min())?,
                rail.evaluate_point(ivl.max())?,
            );
            let which = if distance(p0, at) <= distance(p1, at) {
                CurveEnd::Start
            } else {
                CurveEnd::End
            };
            let p = if which == CurveEnd::Start { p0 } else { p1 };
            let off = surface.signed_distance(p);
            if off.abs() <= tol {
                continue;
            }
            let reach = 4.0 * self.offset_distance.abs() + 2.0 * off.abs();
            let Some(ext) =
                rail.create_extended_curve_by_distance(reach, which, ContinuityType::G1)?
            else {
                continue;
            };
            let e_ivl = ext.natural_interval();
            // the parameter of the kept (far) end on the extended curve
            let far = if which == CurveEnd::Start {
                e_ivl.max()
            } else {
                e_ivl.min()
            };
            let near = if which == CurveEnd::Start {
                e_ivl.min()
            } else {
                e_ivl.max()
            };
            // the crossing nearest the old end: sign changes of the signed distance in
            // `STEPS` steps from the extended end inward, each refined by bisection
            let at_t =
                |t: f64| -> Result<f64> { Ok(surface.signed_distance(ext.evaluate_point(t)?)) };
            let mut best: Option<(f64, f64)> = None;
            let mut t_prev = near;
            let mut s_prev = at_t(near)?;
            for ii in 1..=STEPS {
                let t = near + (far - near) * f64::from(ii) / f64::from(STEPS);
                let s_now = at_t(t)?;
                if (s_prev <= 0.0) != (s_now <= 0.0) {
                    let (mut lo, mut hi, mut s_lo) = (t_prev, t, s_prev);
                    for _ in 0..64 {
                        let mid = 0.5 * (lo + hi);
                        let s_mid = at_t(mid)?;
                        if (s_mid <= 0.0) == (s_lo <= 0.0) {
                            lo = mid;
                            s_lo = s_mid;
                        } else {
                            hi = mid;
                        }
                    }
                    let root = 0.5 * (lo + hi);
                    let gap = distance(ext.evaluate_point(root)?, p);
                    // a crossing farther from the old end than the stretch searched past it
                    // is no fit of this end: the end stays as it was
                    if gap > reach {
                        t_prev = t;
                        s_prev = s_now;
                        continue;
                    }
                    if best.is_none_or(|(_, g)| gap < g) {
                        best = Some((root, gap));
                    }
                }
                t_prev = t;
                s_prev = s_now;
            }
            let Some((root, _)) = best else {
                continue;
            };
            let mut keep = if which == CurveEnd::Start {
                Extent1d::from_min_max(root, far)
            } else {
                Extent1d::from_min_max(far, root)
            };
            let mut fitted = ext;
            fitted.trim(k, &mut keep, TrimMode::Silent)?;
            moved.push((vertex, fitted.evaluate_point(root)?));
            rail = fitted;
        }
        // the edge follows its rail, and its moved vertices sit on the faces beside them
        if !moved.is_empty() {
            let Some(h) = brep.insert_curve(Curve::from(rail.clone())) else {
                return Err(dangling("curve store is full"));
            };
            brep.edge_set_curve(k, edge, h)?;
            brep.set_edge_interval(edge, rail.natural_interval())?;
            for (vertex, point) in moved {
                brep.set_vertex_point(k, vertex, point)?;
            }
        }
        Ok(rail)
    }

    /// Not upstream (solidcraft#39735): whether the edge of `edgeuse` and `other` is one an inset
    /// can close with the round of a ball that rolls along it: both its faces move, and the
    /// ball's side of it is the inset's.
    ///
    /// # Errors
    ///
    /// Those of the sector's test.
    fn closes_with_round<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        edgeuse: O,
        other: Option<O>,
    ) -> Result<bool> {
        let Some(other) = other else {
            return Ok(false);
        };
        if !executive.inset() || executive.is_local_operation() {
            return Ok(false);
        }
        let open = executive.shell_faces();
        for u in [edgeuse, other] {
            if brep.edgeuse_face(u)?.is_none_or(|f| contains(&open, &f)) {
                return Ok(false);
            }
        }
        brep.edgeuse_is_convex_radial_sector(k, edgeuse, 10)
    }

    /// Not upstream (solidcraft#39735): whether the two faces' insets part along the edge of
    /// `original` (its edge use on each face): the inset surfaces, carried on as far as a mate
    /// carries them, have no curve in common, or are proved to touch all along every one they have. The mitre has
    /// no edge there. `offset` are the edge uses' offsets.
    ///
    /// # Errors
    ///
    /// Those of the extensions, the intersection and the evaluations.
    pub(crate) fn insets_part<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        original: [O; 2],
        offset: [O; 2],
    ) -> Result<bool> {
        let [edgeuse, other] = original;
        if !Self::closes_with_round(k, brep, executive, edgeuse, Some(other))?
            || brep.edgeuse_is_tangent_sector(k, edgeuse, self.tangency_tol_degrees())?
        {
            return Ok(false);
        }
        let edge = brep
            .edgeuse_edge(edgeuse)?
            .ok_or(dangling("edge use without edge"))?;
        let mut extended = Vec::new();
        for u in offset {
            let face = brep
                .edgeuse_face(u)?
                .ok_or(dangling("edge use without face"))?;
            let surface = brep
                .face_surface(face)?
                .ok_or(dangling("face without surface"))?;
            extended.push(executive.get_create_extended_surface(k, brep, surface)?);
        }
        let [(h1, d1), (h2, d2)] = extended.as_slice() else {
            return Ok(false);
        };
        if h1 == h2 {
            return Ok(false);
        }
        let s1 = surface_of(brep, *h1)?.clone_for_evaluation()?;
        let s2 = surface_of(brep, *h2)?.clone_for_evaluation()?;
        let tol = brep.brep_tolerance(edge)? / 4.0;
        let made = mate_intersection(
            k,
            &mut OffsetSurfaceSolveContext(brep),
            [Some(*h1), Some(*h2)],
            [&s1, &s2],
            [d1, d2],
            [tol, tol],
            None,
        );
        let Some(ssi) = ignore_soft(made)? else {
            return Ok(false);
        };
        let uvs = ssi.surface1_uv_curves.iter().zip(&ssi.surface2_uv_curves);
        for (curve, uvs) in ssi.curves_3d.iter().zip(uvs) {
            if curve.is_degenerate(k, EFF_ZERO, None)? {
                continue;
            }
            let (Some(uv1), Some(uv2)) = uvs else {
                return Ok(false);
            };
            let (over, tangency) = (curve.natural_interval(), self.tangency_tol_radians());
            if !touch_along(k, curve, over, [&s1, &s2], [uv1, uv2], tangency)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `EdgeuseOffset(ctx, exec, cpOriginalEdgeuse, cpOtherOriginalEdgeuse,
    /// cpOffsetEdgeuse, cpOtherOffsetEdgeuse, ..)`: the cap surface of an edge of the
    /// offset. A tangent edge between an offset face and a shell face whose offset edge
    /// uses leave gaps is always bridged by a cap below. Otherwise, when the executive
    /// extends convex edges, lamina and tangent edges are
    /// extended/trimmed (`ExtendTrimEdges`) and the others mated (`MateEdges`),
    /// problems only reported (not upstream: a tangent edge whose new surfaces cross in a
    /// local operation is mated, and the mate's [`OffsetFailure::TangentEndOffCurve`] is
    /// passed on). Otherwise a non-convex radial sector gets nothing
    /// (`SM_ERR` for a tangent sector with gaps between the offsets), a lamina edge
    /// nothing, an inset on a shell face mates the offset edges to the other face's
    /// surface; else the rails (the offset edges' trimmed curves, or the approximated
    /// offsets of the original UV trim curves) and the original curve (trimmed to the
    /// rails' ends) make the cap: a trimmed plane or ruled surface for a shell face, a
    /// torus for arcs, a cylinder/cone for lines, else a circular cross-section surface;
    /// rails within ten tolerances of each other only raise the offset edges' tolerances.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a tangent sector with gaps, or rails whose intervals do not line up;
    /// `SM_ERR_NULL_POINTER` for missing curves; `SER` of the geometry calls;
    /// [`OffsetFailure::PeriodicBranchAmbiguous`] from mating is propagated;
    /// [`SolidError::Unported`] for the callees listed in the module header;
    /// [`SolidError::InvalidInput`] for null objects upstream dereferences.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn edgeuse_offset<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        original_edgeuse: O,
        other_original_edgeuse: Option<O>,
        offset_edgeuse: Option<O>,
        other_offset_edgeuse: Option<O>,
        mark: MarkType,
    ) -> Result<EdgeuseOffset<O>> {
        // init output
        let mut out = EdgeuseOffset {
            surface: None,
            trimming_curves: Vec::new(),
            trim_orientations: Vec::new(),
            self_intersections: SsiData::default(),
            closing_wall: false,
        };
        let orig_edge = brep
            .edgeuse_edge(original_edgeuse)?
            .ok_or(dangling("edge use without edge"))?;

        // A tangent edge between an offset face and a shell face can't be closed by
        // extension: bridge it below. Not upstream (solidcraft#13704): unless the offset,
        // run straight on past the edge, is certified to cross the shell face
        // (`OffsetExecutive::crosses_at`): that edge is mated, as one whose faces meet at
        // an angle is.
        let shell_faces = executive.shell_faces();
        let gap_edgeuses = (other_original_edgeuse, offset_edgeuse, other_offset_edgeuse);
        let shell_tangent_gap = match gap_edgeuses {
            (Some(other_orig), Some(off), Some(other_off)) => {
                let on_shell = |face: Option<O>| face.is_some_and(|f| contains(&shell_faces, &f));
                !executive.crosses_at(original_edgeuse)
                    && on_shell(brep.edgeuse_face(original_edgeuse)?)
                        != on_shell(brep.edgeuse_face(other_orig)?)
                    && brep.edgeuse_is_tangent_sector(
                        k,
                        original_edgeuse,
                        self.tangency_tol_degrees(),
                    )?
                    && self.have_tangent_gaps(k, brep, 10, off, other_off)?
            }
            _ => false,
        };

        // If we are extending convex edges, extend both offset surfaces to hit each other.
        // (not upstream, solidcraft#39735: but for an inside edge whose faces' offsets part, which
        // the cap below closes, its two rails run on to their neighbours' offsets at the end)
        let parted = executive.is_parted(orig_edge);
        if executive.extend_convex_edges() && !shell_tangent_gap && !parted {
            // Not upstream: in a local operation, an edge whose faces and vertices' faces
            // all keep their surfaces keeps its geometry: the offset edges keep the faces'
            // own curves (owner's decision; their surfaces are not intersected again)
            if executive.keeps_edge(original_edgeuse) {
                return Ok(out);
            }
            let lamina = brep.edge_is_lamina(orig_edge)?;

            // No, we have to call ExtendTrimEdges() for Lamina Edges.  [cbi B01; B256 ok]
            let tan_tol_deg = self.tangency_tol_degrees();
            // Not upstream: in a local operation, faces tangent in the input whose new
            // surfaces cross (certified in every normal section by the reach) meet at an
            // angle: their edge is mated (on the curved face's side, `mate_edges`), not
            // extended and trimmed along its old line.
            let tan_sec = !executive.crosses_at(original_edgeuse)
                && brep.edgeuse_is_tangent_sector(k, original_edgeuse, tan_tol_deg)?;

            if !lamina
                && !executive.crosses_at(original_edgeuse)
                && executive.refines_thread_corners()
            {
                if let (Some(other), Some(off), Some(radial)) =
                    (other_original_edgeuse, offset_edgeuse, other_offset_edgeuse)
                {
                    if Self::transfer_cap_rail(
                        k,
                        brep,
                        executive,
                        orig_edge,
                        [original_edgeuse, other],
                        [off, radial],
                    )? {
                        return Ok(out);
                    }
                }
            }

            // Not upstream (WR-530 addendum, fork
            // tangency-labs/smlib 5d428ae): a local operation that moved only one of two
            // tangent faces along its normal leaves them parallel, one step apart: a wall
            // between their edges closes the body.
            if tan_sec && !lamina && executive.is_local_operation() {
                if let (Some(off), Some(other_off)) = (offset_edgeuse, other_offset_edgeuse) {
                    if self.is_step_across_edge(k, brep, off, other_off)? {
                        out.surface = Some(self.create_step_wall(
                            k,
                            brep,
                            off,
                            other_off,
                            Some((orig_edge, &|f| executive.moves_face_surface(f))),
                        )?);
                        out.closing_wall = true;
                        return Ok(out);
                    }
                }
            }

            // Not upstream (#34749), asked for by `Kernel::mate_parted_tangent_edges`: faces
            // tangent only within the tangency tolerance (0.18 degrees apart along the long
            // side edges of #20595's lofted body) offset their edge to two copies that part by
            // up to `d * angle` (0.0063 at 2 mm, 0.0078 at 2.5). Extended and trimmed apart,
            // the stitch joins them by widening the edge's tolerance past what the B-rep allows
            // (SMLib's tests #59 and #82) from 2.5 on. Their offset surfaces still cross along
            // the edge: such an edge is mated as one whose faces meet at an angle, and is
            // extended and trimmed as before where the copies lie within half the B-rep's
            // tolerance of each other ([`Self::copies_part`]) or the mate finds no curve. Off
            // by default: where the stitch's edge fits, upstream's construction stands (near
            // tangent surfaces cross at a shallow angle, and their crossing can bend sharply).
            if k.mate_parted_tangent_edges && tan_sec && !lamina {
                if let (Some(other), Some(off), Some(other_off)) =
                    (other_original_edgeuse, offset_edgeuse, other_offset_edgeuse)
                {
                    if Self::copies_part(k, brep, off, other_off)?
                        && mating_result(self.mate_edges(
                            k,
                            brep,
                            executive,
                            Some(original_edgeuse),
                            Some(other),
                            Some(off),
                            Some(other_off),
                            mark,
                        ))?
                        .is_some()
                    {
                        return Ok(out);
                    }
                }
            }

            if tan_sec || lamina {
                if let (Some(other), Some(off), Some(other_off)) =
                    (other_original_edgeuse, offset_edgeuse, other_offset_edgeuse)
                {
                    if Self::extend_thread_separator(
                        k,
                        brep,
                        executive,
                        [original_edgeuse, other],
                        [off, other_off],
                    )? {
                        return Ok(out);
                    }
                }
                // Extend or Trim Lamina or Tangent Edges (a problem is only reported)
                let extended = self.extend_trim_edges(
                    k,
                    brep,
                    executive,
                    original_edgeuse,
                    other_original_edgeuse,
                    offset_edgeuse,
                    other_offset_edgeuse,
                    mark,
                );
                // Not upstream (WR-530): in a local operation, an edge whose faces no
                // longer meet along it ([`OffsetFailure::LooseTangentEdge`]), or meet only
                // elsewhere ([`OffsetFailure::FacesApart`]), has no later
                // step that would close the gap: it fails. Any other problem is only
                // reported, as upstream's
                match extended {
                    Err(e) if is_loose_tangent_edge(&e) || is_faces_apart(&e) => return Err(e),
                    r => {
                        let _ = ignore_soft(r)?;
                    }
                }
                return Ok(out);
            }

            // Mate a couple of edges by extension and intersection (a problem is only
            // reported; not upstream: a defect, an exact intersection curve that cannot be
            // cut into its pieces and an uncertified or ambiguous retained intersection
            // branch are passed on, `mating_result`). Not upstream: an edge without both
            // offset edge uses and the other original one is not mated, as `MateEdges`
            // refused it, without asking it (its null check, an invalid argument there).
            let mated = match (other_original_edgeuse, offset_edgeuse, other_offset_edgeuse) {
                (Some(other), Some(off), Some(other_off)) => mating_result(self.mate_edges(
                    k,
                    brep,
                    executive,
                    Some(original_edgeuse),
                    Some(other),
                    Some(off),
                    Some(other_off),
                    mark,
                ))?,
                _ => None,
            };
            // Not upstream (WR-344 refinement, #1795): the merge must still intersect the
            // offsets of an edge that could not be mated
            if mated.is_none() {
                executive.note_unmated_edgeuse(original_edgeuse);
                // (not upstream, solidcraft#39735) a shell refused with this edge open is tried
                // with it round
                if Self::closes_with_round(
                    k,
                    brep,
                    executive,
                    original_edgeuse,
                    other_original_edgeuse,
                )? {
                    k.parted_edges.note();
                }
            }
            return Ok(out);
        } // end when extending convex edges

        // Make sure sector being offset is convex otherwise just skip it
        if !shell_tangent_gap
            && brep.edgeuse_radial(original_edgeuse)? == other_original_edgeuse
            && !brep.edgeuse_is_convex_radial_sector(k, original_edgeuse, 10)?
        {
            if brep.edgeuse_is_tangent_sector(k, original_edgeuse, 3.0)? {
                if let (Some(off), Some(other_off)) = (offset_edgeuse, other_offset_edgeuse) {
                    if self.have_tangent_gaps(k, brep, 10, off, other_off)? {
                        // (Figure out how to recover from this outside)
                        return Err(failed(OP_EDGEUSE, OffsetFailure::TangentGapsAtConcaveEdge));
                    }
                }
            }
            return Ok(out);
        }

        // Now take care of case where we are insetting and hit the shell face
        // we need to extend and intersect the side face.
        // Note: if cpOtherOriginalEdgeuse was passed in NULL, then there's nothing
        // else we can do in this method.  That will happen for Lamina edges.
        let Some(other_original_edgeuse) = other_original_edgeuse else {
            return Ok(out);
        };

        let orig_face = brep
            .edgeuse_face(original_edgeuse)?
            .ok_or(dangling("edge use without face"))?;
        let other_orig_face = brep
            .edgeuse_face(other_original_edgeuse)?
            .ok_or(dangling("edge use without face"))?;

        // when Orig or OtherOrig face is a ShellFace (not offset - just copied) and we are insetting
        if !shell_tangent_gap
            && (contains(&shell_faces, &orig_face) || contains(&shell_faces, &other_orig_face))
            && executive.inset()
        {
            // when OrigFace is not a shell face and we have an OffsetEdgeuse
            if let (false, Some(off)) = (contains(&shell_faces, &orig_face), offset_edgeuse) {
                let offset_edge = brep
                    .edgeuse_edge(off)?
                    .ok_or(dangling("edge use without edge"))?;
                let other_surf = brep
                    .face_surface(other_orig_face)?
                    .ok_or(dangling("face without surface"))?;
                // a problem is only reported
                let _ = ignore_soft(brep_mate_lamina_edge_to_surface(
                    k,
                    brep,
                    offset_edge,
                    other_surf,
                    1.5,
                    10.0,
                ))?;
            }

            // when OtherFace is not a shell face and we have an OtherOffsetEdgeuse
            if let (false, Some(other_off)) = (
                contains(&shell_faces, &other_orig_face),
                other_offset_edgeuse,
            ) {
                let other_offset_edge = brep
                    .edgeuse_edge(other_off)?
                    .ok_or(dangling("edge use without edge"))?;
                let surf = brep
                    .face_surface(orig_face)?
                    .ok_or(dangling("face without surface"))?;
                let _ = ignore_soft(brep_mate_lamina_edge_to_surface(
                    k,
                    brep,
                    other_offset_edge,
                    surf,
                    1.5,
                    10.0,
                ))?;
            }

            // all done - Don't need to build one if it is an inset
            return Ok(out);
        } // end inset on shell face check

        // let pCenterLine = temporary copy of OrigEU->Edge->Curve
        // (SM_CAST_PTR(SmBSplineCurve, ..), NER, then Copy: the copy keeps the curve's kind)
        // (the edge of the caller's body: a missing curve is the body as supplied, a curve
        // of another kind one the cap does not handle)
        let e_curve = brep.edge_curve(orig_edge)?.ok_or_else(|| {
            failed(
                OP_EDGEUSE,
                OffsetFailure::EdgeHasNoCurve {
                    edge: input_edge(brep, orig_edge),
                },
            )
        })?;
        let mut center_line = b_spline_kind_of(brep, e_curve)?
            .ok_or_else(|| {
                let curve_type = curve_of(brep, e_curve).map_or(0, Curve::type_code);
                failed(
                    OP_EDGEUSE,
                    OffsetFailure::CurveKindUnsupported {
                        edge: input_edge(brep, orig_edge),
                        curve_type,
                    },
                )
            })?
            .copy(k)?;

        // get OrigEU->Edge interval (snapped by the trims below)
        let mut edge_ivl = brep.edge_interval(orig_edge)?;

        // Let RailCurves = 3dCurve Copies of offsetEdge->Curves - trimmed to edge intervals
        let mut rail1: Option<BSplineCurve> = None;
        let mut rail2: Option<BSplineCurve> = None;
        if let Some(off) = offset_edgeuse {
            let off_edge = brep
                .edgeuse_edge(off)?
                .ok_or(dangling("edge use without edge"))?;
            if let Some(h) = brep.edge_create_trimmed_nurbs_curve(k, off_edge)? {
                rail1 = b_spline_of(brep, h)?;
            }
        }
        if let Some(other_off) = other_offset_edgeuse {
            let off_edge = brep
                .edgeuse_edge(other_off)?
                .ok_or(dangling("edge use without edge"))?;
            if let Some(h) = brep.edge_create_trimmed_nurbs_curve(k, off_edge)? {
                rail2 = b_spline_of(brep, h)?;
            }
        }
        if shell_tangent_gap {
            if let (Some(off), Some(other_off)) = (offset_edgeuse, other_offset_edgeuse) {
                let cl_pv = center_line.evaluate(k, edge_ivl.evaluate(0.5), 1, true, true)?;
                let cl_tan = cl_pv
                    .get(1)
                    .copied()
                    .ok_or(dangling("centre line tangent"))?;
                self.reconcile_shell_tangent_rails(
                    k,
                    brep,
                    executive,
                    [
                        ShellTangentInput {
                            orig_eu: original_edgeuse,
                            off_eu: off,
                            rail: &mut rail1,
                        },
                        ShellTangentInput {
                            orig_eu: other_original_edgeuse,
                            off_eu: other_off,
                            rail: &mut rail2,
                        },
                    ],
                    cl_tan,
                )?;
            }
        }
        if rail1.is_none() {
            // make temporary copy of the OrigEU->UVTrimCurve trimmed to sEdgeIvl
            // (UV trim curves are optional on a valid body, and nothing made this one)
            let uv = brep
                .edgeuse_uv_trim_curve(original_edgeuse)?
                .ok_or_else(|| {
                    failed(
                        OP_EDGEUSE,
                        OffsetFailure::EdgeuseHasNoUvTrim {
                            edge: input_edge(brep, orig_edge),
                        },
                    )
                })?;
            let mut uv_copy = curve_of(brep, uv)?.copy(k)?;
            uv_copy.trim(k, &mut edge_ivl, TrimMode::Notify)?; // may snap sIvl by tol to existing knots

            // make an offset surface from origEU->Face->Surface
            let surface = brep
                .face_surface(orig_face)?
                .ok_or_else(|| face_without_surface(brep, orig_face))?;
            let fu = brep
                .edgeuse_faceuse(original_edgeuse)?
                .ok_or(dangling("edge use without face use"))?;
            let sign = if brep.faceuse_orientation(fu)? == OrientType::Same {
                1.0
            } else {
                -1.0
            };

            // let pRail1Curve = approximation of the 3dCurve on the offset surface
            rail1 = Some(offset_surface_rail(
                k,
                brep,
                surface,
                uv_copy,
                sign * self.offset_distance,
                false,
                rail2.as_ref(),
                self.this_approx_tol_3d,
                ApproximateCurveFlags {
                    create_analytics: true,
                    match_parameterization: false,
                    just_copy_b_splines: false,
                },
            )?);
        } // end not given an OffsetEdgeuse check

        // When not given an OtherOffsetEdgeuse - make a Rail2Curve by approximating OtherOrigEU->UVTrimCurve Offset
        if rail2.is_none() {
            let uv = brep
                .edgeuse_uv_trim_curve(other_original_edgeuse)?
                .ok_or_else(|| {
                    failed(
                        OP_EDGEUSE,
                        OffsetFailure::EdgeuseHasNoUvTrim {
                            edge: input_edge(brep, orig_edge),
                        },
                    )
                })?;
            let mut uv_copy = curve_of(brep, uv)?.copy(k)?;
            uv_copy.trim(k, &mut edge_ivl, TrimMode::Notify)?;

            let surface = brep
                .face_surface(other_orig_face)?
                .ok_or_else(|| face_without_surface(brep, other_orig_face))?;
            let fu = brep
                .edgeuse_faceuse(other_original_edgeuse)?
                .ok_or(dangling("edge use without face use"))?;
            let sign = if brep.faceuse_orientation(fu)? == OrientType::Same {
                1.0
            } else {
                -1.0
            };

            rail2 = Some(offset_surface_rail(
                k,
                brep,
                surface,
                uv_copy,
                sign * self.offset_distance,
                false,
                Some(rail1.as_ref().ok_or(dangling("rail 1"))?),
                self.this_approx_tol_3d,
                ApproximateCurveFlags {
                    create_analytics: true,
                    match_parameterization: false,
                    just_copy_b_splines: false,
                },
            )?);
        } // end not given an OtherOffsetEdgeuse check

        // Make sure intervals of rail curves are the same
        let mut rail1 = rail1.ok_or(dangling("rail 1"))?;
        let mut rail2 = rail2.ok_or(dangling("rail 2"))?;
        let ivl1 = rail1.natural_interval();
        let ivl2 = rail2.natural_interval();
        if !one_interval(&ivl1, &ivl2) {
            // Non syncronized edgeuses
            return Err(failed(
                OP_EDGEUSE,
                OffsetFailure::RailIntervalsDiffer {
                    first: [ivl1.min(), ivl1.max()],
                    second: [ivl2.min(), ivl2.max()],
                },
            ));
        }

        // get Rail1Curve/Rail2Curve max distance
        let max_dist = Curve::from(rail1.clone())
            .curve_max_distance_between(
                k,
                &rail1.natural_interval(),
                &Curve::from(rail2.clone()),
                rail2.natural_interval().min(),
                rail2.natural_interval().max(),
                30,
                None,
            )?
            .distance;

        // When railCurves are within 10*Tolerance of each other
        let e_tol = brep.edge_tolerance(orig_edge)?;
        if max_dist < e_tol * 10.0 {
            // don't build a capSurface - just increase railCurve tolerances and return
            if let Some(off) = offset_edgeuse {
                let e = brep
                    .edgeuse_edge(off)?
                    .ok_or(dangling("edge use without edge"))?;
                brep.set_edge_tolerance(k, e, max_dist * 2.0)?;
            }
            if let Some(other_off) = other_offset_edgeuse {
                let e = brep
                    .edgeuse_edge(other_off)?
                    .ok_or(dangling("edge use without edge"))?;
                brep.set_edge_tolerance(k, e, max_dist * 2.0)?;
            }
            return Ok(out);
        }

        // regularize the railCurve knot vectors by inserting knots into large spans
        if rail1.degree()? == 3 {
            rail1.dampen_knot_spacing(2.0, 3)?;
        }
        if rail2.degree()? == 3 {
            rail2.dampen_knot_spacing(2.0, 3)?;
        }

        // The offset edgeuses must be syncronized but may only be a subset of
        // the original edge.  Therefore we do a trim just to make sure.

        // get Rail1Curve StartPoint
        let rail1_ivl = rail1.natural_interval();
        let mut pnt1 = rail1.evaluate_point(rail1_ivl.min())?;

        // get CenterLine StartPoint
        let mut center_ivl = center_line.natural_interval();
        let mut pnt2 = center_line.evaluate_point(k, center_ivl.min())?;

        // When StartPoints Gap != OffsetDistance to within tolerance
        if (distance(pnt1, pnt2) - self.offset_distance).abs() > self.this_approx_tol_3d {
            // drop Rail1Curve StartPoint to CenterLine (SmBSplineCurve::Evaluate: no
            // non-zero tangent substitution)
            let pv = rail1.evaluate(rail1_ivl.min(), 1, true, false)?;
            let p0 = pv.first().copied().ok_or(dangling("evaluation"))?;
            let p1 = pv.get(1).copied().ok_or(dangling("evaluation"))?;
            let dropped = center_line.drop_point(
                k,
                &center_ivl,
                p0,
                Some(p1),
                1.1 * self.offset_distance,
                None,
                SolverOperation::Intersect,
            )?;
            // when Rail1Curve StartPoint dropped to CenterLine
            if dropped.success {
                // Trim CenterLine to Start dropPoint (both statuses ignored upstream and
                // passed on here, WR-658; the trim may snap sCenterIvl by tol to existing
                // knots)
                center_ivl.set_min_max(dropped.parameter, center_ivl.max())?;
                center_line.trim(k, &mut center_ivl, TrimMode::Notify)?;
            }
        } // end Rail1/CenterLine StartPoint gapSize check

        // get Rail1 and CenterLine EndPoints
        pnt1 = rail1.evaluate_point(rail1_ivl.max())?;
        pnt2 = center_line.evaluate_point(k, center_ivl.max())?;

        // When EndPoints Gap != OffsetDistance to within tolerance
        if (distance(pnt1, pnt2) - self.offset_distance).abs() > self.this_approx_tol_3d {
            // drop Rail1Curve EndPoint to CenterLine
            let pv = rail1.evaluate(rail1_ivl.max(), 1, true, false)?;
            let p0 = pv.first().copied().ok_or(dangling("evaluation"))?;
            let p1 = -pv.get(1).copied().ok_or(dangling("evaluation"))?; // "inward-pointing vector".

            // Call DropPoint() with INTERSECT, and pass a maximum allowable distance.
            let max_drop_dist = 1.1 * self.offset_distance;

            let dropped = center_line.drop_point(
                k,
                &center_ivl,
                p0,
                Some(p1),
                max_drop_dist,
                None,
                SolverOperation::Intersect,
            )?;
            // when Rail1Curve EndPoint dropped to CenterLine
            if dropped.success {
                // Trim CenterLine to End dropPoint
                center_ivl.set_min_max(center_ivl.min(), dropped.parameter)?;
                center_line.trim(k, &mut center_ivl, TrimMode::Notify)?;
            }
        } // end Rail1/CenterLine EndPoint gapSize check

        // when either railCurve is degree 3 or higher
        if rail1.degree()? > 2 || rail2.degree()? > 2 {
            // make rail1/rail2/centerLine curves compatible i.e. share a common knotVector
            // (the static routine edits the NURB part of the centre line, whatever its kind)
            if shell_tangent_gap {
                if let Some(mut made_cl) = b_spline_with_nurb(k, &center_line)? {
                    made_cl.edit_parameterization(&rail1.natural_interval())?;
                    if let Some(cl_slot) = b_spline_part_mut(&mut center_line)? {
                        *cl_slot = made_cl;
                    }
                }
            }
            let cl_part =
                b_spline_part_mut(&mut center_line)?.ok_or(dangling("centre line kind"))?;
            let mut curves = [rail1, rail2, cl_part.clone()];
            BSplineCurve::make_curves_compatible(&mut curves, EFF_ZERO_PARAM)?;
            let [r1, r2, cl] = curves;
            rail1 = r1;
            rail2 = r2;
            *cl_part = cl;
        }

        // railCurve's have been manicured - make a surface between them
        let mut new_surface: Option<BSplineSurface> = None;

        // First handle case of one face being shelling face and just
        // create a linear blend between the rails or extend the surface.
        if contains(&shell_faces, &orig_face) || contains(&shell_faces, &other_orig_face) {
            // Now that we have the curves create the geometry for the surface.
            match BSplineSurface::create_trimmed_plane_from_ruled(k, &rail1, &rail2) {
                Ok(trimmed) => {
                    for c in trimmed.trimming_curves {
                        out.trimming_curves.push(store_curve(brep, c)?);
                    }
                    out.trim_orientations = trimmed.trim_orientations;
                    new_surface = Some(trimmed.plane);
                }
                Err(
                    e @ (SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }),
                ) => return Err(e),
                // any other failure is upstream's `!= SM_SUCCESS` (e.g. the `SM_ERR` of
                // `Unitize` on the zero cross product of two collinear-derivative rails):
                // the ruled surface between the rails instead
                Err(_) => {
                    new_surface = Some(BSplineSurface::create_ruled_surface(
                        &rail1,
                        &rail2,
                        SurfParamType::U,
                    )?);
                    if shell_tangent_gap {
                        out.closing_wall = true;
                    }
                }
            }
        } // end one face is a shell face check

        // First do a quick check for the self intersecting torus situation.
        if new_surface.is_none() {
            if let Some((ref_frame, major_radius, start_angle, end_angle)) =
                center_line.is_arc(k, 10, self.this_approx_tol_3d)?
            {
                // (`&&`: the second IsArc runs only when the first succeeds)
                let rails = match is_arc(k, &rail1, 10, self.this_approx_tol_3d)? {
                    Some((_, radius_r1, _, _)) => is_arc(k, &rail2, 10, self.this_approx_tol_3d)?
                        .map(|(_, radius_r2, _, _)| (radius_r1, radius_r2)),
                    None => None,
                };
                if let Some((radius_r1, radius_r2)) = rails {
                    // Have a torus situation
                    let cl_point = center_line
                        .evaluate_point(k, center_line.natural_interval().evaluate(0.0))?;
                    let mut r1_point =
                        rail1.evaluate_point(rail1.natural_interval().evaluate(0.0))?;
                    let mut r2_point =
                        rail2.evaluate_point(rail2.natural_interval().evaluate(0.0))?;
                    let rad1 = distance(cl_point, r1_point);
                    let rad2 = distance(cl_point, r2_point);
                    if (rad1 - rad2).abs() < EFF_ZERO * (1.0 + r1_point.max_dimension()) {
                        let minor_radius = (rad1 + rad2) / 2.0;

                        // Swap and start arc so that it corresponds to the curve which is
                        // the same radius as the center line.
                        if (major_radius - radius_r2).abs() < (major_radius - radius_r1).abs() {
                            core::mem::swap(&mut r1_point, &mut r2_point);
                        }
                        let mut arc = BSplineCurve::create_arc_from_points(
                            cl_point,
                            r1_point,
                            r2_point,
                            NurbCircleParam::Quadratic,
                        )?;

                        // Make a ray going in the right direction
                        let ray_vector = ref_frame.z_axis();
                        let ray_point =
                            ref_frame.origin() - (minor_radius + major_radius) * ray_vector;

                        if major_radius - minor_radius < -EFF_ZERO {
                            // Self intersecting torus case - create a new point and a new circle
                            // (a copy of the arc goes to the store so that the solutions
                            // name an object, as upstream's name pArc)
                            let mut arc_ivl = arc.natural_interval();
                            let arc_h = store_curve(brep, Curve::from(arc.clone()))?;
                            let rays = [ray_vector];
                            // SmTol::GetZoneTol3d(pArc): the arc has no owner, so its
                            // curve branch gives the system zone tolerance
                            let zone_tol = |o: O| zone_tol_3d_of_curve(k, curve_of(brep, o)?);
                            let sols: SolutionArray<O> = curve_of(brep, arc_h)?
                                .global_point_solve(
                                    k,
                                    &arc_ivl,
                                    SolverOperation::Rayfire,
                                    ray_point,
                                    self.this_approx_tol_3d,
                                    SolutionRequested::Single,
                                    &GlobalPointSolveOptions {
                                        target_distance: None,
                                        opt_vectors: Some(&rays),
                                        handle: Some(arc_h),
                                        analytic_handle: None,
                                        zone_tol_3d: Some(ObjectZoneTol(&zone_tol)),
                                    },
                                )?;
                            if let Some(sol) = sols.get(0) {
                                let t = sol.start.param(0)?;
                                if (t - arc_ivl.min()).abs() > EFF_ZERO_SQRT {
                                    arc_ivl.set_min_max(arc_ivl.min(), t)?;
                                    arc.trim(k, &mut arc_ivl, TrimMode::Notify)?;
                                }
                            }
                        }
                        // Now Create torus
                        new_surface = Some(BSplineSurface::create_surf_of_revolution(
                            k,
                            &arc,
                            ref_frame.origin(),
                            ref_frame.z_axis(),
                            end_angle - start_angle,
                            false,
                            None,
                        )?);
                    }
                }
            }
        } // end quick check for self intersecting torus case

        // Check for case of cone or cylinder
        if new_surface.is_none() {
            if let Some((_line_pt, line_vec)) =
                center_line.is_line(k, 10, self.this_approx_tol_3d)?
            {
                if rail1.is_line(10, self.this_approx_tol_3d)?.is_some()
                    && rail2.is_line(10, self.this_approx_tol_3d)?.is_some()
                {
                    let cl_point = center_line
                        .evaluate_point(k, center_line.natural_interval().evaluate(0.0))?;
                    let r1_point = rail1.evaluate_point(rail1.natural_interval().evaluate(0.0))?;
                    let r2_point = rail2.evaluate_point(rail2.natural_interval().evaluate(0.0))?;
                    let rad1 = distance(cl_point, r1_point);
                    let rad2 = distance(cl_point, r2_point);
                    if (rad1 - rad2).abs() < EFF_ZERO * (1.0 + r1_point.max_dimension()) {
                        let mut arc = BSplineCurve::create_arc_from_points(
                            cl_point,
                            r2_point,
                            r1_point,
                            NurbCircleParam::Quadratic,
                        )?;
                        if is_arc(k, &arc, 10, self.this_approx_tol_3d)?.is_some() {
                            new_surface =
                                Some(BSplineSurface::create_linear_sweep(&mut arc, line_vec)?);
                        }
                    }
                }
            }
        } // end cone or cylinder case

        // when case is not already handled - build a surface to fill the curves with circular cross section
        let new_surface = match new_surface {
            Some(s) => s,
            None => circular_cross_section_surface(
                k,
                // SmCircularCrossSectionFSG sFSG(FALSE): the other arguments' defaults
                CircularCrossSectionFsg {
                    approximate_arcs: false,
                    ..CircularCrossSectionFsg::default()
                },
                &mut center_line,
                &mut rail1,
                &mut rail2,
                self.this_approx_tol_3d,
                false,
            )?,
        };

        // when working with analytics - turn NewSurface into Analytic when possible
        let final_surface = if self.make_analytics {
            // Copy pNewSurface, when possible as an analytic surface
            Surface::from(new_surface).copy_and_add_analytics(k)?
        } else {
            Surface::from(new_surface)
        };
        out.surface = Some(store_surface(brep, final_surface)?);
        if parted {
            for (original, off) in [
                (original_edgeuse, offset_edgeuse),
                (other_original_edgeuse, other_offset_edgeuse),
            ] {
                self.extend_trim_edges(k, brep, executive, original, None, off, None, mark)?;
            }
        }

        // (the self-intersection block is #if 0)

        // all done
        Ok(out)
    }

    /// Inspects one offset side of a deferred shell-tangent gap, returning `Ok(None)` when the
    /// edge has unsettled vertices or degenerates within its zone/edge tolerance (which acts
    /// as a no-op in `reconcile_shell_tangent_rails`, leaving the original `edgeuse_offset`
    /// curve and step-wall rail intact), or its endpoint match status and certified endpoint
    /// margins (`tau_e + tau_v` floored by the pre-`Fix_TolSizes` meeting tolerance).
    fn prepare_shell_tangent_side<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        orig_eu: O,
        off_eu: O,
    ) -> Result<Option<ShellTangentPrepared<O>>> {
        let edge = brep.edgeuse_edge(off_eu)?.ok_or(dangling("off edge"))?;
        let v1 = brep.edgeuse_vertex(off_eu)?;
        let mate = brep.edgeuse_mate(off_eu)?;
        let v2 = mate.map(|m| brep.edgeuse_vertex(m)).transpose()?.flatten();
        let p1 = v1.map(|v| brep.vertex_point(v)).transpose()?;
        let p2 = v2.map(|v| brep.vertex_point(v)).transpose()?;
        let (Some(p1), Some(p2)) = (p1, p2) else {
            return Ok(None);
        };
        // `docs/validity-and-tolerances.md` §4 (Edge test 7) & §5.1: an edge is at least
        // its tube radius `tau_e` and two points within the body's zone tolerance are one
        // point.
        let tol = brep.edge_tolerance(edge)?;
        let min_len = tol.max(brep.brep_tolerance(edge)?);
        if (p1 - p2).length() <= min_len {
            return Ok(None);
        }
        let tv1 = v1
            .map(|v| brep.vertex_tolerance(v))
            .transpose()?
            .unwrap_or(0.0)
            .max(tol);
        let tv2 = v2
            .map(|v| brep.vertex_tolerance(v))
            .transpose()?
            .unwrap_or(0.0)
            .max(tol);
        // `docs/validity-and-tolerances.md` §4 (Edge tests 16, 17) & §5.1:
        // `|C(t_end) - P_v| <= tau_e + tau_v`, floored by the pre-`Fix_TolSizes`
        // offset edge meeting tolerance `10 * max(tau_e, this_approx_tol_3d)`
        // (`extend_trim_edges` / `is_step_across_edge`).
        let meet_tol = 10.0 * max2(tol, self.this_approx_tol_3d);
        let margin1 = (tol + tv1).max(meet_tol);
        let margin2 = (tol + tv2).max(meet_tol);
        let matched = if let Some(ch) = brep.edge_curve(edge)? {
            let cv = curve_of(brep, ch)?;
            let ivl = brep.edge_interval(edge)?;
            let e0 = cv.evaluate_point(k, ivl.min())?;
            let e1 = cv.evaluate_point(k, ivl.max())?;
            ((p1 - e0).length() <= margin1 && (p2 - e1).length() <= margin2)
                || ((p1 - e1).length() <= margin1 && (p2 - e0).length() <= margin2)
        } else {
            false
        };
        Ok(Some(ShellTangentPrepared {
            orig_eu,
            off_eu,
            edge,
            v1,
            v2,
            p1,
            p2,
            tol,
            matched,
            margin1,
            margin2,
        }))
    }

    /// Validates a pre-existing matched rail's interval against its edge's stored interval,
    /// or materializes the rail when the edge's curve is analytic without a pre-built NURBS
    /// slot.
    fn ensure_matched_shell_tangent_rail<O: ClassObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        side: &ShellTangentPrepared<O>,
        rail: &mut Option<BSplineCurve>,
    ) -> Result<()> {
        if let Some(r) = rail.as_ref() {
            let e_ivl = brep.edge_interval(side.edge)?;
            let r_ivl = r.natural_interval();
            if r_ivl.is_init()
                || r_ivl.length() <= EFF_ZERO_PARAM
                || !r_ivl.is_value_on_boundary(e_ivl.min(), EFF_ZERO).0
                || !r_ivl.is_value_on_boundary(e_ivl.max(), EFF_ZERO).0
            {
                return Err(defect(OP_EDGEUSE, MATCHED_RAIL_OFF_EDGE, SM_ERR));
            }
        } else {
            let (_, r, _, _) = Self::derive_shell_tangent_curve_and_rail(
                k,
                brep,
                side.edge,
                side.p1,
                side.p2,
                side.margin1,
                side.margin2,
            )?;
            *rail = Some(r);
        }
        Ok(())
    }

    /// Rebuilds the 3D curve, certified UV trim, and step-wall rail for an unmatched side of
    /// a shell-tangent gap.
    fn rebuild_shell_tangent_side<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        side: &ShellTangentPrepared<O>,
    ) -> Result<ShellTangentRebuilt> {
        let (curve, rail, start, end) = Self::derive_shell_tangent_curve_and_rail(
            k,
            brep,
            side.edge,
            side.p1,
            side.p2,
            side.margin1,
            side.margin2,
        )?;
        // Where the own trim cannot be cut, for any reason but a cancel, the drop answers.
        let own = match Self::own_uv_trim_cut_to(k, brep, executive, side, &curve, start) {
            Err(e) if e.is_cancelled() => return Err(e),
            own => own.ok().flatten(),
        };
        let uv = match own {
            Some(uv) => uv,
            None => Self::drop_curve_onto_extended_face(
                k,
                brep,
                executive,
                side.off_eu,
                &curve,
                side.tol,
            )?,
        };
        Ok(ShellTangentRebuilt {
            curve,
            uv,
            rail,
            start,
            end,
        })
    }

    /// Normalizes both step-wall rails onto `[0, 1]` oriented along `cl_tan`.
    fn normalize_shell_tangent_rails(
        rail1: &mut Option<BSplineCurve>,
        rail2: &mut Option<BSplineCurve>,
        cl_tan: Vec3,
    ) -> Result<()> {
        if let (Some(r1), Some(r2)) = (rail1.as_mut(), rail2.as_mut()) {
            for r in [r1, r2] {
                r.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
                let r_pv = r.evaluate(0.5, 1, true, true)?;
                let r_tan = r_pv.get(1).copied().ok_or(dangling("rail tangent"))?;
                if r_tan.dot(cl_tan) < 0.0 {
                    let nat = r.natural_interval();
                    r.reverse_parameterization(&nat)?;
                    r.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
                }
            }
        }
        Ok(())
    }

    /// The edge use's own UV trim curve cut to `curve`, a part of its edge's own curve that
    /// starts at `start`, for a face whose surface's net is only an approximation (a rolling
    /// ball's round or a sweep, and an offset of one): the lift of a UV curve dropped there
    /// cannot be certified on the net ([`Self::drop_curve_onto_extended_face`]). The edge's
    /// curve and its trim share one parameter, so over a part of the edge's interval the trim
    /// lies as near the curve as it does over the whole edge, and nothing is dropped.
    ///
    /// `None` where the surface's net is exact, the edge has no curve or no trim, `curve`
    /// runs past the edge's interval, or the cut trim does not lift onto the ends and the
    /// middle of `curve` within the edge's tolerance on the extended surface: the drop then
    /// answers, or refuses, as it does without this.
    fn own_uv_trim_cut_to<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        side: &ShellTangentPrepared<O>,
        curve: &Curve,
        start: Point3,
    ) -> Result<Option<Curve>> {
        use crate::surface::surface::exact_pieces::{surface_uses_approximate_net, trim_unsnapped};

        let face = brep.edgeuse_face(side.off_eu)?.ok_or(dangling("face"))?;
        let own = brep.face_surface(face)?.ok_or(dangling("surf"))?;
        if !surface_uses_approximate_net(surface_of(brep, own)?) {
            return Ok(None);
        }
        let (Some(edge_curve), Some(trim)) = (
            brep.edge_curve(side.edge)?,
            brep.edgeuse_uv_trim_curve(side.off_eu)?,
        ) else {
            return Ok(None);
        };
        let ivl = curve.natural_interval();
        let whole = brep.edge_interval(side.edge)?;
        if ivl.min() < whole.min() - EFF_ZERO_PARAM || ivl.max() > whole.max() + EFF_ZERO_PARAM {
            return Ok(None);
        }
        let old = curve_of(brep, edge_curve)?;
        let turned = distance(start, old.evaluate_point(k, ivl.max())?)
            < distance(start, old.evaluate_point(k, ivl.min())?);
        let mut uv = curve_of(brep, trim)?.copy(k)?;
        trim_unsnapped(k, &mut uv, ivl, OP_EDGEUSE)?;
        if turned {
            uv.reverse_parameterization(k, &ivl)?;
        }
        let (extended, _) = executive.get_create_extended_surface(k, brep, own)?;
        let surface = surface_of(brep, extended)?;
        for at in [0.0, 0.5, 1.0] {
            let t = ivl.evaluate(at);
            let on = uv.evaluate_point(k, t)?;
            let lifted = surface.evaluate_point(k, Point2::new(on.x, on.y))?;
            if distance(lifted, curve.evaluate_point(k, t)?) > side.tol {
                return Ok(None);
            }
        }
        Ok(Some(uv))
    }

    /// Reconciles the boundary curves, UV trims, and step-wall rails across a deferred
    /// shell-tangent gap (`shell_tangent_gap`), replacing only an offset edge whose
    /// curve does not already span its settled vertices within the certified endpoint
    /// bound `tau_e + tau_v` (`docs/validity-and-tolerances.md` §4 Edge 16–17, §5.1).
    fn reconcile_shell_tangent_rails<O: ClassObject + SolutionObject>(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        [in1, in2]: [ShellTangentInput<'_, O>; 2],
        cl_tan: Vec3,
    ) -> Result<()> {
        let Some(s1) = self.prepare_shell_tangent_side(k, brep, in1.orig_eu, in1.off_eu)? else {
            return Ok(());
        };
        let Some(s2) = self.prepare_shell_tangent_side(k, brep, in2.orig_eu, in2.off_eu)? else {
            return Ok(());
        };
        if s1.matched && s2.matched {
            return Ok(());
        }
        if s1.matched {
            Self::ensure_matched_shell_tangent_rail(k, brep, &s1, in1.rail)?;
        }
        if s2.matched {
            Self::ensure_matched_shell_tangent_rail(k, brep, &s2, in2.rail)?;
        }

        let work1 = if s1.matched {
            None
        } else {
            Some(Self::rebuild_shell_tangent_side(k, brep, executive, &s1)?)
        };
        let work2 = if s2.matched {
            None
        } else {
            Some(Self::rebuild_shell_tangent_side(k, brep, executive, &s2)?)
        };

        // Before `replace_edge_curves` updates any shared vertex position, verify that
        // every other incident edge at each moved vertex remains within `tau_inc + tau_v`.
        let partner_for_1 = work2.as_ref().map(|w| s2.as_partner(w));
        let partner_for_2 = work1.as_ref().map(|w| s1.as_partner(w));
        for (side, work, partner) in [
            (&s1, work1.as_ref(), partner_for_1),
            (&s2, work2.as_ref(), partner_for_2),
        ] {
            if let Some(w) = work {
                for (v, pt) in [(side.v1, w.start), (side.v2, w.end)] {
                    Self::verify_vertex_move_on_incident_edges(
                        k, brep, v, pt, side.edge, side.tol, partner,
                    )?;
                }
            }
        }

        for (side, work, rail_out) in [(&s1, work1, &mut *in1.rail), (&s2, work2, &mut *in2.rail)] {
            if let Some(w) = work {
                let h_c = store_curve(brep, w.curve)?;
                let h_uv = store_curve(brep, w.uv)?;
                self.replace_edge_curves(
                    k,
                    brep,
                    side.off_eu,
                    Some(h_c),
                    Some(h_uv),
                    Some(side.orig_eu),
                )?;
                *rail_out = Some(w.rail);
            }
        }

        Self::normalize_shell_tangent_rails(in1.rail, in2.rail, cl_tan)
    }

    /// Derives a trimmed 3D curve and `[0, 1]` B-spline rail between `q1` and `q2` from
    /// `e`'s boundary curve, certifying endpoint and interior deviations against
    /// `(margin1, margin2)` directly from control nets without point sampling.
    fn derive_shell_tangent_curve_and_rail<O: ClassObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        e: O,
        q1: Point3,
        q2: Point3,
        margin1: f64,
        margin2: f64,
    ) -> Result<(Curve, BSplineCurve, Point3, Point3)> {
        let Some(ch) = brep.edge_curve(e)? else {
            let line = BSplineCurve::create_line_segment(3, q1, q2)?;
            let mut r = line.clone();
            r.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
            return Ok((Curve::from(line), r, q1, q2));
        };
        let cv = curve_of(brep, ch)?;
        let uncertified = || failed(OP_EDGEUSE, OffsetFailure::ShellTangentCurveUncertified);
        if let Some((pt, dir, eps_line)) = exact_collinear_line(cv) {
            let dir_u = dir.unitize_or_z();
            let s1 = pt + (q1 - pt).dot(dir_u) * dir_u;
            let s2 = pt + (q2 - pt).dot(dir_u) * dir_u;
            let d1 = (q1 - s1).length();
            let d2 = (q2 - s2).length();
            if d1 + eps_line > margin1 || d2 + eps_line > margin2 || (s1 - s2).length() <= EFF_ZERO
            {
                return Err(uncertified());
            }
            let line = BSplineCurve::create_line_segment(3, s1, s2)?;
            let mut r = line.clone();
            r.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
            return Ok((Curve::from(line), r, s1, s2));
        }

        let nat = cv.natural_interval();
        let dp1 = cv.drop_point(k, &nat, q1, None, margin1, None, SolverOperation::Minimize)?;
        let dp2 = cv.drop_point(k, &nat, q2, None, margin2, None, SolverOperation::Minimize)?;
        if !dp1.success
            || !dp2.success
            || dp1.distance > margin1
            || dp2.distance > margin2
            || (dp1.parameter - dp2.parameter).abs() <= EFF_ZERO_PARAM
        {
            return Err(uncertified());
        }
        let t1 = dp1.parameter;
        let t2 = dp2.parameter;
        let mut trimmed_cv = cv.copy(k)?;
        let mut ivl = Extent1d::from_min_max(t1.min(t2), t1.max(t2));
        trimmed_cv.trim(k, &mut ivl, TrimMode::Notify)?;
        if t1 > t2 {
            trimmed_cv.reverse_parameterization(k, &ivl)?;
        }
        match trimmed_cv.kind_mut() {
            CurveKind::Ellipse(e) if e.base().gw_nurb().is_none() => e.make_nurb(k)?,
            CurveKind::Hyperbola(h) if h.base().gw_nurb().is_none() => h.make_nurb(None)?,
            CurveKind::Parabola(p) if p.base().gw_nurb().is_none() => p.make_nurb(None)?,
            _ => {}
        }
        let trimmed_ivl = trimmed_cv.natural_interval();
        let c_start = trimmed_cv.evaluate_point(k, trimmed_ivl.min())?;
        let c_end = trimmed_cv.evaluate_point(k, trimmed_ivl.max())?;
        if (c_start - q1).length() > margin1 || (c_end - q2).length() > margin2 {
            return Err(uncertified());
        }
        // (an offset edge's curve, of a kind with no B-spline form)
        let src_bs = b_spline_with_nurb(k, &trimmed_cv)?.ok_or_else(|| {
            Failure::new(
                OP_EDGEUSE,
                OffsetFailure::CurveKindUnsupported {
                    edge: None,
                    curve_type: trimmed_cv.type_code(),
                },
            )
            .with_status(SM_ERR)
            .into_error()
        })?;
        let mut b_spline = src_bs.clone();
        b_spline.edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))?;
        if !is_exact_unit_reparameterization(&src_bs, &b_spline) {
            return Err(uncertified());
        }
        Ok((trimmed_cv, b_spline, c_start, c_end))
    }

    /// Projects `c3` onto the extended surface of `eu`'s owning face within `tol`
    /// (`executive.get_create_extended_surface` + `Surface::drop_curve`), requiring a
    /// certified 3D bound `<= 2 * tol` on `||ext_s(uvc(t)) - c3(t)||` over `c3`'s full
    /// interval ([`crate::surface::surface::exact_pieces::certified_lift`]).
    ///
    /// The fit's samples are within `tol`, the edge's tolerance, but a bound proved over the
    /// whole interval can pass it between them (a cut capsule's rail on its placed sphere,
    /// sampled 1.31e-5 from the surface against an edge tolerance of 1.32e-5). Twice `tol` is
    /// what the edge covers once the trim is on it: [`Self::replace_edge_curves`] gives the
    /// trim's distance as `tol` and `topology::edgeuse::p1::set_uv_trim_curve` raises the edge
    /// to twice that distance, or to the trim's proved distance where that is enclosed.
    fn drop_curve_onto_extended_face<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        eu: O,
        c3: &Curve,
        tol: f64,
    ) -> Result<Curve> {
        if !(tol.is_finite() && tol > 0.0) {
            return Err(SolidError::Unsupported {
                operation: OP_EDGEUSE,
                reason: "shell-tangent UV lift requires a positive finite tolerance",
            });
        }
        let face = brep.edgeuse_face(eu)?.ok_or(dangling("face"))?;
        let surf_h = brep.face_surface(face)?.ok_or(dangling("surf"))?;
        let (ext_surf_h, ext_dom) = executive.get_create_extended_surface(k, brep, surf_h)?;
        let raw_ext_s = surface_of(brep, ext_surf_h)?;
        if crate::surface::surface::exact_pieces::surface_uses_approximate_net(raw_ext_s) {
            return Err(SolidError::Unsupported {
                operation: OP_EDGEUSE,
                reason: crate::surface::surface::exact_pieces::APPROXIMATE_NET_REASON,
            });
        }
        let ext_s = raw_ext_s.clone_for_evaluation()?;
        let c3_ivl = c3.natural_interval();
        let dropped =
            ext_s.drop_curve::<NoObject>(k, &ext_dom, c3, &c3_ivl, tol, false, None, true)?;
        let drop_dev = det::hypot(dropped.max_drop_to_surf, dropped.max_approx_dev);
        if dropped.uv_curves.is_empty() || !drop_dev.is_finite() || drop_dev > tol {
            return Err(SolidError::Unsupported {
                operation: OP_EDGEUSE,
                reason: "a UV curve's lift is farther than the tolerance from its 3D curve",
            });
        }
        let unmatched = || failed(OP_EDGEUSE, OffsetFailure::ShellTangentUvUnmatched);
        let uvc = match <[Curve; 1]>::try_from(dropped.uv_curves) {
            Ok([candidate]) => {
                let uv_ivl = candidate.natural_interval();
                if !uv_ivl.is_value_on_boundary(c3_ivl.min(), EFF_ZERO).0
                    || !uv_ivl.is_value_on_boundary(c3_ivl.max(), EFF_ZERO).0
                {
                    return Err(unmatched());
                }
                candidate
            }
            Err(uv_curves) => {
                // When extending a bounded surface (e.g. a half-cylinder) closes it into a
                // periodic surface, an edge along that periodic seam drops to two
                // full-interval UV seam branches (`u_min` and `u_max`, or `v_min` and
                // `v_max`). Select the full-interval branch on `eu`'s side of the face using
                // its existing UV trim curve (`extend_trim_edges`,
                // `extended_sides_keeping_parameters`).
                let edge = brep.edgeuse_edge(eu)?.ok_or(dangling("edge"))?;
                // (an offset edge use, whose edge names none of the input's)
                let orig_uv_h = brep.edgeuse_uv_trim_curve(eu)?.ok_or_else(|| {
                    Failure::new(OP_EDGEUSE, OffsetFailure::EdgeuseHasNoUvTrim { edge: None })
                        .with_status(SM_ERR)
                        .into_error()
                })?;
                let orig_mid = curve_of(brep, orig_uv_h)?
                    .evaluate_point(k, brep.edge_interval(edge)?.evaluate(0.5))?;
                let mut best: Option<Curve> = None;
                let mut min_dist = BIG_DOUBLE;
                for cand in uv_curves {
                    let uv_ivl = cand.natural_interval();
                    if !uv_ivl.is_value_on_boundary(c3_ivl.min(), EFF_ZERO).0
                        || !uv_ivl.is_value_on_boundary(c3_ivl.max(), EFF_ZERO).0
                    {
                        continue;
                    }
                    let sols: SolutionArray<NoObject> = cand.global_point_solve(
                        k,
                        &uv_ivl,
                        SolverOperation::Minimize,
                        orig_mid,
                        EFF_ZERO_SQRT,
                        SolutionRequested::Single,
                        &GlobalPointSolveOptions::default(),
                    )?;
                    let nearer = sols
                        .get(0)
                        .map(|sol| sol.start.solution_value)
                        .filter(|&value| value < min_dist);
                    if let Some(value) = nearer {
                        min_dist = value;
                        best = Some(cand);
                    }
                }
                best.ok_or_else(unmatched)?
            }
        };
        crate::surface::surface::exact_pieces::certified_lift(
            k,
            &ext_s,
            &uvc,
            c3,
            c3_ivl,
            2.0 * tol,
        )?;
        Ok(uvc)
    }

    /// Verifies that moving `opt_v` to `moved_pt` keeps every other incident edge's
    /// endpoint at `opt_v` within `tau_inc + tau_v` (`AssertValid` Edge tests 16–17,
    /// with `tau_v >= max(tau_self, tau_inc)` after `Fix_TolSizes`,
    /// `docs/validity-and-tolerances.md` §5.1).
    pub(crate) fn verify_vertex_move_on_incident_edges<O: ClassObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        opt_v: Option<O>,
        moved_pt: Point3,
        self_edge: O,
        self_tol: f64,
        partner_rebuilt: Option<RebuiltPartnerEdge<O>>,
    ) -> Result<()> {
        let Some(v) = opt_v else {
            return Ok(());
        };
        let too_far = |moved, bound| {
            failed(
                OP_EDGEUSE,
                OffsetFailure::ShellTangentVertexMoveTooFar { moved, bound },
            )
        };
        let cur_pt = brep.vertex_point(v)?;
        let raw_v_tol = brep.vertex_tolerance(v)?;
        for inc_e in brep.vertex_edges(v)? {
            if inc_e == self_edge {
                continue;
            }
            if let Some(p) = partner_rebuilt {
                if inc_e == p.edge {
                    let eff_v_tol = raw_v_tol.max(self_tol).max(p.tol);
                    let bound = p.tol + eff_v_tol;
                    for (end_vertex, end) in [(p.v1, p.start), (p.v2, p.end)] {
                        let moved = (moved_pt - end).length();
                        if end_vertex == Some(v) && moved > bound {
                            return Err(too_far(moved, bound));
                        }
                    }
                    continue;
                }
            }
            if (moved_pt - cur_pt).length() <= EFF_ZERO || brep.edge_curve(inc_e)?.is_none() {
                continue;
            }
            let inc_tol = brep.edge_tolerance(inc_e)?;
            let eff_v_tol = raw_v_tol.max(self_tol).max(inc_tol);
            let bound = inc_tol + eff_v_tol;
            for inc_eu in brep.edge_edgeuses(inc_e)? {
                if brep.edgeuse_vertex(inc_eu)? == Some(v) {
                    let end_pt =
                        edgeuse_normalized_evaluate(k, brep, inc_eu, 0.0, false, false, false)?;
                    let moved = (moved_pt - end_pt).length();
                    if (cur_pt - end_pt).length() <= bound && moved > bound {
                        return Err(too_far(moved, bound));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Input edgeuses and rail slot for one side of `reconcile_shell_tangent_rails`.
struct ShellTangentInput<'a, O> {
    orig_eu: O,
    off_eu: O,
    rail: &'a mut Option<BSplineCurve>,
}

/// Settled endpoint data and endpoint-match margins for one side of a shell-tangent gap.
struct ShellTangentPrepared<O> {
    orig_eu: O,
    off_eu: O,
    edge: O,
    v1: Option<O>,
    v2: Option<O>,
    p1: Point3,
    p2: Point3,
    tol: f64,
    matched: bool,
    margin1: f64,
    margin2: f64,
}

impl<O: Copy> ShellTangentPrepared<O> {
    fn as_partner(&self, rebuilt: &ShellTangentRebuilt) -> RebuiltPartnerEdge<O> {
        RebuiltPartnerEdge {
            edge: self.edge,
            tol: self.tol,
            v1: self.v1,
            start: rebuilt.start,
            v2: self.v2,
            end: rebuilt.end,
        }
    }
}

/// Rebuilt 3D curve, certified UV trim, and step-wall rail for one side of a shell-tangent gap.
struct ShellTangentRebuilt {
    curve: Curve,
    uv: Curve,
    rail: BSplineCurve,
    start: Point3,
    end: Point3,
}

/// Candidate rebuilt partner rail endpoints checked before mutating shared vertices.
#[derive(Clone, Copy)]
pub(crate) struct RebuiltPartnerEdge<O> {
    edge: O,
    tol: f64,
    v1: Option<O>,
    start: Point3,
    v2: Option<O>,
    end: Point3,
}

/// Returns `(origin, direction, eps_line)` when `cv` is an exact line (`eps_line = 0`) or a
/// 3D positive-weight B-spline whose control polygon is collinear to machine precision,
/// bounding `sup_t dist(cv(t), line(origin, direction)) <= eps_line` in outward-rounded [`Ivl`]
/// arithmetic via NURBS convex-hull containment and convexity of Euclidean point-to-line
/// distance. Curved conics and non-collinear B-splines return `None`.
pub(crate) fn exact_collinear_line(cv: &Curve) -> Option<(Point3, Vec3, f64)> {
    use crate::blend::fillet_section::series::{v_sub, V3};

    if cv.dim() != 3 {
        return None;
    }
    match cv.kind() {
        CurveKind::Line(l) => {
            let (pt, dir) = l.is_line();
            (dir.length() > EFF_ZERO).then_some((pt, dir, 0.0))
        }
        CurveKind::BSpline(bs) => {
            let nurb = bs.gw_nurb()?;
            let cpts = nurb.cpts();
            if cpts.len() < 2 {
                return None;
            }
            let rational = nurb.is_rational();
            let to_ivl_pt = |cp: &crate::nurbs::math::CPoint| -> Option<V3<Ivl>> {
                if rational {
                    if !(cp.w.is_finite() && cp.w > 0.0) {
                        return None;
                    }
                    let inv_w = Ivl::from(1.0) / Ivl::from(cp.w);
                    Some(V3 {
                        x: Ivl::from(cp.x) * inv_w,
                        y: Ivl::from(cp.y) * inv_w,
                        z: Ivl::from(cp.z) * inv_w,
                    })
                } else {
                    Some(V3 {
                        x: Ivl::from(cp.x),
                        y: Ivl::from(cp.y),
                        z: Ivl::from(cp.z),
                    })
                }
            };
            let p0 = to_ivl_pt(cpts.first()?)?;
            let pn = to_ivl_pt(cpts.last()?)?;
            let d_ivl = v_sub(pn, p0);
            let d_len = (d_ivl.x * d_ivl.x + d_ivl.y * d_ivl.y + d_ivl.z * d_ivl.z).sqrt();
            if !(d_len.lo.is_finite() && d_len.lo > EFF_ZERO) {
                return None;
            }
            let scale = 1.0 + p0.x.mag().max(p0.y.mag()).max(p0.z.mag()).max(d_len.hi);
            let mut eps_line = 0.0_f64;
            for cp in cpts.iter().skip(1).take(cpts.len().saturating_sub(2)) {
                let pi = to_ivl_pt(cp)?;
                let rel = v_sub(pi, p0);
                let cr = V3 {
                    x: rel.y * d_ivl.z - rel.z * d_ivl.y,
                    y: rel.z * d_ivl.x - rel.x * d_ivl.z,
                    z: rel.x * d_ivl.y - rel.y * d_ivl.x,
                };
                let cr_norm_hi = (cr.x * cr.x + cr.y * cr.y + cr.z * cr.z).sqrt().hi;
                let dist_hi = (Ivl::from(cr_norm_hi) / d_len).hi;
                if !dist_hi.is_finite() {
                    return None;
                }
                eps_line = eps_line.max(dist_hi);
            }
            if eps_line > EFF_ZERO * scale {
                return None;
            }
            let pt0 = cpts.first()?.to_euclid();
            let ptn = cpts.last()?.to_euclid();
            let dir = ptn - pt0;
            if dir.length() <= EFF_ZERO {
                return None;
            }
            Some((pt0, dir, eps_line + 2.0 * f64::EPSILON * scale))
        }
        _ => None,
    }
}

/// Verifies directly on the NURBS nets that `unit` on `[0, 1]` is an affine knot
/// reparameterization of `src` with identical degree, rationality, and homogeneous control
/// points (so both curves trace the exact same 3D locus by affine invariance of B-spline basis
/// functions, without point sampling).
fn is_exact_unit_reparameterization(src: &BSplineCurve, unit: &BSplineCurve) -> bool {
    use crate::blend::fillet_section::interval::Ivl;

    let (Some(n1), Some(n2)) = (src.gw_nurb(), unit.gw_nurb()) else {
        return false;
    };
    if n1.degree() != n2.degree()
        || n1.is_rational() != n2.is_rational()
        || n1.cpts().len() != n2.cpts().len()
    {
        return false;
    }
    for (c1, c2) in n1.cpts().iter().zip(n2.cpts().iter()) {
        if c1.x.to_bits() != c2.x.to_bits()
            || c1.y.to_bits() != c2.y.to_bits()
            || c1.z.to_bits() != c2.z.to_bits()
            || c1.w.to_bits() != c2.w.to_bits()
        {
            return false;
        }
    }
    let (u1, u2) = (n1.knots(), n2.knots());
    let Some(m) = u1.len().checked_sub(1) else {
        return false;
    };
    let p = n1.degree();
    if u1.len() != u2.len() || 2_usize.saturating_mul(p).saturating_add(1) > u1.len() {
        return false;
    }
    if u2.windows(2).any(|w| match (w.first(), w.get(1)) {
        (Some(&a), Some(&b)) => !(a.is_finite() && b.is_finite() && a <= b),
        _ => true,
    }) {
        return false;
    }
    let (Some(&first), Some(&last), Some(&u2_first), Some(&u2_last)) =
        (u1.first(), u1.last(), u2.first(), u2.last())
    else {
        return false;
    };
    if u1
        .iter()
        .zip(u2.iter())
        .all(|(k1, k2)| k1.to_bits() == k2.to_bits())
    {
        return u2_first.abs() <= EFF_ZERO && (u2_last - 1.0).abs() <= EFF_ZERO;
    }
    let span = Ivl::from(last) - Ivl::from(first);
    if !(span.lo.is_finite() && span.lo > EFF_ZERO_PARAM) {
        return false;
    }
    for (idx, (&k1, &k2)) in u1.iter().zip(u2.iter()).enumerate() {
        if idx <= p {
            if k2 != 0.0 {
                return false;
            }
        } else if idx >= m.saturating_sub(p) {
            if k2 != 1.0 {
                return false;
            }
        } else {
            let ideal = (Ivl::from(k1) - Ivl::from(first)) / span;
            let pad = 4.0 * f64::EPSILON;
            if k2 < ideal.lo - pad || k2 > ideal.hi + pad {
                return false;
            }
        }
    }
    true
}

// ---- the local-operation variant --------------------------------------------------------------

/// The geometry creator of local operations (`SmLocalOperationGeometryCreation`):
/// the offset surfaces are given per face.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalOperationGeometryCreation<O> {
    /// The base object (its `m_bMakeAnalytics` is `FALSE`).
    pub base: OffsetGeometryCreation,
    /// `m_vFaces`.
    pub faces: Vec<O>,
    /// `m_vSurfaces`: the surface replacing each face's.
    pub surfaces: Vec<O>,
}

impl<O: Copy + PartialEq> LocalOperationGeometryCreation<O> {
    /// The creator over the owned-geometry face adapter ([`FaceOffsetBrep`]) of the
    /// executive: [`LocalOperationGeometryCreation::new`] without the handle bounds.
    pub(crate) fn from_handles(
        offset_distance: f64,
        this_approx_tol_3d: f64,
        faces: Vec<O>,
        surfaces: Vec<O>,
    ) -> Self {
        let mut base = OffsetGeometryCreation::new(offset_distance, this_approx_tol_3d);
        base.make_analytics = false;
        Self {
            base,
            faces,
            surfaces,
        }
    }

    /// [`LocalOperationGeometryCreation::faceuse_offset`] over the face adapter: the
    /// surface listed for the face use's face, as it is (`m_bMakeAnalytics` is `FALSE`
    /// from this constructor on, and its only caller, the executive's `build_local`, asks
    /// at once, so the reparameterisation and analytic copy are never reached).
    pub(crate) fn faceuse_offset_with_backend(
        &self,
        brep: &mut impl FaceOffsetBrep<O>,
        original_faceuse: O,
    ) -> Result<(Option<O>, SsiData<O>)> {
        let face = brep
            .faceuse_face(original_faceuse)?
            .ok_or(dangling("face use without face"))?;
        let Some(index) = self.faces.iter().position(|f| *f == face) else {
            return Err(failed(OP_LOCAL, OffsetFailure::LocalFaceNotListed));
        };
        let new_surface = self
            .surfaces
            .get(index)
            .copied()
            .ok_or(dangling("surface list shorter than the face list"))?;
        Ok((Some(new_surface), SsiData::default()))
    }
}

impl<O: ClassObject + SolutionObject> LocalOperationGeometryCreation<O> {
    /// `SmLocalOperationGeometryCreation(dOffsetDistance, dThisApproxTol3d, rFaces,
    /// rSurfaces)`.
    #[must_use]
    pub fn new(offset_distance: f64, this_approx_tol_3d: f64, faces: &[O], surfaces: &[O]) -> Self {
        let mut base = OffsetGeometryCreation::new(offset_distance, this_approx_tol_3d);
        base.make_analytics = false;
        Self {
            base,
            faces: faces.to_vec(),
            surfaces: surfaces.to_vec(),
        }
    }

    /// `SmLocalOperationGeometryCreation::FaceuseOffset`: the surface listed for the
    /// face use's face (reparameterised to the face surface's natural domain and
    /// copied as an analytic surface when `m_bMakeAnalytics`, which the constructor
    /// clears). `skip_self_intersection` is `NotUsed`; the self-intersections are
    /// always empty.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the face is not listed; `SER` of the analytic copy;
    /// [`SolidError::InvalidInput`] for a face use without face, a face without
    /// surface or a listed face without surface (upstream dereferences them).
    pub fn faceuse_offset(
        &self,
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        original_faceuse: O,
        skip_self_intersection: bool,
    ) -> Result<(Option<O>, SsiData<O>)> {
        let _ = skip_self_intersection;
        // init output
        let self_intersections = SsiData::default();

        // locals
        let face = brep
            .faceuse_face(original_faceuse)?
            .ok_or(dangling("face use without face"))?;

        let Some(index) = self.faces.iter().position(|f| *f == face) else {
            return Err(failed(OP_LOCAL, OffsetFailure::LocalFaceNotListed));
        };

        let mut new_surface = self
            .surfaces
            .get(index)
            .copied()
            .ok_or(dangling("surface list shorter than the face list"))?;

        if self.base.make_analytics {
            // (pFace->GetSurface() is dereferenced only here)
            let sur = brep
                .face_surface(face)?
                .ok_or(dangling("face without surface"))?;
            let old_domain = surface_of(brep, sur)?.natural_uv_domain_with_nurb(k)?;
            // Reparameterize's status is ignored upstream; passed on here (WR-658)
            {
                let s = brep
                    .surface_mut(new_surface)
                    .ok_or(dangling("surface handle cannot be resolved"))?;
                s.reparameterize(k, &old_domain)?;
            }
            // Copy pS, when possible as an analytic surface (the listed surface is deleted)
            let mut analytic = surface_of(brep, new_surface)?.copy_and_add_analytics(k)?;
            if let SurfaceKind::OffsetSurface(offset) = analytic.kind_mut() {
                // SM_CAST_PTR(SmOffsetSurface, pAnalyticS)
                offset.set_allow_extension(false);
            }
            new_surface = store_surface(brep, analytic)?;
        }

        Ok((Some(new_surface), self_intersections))
    }
}

/// Where a UV curve piece lies against a domain, each point within the kernel's UV
/// point tolerance `EFF_ZERO_SQRT * (1 + |uv|)` ([`uv_piece_in_domain`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum PieceInDomain {
    /// Every point of the piece is inside, certified by control-point hulls.
    Inside,
    /// A point of the piece is outside, at this distance from the domain.
    Outside(f64),
    /// Neither was settled within [`PIECE_SPLIT_DEPTH`] and [`PIECE_SEGMENT_BUDGET`].
    Undecided,
}

/// The deepest halving of one Bezier segment by [`uv_piece_in_domain`].
const PIECE_SPLIT_DEPTH: u32 = 40;
/// The most Bezier segments [`uv_piece_in_domain`] looks at.
const PIECE_SEGMENT_BUDGET: usize = 4096;

/// Whether every point of `piece` is inside `domain`, each within the UV point
/// tolerance `EFF_ZERO_SQRT * (1 + |uv|)` (#21743). The check is not upstream.
///
/// Each Bezier segment of the curve is checked in turn:
/// - **Witness.** Its end points are points of the curve. One that is outside its
///   tolerance proves the piece leaves the domain.
/// - **Certificate.** With positive weights, the box of its Euclidean control points
///   holds the segment. Every point `q` of that box has `|q| >= m`, where `m` is the
///   box's least max-norm, so its tolerance is at least `t = EFF_ZERO_SQRT * (1 + m)`.
///   A box inside the domain grown by `t` therefore certifies the whole segment.
/// - **Otherwise** the segment is halved by de Casteljau and both halves are checked.
///
/// The work is a loop over an explicit stack, left to right, bounded by
/// [`PIECE_SPLIT_DEPTH`] and [`PIECE_SEGMENT_BUDGET`].
fn uv_piece_in_domain(piece: &BSplineCurve, domain: &Extent2d) -> Result<PieceInDomain> {
    let nurb = piece.nurb_ref()?;
    let p = nurb.degree();
    let mut stack: Vec<(Vec<crate::nurbs::math::CPoint>, u32)> = Vec::new();
    for seg in nurb.decompose_bez()?.into_iter().rev() {
        stack.push((seg.cpts().to_vec(), 0));
    }
    let point_tol = |q: Vec3| EFF_ZERO_SQRT * (1.0 + q.max_dimension());
    // the least |x| over [a, b]
    let nearest = |a: f64, b: f64| {
        if a > 0.0 {
            a
        } else if b < 0.0 {
            -b
        } else {
            0.0
        }
    };
    let (lo_d, hi_d) = (domain.min(), domain.max());
    let mut visited = 0usize;
    let mut undecided = false;
    while let Some((pw, depth)) = stack.pop() {
        visited += 1;
        for q in [pw.first(), pw.last()].into_iter().flatten() {
            let q = q.to_euclid();
            let (inside, outside) = domain.contains_point_dist(Point2::new(q.x, q.y), point_tol(q));
            if !inside {
                return Ok(PieceInDomain::Outside(outside));
            }
        }
        if pw.iter().any(|c| c.w != NOW && c.w <= 0.0) {
            // (no hull property without positive weights)
            undecided = true;
            continue;
        }
        let (mut lo, mut hi) = (
            Point2::new(f64::INFINITY, f64::INFINITY),
            Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
        );
        for c in &pw {
            let e = c.to_euclid();
            lo = Point2::new(lo.x.min(e.x), lo.y.min(e.y));
            hi = Point2::new(hi.x.max(e.x), hi.y.max(e.y));
        }
        let t = EFF_ZERO_SQRT * (1.0 + nearest(lo.x, hi.x).max(nearest(lo.y, hi.y)));
        if lo.x >= lo_d.x - t && hi.x <= hi_d.x + t && lo.y >= lo_d.y - t && hi.y <= hi_d.y + t {
            continue;
        }
        if depth >= PIECE_SPLIT_DEPTH || visited >= PIECE_SEGMENT_BUDGET {
            undecided = true;
            continue;
        }
        let (left, right) = crate::nurbs::bezier::split(&pw, p, 0.5)?;
        stack.push((right, depth + 1));
        stack.push((left, depth + 1));
    }
    Ok(if undecided {
        PieceInDomain::Undecided
    } else {
        PieceInDomain::Inside
    })
}

/// How far the curve `handle`, trimmed to `trim`, lies from the middle of `edgeuse`'s old edge:
/// the rule by which the curves of an intersection are ranked as the edge's offset, and by which
/// one left out is compared with the one chosen (`mate_edges`). The middle of the trimmed
/// interval is measured; for a standalone closed edge ([`is_standalone_closed_edge`], its seam
/// phase unpinned) and a trim closed within `tol`, the trimmed curve's nearest point, the middle
/// where that point is not found.
///
/// # Errors
///
/// Those of the edge use's evaluation, [`Curve::is_closed`], [`Curve::drop_point`] and
/// [`Curve::evaluate_point`]; a curve handle that cannot be resolved.
fn distance_from_old_middle<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    edgeuse: O,
    handle: O,
    trim: &Extent1d,
    tol: f64,
) -> Result<f64> {
    // FALSE = 3d Eval
    let orig_mid = edgeuse_normalized_evaluate(k, brep, edgeuse, 0.5, false, false, true)?;
    let standalone_closed = is_standalone_closed_edge(brep, edgeuse)?;
    let curve = curve_of(brep, handle)?;
    let sample_pnt = if standalone_closed && curve.is_closed(k, trim, tol)? {
        let dropped = curve.drop_point(
            k,
            trim,
            orig_mid,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if dropped.success {
            curve.evaluate_point(k, dropped.parameter)?
        } else {
            curve.evaluate_point(k, trim.evaluate(0.5))?
        }
    } else {
        curve.evaluate_point(k, trim.evaluate(0.5))?
    };
    Ok(distance(sample_pnt, orig_mid))
}

/// Whether `edgeuse`'s edge is a standalone closed loop edge whose single vertex has no
/// other incident edges (so its seam phase is unpinned).
fn is_standalone_closed_edge<O: ClassObject + SolutionObject>(
    brep: &mut impl OffsetBrep<O>,
    edgeuse: O,
) -> Result<bool> {
    let edge = brep
        .edgeuse_edge(edgeuse)?
        .ok_or(dangling("edge use without edge"))?;
    if !brep.edge_is_closed(edge)? {
        return Ok(false);
    }
    let Some(vertex) = brep.edgeuse_vertex(edgeuse)? else {
        return Ok(false);
    };
    Ok(brep.vertex_edges(vertex)?.len() == 1)
}

/// Twice the signed area vector of a closed curve sampled over `ivl`: invariant to both
/// seam phase and rigid translation, and negated when the curve is reversed.
fn closed_curve_signed_area(k: &Kernel, curve: &Curve, ivl: &Extent1d) -> Result<Vec3> {
    Ok(sampled_loop(|t| curve.evaluate_point(k, ivl.evaluate(t)))?.area)
}

/// A loop sampled by [`sampled_loop`].
struct SampledLoop {
    /// Twice its signed area vector, the loop closed by its chord.
    area: Vec3,
    /// From its start to its end: nothing in space, a period for a loop round a periodic
    /// surface in its UV space.
    advance: Vec3,
    /// The length of its samples' polygon.
    length: f64,
}

/// The loop `point` runs along for parameters from 0 to 1, by 16 chords.
fn sampled_loop(mut point: impl FnMut(f64) -> Result<Point3>) -> Result<SampledLoop> {
    const SAMPLES: u32 = 16;
    let p0 = point(0.0)?;
    let mut prev = p0;
    let mut area = Vec3::ZERO;
    let mut length = 0.0;
    for i in 1..=SAMPLES {
        let cur = point(f64::from(i) / f64::from(SAMPLES))?;
        area += (prev - p0).cross(cur - p0);
        length += (cur - prev).length();
        prev = cur;
    }
    Ok(SampledLoop {
        area,
        advance: prev - p0,
        length,
    })
}

/// Whether the closed curve `curve_3d`, `uv` on the offset of `edgeuse`'s face, runs round
/// the same side of the face's UV space as `edgeuse`'s closed edge, both taken in the same
/// direction in space: each round a period the same way, or neither and the same way round
/// in UV space.
fn runs_round_same_side<O: ClassObject + SolutionObject>(
    k: &Kernel,
    brep: &mut impl OffsetBrep<O>,
    edgeuse: O,
    curve_3d: O,
    uv: O,
) -> Result<bool> {
    let [was, was_uv] = [false, true].map(|in_uv| {
        sampled_loop(|t| edgeuse_normalized_evaluate(k, brep, edgeuse, t, in_uv, false, true))
    });
    let [now, now_uv] = [curve_3d, uv].map(|curve| {
        let curve = curve_of(brep, curve)?;
        let ivl = curve.natural_interval();
        sampled_loop(|t| curve.evaluate_point(k, ivl.evaluate(t)))
    });
    let (was_uv, now_uv) = (was_uv?, now_uv?);
    let along = was?.area.dot(now?.area);
    let round_period = |l: &SampledLoop| l.advance.length() > 1.0e-3 * l.length;
    Ok(match (round_period(&was_uv), round_period(&now_uv)) {
        (true, true) => along * was_uv.advance.dot(now_uv.advance) > 0.0,
        (false, false) => along * was_uv.area.dot(now_uv.area) > 0.0,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::ContactReadings;
    use crate::nurbs::math::CPoint;

    /// The quadratic `UV(t) = (t, -d - (t - 1/2)^2)` on `[0, 1]`, as a Bezier curve.
    fn dipping_uv_piece(d: f64) -> BSplineCurve {
        let pw = [
            CPoint::new(0.0, -d - 0.25, NOZ, NOW),
            CPoint::new(0.5, -d + 0.25, NOZ, NOW),
            CPoint::new(1.0, -d - 0.25, NOZ, NOW),
        ];
        BSplineCurve::from_data(2, 2, 5, 2, &pw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
            .expect("a quadratic")
    }

    /// (#34749 review) Of two curves beside an edge's offset copies the nearer one is told by what
    /// is kept of each. The copies run along `y = 0`. One curve runs 0.1 mm beside them. The other
    /// runs 1 mm beside them as far as its trim, and then comes back 0.02 mm beside them: over the
    /// whole curves it is the nearer one, over the kept intervals it is not.
    #[test]
    fn a_curve_nearer_only_past_its_trims_is_not_the_nearer_one() {
        let polyline = |points: &[[f64; 2]]| {
            let pw: Vec<CPoint> = (points.iter())
                .map(|&[x, y]| CPoint::new(x, y, 0.0, NOW))
                .collect();
            let last = points.len() - 1;
            let mut knots = vec![0.0];
            knots.extend((0..=last).map(|i| i as f64));
            knots.push(last as f64);
            let curve = BSplineCurve::from_data(3, last, last + 2, 1, &pw, &knots);
            Curve::from(curve.expect("a polyline"))
        };
        let k = Kernel::default();
        let at = |x: f64| Point3::new(x, 0.0, 0.0);
        let copies = CopiesOfEdge {
            points: vec![at(2.5), at(5.0), at(7.5)],
        };
        let right = polyline(&[[0.0, 0.1], [10.0, 0.1]]);
        let wrong = polyline(&[[0.0, 1.0], [10.0, 1.0], [10.0, 0.02], [0.0, 0.02]]);
        let nearer = |kept: &Extent1d| {
            let all = right.natural_interval();
            copies
                .nearer(&k, (&right, &all), (&wrong, kept), 1e-5)
                .unwrap()
        };
        assert_eq!(nearer(&wrong.natural_interval()), Some(false));
        assert_eq!(nearer(&Extent1d::from_min_max(0.0, 1.0)), Some(true));
    }

    /// #21744 review (CodeRabbit): the piece `(t, -d - (t - 1/2)^2)`, `d = EFF_ZERO_SQRT /
    /// 4`, stays below the domain `[0, 1]^2` and never crosses its boundary, so no crossing
    /// cuts it, and its midpoint `(1/2, -d)` is inside within the UV point tolerance. Its
    /// ends `(0, -d - 1/4)` and `(1, -d - 1/4)` are `d + 1/4` outside, and the whole-piece
    /// test finds one of them. Without it the midpoint test alone kept the piece.
    #[test]
    fn a_piece_outside_with_its_midpoint_within_tolerance_is_refused() {
        let d = EFF_ZERO_SQRT / 4.0;
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let piece = dipping_uv_piece(d);
        let mid = piece.evaluate_point(0.5).expect("the midpoint");
        let (inside, _) = domain.contains_point_dist(
            Point2::new(mid.x, mid.y),
            EFF_ZERO_SQRT * (1.0 + mid.max_dimension()),
        );
        assert!(inside, "the midpoint {mid:?} passes the midpoint test");
        assert_eq!(
            uv_piece_in_domain(&piece, &domain).expect("checked"),
            PieceInDomain::Outside(d + 0.25)
        );
    }

    /// The same parabola raised wholly into the domain (`d = -1/2`: `v` in `[1/4, 1/2]`)
    /// is certified inside. So is one whose control polygon leaves the domain while the
    /// curve does not: `d = -1/4 - 1e-3` puts the curve's `v` in `[1e-3, 1/4 + 1e-3]` and
    /// its middle control point at `v = 1/2 + 1e-3`, above a domain topped at `0.3`; one
    /// halving brings each half's control points to `v <= 1/4 + 1e-3`.
    #[test]
    fn a_piece_inside_is_certified_inside() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        assert_eq!(
            uv_piece_in_domain(&dipping_uv_piece(-0.5), &domain).expect("checked"),
            PieceInDomain::Inside
        );
        let low_top = Extent2d::from_bounds(0.0, 0.0, 1.0, 0.3);
        assert_eq!(
            uv_piece_in_domain(&dipping_uv_piece(-0.25 - 1e-3), &low_top).expect("checked"),
            PieceInDomain::Inside
        );
    }

    /// [`remove_joint_copies`] with no cap: the bound alone.
    fn remove_exact_joint_knot(curve: &mut BSplineCurve, at: f64) -> Result<f64> {
        Ok(remove_joint_copies(curve, at, usize::MAX)?.1)
    }

    #[test]
    fn periodic_branch_ambiguity_is_not_an_unmated_edge() {
        let error = mating_result::<()>(Err(SolidError::offset(
            OP_MATE,
            OffsetFailure::PeriodicBranchAmbiguous,
        )))
        .unwrap_err();
        let failure = error.failure().unwrap();
        assert_eq!(failure.operation, OP_MATE);
        assert_eq!(failure.kind(), crate::error::ErrorKind::Unsupported);
        assert!(!error.is_defect());
        assert_eq!(
            failure.reason,
            Reason::Offset(OffsetFailure::PeriodicBranchAmbiguous)
        );
        assert_eq!(
            mating_result::<()>(Err(SolidError::Unsupported {
                operation: OP_MATE,
                reason: "ordinary trim miss",
            }))
            .unwrap(),
            None
        );
        assert_eq!(
            mating_result::<()>(Err(failed(OP_MATE, OffsetFailure::ExtendedEdgeUntrimmed)))
                .unwrap(),
            None
        );
        // (solidcraft#39008) nor are faces that meet only on another branch
        let face = FaceId::from_index(0);
        assert!(
            mating_result::<()>(Err(failed(OP_MATE, OffsetFailure::FacesApart { face }))).is_err()
        );
        // a defect is passed on, never read as an edge that does not mate
        let defect =
            mating_result::<()>(Err(defect(OP_MATE, SSI_UV_CURVE_KIND, SM_ERR))).unwrap_err();
        assert!(defect.is_defect());
        assert_eq!(defect.upstream_status(), Some(SM_ERR));
        assert_eq!(mating_result(Ok(())).unwrap(), Some(()));
    }

    /// #34749 review: a mate whose replacement failed with a refusal keeps that refusal as its
    /// cause (its reason and class), and `mating_result` still passes it on, never reading it as
    /// an edge that does not mate: the pair may be half replaced. Without `half_replaced`, the
    /// refusal's class makes `mating_result` answer `None`.
    #[test]
    fn a_half_replaced_mate_keeps_its_cause_and_is_passed_on() {
        // a refusal (not a defect: `ExtendedEdgeUntrimmed` is one), so its class decides
        let refusal = || OffsetFailure::Folds {
            face: FaceId::from_index(3),
            distance: 2.0,
            largest: 1.5,
            at: None,
        };
        let cause = failed(OP_MATE, refusal());
        assert!(cause.is_refusal());
        let e = Failure::new(OP_MATE, OffsetFailure::Defect { why: HALF_MATED })
            .caused_by(cause)
            .into_error();
        assert!(!e.is_defect(), "the chained refusal decides the class");
        let passed = mating_result::<()>(Err(e)).unwrap_err();
        assert!(
            passed
                .cause()
                .and_then(SolidError::failure)
                .is_some_and(|f| f.reason == Reason::Offset(refusal())),
            "the replacement's refusal is the cause: {passed:?}"
        );
        // the same refusal on its own is still an edge that does not mate
        assert_eq!(
            mating_result::<()>(Err(failed(OP_MATE, refusal()))).unwrap(),
            None
        );
    }

    /// The cubic of the joint-knot tests (simple knot `1`, ends `0` and `2.5`), moved by
    /// `offset` along every axis, cut at `cut` and joined back: the joint knot `cut` at
    /// full multiplicity. With `kink`, the joint's control point (the one the curve passes
    /// through there) is moved by `kink` along `y`, which makes the joint a corner.
    fn rejoined_cubic(offset: f64, cut: f64, kink: f64) -> (BSplineCurve, f64) {
        let k = Kernel::default();
        let o = offset;
        let pw = [
            CPoint::new(o, o, o, NOW),
            CPoint::new(1.0 + o, 2.0 + o, 0.5 + o, NOW),
            CPoint::new(3.0 + o, 3.0 + o, -1.0 + o, NOW),
            CPoint::new(4.0 + o, 1.0 + o, 2.0 + o, NOW),
            CPoint::new(6.0 + o, o, 1.0 + o, NOW),
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let whole = BSplineCurve::from_data(3, 4, 8, 3, &pw, &u).unwrap();
        let mut head = Curve::from(whole.clone_exact());
        let tail = head.create_by_split_curve(&k, cut).unwrap();
        let piece = |c: &Curve| match c.kind() {
            CurveKind::BSpline(b) => b.clone_exact(),
            _ => panic!("not a B-spline"),
        };
        let mut segments = [piece(&head), piece(&tail)];
        let (mut joined, breaks) =
            BSplineCurve::create_by_joining_with_breaks(&mut segments, Some(&[true, true]))
                .unwrap();
        let at = breaks[1];
        assert_eq!(at, cut);
        if kink != 0.0 {
            let on = joined.evaluate_point(at).unwrap();
            let i = (0..joined.number_control_points().unwrap())
                .find(|&i| {
                    let (p, _) = joined
                        .control_point(ControlPointForm::EuclideanRational, i)
                        .unwrap();
                    p.distance(on) <= 1e-9 * (1.0 + offset.abs())
                })
                .expect("the curve passes through a control point at its joint");
            let (p, _) = joined
                .control_point(ControlPointForm::EuclideanRational, i)
                .unwrap();
            let moved = Point3::new(p.x, p.y + kink, p.z);
            joined
                .set_control_point(ControlPointForm::NonRational, i, moved, 1.0)
                .unwrap();
        }
        (joined, at)
    }

    /// A 3D curve and its two UV curves keep one knot vector at the joint
    /// (`docs/ssi.md` section 8, invariant 5): when one of them turns there (kink 1e-6),
    /// all three keep every copy of the knot, though the other two alone would lose them;
    /// when all three are smooth, all three lose the copies, and the 3D curve's bound is
    /// returned.
    #[test]
    fn a_joint_knot_is_kept_or_dropped_in_all_three_curves_together() {
        let kept = rejoined_cubic(0.0, 1.7, 0.0).0.knots(None).unwrap();
        assert_eq!(kept, (vec![0.0, 1.0, 1.7, 2.5], vec![4, 1, 3, 4]));
        let (smooth, at) = rejoined_cubic(0.0, 1.7, 0.0);
        let (kinked, at_kinked) = rejoined_cubic(0.0, 1.7, 1e-6);
        assert_eq!(at, at_kinked);
        for turning in 0..3 {
            let mut joined: [(BSplineCurve, f64); 3] = core::array::from_fn(|i| {
                if i == turning {
                    (kinked.clone_exact(), at)
                } else {
                    (smooth.clone_exact(), at)
                }
            });
            assert_eq!(remove_exact_joint_knot_together(&mut joined).unwrap(), 0.0);
            for (curve, _) in &joined {
                assert_eq!(curve.knots(None).unwrap(), kept, "{turning}");
            }
        }
        let mut joined: [(BSplineCurve, f64); 3] =
            core::array::from_fn(|_| (smooth.clone_exact(), at));
        let bound = remove_exact_joint_knot_together(&mut joined).unwrap();
        assert!(bound > 0.0, "{bound}");
        for (curve, _) in &joined {
            assert_eq!(
                curve.knots(None).unwrap(),
                (vec![0.0, 1.0, 2.5], vec![4, 1, 4])
            );
        }
    }

    /// When one of the three curves can lose only some copies of the joint knot, all three
    /// lose exactly that many: a cubic that already had a simple knot at the cut loses 2
    /// of its 3 copies, the rejoined cubic without one would lose all 3, and all three end
    /// with one copy left. The 3D curve's bound is its two copies' tolerance, rounded up.
    #[test]
    fn a_joint_knot_is_reduced_in_all_three_curves_to_the_fewest_removable() {
        let k = Kernel::default();
        let pw = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.5, NOW),
            CPoint::new(2.0, 3.0, -0.5, NOW),
            CPoint::new(3.0, 3.0, -1.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(6.0, 0.0, 1.0, NOW),
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 1.7, 2.5, 2.5, 2.5, 2.5];
        let whole = BSplineCurve::from_data(3, 5, 9, 3, &pw, &u).unwrap();
        let mut head = Curve::from(whole.clone_exact());
        let tail = head.create_by_split_curve(&k, 1.7).unwrap();
        let piece = |c: &Curve| match c.kind() {
            CurveKind::BSpline(b) => b.clone_exact(),
            _ => panic!("not a B-spline"),
        };
        let mut segments = [piece(&head), piece(&tail)];
        let (had_knot, breaks) =
            BSplineCurve::create_by_joining_with_breaks(&mut segments, Some(&[true, true]))
                .unwrap();
        assert_eq!(breaks[1], 1.7);
        let joined_at = (vec![0.0, 1.0, 1.7, 2.5], vec![4, 1, 3, 4]);
        assert_eq!(had_knot.knots(None).unwrap(), joined_at);
        let mut alone = had_knot.clone_exact();
        assert_eq!(
            remove_joint_copies(&mut alone, 1.7, usize::MAX).unwrap().0,
            2
        );
        let (smooth, at) = rejoined_cubic(0.0, 1.7, 0.0);
        assert_eq!(smooth.knots(None).unwrap(), joined_at);
        let tol = joint_knot_tolerance(&had_knot).unwrap();
        for first in 0..3 {
            let mut joined: [(BSplineCurve, f64); 3] = core::array::from_fn(|i| {
                if i == first {
                    (had_knot.clone_exact(), at)
                } else {
                    (smooth.clone_exact(), at)
                }
            });
            let bound = remove_exact_joint_knot_together(&mut joined).unwrap();
            if first == 0 {
                assert_eq!(bound, (Ivl::from(2.0) * Ivl::from(tol)).hi);
            }
            for (curve, _) in &joined {
                assert_eq!(
                    curve.knots(None).unwrap(),
                    (vec![0.0, 1.0, 1.7, 2.5], vec![4, 1, 1, 4]),
                    "{first}"
                );
            }
        }
    }

    /// The joint-knot decision depends on the curve's shape, not on where it lies. The
    /// cubic rejoined at 1.7, moved 1000 out along every axis, loses its knot as at the
    /// origin, within the same bound. With a kink of 1e-10 at the joint it keeps its knot,
    /// at the origin and moved out alike, though a tolerance scaled by the largest
    /// coordinate (1e-9 out there) would take the kink's knot out.
    #[test]
    fn a_joint_far_from_the_origin_is_decided_as_at_the_origin() {
        // the curve's extent is 6 wherever it lies: tolerance EFF_ZERO (1 + 6)
        let tol = 7.0 * EFF_ZERO * (1.0 + 1e-12);
        for offset in [0.0, 1000.0] {
            let (mut smooth, at) = rejoined_cubic(offset, 1.7, 0.0);
            let whole = rejoined_cubic(offset, 1.7, 0.0).0;
            let bound = remove_exact_joint_knot(&mut smooth, at).unwrap();
            assert!(bound > 0.0 && bound <= 3.0 * tol, "{offset}: {bound}");
            assert_eq!(
                smooth.knots(None).unwrap(),
                (vec![0.0, 1.0, 2.5], vec![4, 1, 4])
            );
            for j in 0..=25 {
                let t = 0.1 * f64::from(j);
                let a = whole.evaluate_point(t).unwrap();
                let b = smooth.evaluate_point(t).unwrap();
                assert!(a.distance(b) <= bound, "{offset} {t}: {a:?} {b:?}");
            }

            let (mut kinked, at) = rejoined_cubic(offset, 1.7, 1e-10);
            let before = kinked.knots(None).unwrap();
            assert_eq!(
                remove_exact_joint_knot(&mut kinked, at).unwrap(),
                0.0,
                "{offset}"
            );
            assert_eq!(kinked.knots(None).unwrap(), before);
        }
        // a tolerance from the largest coordinate, 1e-12 (1 + 1002) out there, takes the
        // kink's knot out
        let (mut kinked, at) = rejoined_cubic(1000.0, 1.7, 1e-10);
        let by_coordinate = (Ivl::from(EFF_ZERO) * (Ivl::from(1.0) + Ivl::from(1002.0))).hi;
        assert!(kinked.remove_knot_certified(at, 3, by_coordinate).unwrap() > 0);
    }

    /// A vertex move with a NaN distance or a NaN tolerance does not fit.
    #[test]
    fn a_vertex_move_with_a_nan_does_not_fit() {
        assert!(move_within(1e-6, 1e-5));
        assert!(move_within(1e-5, 1e-5));
        assert!(!move_within(2e-5, 1e-5));
        assert!(!move_within(f64::NAN, 1e-5));
        assert!(!move_within(1e-6, f64::NAN));
        assert!(!move_within(f64::NAN, f64::NAN));
        assert_eq!(smallest_tolerance(&[1e-5, 2e-6, 1e-4]), Some(2e-6));
        assert_eq!(smallest_tolerance(&[f64::NAN, 1e-5]), None);
        assert_eq!(smallest_tolerance(&[1e-5, f64::NAN]), None);
        assert_eq!(smallest_tolerance(&[]), None);
    }

    /// A circle of radius 5 about `(10, 15)` from `start_deg` to `end_deg`, in the plane
    /// z = 10 (`dim` 3) or as the UV curve of that plane read as `(u, v) = (x, y)` (`dim`
    /// 2): one parametrisation, so the 3D curve is the UV curve lifted for every `t`.
    fn rim(dim: u64, start_deg: f64, end_deg: f64) -> Curve {
        let frame = Axis2Placement::new(Point3::new(10.0, 15.0, 10.0), Vec3::X, Vec3::Y);
        Curve::from(
            BSplineCurve::create_circle_segment(
                dim,
                &frame,
                5.0,
                start_deg,
                end_deg,
                NurbCircleParam::Quadratic,
            )
            .unwrap(),
        )
    }

    /// #34385 review (CodeRabbit): a closed edge's offset curve started at its crossing
    /// with a kept tangent edge, as `ExtendTrimEdges` then trims it. Its 3D curve and its
    /// UV curve are started there together, so both run over `[at, at + 2 pi r-length]`
    /// and the extension's common trim to that interval takes both, with the 3D curve
    /// still the lifted UV curve (the plane `(u, v, 10)`) all round and its old point at
    /// `at` its new start. Started alone, the 3D curve's interval runs past the UV
    /// curve's end and that trim fails: the 3D curve must not move without its UV curves.
    #[test]
    fn a_closed_edges_curves_are_started_again_together() {
        let k = Kernel::default();
        let (c3, uv) = (rim(3, 0.0, 360.0), rim(2, 0.0, 360.0));
        let ivl = c3.natural_interval();
        let at = ivl.min() + 0.3 * ivl.length();
        let old_at = c3.evaluate_point(&k, at).unwrap();
        let restarted = reseated_b_splines(&k, &[&c3, &uv], at).expect("both closed");
        let [c3_new, uv_new] = <[BSplineCurve; 2]>::try_from(restarted)
            .unwrap()
            .map(Curve::from);
        let new_ivl = c3_new.natural_interval();
        assert!((new_ivl.min() - at).abs() < 1e-12, "{new_ivl:?}");
        assert!(
            (new_ivl.length() - ivl.length()).abs() < 1e-12,
            "{new_ivl:?}"
        );
        assert!(c3_new.evaluate_point(&k, at).unwrap().distance(old_at) < 1e-9);
        // the extension's trim of the 3D curve and its UV curve to the edge's interval
        let ti = crate::surface::surface::exact_pieces::common_trim_interval(
            &k,
            &[&c3_new, &uv_new],
            new_ivl,
            OP_EXTEND,
        )
        .expect("one interval for both");
        let mut trimmed = [c3_new, uv_new];
        for c in &mut trimmed {
            crate::surface::surface::exact_pieces::trim_unsnapped(&k, c, ti, OP_EXTEND)
                .expect("each trims");
        }
        let [c3_new, uv_new] = trimmed;
        for i in 0..=16 {
            let t = ti.min() + ti.length() * f64::from(i) / 16.0;
            let p = c3_new.evaluate_point(&k, t).unwrap();
            let q = uv_new.evaluate_point(&k, t).unwrap();
            assert!(
                p.distance(Point3::new(q.x, q.y, 10.0)) < 1e-9,
                "{t}: {p:?} against {q:?}"
            );
        }
        // the 3D curve started alone: its UV curve cannot follow it to the new end
        let mut stale_uv = uv.copy(&k).unwrap();
        assert!(crate::surface::surface::exact_pieces::trim_unsnapped(
            &k,
            &mut stale_uv,
            new_ivl,
            OP_EXTEND
        )
        .is_err());
    }

    /// #34385 review (CodeRabbit): an open candidate (half the rim, the piece of a closed
    /// section cut at a surface's seam) is not started again, and that is no error: the
    /// mate goes on to its other candidates. Nor is a closed 3D curve whose UV curve is
    /// closed only round a periodic surface (the rim on a cylinder, `u` from 0 to 2 pi at
    /// one `v`: its pieces are not end to end in UV); nor one whose UV curve has another
    /// interval; nor at the old seam.
    #[test]
    fn curves_that_cannot_all_start_again_stay_as_they_were() {
        let k = Kernel::default();
        let half = rim(3, 0.0, 180.0);
        let ivl = half.natural_interval();
        let mid = ivl.min() + 0.5 * ivl.length();
        assert!(reseated_b_splines(&k, &[&half, &rim(2, 0.0, 180.0)], mid).is_none());
        assert!(reseated_b_splines(&k, &[&half], mid).is_none());

        let whole = rim(3, 0.0, 360.0);
        let ivl = whole.natural_interval();
        let at = ivl.min() + 0.3 * ivl.length();
        let line = |a: f64, b: f64| {
            let pw = [
                CPoint::new(0.0, 4.0, NOZ, NOW),
                CPoint::new(std::f64::consts::TAU, 4.0, NOZ, NOW),
            ];
            Curve::from(BSplineCurve::from_data(2, 1, 3, 1, &pw, &[a, a, b, b]).unwrap())
        };
        let round_cylinder = line(ivl.min(), ivl.max());
        assert!(reseated_b_splines(&k, &[&whole, &round_cylinder], at).is_none());
        let other_interval = line(ivl.min(), ivl.max() + 1.0);
        assert!(reseated_b_splines(&k, &[&whole, &other_interval], at).is_none());
        assert!(reseated_b_splines(&k, &[&whole, &rim(2, 0.0, 360.0)], ivl.min()).is_none());
    }

    /// Arcs of radius 18 over 90, 240 and 330 degrees, each continued ten of its lengths each way as
    /// `ExtendTrimEdges` does it, so round its circle five times or more, and cut anew 20 degrees before
    /// or past each of its two ends. Each cut is met again on every turn, and whichever of its passages
    /// is given, alone, the one on the arc's own turn is found: the two leave an arc as long as 18 times
    /// its angle, the arc's own and 20 degrees more or less at each end, 18 x 50 degrees = 15.708 mm for
    /// the shortest and 18 x 330 = 103.673 mm for the longest. (330 and 40 more would be past a whole
    /// turn, and is left out.)
    #[test]
    fn a_continued_arcs_cuts_are_taken_on_its_own_turn() {
        let k = Kernel::default();
        for turn in [90.0_f64, 240.0, 330.0] {
            let arc = BSplineCurve::create_circle_segment(
                3,
                &Axis2Placement::default(),
                18.0,
                0.0,
                turn,
                NurbCircleParam::Quadratic,
            )
            .unwrap();
            let own = arc.natural_interval();
            let reach = 10.0 * own.length();
            let continued = arc
                .create_extended_curve(own.min() - reach, ContinuityType::G1G2, true)
                .unwrap()
                .unwrap()
                .create_extended_curve(own.max() + reach, ContinuityType::G1G2, true)
                .unwrap()
                .unwrap();
            let curve = Curve::from(continued);
            let whole = curve.natural_interval();
            // where the curve comes past the angle `degrees`: how far a point is to the left of that
            // ray changes sign there, sampled every 5 degrees or so and halved to the point itself
            let passages_of = |degrees: f64| {
                let (sin, cos) = det::sin_cos(degrees.to_radians());
                let left = |t: f64| {
                    let p = curve.evaluate_point(&k, t).unwrap();
                    cos * p.y - sin * p.x
                };
                let step = own.length() * 5.0 / turn;
                let mut passages = Vec::new();
                let mut t = whole.min();
                while t + step <= whole.max() {
                    let (mut low, mut high) = (t, t + step);
                    t = high;
                    if !(left(low) < 0.0 && left(high) >= 0.0) {
                        continue;
                    }
                    for _ in 0..80 {
                        let mid = 0.5 * (low + high);
                        if left(mid) < 0.0 {
                            low = mid;
                        } else {
                            high = mid;
                        }
                    }
                    passages.push(high);
                }
                passages
            };
            // an end far inside the edge, on its own turn already, comes back to the last digit (a
            // turn on, the point of a longer arc would be nearer)
            if turn < 180.0 {
                let inside = own.max() - 0.9 * own.length();
                let same = on_own_turn(&k, &curve, inside, &own, own.max(), 1e-5).unwrap();
                assert!(same == inside, "{turn}: {same}, not {inside}");
            }
            for (first, last) in [(-20.0, 20.0), (-20.0, -20.0), (20.0, 20.0), (20.0, -20.0)] {
                let left = turn + last - first;
                if left >= 360.0 {
                    continue;
                }
                let mut cuts = Vec::new();
                for (degrees, own_end) in [(first, own.min()), (turn + last, own.max())] {
                    let passages = passages_of(degrees);
                    assert!(passages.len() > 4, "{turn}: {passages:?}");
                    let taken: Vec<f64> = passages
                        .iter()
                        .map(|&t| on_own_turn(&k, &curve, t, &own, own_end, 1e-5).unwrap())
                        .collect();
                    for t in &taken {
                        assert!((t - taken[0]).abs() < 1e-6, "{turn}: {taken:?}");
                    }
                    cuts.push(taken[0]);
                }
                let between = Extent1d::from_min_max(cuts[0], cuts[1]);
                let length = curve.length(&k, &between, 1e-9).unwrap();
                let expected = 18.0 * left.to_radians();
                assert!(
                    (length - expected).abs() < 1e-6,
                    "{turn} from {first} to {last}: {length}, not {expected}"
                );
            }
        }
    }

    /// A quarter circle of radius 18 continued ten of its lengths each way, as
    /// `ExtendTrimEdges` continues an edge's UV trim curve, runs round its circle several
    /// times: its two ends and its middle are each passed more than once, every passage of
    /// one of them the same point. Whichever passage of the middle the edge's middle drops
    /// onto, the two ends are taken on that turn, however their passages are listed: the
    /// curve between them is the quarter (it stays in the quarter's quadrant and passes
    /// the middle once), not the other three quarters nor more than a turn. A solution at
    /// another point stays a candidate, and nothing is dropped where the nearest the base
    /// vertex is such a point or the curve misses the image.
    #[test]
    fn a_continued_arcs_ends_are_taken_on_one_turn() {
        let k = Kernel::default();
        let quarter = BSplineCurve::create_circle_segment(
            3,
            &Axis2Placement::default(),
            18.0,
            0.0,
            90.0,
            NurbCircleParam::Quadratic,
        )
        .unwrap();
        let own = quarter.natural_interval();
        let reach = 10.0 * own.length();
        let continued = quarter
            .create_extended_curve(own.min() - reach, ContinuityType::G1G2, true)
            .unwrap()
            .unwrap()
            .create_extended_curve(own.max() + reach, ContinuityType::G1G2, true)
            .unwrap()
            .unwrap();
        let curve = Curve::from(continued);
        let whole = curve.natural_interval();
        assert!(whole.min() < own.min() - 9.0 * own.length());
        assert!(whole.max() > own.max() + 9.0 * own.length());
        let at = |t: f64| curve.evaluate_point(&k, t).unwrap();
        // the curve's passages of a point: where its distance to it, sampled 64 times a
        // quarter's length, has a minimum, narrowed to the point itself
        let passages_of = |point: Point3| {
            let off = |t: f64| distance(at(t), point);
            let step = own.length() / 64.0;
            let mut passages = Vec::new();
            let mut t = whole.min() + step;
            while t + step <= whole.max() {
                if off(t) < off(t - step) && off(t) <= off(t + step) {
                    let (mut low, mut high) = (t - step, t + step);
                    for _ in 0..80 {
                        let third = (high - low) / 3.0;
                        if off(low + third) < off(high - third) {
                            high -= third;
                        } else {
                            low += third;
                        }
                    }
                    let t = 0.5 * (low + high);
                    if off(t) < 1e-6 {
                        passages.push(t);
                    }
                }
                t += step;
            }
            passages
        };
        let (start, end) = (Point3::new(18.0, 0.0, 0.0), Point3::new(0.0, 18.0, 0.0));
        let half = 18.0 * std::f64::consts::FRAC_1_SQRT_2;
        let middle = Point3::new(half, half, 0.0);
        let (starts, ends, middles) = (passages_of(start), passages_of(end), passages_of(middle));
        assert!(starts.len() > 1 && ends.len() > 1 && middles.len() > 1);
        // the base vertices: the ends moved 2 off the curve's plane, as an offset leaves them
        let lift = Vec3::new(0.0, 0.0, 2.0);
        let tol = 1e-5;
        for &on in &middles {
            let mut trims = [0.0; 2];
            for (trim, (point, passages)) in trims.iter_mut().zip([(start, &starts), (end, &ends)])
            {
                let kept = passages_on_one_turn(&k, &curve, passages, point, point + lift, on, tol)
                    .unwrap();
                assert_eq!(kept.len(), 1, "{passages:?}");
                *trim = passages[kept[0]];
                // listed the other way round, the same passage
                let reversed: Vec<f64> = passages.iter().rev().copied().collect();
                let kept =
                    passages_on_one_turn(&k, &curve, &reversed, point, point + lift, on, tol)
                        .unwrap();
                assert_eq!(kept.len(), 1);
                assert_eq!(reversed[kept[0]], *trim);
            }
            let [from, to] = trims;
            assert!(distance(at(from), start) < 1e-6 && distance(at(to), end) < 1e-6);
            assert!(from < on && on < to, "{from} {on} {to}");
            let between = middles.iter().filter(|&&m| from < m && m < to).count();
            assert_eq!(between, 1, "{from} to {to} passes the middle once");
            for i in 0..=64 {
                let point = at(from + (to - from) * f64::from(i) / 64.0);
                assert!(point.x > -1e-6 && point.y > -1e-6, "{point:?}");
            }
        }
        // the edge's middle stands for the passage farthest from the curve's ends, the one
        // on the quarter itself (the curve reaches as far either way), however they are
        // listed; its base point is the middle moved 2 off the plane
        let own_middle = middle_passage(&k, &curve, &middles, middle + lift, tol)
            .unwrap()
            .unwrap();
        assert!(
            own.min() < own_middle && own_middle < own.max(),
            "{own_middle}"
        );
        assert!(distance(at(own_middle), middle) < 1e-6);
        let reversed: Vec<f64> = middles.iter().rev().copied().collect();
        assert_eq!(
            middle_passage(&k, &curve, &reversed, middle + lift, tol).unwrap(),
            Some(own_middle)
        );
        // a drop elsewhere is no passage of the nearest one's point
        let mut drops = vec![own.evaluate(0.9)];
        drops.extend(&middles);
        assert_eq!(
            middle_passage(&k, &curve, &drops, middle + lift, tol).unwrap(),
            Some(own_middle)
        );
        assert_eq!(middle_passage(&k, &curve, &[], middle, tol).unwrap(), None);
        // a solution at another point (a third of the way along the quarter) stays, beside
        // the one passage of the image left
        let mut mixed = starts.clone();
        mixed.push(own.evaluate(1.0 / 3.0));
        let other = mixed.len() - 1;
        let kept =
            passages_on_one_turn(&k, &curve, &mixed, start, start + lift, middles[0], tol).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1], other);
        // where the nearest the base vertex is that other point, the search takes it
        // whatever is kept: everything stays
        let kept =
            passages_on_one_turn(&k, &curve, &mixed, start, at(mixed[other]) + lift, 0.0, tol)
                .unwrap();
        assert_eq!(kept.len(), mixed.len());
        // a curve that misses the image passes it nowhere: its nearest points all stay
        let off_curve = start + Vec3::new(0.0, 0.0, 1.0);
        let kept = passages_on_one_turn(&k, &curve, &starts, off_curve, off_curve + lift, 0.0, tol)
            .unwrap();
        assert_eq!(kept.len(), starts.len());
        // nothing to take from no solution
        assert!(
            passages_on_one_turn(&k, &curve, &[], start, start + lift, 0.0, tol)
                .unwrap()
                .is_empty()
        );
    }

    /// WR-673: an open edge's second trim point is passed over only where it is the first
    /// trim point again, reached round a closed 3D curve (its twin across the seam). An
    /// open edge whose real second point lies within the "same point" tolerance of the
    /// first keeps it, on an open curve and on a closed one alike: a test of the distance
    /// alone (the guard as first retired) passed both over and left the edge with no
    /// second point.
    #[test]
    fn a_short_open_edge_keeps_its_second_trim_point() {
        let k = Kernel::default();
        let tol = 1e-5;
        // an open line: its second point 4e-6 along, within the tolerance of the first
        let line = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let ivl = line.natural_interval();
        let (t0, t) = (ivl.min(), ivl.evaluate(4e-6));
        let near = distance(
            line.evaluate_point(&k, t0).unwrap(),
            line.evaluate_point(&k, t).unwrap(),
        );
        assert!(near > 0.0 && near <= tol, "{near}");
        assert!(!is_first_point_again(&k, &line, t0, t, tol, false).unwrap());

        // a closed circle of radius 10: the seam twin of its start is the first point
        // again; a point 5e-6 along the circle from the start is a real second point
        let circle = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::new(1.0, 2.0, 3.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_min_max(0.0, 360.0),
                10.0,
                &crate::curve::ellipse::EllipseOptions::default(),
            )
            .unwrap(),
        );
        let ivl = circle.natural_interval();
        let (t0, twin) = (ivl.min(), ivl.max());
        let same = distance(
            circle.evaluate_point(&k, t0).unwrap(),
            circle.evaluate_point(&k, twin).unwrap(),
        );
        assert!(same <= tol, "{same}");
        for ends_apart in [false, true] {
            assert!(is_first_point_again(&k, &circle, t0, twin, tol, ends_apart).unwrap());
            assert!(is_first_point_again(&k, &circle, twin, t0, tol, ends_apart).unwrap());
        }
        let step = 5e-6 / (10.0 * 2.0 * PI) * (ivl.max() - ivl.min());
        let short = t0 + step;
        let near = distance(
            circle.evaluate_point(&k, t0).unwrap(),
            circle.evaluate_point(&k, short).unwrap(),
        );
        assert!(near > 0.0 && near <= tol, "{near}");
        assert!(!is_first_point_again(&k, &circle, t0, short, tol, false).unwrap());
        // reversed: the first point at the natural end and the second 5e-6 across the
        // seam, the edge's ends as near as above. The span from the second point to the
        // first runs round the curve, its ends within the tolerance, but the edge is the
        // short arc across the seam: a real second point, kept as on the other side.
        assert!(!is_first_point_again(&k, &circle, twin, short, tol, false).unwrap());
        let before = twin - step;
        assert!(!is_first_point_again(&k, &circle, t0, before, tol, false).unwrap());
        // where the edge's own ends are apart, a span round the curve is its first
        // point again (WR-673 as merged)
        assert!(is_first_point_again(&k, &circle, twin, short, tol, true).unwrap());
        // a point half way round is not the first point at all
        for ends_apart in [false, true] {
            let half = ivl.evaluate(0.5);
            assert!(!is_first_point_again(&k, &circle, t0, half, tol, ends_apart).unwrap());
        }

        // an open half circle whose ends are apart: never the first point again
        let arc = Curve::from(
            Ellipse::new_circle(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_min_max(0.0, 180.0),
                10.0,
                &crate::curve::ellipse::EllipseOptions::default(),
            )
            .unwrap(),
        );
        let ivl = arc.natural_interval();
        let t = ivl.min() + step / 2.0;
        assert!(!is_first_point_again(&k, &arc, ivl.min(), t, tol, true).unwrap());
    }

    /// The segment from `(0, 0)` to `(1, 0)` on two planes `z` apart, run either way, and one that
    /// ends elsewhere.
    #[test]
    fn offset_edges_meet_where_both_their_ends_do() {
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let plane = |z: f64| {
            Surface::from(crate::surface::plane::Plane::from_normal(
                Vec3::new(0.0, 0.0, z),
                Vec3::Z,
            ))
        };
        let uv = |from: f64, to: f64| {
            let pw = [from, to].map(|x| CPoint::new(x, 0.0, NOZ, NOW));
            Curve::from(
                BSplineCurve::from_data(2, 1, 2, 1, &pw, &[0.0, 0.0, 1.0, 1.0]).expect("a segment"),
            )
        };
        let tol = 1e-3;
        let meet = |z: f64, from: f64, to: f64| {
            offset_edges_meet(
                &k,
                &plane(0.0),
                &uv(0.0, 1.0),
                &plane(z),
                &uv(from, to),
                tol,
            )
            .expect("evaluated")
        };
        assert!(meet(0.0, 0.0, 1.0) && meet(0.0, 1.0, 0.0));
        assert!(meet(0.5 * tol, 0.0, 1.0) && meet(0.5 * tol, 1.0, 0.0));
        assert!(!meet(2.0 * tol, 0.0, 1.0) && !meet(2.0 * tol, 1.0, 0.0));
        assert!(!meet(0.0, 0.0, 1.0 + 2.0 * tol) && !meet(0.0, 1.0 + 2.0 * tol, 0.0));
    }

    /// The UV curve `(t^2, 0)` lifted as the segment it runs along, at one speed: its middle is a
    /// quarter of the way along the segment. `(t, 0)` keeps its parameter.
    #[test]
    fn the_edges_middle_is_found_on_a_lift_that_runs_at_another_speed() {
        let k = Kernel::new(&crate::kernel::KernelOptions::default());
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        let at = |u: f64| {
            plane
                .evaluate_point(&k, Point2::new(u, 0.0))
                .expect("a point")
        };
        let ends = [at(0.0), at(1.0)].map(|p| CPoint::new(p.x, p.y, p.z, NOW));
        let lifted = Curve::from(
            BSplineCurve::from_data(3, 1, 3, 1, &ends, &[0.0, 0.0, 1.0, 1.0]).expect("a segment"),
        );
        let uv = |x: [f64; 3]| {
            let pw = x.map(|x| CPoint::new(x, 0.0, NOZ, NOW));
            Curve::from(
                BSplineCurve::from_data(2, 2, 5, 2, &pw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
                    .expect("a quadratic"),
            )
        };
        let squared = lifted_parameter_at(&k, &lifted, &plane, &uv([0.0, 0.0, 1.0]), 0.5, 1.0e-6)
            .expect("no error")
            .expect("a parameter");
        assert!((squared - 0.25).abs() < 1.0e-9, "{squared}");
        let even = lifted_parameter_at(&k, &lifted, &plane, &uv([0.0, 0.5, 1.0]), 0.5, 1.0e-6)
            .expect("no error");
        assert_eq!(even, Some(0.5));
    }

    /// The segment from the origin to `(length, 0, 0)` as a cubic of four Bezier pieces, each bowed
    /// to `y = 3 a s (1 - s)` over its own parameter `s`: on the segment at `t` = 0, 1/4, 1/2, 3/4
    /// and 1, and `45 a / 64` off it at 3/8 and 5/8 of each piece. Run backwards with `reversed`.
    fn bowed(length: f64, a: f64, reversed: bool) -> Curve {
        let mut pw: Vec<CPoint> = (0..=12)
            .map(|i| {
                let y = if i % 3 == 0 { 0.0 } else { a };
                CPoint::new(f64::from(i) / 12.0 * length, y, 0.0, NOW)
            })
            .collect();
        if reversed {
            pw.reverse();
        }
        let mut knots = vec![0.0; 4];
        knots.extend([0.25, 0.5, 0.75].iter().flat_map(|t| [*t; 3]));
        knots.extend([1.0; 4]);
        Curve::from(BSplineCurve::from_data(3, 12, 16, 3, &pw, &knots).expect("a cubic"))
    }

    /// #24961: two curves that agree at every point the test used to read and bow 2.8e-3 apart
    /// between are not one at a tolerance of 1e-5, proved or seen; bowed by 7e-7 they are.
    /// "Certify geometry" decides which: over a segment 1e6 long, whose points carry a rounding of
    /// `2 γ_40` of that, 8.9e-9, a bow of 1.4e-8 is seen past a tolerance of 1e-8 and not proved.
    #[test]
    fn a_curve_that_bows_off_another_between_shared_points_does_not_lie_on_it() {
        let certified = Kernel::new(&crate::kernel::KernelOptions::default());
        let mut uncertified = Kernel::new(&crate::kernel::KernelOptions::default());
        uncertified.certify_geometry = false;
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let one = |k: &Kernel, a: &Curve, b: &Curve, tol| {
            let [ab, ba] = [(a, b), (b, a)].map(|(a, b)| curve_lies_on(k, a, &ivl, b, &ivl, tol));
            let (ab, ba) = (ab.unwrap(), ba.unwrap());
            assert_eq!(ab, ba);
            ab
        };
        let straight = bowed(1.0, 0.0, false);
        for k in [&certified, &uncertified] {
            for reversed in [false, true] {
                assert!(!one(k, &straight, &bowed(1.0, 4.0e-3, reversed), 1.0e-5));
                assert!(one(k, &straight, &bowed(1.0, 1.0e-6, reversed), 1.0e-5));
            }
        }
        let (straight, barely) = (bowed(1.0e6, 0.0, false), bowed(1.0e6, 2.0e-8, false));
        assert!(one(&certified, &straight, &barely, 1.0e-8));
        assert!(!one(&uncertified, &straight, &barely, 1.0e-8));
    }

    /// WR-530: a tangent edge's drop passes only within its limit; a drop or limit that
    /// is not a number refuses the edge as loose rather than passing it.
    #[test]
    fn a_drop_that_is_not_a_number_is_loose() {
        assert!(!drop_is_loose(0.0, 1e-4));
        assert!(!drop_is_loose(1e-4, 1e-4));
        assert!(drop_is_loose(1.000_000_1e-4, 1e-4));
        assert!(drop_is_loose(f64::NAN, 1e-4));
        assert!(drop_is_loose(0.0, f64::NAN));
        assert!(drop_is_loose(f64::INFINITY, 1e-4));
    }

    /// WR-495 (`shell_file_problemShell4_face2_extend`): a range of values that covers the
    /// whole curve, ends to within `EFF_ZERO` relative, either way round, is a curve lying
    /// on the neighbour surface; a range that stops short of either end is not.
    #[test]
    fn a_range_covering_the_whole_curve_is_not_a_cut() {
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        assert!(covers_curve(0.0, 360.0, &ivl));
        assert!(covers_curve(360.0, 0.0, &ivl));
        assert!(covers_curve(-1.0, 361.0, &ivl));
        assert!(covers_curve(0.0, 360.0 * (1.0 - 0.5 * EFF_ZERO), &ivl));
        assert!(!covers_curve(0.0, 359.0, &ivl));
        assert!(!covers_curve(1e-3, 360.0, &ivl));
        assert!(!covers_curve(f64::NAN, 360.0, &ivl));
    }

    /// WR-495 (`shell_file_problemShell4_face2_extend`): a closed exact circle running the
    /// other way round from the marched curve it replaces is reversed, so its arcs run as
    /// the edge's did; one running the same way is kept.
    #[test]
    fn an_exact_circle_running_backwards_is_reversed() {
        let k = Kernel::default();
        let circle = |y: f64| {
            Ellipse::new_circle(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, y, 0.0),
                Extent1d::from_min_max(0.0, 360.0),
                50.8,
                &crate::curve::ellipse::EllipseOptions::default(),
            )
            .unwrap()
        };
        let tangent = |c: &Curve| {
            let ivl = c.natural_interval();
            c.evaluate(&k, ivl.evaluate(0.5), 1, true, true).unwrap()[1]
        };
        let marched = Curve::from(circle(-1.0));
        let mut backwards = ExactPiece::Conic(circle(1.0));
        assert!(tangent(&Curve::from(backwards.clone())).dot(tangent(&marched)) < 0.0);
        run_as(&k, &mut backwards, &marched, OP_MATE).unwrap();
        assert!(tangent(&Curve::from(backwards)).dot(tangent(&marched)) > 0.0);
        let mut forwards = ExactPiece::Conic(circle(-1.0));
        run_as(&k, &mut forwards, &marched, OP_MATE).unwrap();
        let (a, b) = (tangent(&Curve::from(forwards)), tangent(&marched));
        assert!(a.dot(b) > 0.0);
    }

    /// Two planes whose normals are 10° apart (the draft of `a_draft_moves_a_face`): a
    /// marched piece `2e-5` off their line along the normals' difference is within
    /// `2e-5 * sin(5°) = 1.74e-6` of each plane, so it lies on both faces within the
    /// tolerance `1e-5`, yet farther than it from the line. The line is taken only when the
    /// planes are given; a piece `2e-5` off along the normals' sum (about `2e-5` from each
    /// plane) is refused either way.
    #[test]
    fn a_piece_on_two_planes_at_a_small_angle_takes_their_line() {
        let k = Kernel::default();
        let tol = 1e-5;
        let phi = 10.0_f64.to_radians();
        let origin = Point3::new(20.0, 0.0, 10.0);
        let n1 = Vec3::new(1.0, 0.0, 0.0);
        let n2 = Vec3::new(det::cos(phi), 0.0, det::sin(phi));
        let planes = Some([(origin, n1), (origin, n2)]);
        let line = Curve::from(Line::from_points(
            Point3::new(20.0, -10.0, 10.0),
            Point3::new(20.0, 10.0, 10.0),
            3,
        ));
        let marched_along = |dir: Vec3| {
            let off = dir * (2e-5 / dir.length());
            Curve::from(Line::from_points(
                Point3::new(20.0, -5.0, 10.0) + off,
                Point3::new(20.0, 5.0, 10.0) + off,
                3,
            ))
        };
        let across = marched_along(n1 - n2);
        let exact = std::slice::from_ref(&line);
        assert!(exact_piece(&k, &across, exact, tol, None)
            .unwrap()
            .is_none());
        match exact_piece(&k, &across, exact, tol, planes).unwrap() {
            Some(ExactPiece::Line(l)) => {
                let c = Curve::from(l);
                let ivl = c.natural_interval();
                for (t, y) in [(ivl.min(), -5.0), (ivl.max(), 5.0)] {
                    let p = c.evaluate_point(&k, t).unwrap();
                    assert!(distance(p, Point3::new(20.0, y, 10.0)) <= 1e-12, "{p:?}");
                }
            }
            other => panic!("not the line: {other:?}"),
        }
        let off_both = marched_along(n1 + n2);
        assert!(exact_piece(&k, &off_both, exact, tol, planes)
            .unwrap()
            .is_none());
    }

    /// The pieces of one cubic split apart and joined back again: the joint knot (full
    /// multiplicity) comes out, the curve is the original to rounding at every sample, and
    /// the bound covers how far it moved. Two lines meeting at a corner keep their knot.
    #[test]
    fn a_joint_inside_a_smooth_curve_loses_its_knot_and_a_corner_keeps_it() {
        let k = Kernel::default();
        let pw = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.5, NOW),
            CPoint::new(3.0, 3.0, -1.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(6.0, 0.0, 1.0, NOW),
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let whole = BSplineCurve::from_data(3, 4, 8, 3, &pw, &u).unwrap();
        let mut head = Curve::from(whole.clone_exact());
        let tail = head.create_by_split_curve(&k, 1.7).unwrap();
        let piece = |c: &Curve| match c.kind() {
            CurveKind::BSpline(b) => b.clone_exact(),
            _ => panic!("not a B-spline"),
        };
        let mut segments = [piece(&head), piece(&tail)];
        let (mut joined, breaks) =
            BSplineCurve::create_by_joining_with_breaks(&mut segments, Some(&[true, true]))
                .unwrap();
        let at = breaks[1];
        assert_eq!(at, 1.7);
        let (knots, mults) = joined.knots(None).unwrap();
        assert!(knots.iter().zip(&mults).any(|(&u, &m)| u == at && m == 3));
        let bound = remove_exact_joint_knot(&mut joined, at).unwrap();
        assert!(bound > 0.0 && bound < 1e-10, "{bound}");
        let (knots, mults) = joined.knots(None).unwrap();
        assert_eq!(knots, vec![0.0, 1.0, 2.5]);
        assert_eq!(mults, vec![4, 1, 4]);
        for j in 0..=25 {
            let t = 0.1 * f64::from(j);
            let a = whole.evaluate_point(t).unwrap();
            let b = joined.evaluate_point(t).unwrap();
            assert!(a.distance(b) <= bound, "{t}: {a:?} {b:?}");
        }

        let mut corner = [
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            BSplineCurve::create_line_segment(
                3,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            )
            .unwrap(),
        ];
        let (mut kinked, breaks) =
            BSplineCurve::create_by_joining_with_breaks(&mut corner, Some(&[true, true])).unwrap();
        let before = kinked.knots(None).unwrap();
        assert_eq!(
            remove_exact_joint_knot(&mut kinked, breaks[1]).unwrap(),
            0.0
        );
        assert_eq!(kinked.knots(None).unwrap(), before);
    }

    /// The cubic of the test above split at its knot `1` (multiplicity 1) and joined back:
    /// the joint has the knot at full multiplicity 3, of which the join added 2. Those two
    /// come out exactly, the third would move the curve, so it stays: the original knots
    /// and curve come back, within the bound of the 2 copies removed.
    #[test]
    fn a_cut_on_an_existing_knot_loses_only_the_copies_the_join_added() {
        let k = Kernel::default();
        let pw = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.5, NOW),
            CPoint::new(3.0, 3.0, -1.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(6.0, 0.0, 1.0, NOW),
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let whole = BSplineCurve::from_data(3, 4, 8, 3, &pw, &u).unwrap();
        let mut head = Curve::from(whole.clone_exact());
        let tail = head.create_by_split_curve(&k, 1.0).unwrap();
        let piece = |c: &Curve| match c.kind() {
            CurveKind::BSpline(b) => b.clone_exact(),
            _ => panic!("not a B-spline"),
        };
        let mut segments = [piece(&head), piece(&tail)];
        let (mut joined, breaks) =
            BSplineCurve::create_by_joining_with_breaks(&mut segments, Some(&[true, true]))
                .unwrap();
        let at = breaks[1];
        assert_eq!(at, 1.0);
        let (knots, mults) = joined.knots(None).unwrap();
        assert_eq!(knots, vec![0.0, 1.0, 2.5]);
        assert_eq!(mults, vec![4, 3, 4]);
        let bound = remove_exact_joint_knot(&mut joined, at).unwrap();
        // two copies, each at most EFF_ZERO (1 + 6)
        assert!(
            bound > 0.0 && bound <= 2.0 * 7.0 * EFF_ZERO * (1.0 + 1e-12),
            "{bound}"
        );
        let (knots, mults) = joined.knots(None).unwrap();
        assert_eq!(knots, vec![0.0, 1.0, 2.5]);
        assert_eq!(mults, vec![4, 1, 4]);
        for j in 0..=25 {
            let t = 0.1 * f64::from(j);
            let a = whole.evaluate_point(t).unwrap();
            let b = joined.evaluate_point(t).unwrap();
            assert!(a.distance(b) <= bound, "{t}: {a:?} {b:?}");
        }
    }

    /// The certified removal keeps a removal only within its bound. A knot that is not
    /// removable exactly (the cubic's simple knot `1`), removed with a loose tolerance:
    /// the curve moves by what the certificate measures, which covers the curve's move at
    /// every sample and is within the removal's budget. The same knot with a tolerance
    /// below that move stays, and a rational curve is never changed.
    #[test]
    fn a_knot_removal_is_kept_only_within_its_certified_bound() {
        let pw = [
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 2.0, 0.5, NOW),
            CPoint::new(3.0, 3.0, -1.0, NOW),
            CPoint::new(4.0, 1.0, 2.0, NOW),
            CPoint::new(6.0, 0.0, 1.0, NOW),
        ];
        let u = [0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 2.5, 2.5, 2.5];
        let whole = BSplineCurve::from_data(3, 4, 8, 3, &pw, &u).unwrap();
        let mut loose = whole.clone_exact();
        assert_eq!(loose.remove_knot_certified(1.0, 1, 10.0).unwrap(), 1);
        assert_eq!(loose.knots(None).unwrap().0, vec![0.0, 2.5]);
        let mut moved = 0.0_f64;
        for j in 0..=250 {
            let t = 0.01 * f64::from(j);
            let a = whole.evaluate_point(t).unwrap();
            moved = moved.max(a.distance(loose.evaluate_point(t).unwrap()));
        }
        assert!(moved > 0.1 && moved <= 10.0, "{moved}");
        // below the sampled move, no removal can be certified
        let mut tight = whole.clone_exact();
        assert_eq!(tight.remove_knot_certified(1.0, 1, 0.5 * moved).unwrap(), 0);
        assert_eq!(tight.knots(None).unwrap(), whole.knots(None).unwrap());
        // a rational curve keeps its knots whatever the tolerance
        let rpw = [
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(2.0, 4.0, 1.0, 2.0),
            CPoint::new(3.0, 3.0, -1.0, 1.0),
            CPoint::new(4.0, 1.0, 2.0, 1.0),
            CPoint::new(6.0, 0.0, 1.0, 1.0),
        ];
        let mut rational = BSplineCurve::from_data(3, 4, 8, 3, &rpw, &u).unwrap();
        assert_eq!(rational.remove_knot_certified(1.0, 1, 1e9).unwrap(), 0);
        assert_eq!(rational.knots(None).unwrap().0, vec![0.0, 1.0, 2.5]);
    }

    /// solidcraft#40910: two cylinders of radius 5 about x and about z cross in the ellipses
    /// `(±5 sin a, 5 cos a, 5 sin a)`, which cross at (0, 5, 0) and (0, -5, 0), where the
    /// cylinders are tangent. Cut there and at both cylinders' seams, the arcs are joined through
    /// the tangent points and end at seams only: each ellipse whole where both seams run through
    /// (0, 5, 0), else in two arcs. They still go round each ellipse once, and are on both
    /// cylinders within the deviation given.
    #[test]
    fn exact_arcs_through_a_tangent_point_are_one_arc() {
        let k = Kernel::default();
        let tol = 1e-5;
        for ([turn1, turn2], cut, joined) in [
            ([0.0, 0.0], 4, 2),
            ([0.7, 2.0], 8, 4),
            ([0.0, 2.0], 6, 4),
            ([PI, PI], 4, 2),
        ] {
            // the seam of each: its frame's x axis, turned from y about its axis; each as its
            // B-spline net, which is what a mate's extended walls are
            let cylinder = |y: Vec3, turn: f64| {
                let (s, c) = (det::sin(turn), det::cos(turn));
                let (x, y) = (c * Vec3::Y + s * y, c * y - s * Vec3::Y);
                let mut cone = crate::surface::cone::Cone::new_cylinder_bounded(
                    -20.0 * x.cross(y),
                    x,
                    y,
                    5.0,
                    0.0,
                    360.0,
                    40.0,
                    false,
                    false,
                    true,
                );
                cone.make_nurb(&k).unwrap();
                Surface::from(cone.rev().base().clone())
            };
            let (s1, s2) = (cylinder(Vec3::Z, turn1), cylinder(-Vec3::X, turn2));
            let [d1, d2] = [&s1, &s2].map(|s| s.natural_uv_domain_with_nurb(&k).unwrap());
            let mut ssi = SurfaceIntersection::default();
            for side in [1.0, -1.0] {
                let mut cuts = [0.0, 180.0, turn1.to_degrees(), -side * turn2.to_degrees()]
                    .map(|a: f64| a.rem_euclid(360.0))
                    .to_vec();
                cuts.sort_by(f64::total_cmp);
                cuts.dedup();
                cuts.push(cuts[0] + 360.0);
                for span in cuts.windows(2) {
                    let arc = Curve::from(
                        Ellipse::new(
                            &k,
                            Point3::ZERO,
                            Vec3::Y,
                            Vec3::new(side, 0.0, 1.0) / 2.0_f64.sqrt(),
                            Extent1d::from_min_max(span[0], span[1]),
                            5.0,
                            5.0 * 2.0_f64.sqrt(),
                            &crate::curve::ellipse::EllipseOptions::default(),
                        )
                        .unwrap(),
                    );
                    let uvs = [(&s1, &d1), (&s2, &d2)].map(|(s, d)| {
                        let ivl = arc.natural_interval();
                        s.drop_curve::<NoObject>(&k, d, &arc, &ivl, 0.25 * tol, true, None, true)
                            .unwrap()
                            .uv_curves
                    });
                    let [uv1, uv2] = uvs.map(|uv| <[Curve; 1]>::try_from(uv).unwrap());
                    ssi.curves_3d.push(arc);
                    ssi.surface1_uv_curves.extend(uv1.map(Some));
                    ssi.surface2_uv_curves.extend(uv2.map(Some));
                    ssi.curve_types.push(TsectCurveType::default());
                    ssi.deviations.push(tol);
                }
            }
            assert_eq!(ssi.curves_3d.len(), cut);
            let mate = whole_conics::Mate {
                surfaces: [&s1, &s2],
                domains: [&d1, &d2],
                drop_tol: 0.25 * tol,
                tol,
                sine: det::sin(0.5_f64.to_radians()),
                through: vec![5.0 * Vec3::Y, -5.0 * Vec3::Y],
            };
            whole_conics::join_conic_arcs(&k, &mut ssi, &mate).unwrap();
            assert_eq!(ssi.curves_3d.len(), joined, "{turn1} {turn2}");
            assert_eq!(ssi.surface1_uv_curves.len(), joined);
            assert_eq!(ssi.surface2_uv_curves.len(), joined);
            assert_eq!(ssi.curve_types.len(), joined);
            assert_eq!(ssi.deviations.len(), joined);
            let mut round = 0.0;
            for (i, c) in ssi.curves_3d.iter().enumerate() {
                let CurveKind::Ellipse(e) = c.kind() else {
                    panic!("not an ellipse");
                };
                round += e.step_interval().length();
                let side = e.position().y_axis().x.signum();
                let ivl = c.natural_interval();
                for j in 0..=16 {
                    let t = ivl.evaluate(f64::from(j) / 16.0);
                    let at = c.evaluate_point(&k, t).unwrap();
                    assert!((at.x - side * at.z).abs() < 1e-12, "{at:?}");
                    assert!((det::hypot(at.y, at.z) - 5.0).abs() < 1e-12, "{at:?}");
                    for (surface, uvs) in [
                        (&s1, &ssi.surface1_uv_curves),
                        (&s2, &ssi.surface2_uv_curves),
                    ] {
                        let w = uvs[i].as_ref().unwrap().evaluate_point(&k, t).unwrap();
                        let lifted = surface.evaluate_point(&k, Point2::new(w.x, w.y)).unwrap();
                        assert!(lifted.distance(at) <= ssi.deviations[i] + 1e-12, "{at:?}");
                    }
                }
            }
            assert!((round - 720.0).abs() < 1e-9, "{turn1} {turn2}: {round}");
        }
    }

    /// #34749: the rails of the cap at a chamfer 139 mm round, cut `1.2e-12` apart at their ends:
    /// one interval. A hundredth of a micrometre is two, at either end, and so is a shift of both
    /// ends of a short one by a billionth of its length.
    #[test]
    fn two_rails_cut_apart_by_rounding_run_over_one_interval() {
        let ivl = Extent1d::from_min_max;
        let long = ivl(0.0, 139.121_957_954_329_2);
        assert!(one_interval(&long, &ivl(0.0, 139.121_957_954_328_05)));
        assert!(!one_interval(&long, &ivl(0.0, long.max() - 1e-8)));
        assert!(!one_interval(&long, &ivl(1e-8, long.max())));
        assert!(!one_interval(&ivl(0.0, 1.0), &ivl(1e-9, 1.0 + 1e-9)));
        // half a length apart, far from zero, where that is within the rounding (#39522 review)
        let far = |by: f64| ivl(1e12 + by, 1e12 + 1.0 + by);
        assert!(far(0.0).are_same(&far(0.5)));
        assert!(!one_interval(&far(0.0), &far(0.5)));
        assert!(one_interval(&far(0.0), &far(0.0)));
    }

    /// Two curves from `(0, 0, 0)` to `(10, 0, 0)` that bow to either side of the line between
    /// them, 0.2 mm apart in the middle: `y = ±0.4 u (1 - u)` at `x = 10 u`, the second given
    /// backwards, at `z = tilt y / 2`. Their UV curves are those of a surface `(10 u, 0.6 v - 0.3)`
    /// over the plane, and each is `deviation` from both surfaces.
    fn two_bows(tilt: f64, deviation: f64) -> SurfaceIntersection {
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let mut ssi = SurfaceIntersection::default();
        for (side, backwards) in [(1.0, false), (-1.0, true)] {
            let mut at = [(0.0, 0.0), (5.0, 0.2 * side), (10.0, 0.0)];
            if backwards {
                at.reverse();
            }
            let curve = |dim: u64, net: Vec<CPoint>| {
                Curve::from(BSplineCurve::from_data(dim, 2, 5, 2, &net, &knots).unwrap())
            };
            let points = at.map(|(x, y)| CPoint::new(x, y, 0.5 * tilt * y, NOW));
            ssi.curves_3d.push(curve(3, points.to_vec()));
            let feet = at.map(|(x, y)| CPoint::new(0.1 * x, (y + 0.3) / 0.6, NOZ, NOW));
            for list in [&mut ssi.surface1_uv_curves, &mut ssi.surface2_uv_curves] {
                list.push(Some(curve(2, feet.to_vec())));
            }
            ssi.curve_types.push(TsectCurveType::default());
            ssi.deviations.push(deviation);
        }
        ssi
    }

    /// The surface `z = height(i, j)` over `(10 u, 0.6 v - 0.3)`, by its net in `u` of the degree
    /// `p` and in `v` of the degree `q`.
    fn over_ten_by_six_tenths(p: usize, q: usize, height: impl Fn(usize, usize) -> f64) -> Surface {
        let knots = [vec![0.0; p + 1], vec![1.0; p + 1]].concat();
        over_ten_by_six_tenths_on(&knots, p, q, height)
    }

    /// [`over_ten_by_six_tenths`] on the knots `u` in the first parameter.
    fn over_ten_by_six_tenths_on(
        u: &[f64],
        p: usize,
        q: usize,
        height: impl Fn(usize, usize) -> f64,
    ) -> Surface {
        let last = u.len() - p - 2;
        let net: Vec<Vec<CPoint>> = (0..=last)
            .map(|i| {
                // (`x = 10 u` has its control points over the knots' means)
                let x = 10.0 * u[i + 1..=i + p].iter().sum::<f64>() / p as f64;
                (0..=q)
                    .map(|j| {
                        let y = 0.6 * (j as f64 / q as f64) - 0.3;
                        CPoint::new(x, y, height(i, j), NOW)
                    })
                    .collect()
            })
            .collect();
        let v = [vec![0.0; q + 1], vec![1.0; q + 1]].concat();
        Surface::from(
            BSplineSurface::from_data(last, q, p, q, u.len() - 1, 2 * q + 1, &net, u, &v).unwrap(),
        )
    }

    /// The surface `z = 10 N(u) (g(0.375)^2 / 100 - y^2)`, `g = 4 u (1 - u)`, over
    /// `(10 u, 0.6 v - 0.3)`: `N`, a quadratic B-spline, is zero but for `u` in 0.27..0.48.
    fn with_a_bump() -> Surface {
        let g = 4.0 * 0.375 * (1.0 - 0.375);
        let knots = [0.0, 0.0, 0.0, 0.27, 0.34, 0.41, 0.48, 1.0, 1.0, 1.0];
        over_ten_by_six_tenths_on(&knots, 2, 2, |i, j| {
            let y2 = if j == 1 { -0.09 } else { 0.09 };
            if i == 3 {
                10.0 * (0.01 * g * g - y2)
            } else {
                0.0
            }
        })
    }

    /// #34749: where two surfaces are nearly tangent, two traces of one branch of their
    /// intersection lie many times the tolerance apart, each within it of both surfaces. The
    /// planes `z = 0` and `z = y / 10` meet in the line `y = 0`; the two traces bow 0.1 mm to
    /// either side of it, 0.005 mm from both planes, 0.2 mm from each other: ten times the 0.02 mm
    /// the tolerance and their deviations allow. Everything between them lies on both planes to
    /// that measure, so they are one curve, and the later is dropped. Kept, the join through the
    /// tangent point beside them saw two ways on and took none, and the edge ended there: the
    /// 2.999, 2.9999 and 4 mm walls of #25995's dome were refused.
    #[test]
    fn one_branch_traced_twice_between_nearly_tangent_surfaces_is_one_curve() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        let tilted = over_ten_by_six_tenths(1, 1, |_, j| 0.1 * (0.6 * j as f64 - 0.3));
        let mut ssi = two_bows(0.1, 0.005);
        drop_repeated_pieces(&k, &mut ssi, [&flat, &tilted], 0.01).unwrap();
        assert_eq!(ssi.curves_3d.len(), 1);
        assert_eq!(ssi.surface1_uv_curves.len(), 1);
        assert_eq!(ssi.surface2_uv_curves.len(), 1);
        assert_eq!(ssi.curve_types.len(), 1);
        assert_eq!(ssi.deviations.len(), 1);
    }

    /// #39522 review: three traces side by side at `y` = 0, 0.0075 and 0.015, each a better fit than
    /// the one before. Neighbours are nearer than the tolerance of 0.01 and the outer two are not. The
    /// middle one is kept, 0.0075 from each: it was dropped for the third, which was never compared
    /// with the first and lies 0.015 from it.
    #[test]
    fn a_piece_that_stands_for_another_stays() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        let steep = over_ten_by_six_tenths(1, 1, |_, j| 0.6 * j as f64 - 0.3);
        let knots = [0.0, 0.0, 1.0, 1.0];
        let mut ssi = SurfaceIntersection::default();
        for (y, deviation) in [(0.0, 0.003), (0.0075, 0.002), (0.015, 0.001)] {
            let line = |dim: u64, ends: [CPoint; 2]| {
                Curve::from(BSplineCurve::from_data(dim, 1, 3, 1, &ends, &knots).unwrap())
            };
            let at = [0.0, 10.0].map(|x| CPoint::new(x, y, 0.0, NOW));
            ssi.curves_3d.push(line(3, at));
            let feet = [0.0, 1.0].map(|u| CPoint::new(u, (y + 0.3) / 0.6, NOZ, NOW));
            for list in [&mut ssi.surface1_uv_curves, &mut ssi.surface2_uv_curves] {
                list.push(Some(line(2, feet)));
            }
            ssi.curve_types.push(TsectCurveType::default());
            ssi.deviations.push(deviation);
        }
        drop_repeated_pieces(&k, &mut ssi, [&flat, &steep], 0.01).unwrap();
        assert_eq!(ssi.curves_3d.len(), 1);
        let middle = ssi.curves_3d[0].evaluate_point(&k, 0.5).unwrap();
        assert!((middle.y - 0.0075).abs() < 1e-12, "{middle:?}");
        assert_eq!(ssi.deviations, [0.002]);
    }

    /// Two curves of an intersection as close as those traces stay two where the surfaces part
    /// between them. The surface `z = 10 (0.1 g(u))^2 - 10 y^2`, `g = 4 u (1 - u)`, meets the plane
    /// `z = 0` in `y = ±0.1 g`: the same two curves, but the surfaces are up to 0.1 mm apart
    /// between them, ten times the tolerance. A rule that read only how close the two curves are
    /// would drop one, and with it a side of the lens between them.
    #[test]
    fn two_curves_with_the_surfaces_apart_between_them_stay_two() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        // in Bernstein form: g^2 = 16 u^2 (1 - u)^2 is 8/3 of the middle one of degree 4, and y^2
        // over -0.3..0.3 is 0.09, -0.09, 0.09
        let lens = over_ten_by_six_tenths(4, 2, |i, j| {
            let g2 = if i == 2 { 8.0 / 3.0 } else { 0.0 };
            let y2 = if j == 1 { -0.09 } else { 0.09 };
            10.0 * (0.01 * g2 - y2)
        });
        let at = lens.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap();
        assert!(at.distance(Point3::new(5.0, 0.0, 0.1)) < 1e-12, "{at:?}");
        let mut ssi = two_bows(0.0, 0.0);
        drop_repeated_pieces(&k, &mut ssi, [&flat, &lens], 0.01).unwrap();
        assert_eq!(ssi.curves_3d.len(), 2);
    }

    /// #34749 review: and where a third curve runs between them. The surface
    /// `z = h y^2 (a^2 - y^2)`, `a = 0.4 u (1 - u)`, meets the plane `z = 0` in the same two
    /// curves `y = ±a` and in the line `y = 0` midway between them. All the middles between the two
    /// lie on that line, on both surfaces, while at half the way to it the surface is above the
    /// plane by more than the tolerance: by 0.019 mm where `h` is 10^3, by 0.19 mm where it is
    /// 10^4. Read at the middles, one of the two was dropped where `h` is 10^3.
    #[test]
    fn two_curves_with_a_third_midway_between_them_stay_two() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        // in Bernstein form of the degree 4 each way, over y = -0.3..0.3
        let a2 = [0.0, 0.0, 0.16 / 6.0, 0.0, 0.0];
        let y2 = [0.09, 0.0, -0.03, 0.0, 0.09];
        let y4 = [0.0081, -0.0081, 0.0081, -0.0081, 0.0081];
        for h in [1e3, 1e4] {
            let waves = over_ten_by_six_tenths(4, 4, |i, j| h * (a2[i] * y2[j] - y4[j]));
            let z = |u: f64, y: f64| {
                let uv = Point2::new(u, (y + 0.3) / 0.6);
                waves.evaluate_point(&k, uv).unwrap().z
            };
            for i in 0..=100 {
                let u = f64::from(i) / 100.0;
                let a = 0.4 * u * (1.0 - u);
                assert!(
                    [-a, 0.0, a].iter().all(|&y| z(u, y).abs() < 1e-11),
                    "{h} {u}"
                );
            }
            assert!((z(0.5, 0.05) - 1.875e-5 * h).abs() < 1e-11, "{h}");
            let mut ssi = two_bows(0.0, 0.0);
            drop_repeated_pieces(&k, &mut ssi, [&flat, &waves], 0.01).unwrap();
            assert_eq!(ssi.curves_3d.len(), 2, "h = {h}");
        }
    }

    /// #34749 review: and where the surfaces stay near each other all the way between them. The
    /// surface `z = (y^2 - a^2) / 100`, `a = 0.4 u (1 - u)`, meets the plane `z = 0` in the same two
    /// curves and is nowhere farther than 1e-4 from it between them, a hundredth of the tolerance.
    #[test]
    fn two_curves_with_next_to_nothing_between_them_stay_two() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        let low = over_ten_by_six_tenths(4, 2, |i, j| {
            let a2 = if i == 2 { 0.16 / 6.0 } else { 0.0 };
            let y2 = if j == 1 { -0.09 } else { 0.09 };
            0.01 * (y2 - a2)
        });
        let at = low.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap();
        assert!(at.distance(Point3::new(5.0, 0.0, -1e-4)) < 1e-12, "{at:?}");
        let mut ssi = two_bows(0.0, 0.0);
        drop_repeated_pieces(&k, &mut ssi, [&flat, &low], 0.01).unwrap();
        assert_eq!(ssi.curves_3d.len(), 2);
    }

    /// #34749 review: and where they part over a short stretch only, that no quarter of the traces
    /// falls into. The surface `z = 10 N(u) (g(0.375)^2 / 100 - y^2)` leaves the plane `z = 0` for
    /// `u` in 0.27..0.48 alone (`N`, a quadratic B-spline, is zero elsewhere): between the traces
    /// `y = ±0.1 g` it is up to 0.066 mm above it, on them at most 0.0037, and the two may be 0.018
    /// apart. The middles read at 0.25, 0.5 and 0.75 lay in the plane, and one curve was dropped.
    #[test]
    fn two_curves_with_a_bump_between_them_stay_two() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        let g = |u: f64| 4.0 * u * (1.0 - u);
        let bump = with_a_bump();
        let z = |u: f64, y: f64| {
            let uv = Point2::new(u, (y + 0.3) / 0.6);
            bump.evaluate_point(&k, uv).unwrap().z
        };
        assert!((z(0.375, 0.0) - 0.0659).abs() < 1e-4);
        for i in 0..=100 {
            let u = f64::from(i) / 100.0;
            assert!(z(u, 0.1 * g(u)).abs() < 0.004, "{u}");
        }
        assert!([0.25, 0.5, 0.75].iter().all(|&u| z(u, 0.0).abs() < 1e-15));
        let mut ssi = two_bows(0.0, 0.004);
        drop_repeated_pieces(&k, &mut ssi, [&flat, &bump], 0.01).unwrap();
        assert_eq!(ssi.curves_3d.len(), 2);
    }

    /// #34749: and so they do where a pair that cannot be halved any further is all that is left to
    /// prove: here one step of a double at the middle of the same two curves, 0.2 mm apart.
    #[test]
    fn a_last_pair_left_unproved_keeps_both_curves() {
        let k = Kernel::default();
        let flat = over_ten_by_six_tenths(1, 1, |_, _| 0.0);
        let low = over_ten_by_six_tenths(4, 2, |i, j| {
            let a2 = if i == 2 { 0.16 / 6.0 } else { 0.0 };
            let y2 = if j == 1 { -0.09 } else { 0.09 };
            0.01 * (y2 - a2)
        });
        let ssi = two_bows(0.0, 0.0);
        let step = 0.5 * f64::EPSILON;
        // (the second runs backwards)
        let pair = vec![[0.5, 0.5 + step, 0.5, 0.5 - step]];
        let one = one_band(&k, &ssi, [&flat, &low], [0, 1], (true, pair), [0.01; 2]);
        assert!(!one.unwrap());
    }

    /// (#34749) What a gap between a trace and a surface costs is asked for only where the answer
    /// hangs on it, and no closer than it does. Two traces of the one line of `z = 0` and
    /// `z = y / 10`, each 0.005 mm from both planes, are one curve for a gap of more than twice
    /// that where the planes go on far enough past the traces, and the bound read off the control
    /// points shows as much: nothing is bisected. The two curves with a bump between them are two
    /// however small the gap is, so none is worked out. Both were asked for the gaps to a hundredth
    /// of the tolerance over every quarter of the traces, the second again at each halving.
    #[test]
    fn the_gaps_of_two_traces_are_shown_no_closer_than_it_takes() {
        // `(10 u, 0.6 v - 0.3)` as in the tests above, but for `u` in -1..2 and `v` in -2..3
        let plane = |tilt: f64| {
            let row = |x: f64| {
                [-1.5, 1.5]
                    .map(|y| CPoint::new(x, y, tilt * y, NOW))
                    .to_vec()
            };
            let (net, u) = ([row(-10.0), row(20.0)], [-1.0, -1.0, 2.0, 2.0]);
            let v = [-2.0, -2.0, 3.0, 3.0];
            Surface::from(BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &u, &v).unwrap())
        };
        for (other, bows, left) in [
            (plane(0.1), two_bows(0.1, 0.005), 1),
            (with_a_bump(), two_bows(0.0, 0.004), 2),
        ] {
            let k = Kernel::default();
            let mut ssi = bows;
            drop_repeated_pieces(&k, &mut ssi, [&plane(0.0), &other], 0.01).unwrap();
            assert_eq!(ssi.curves_3d.len(), left);
            assert_eq!(k.work_counters.trim_bisection_pieces(), 0, "{left} left");
        }
    }

    /// solidcraft#37302: the line `y = 0` of the plane `z = 0` and the saddle `z = -x y` comes
    /// in two halves that meet where the surfaces are tangent, one of them marched twice, whole
    /// or in part. It is joined into one line all the same, and the copy is gone; the line
    /// `x = 0` through the same point is not taken for a copy.
    #[test]
    fn a_half_marched_twice_does_not_keep_a_branch_from_being_joined() {
        let mut k = Kernel::default();
        let first_try = || ContactReadings::default().keeping_edges_whole();
        k.set_contact_readings(first_try());
        let p = Point3::new;
        let bilinear = |z: [f64; 4]| {
            let [a, b, c, d] = z;
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    p(-1.0, -1.0, a),
                    p(1.0, -1.0, b),
                    p(-1.0, 1.0, c),
                    p(1.0, 1.0, d),
                )
                .unwrap(),
            )
        };
        let (saddle, plane) = (bilinear([1.0, -1.0, -1.0, 1.0]), bilinear([0.0; 4]));
        let line = |dim: u64, a: Point3, b: Point3| {
            Curve::from(BSplineCurve::create_line_segment(dim, a, b).unwrap())
        };
        let uv = |(x, y): (f64, f64)| p(0.5 * (x + 1.0), 0.5 * (y + 1.0), 0.0);
        let o = (0.0, 0.0);
        let halves = [((-1.0, 0.0), o), ((1.0, 0.0), o)];
        for copies in [
            vec![(o, (1.0, 0.0))],
            vec![((0.4, 0.0), o)],
            vec![((-1.0, 0.0), o), (o, (0.7, 0.0))],
        ] {
            for first in [true, false] {
                let mut pieces = copies.clone();
                pieces.splice(
                    if first {
                        0..0
                    } else {
                        copies.len()..copies.len()
                    },
                    halves,
                );
                pieces.extend([((0.0, -1.0), o), (o, (0.0, 1.0))]);
                let mut ssi = SurfaceIntersection::default();
                for &(a, b) in &pieces {
                    ssi.curves_3d
                        .push(line(3, p(a.0, a.1, 0.0), p(b.0, b.1, 0.0)));
                    for list in [&mut ssi.surface1_uv_curves, &mut ssi.surface2_uv_curves] {
                        list.push(Some(line(2, uv(a), uv(b))));
                    }
                    ssi.curve_types.push(TsectCurveType::default());
                    ssi.deviations.push(0.0);
                }
                let tangency = 0.5_f64.to_radians();
                let as_marched = ssi.clone();
                join_through_tangent_points(&k, &mut ssi, [&saddle, &plane], 1e-6, tangency)
                    .unwrap();
                assert_eq!(ssi.curves_3d.len(), 2, "{pieces:?}");
                assert_eq!(ssi.surface1_uv_curves.len(), 2);
                assert_eq!(ssi.surface2_uv_curves.len(), 2);
                assert_eq!(ssi.deviations.len(), 2);
                for c in &ssi.curves_3d {
                    let ivl = c.natural_interval();
                    let [a, b] = [ivl.min(), ivl.max()].map(|t| c.evaluate_point(&k, t).unwrap());
                    assert!(
                        (a.distance(b) - 2.0).abs() < 1e-6,
                        "{pieces:?}: {a:?} {b:?}"
                    );
                }

                assert!(k.contact_readings().kept_an_edge_whole());

                // without that reading every piece of the branch stays
                k.set_contact_readings(ContactReadings::default());
                let mut again = as_marched;
                join_through_tangent_points(&k, &mut again, [&saddle, &plane], 1e-6, tangency)
                    .unwrap();
                assert!(again.curves_3d.len() > 2, "{pieces:?}");
                assert!(!k.contact_readings().kept_an_edge_whole());
                k.set_contact_readings(first_try());
            }
        }
    }

    /// #17210: a saddle `z = x y` and the plane `z = 0` are tangent at the origin, where the
    /// two lines of their intersection, `x = 0` and `y = 0`, cross. Marched, each line comes
    /// out as two pieces that end there. The pieces of each line are joined into one curve
    /// (one of them given backwards), whose 3D and UV curves keep one parameter, and the two
    /// lines, which cross there, are not joined to each other. Pieces that meet where the
    /// surfaces cross are not joined.
    #[test]
    fn intersection_pieces_through_a_tangent_point_are_one_curve() {
        let k = Kernel::default();
        let p = Point3::new;
        // u, v over [0, 1]: x = 2u − 1, y = 2v − 1
        let saddle = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(-1.0, -1.0, 1.0),
                p(1.0, -1.0, -1.0),
                p(-1.0, 1.0, -1.0),
                p(1.0, 1.0, 1.0),
            )
            .unwrap(),
        );
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(-1.0, -1.0, 0.0),
                p(1.0, -1.0, 0.0),
                p(-1.0, 1.0, 0.0),
                p(1.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let line = |dim: u64, a: Point3, b: Point3| {
            Curve::from(BSplineCurve::create_line_segment(dim, a, b).unwrap())
        };
        let uv = |x: f64, y: f64| p(0.5 * (x + 1.0), 0.5 * (y + 1.0), 0.0);
        let mut ssi = SurfaceIntersection::default();
        // y = 0 from x = −1 in, from x = 1 in (backwards), x = 0 from y = −1 in and out to 1
        for (a, b) in [
            ((-1.0, 0.0), (0.0, 0.0)),
            ((1.0, 0.0), (0.0, 0.0)),
            ((0.0, -1.0), (0.0, 0.0)),
            ((0.0, 0.0), (0.0, 1.0)),
        ] {
            ssi.curves_3d
                .push(line(3, p(a.0, a.1, 0.0), p(b.0, b.1, 0.0)));
            for list in [&mut ssi.surface1_uv_curves, &mut ssi.surface2_uv_curves] {
                list.push(Some(line(2, uv(a.0, a.1), uv(b.0, b.1))));
            }
            ssi.curve_types.push(TsectCurveType::default());
            ssi.deviations.push(0.0);
        }
        let tol = 1e-6;
        join_through_tangent_points(&k, &mut ssi, [&saddle, &plane], tol, 0.5_f64.to_radians())
            .unwrap();
        assert_eq!(ssi.curves_3d.len(), 2);
        let mut lines = Vec::new();
        for (i, c3) in ssi.curves_3d.iter().enumerate() {
            let ivl = c3.natural_interval();
            let ends = [ivl.min(), ivl.max()].map(|t| c3.evaluate_point(&k, t).unwrap());
            for j in 0..=8 {
                let t = ivl.evaluate(f64::from(j) / 8.0);
                let at = c3.evaluate_point(&k, t).unwrap();
                // on both surfaces, through each UV curve at the same parameter
                for (surface, uvs) in [
                    (&saddle, &ssi.surface1_uv_curves),
                    (&plane, &ssi.surface2_uv_curves),
                ] {
                    let w = uvs[i].as_ref().unwrap().evaluate_point(&k, t).unwrap();
                    let lifted = surface.evaluate_point(&k, Point2::new(w.x, w.y)).unwrap();
                    assert!(lifted.distance(at) < tol, "{lifted:?} {at:?}");
                }
            }
            lines.push(ends);
            // two collinear pieces join smoothly: the joint knot comes out of the 3D and
            // both UV curves (a single span is left), and the deviation, 0 for the
            // pieces, is the removal's bound, a few rounding units
            for c in [
                c3,
                ssi.surface1_uv_curves[i].as_ref().unwrap(),
                ssi.surface2_uv_curves[i].as_ref().unwrap(),
            ] {
                let CurveKind::BSpline(b) = c.kind() else {
                    panic!("not a B-spline");
                };
                assert_eq!(b.knots(None).unwrap().0.len(), 2, "{:?}", b.knots(None));
            }
            let d = ssi.deviations[i];
            assert!(
                d > 0.0 && d <= 3.0 * 2.0 * EFF_ZERO * (1.0 + 1e-12),
                "{d:e}"
            );
        }
        // each a whole line through the origin: y = 0 from end to end, and x = 0
        for ends in &lines {
            let [a, b] = ends;
            assert!((a.distance(*b) - 2.0).abs() < tol, "{ends:?}");
            assert!((*a + *b).length() < tol, "{ends:?}");
        }
        // the same pieces where the surfaces cross (the plane z = 0 against z = x): left
        let tilted = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(-1.0, -1.0, -1.0),
                p(1.0, -1.0, 1.0),
                p(-1.0, 1.0, -1.0),
                p(1.0, 1.0, 1.0),
            )
            .unwrap(),
        );
        let mut crossing = SurfaceIntersection::default();
        for (a, b) in [((0.0, -1.0), (0.0, 0.0)), ((0.0, 0.0), (0.0, 1.0))] {
            crossing
                .curves_3d
                .push(line(3, p(a.0, a.1, 0.0), p(b.0, b.1, 0.0)));
            for list in [
                &mut crossing.surface1_uv_curves,
                &mut crossing.surface2_uv_curves,
            ] {
                list.push(Some(line(2, uv(a.0, a.1), uv(b.0, b.1))));
            }
            crossing.curve_types.push(TsectCurveType::default());
            crossing.deviations.push(0.0);
        }
        join_through_tangent_points(
            &k,
            &mut crossing,
            [&tilted, &plane],
            tol,
            0.5_f64.to_radians(),
        )
        .unwrap();
        assert_eq!(crossing.curves_3d.len(), 2);
    }

    #[test]
    fn coaxial_cones_have_only_one_physical_meeting_circle() {
        use crate::primitive::api_primitives as ap;
        let k = Kernel::default();
        let cylinder =
            Surface::from(ap::create_cylinder_surface(&k, Point3::ZERO, 3.0, 4.0).unwrap());
        let cone = Surface::from(
            ap::create_cone_surface(&k, Point3::new(0.0, 0.0, 2.0), 3.0, 2.8, 2.0).unwrap(),
        );
        assert!(unique_cone_meeting(&k, &cylinder, &cone).unwrap());
        assert!(unique_cone_meeting(&k, &cone, &cylinder).unwrap());
        assert!(!unique_cone_meeting(&k, &cone, &cone).unwrap());
        // A tiny transverse shift is not exact coaxiality, even below body tolerance.
        let shifted = Surface::from(
            ap::create_cone_surface(&k, Point3::new(1e-12, 0.0, 2.0), 3.0, 2.8, 2.0).unwrap(),
        );
        assert!(!unique_cone_meeting(&k, &cylinder, &shifted).unwrap());
    }

    #[test]
    fn audit_483_tangent_gaps_preserve_errors_and_no_solution() {
        let k = Kernel::default();
        let error = SolidError::sm_err("injected tangent-gap service");
        for fail_evaluation in [false, true] {
            let mut calls = Vec::new();
            let result = tangent_gap_samples(
                &k,
                &mut calls,
                2,
                1e-6,
                |_, calls, _| {
                    calls.push("evaluate");
                    if fail_evaluation {
                        Err(error.clone())
                    } else {
                        Ok(Vec3::ZERO)
                    }
                },
                |_, calls, _| {
                    calls.push("closest");
                    Err(error.clone())
                },
            );
            // fork 4803d6d: a failed sample is skipped; ClosestPoint's status stays
            // dropped
            assert!(!result.unwrap());
            assert_eq!(
                calls,
                if fail_evaluation {
                    vec!["evaluate"; 3]
                } else {
                    ["evaluate", "closest"].repeat(3)
                }
            );
        }
        let mut samples = Vec::new();
        assert!(!tangent_gap_samples(
            &k,
            &mut samples,
            2,
            1e-6,
            |_, calls, t| {
                calls.push(t);
                Ok(Vec3::X * t)
            },
            |_, _, _| Ok(None)
        )
        .unwrap());
        assert_eq!(samples, vec![0.0, 0.5, 1.0]);
        assert!(tangent_gap_samples(
            &k,
            &mut (),
            2,
            1e-6,
            |_, (), _| Ok(Vec3::X),
            |_, (), _| Ok(Some(2e-6))
        )
        .unwrap());
    }

    /// fork 4803d6d (`SmOffsetGeometryCreation::HaveTangentGaps`), and the default
    /// kernel: a sample that cannot be evaluated shows no gap and is not measured.
    /// Upstream measured the unset point instead, and a closest point far from it read
    /// as a gap.
    #[test]
    fn tangent_gaps_skip_a_sample_that_cannot_be_evaluated() {
        let k = Kernel::default();
        let mut measured = Vec::new();
        let gap = tangent_gap_samples(
            &k,
            &mut measured,
            2,
            1e-6,
            |_, _, t| {
                if t == 0.5 {
                    Err(SolidError::sm_err("injected evaluation failure"))
                } else {
                    Ok(Vec3::X * t)
                }
            },
            |_, measured, p| {
                measured.push(p.x);
                Ok(Some(if p.x == UNDEF_DOUBLE { 1.0 } else { 0.0 }))
            },
        )
        .unwrap();
        assert!(!gap);
        assert_eq!(measured, vec![0.0, 1.0]);
    }

    /// A quadratic in the plane y = 0 over the plane z = 0, from x = -1 to 1 (t = 0 to 1):
    /// `z = e - k x^2 / 2` when `curved`, else the line `z = e x`.
    fn over_the_plane(e: f64, k: f64, curved: bool) -> Curve {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        let (z0, z1, z2) = if curved {
            (e - k / 2.0, e + k / 2.0, e - k / 2.0)
        } else {
            (-e, 0.0, e)
        };
        let pw = vec![
            CPoint::new(-1.0, 0.0, z0, NOW),
            CPoint::new(0.0, 0.0, z1, NOW),
            CPoint::new(1.0, 0.0, z2, NOW),
        ];
        let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nl, 3, false))
    }

    /// The domain the crossing tests drop onto: the planes' parameters about the curves.
    fn about_the_curves() -> Extent2d {
        Extent2d::from_points(Point2::new(-10.0, -10.0), Point2::new(10.0, 10.0))
    }

    /// A curve that touches a surface, exact to the tolerance, meets it where its error
    /// lifts it: the curve of radius 3 lifted 1e-6 over the plane meets it 2.4e-3 from the
    /// touch, 0.05 degrees off it, and does not pass through it by more than the 1e-5
    /// tolerance. Lifted 1e-3, or a line 0.6 degrees off the plane, it does.
    #[test]
    fn a_curve_passes_through_a_surface_only_by_more_than_the_tolerance() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let uv = Point2::new(0.0, 0.0);
        let domain = about_the_curves();
        let tol = 1e-5;
        let at = |e: f64| (1.0 + (6.0 * e).sqrt()) / 2.0;
        let touching = over_the_plane(1e-6, 1.0 / 3.0, true);
        assert!(touching.evaluate_point(&k, at(1e-6)).unwrap().z.abs() < 1e-15);
        assert!(!passes_through(&k, &touching, at(1e-6), &plane, &domain, uv, tol).unwrap());
        let lifted = over_the_plane(1e-3, 1.0 / 3.0, true);
        assert!(passes_through(&k, &lifted, at(1e-3), &plane, &domain, uv, tol).unwrap());
        let shallow = over_the_plane(det::tan(0.6_f64.to_radians()), 0.0, false);
        assert!(passes_through(&k, &shallow, 0.5, &plane, &domain, uv, tol).unwrap());
    }

    /// solidcraft#22787: a curve that dips exactly the tolerance under a surface touches it.
    /// The parabola `z = x^2 / 6 - 1e-5` meets the plane 7.7e-3 from its vertex; the jet's
    /// model reads its dip there as `1e-5 (1 + g1^2 / 2)`, past the tolerance by 3.3e-11, and
    /// called it a crossing. Measured at the model's deepest point, the vertex, the dip is
    /// 1e-5, a touch; 1.1e-5 deep, it crosses.
    #[test]
    fn a_curve_dipping_by_the_tolerance_touches_a_surface() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let uv = Point2::new(0.0, 0.0);
        let domain = about_the_curves();
        let tol = 1e-5;
        let at = |e: f64| (1.0 + (6.0 * e).sqrt()) / 2.0;
        let dipping = over_the_plane(-tol, -1.0 / 3.0, true);
        assert!(dipping.evaluate_point(&k, at(tol)).unwrap().z.abs() < 1e-15);
        assert!(!passes_through(&k, &dipping, at(tol), &plane, &domain, uv, tol).unwrap());
        let deeper = over_the_plane(-1.1 * tol, -1.0 / 3.0, true);
        assert!(passes_through(&k, &deeper, at(1.1 * tol), &plane, &domain, uv, tol).unwrap());
    }

    /// solidcraft#40370: the touch on a stretch of a curve within the tolerance of a plane. The
    /// parabola `z = e - x^2 / 6` touches it at x = 0 whether it dips through the plane there
    /// (e > 0), just meets it or stays short of it, wherever the stretch is cut off on either
    /// side, at the dip's crossings too; past x = 0 the stretch holds none. Nor does a line
    /// in the plane, or one that crosses it at 0.0005 degrees. The two crossings of a dip
    /// deeper than the tolerance hold none either (#40621).
    #[test]
    fn a_stretch_holds_a_touch_where_the_curve_turns_back() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let touch = |curve: &Curve, x0: f64, x1: f64| {
            let end = |x: f64| ((1.0 + x) / 2.0, Point2::new(x, 0.0));
            touch_between(&k, curve, [end(x0), end(x1)], &plane, &domain, 1e-5).unwrap()
        };
        let crossing = 3e-5_f64.sqrt();
        for e in [5e-6, 0.0, -5e-6] {
            let dip = over_the_plane(e, 1.0 / 3.0, true);
            for (x0, x1) in [
                (-9e-3, 9e-3),
                (-9e-3, 2e-3),
                (3e-3, -8e-3),
                (-crossing, crossing),
            ] {
                let at = touch(&dip, x0, x1).unwrap();
                assert!(at.x.abs() < 1e-12 && (at.z - e).abs() < 1e-15, "{at:?}");
            }
            assert!(touch(&dip, 1e-3, 9e-3).is_none());
        }
        // from either crossing of a dip, and from beside the nearest place of a curve that
        // stays off the plane; not from the crossings of a deeper one
        let beside = |curve: &Curve, x: f64| {
            let from = ((1.0 + x) / 2.0, Point2::new(x, 0.0));
            touch_beside(&k, curve, from, &plane, &domain, 1e-5).unwrap()
        };
        for (e, held) in [(9e-6_f64, true), (1.1e-5, false), (1e-3, false)] {
            let at = (6.0 * e).sqrt();
            let dip = over_the_plane(e, 1.0 / 3.0, true);
            assert_eq!(touch(&dip, -at, at).is_some(), held, "{e:e}");
            for x in [-at, at] {
                let found = beside(&dip, x);
                assert_eq!(found.is_some(), held, "{e:e}");
                assert!(found.is_none_or(|p| p.x.abs() < 1e-12), "{found:?}");
            }
        }
        let short = over_the_plane(-3e-6, 1.0 / 3.0, true);
        assert!(beside(&short, 1e-4).unwrap().x.abs() < 1e-12);
        let within = over_the_plane(0.0, 0.0, false);
        assert!(touch(&within, -0.4, 0.9).is_none());
        let shallow = over_the_plane(9e-6, 0.0, false);
        assert!(touch(&shallow, -1.0, 1.0).is_none());
        let steep = over_the_plane(0.1, 0.0, false);
        assert!(beside(&shallow, 0.0).is_none() && beside(&steep, 0.0).is_none());
    }

    /// solidcraft#41702: between the two places where a curve dips through the plane there is a
    /// touch as long as the dip is within the tolerance: at 0.9 of it, not at 1.1.
    #[test]
    fn a_dip_past_the_tolerance_is_no_touch() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let touch = |dip: f64| {
            let curve = over_the_plane(dip, 1.0 / 3.0, true);
            let crossing = (6.0 * dip).sqrt();
            let end = |x: f64| ((1.0 + x) / 2.0, Point2::new(x, 0.0));
            let ends = [end(-crossing), end(crossing)];
            touch_between(&k, &curve, ends, &plane, &domain, 1e-5).unwrap()
        };
        assert!(touch(9e-6).unwrap().x.abs() < 1e-12);
        assert!(touch(1.1e-5).is_none());
    }

    /// solidcraft#16806: a curve that crosses a surface on a cubic passes through it. The cubic
    /// `z = 2e-3 x + 1.5e-2 x^2 - x^3 / 2` crosses the plane at 0 and again at -0.05 and 0.08,
    /// and runs on to opposite sides (0.51 over it at x = -1, 0.48 under it at x = 1). At 0 the
    /// jet's model puts a dip of `g1^2 / (2 g2)` = 6.7e-5 under the plane at x = -0.067, where
    /// the curve is 8.1e-5 over it: that point is in no dip, and read as a depth of zero it made
    /// the crossing a touch. Between the two the curve is 3.3e-5 under the plane (at -0.03),
    /// deeper than the tolerance: the first point measured, at -0.0375, is 2.8e-5 under it, and
    /// the crossing passes through.
    #[test]
    fn a_curve_crossing_on_a_cubic_passes_through_a_surface() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let tol = 1e-5;
        let z = |x: f64| 2e-3 * x + 1.5e-2 * x * x - x * x * x / 2.0;
        let dz = |x: f64| 2e-3 + 3e-2 * x - 1.5 * x * x;
        // the cubic over x = -1 to 1 (t = 0 to 1) as one Bezier span
        let pw = vec![
            CPoint::new(-1.0, 0.0, z(-1.0), NOW),
            CPoint::new(-1.0 / 3.0, 0.0, z(-1.0) + dz(-1.0) * 2.0 / 3.0, NOW),
            CPoint::new(1.0 / 3.0, 0.0, z(1.0) - dz(1.0) * 2.0 / 3.0, NOW),
            CPoint::new(1.0, 0.0, z(1.0), NOW),
        ];
        let nl = NlCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
        let cubic = Curve::from(BSplineCurve::from_nurb(nl, 3, false));
        assert!(cubic.evaluate_point(&k, 0.5).unwrap().z.abs() < 1e-12);
        // the model's deepest point, s = -g1 / g2 = -0.067 from the crossing: over the plane
        let at_dip = cubic.evaluate_point(&k, 0.5 - 1.0 / 30.0).unwrap();
        assert!((at_dip.z - 8.1e-5).abs() < 1e-6, "{}", at_dip.z);
        // the first point measured, 9/16 of the way from the crossing to the model's: under it
        let witness = cubic.evaluate_point(&k, 0.5 - 0.5625 / 30.0).unwrap();
        assert!((witness.z + 2.75e-5).abs() < 1e-7, "{}", witness.z);
        let uv = Point2::new(0.0, 0.0);
        assert!(passes_through(&k, &cubic, 0.5, &plane, &domain, uv, tol).unwrap());
    }

    /// The half-width of the quartic dip below: `c` of `(p0 + p1 t + p2 t^2)^2 - c^2`.
    const QUARTIC_C: f64 = 1.0 / 512.0;

    /// The quartic `z = scale ((p0 + p1 t + p2 t^2)^2 - c^2)` with `c` = [`QUARTIC_C`],
    /// `x = (2 t - 1) / 8`, `t` from 0 to 1 (x from -1/8 to 1/8), and the parameter of its
    /// deepest point, where `p0 + p1 t + p2 t^2` is zero. It crosses the plane z = 0 at
    /// `t` = 1/2 with slope `scale / 512`, is under it only from x = -0.0049 to 0, at most
    /// `scale c^2` (3.8e-6 for a scale of 1), and as much again between 0.0083 and 0.0133, and
    /// ends 1.0 and 0.76 times `scale` over it. At the crossing the model puts a dip of
    /// `g1^2 / (2 g2)` at x = -1/16, where the curve is 0.07 times `scale` over the plane.
    fn quartic_dip(scale: f64) -> (Curve, f64) {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        // x = (2 t - 1) / 8: the quartic is `(p0 + p1 t + p2 t^2)^2 - c^2` in t
        let (p0, p1, p2, c) = (-511.0 / 512.0, 3.875, -3.75, QUARTIC_C);
        let a = [
            p0 * p0 - c * c,
            2.0 * p0 * p1,
            p1 * p1 + 2.0 * p0 * p2,
            2.0 * p1 * p2,
            p2 * p2,
        ];
        // its Bezier ordinates over t = 0 to 1
        let z = [
            a[0],
            a[0] + a[1] / 4.0,
            a[0] + a[1] / 2.0 + a[2] / 6.0,
            a[0] + 3.0 * a[1] / 4.0 + a[2] / 2.0 + a[3] / 4.0,
            a[0] + a[1] + a[2] + a[3] + a[4],
        ];
        let pw = vec![
            CPoint::new(-0.125, 0.0, scale * z[0], NOW),
            CPoint::new(-0.0625, 0.0, scale * z[1], NOW),
            CPoint::new(0.0, 0.0, scale * z[2], NOW),
            CPoint::new(0.0625, 0.0, scale * z[3], NOW),
            CPoint::new(0.125, 0.0, scale * z[4], NOW),
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let nl = NlCurve::new(pw, 4, knots).unwrap();
        let t_low = (p1 - (p1 * p1 - 4.0 * p0 * p2).sqrt()) / (-2.0 * p2);
        (Curve::from(BSplineCurve::from_nurb(nl, 3, false)), t_low)
    }

    /// solidcraft#16806: a curve that comes back from under a surface within the tolerance
    /// touches it, wherever the jet's model puts its dip. The quartic of [`quartic_dip`] is
    /// under the plane by at most `c^2` = 3.8e-6, and over it 0.07 at x = -1/16, where the
    /// model puts its dip: no point measured between the crossing and that point is under the
    /// plane by more than the tolerance, and the crossing reads as a touch.
    #[test]
    fn a_curve_back_from_a_dip_within_the_tolerance_touches_a_surface() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let tol = 1e-5;
        let (quartic, t_low) = quartic_dip(1.0);
        assert!(quartic.evaluate_point(&k, 0.5).unwrap().z.abs() < 1e-12);
        // the model's deepest point, x = -1/16: over the plane
        let at_dip = quartic.evaluate_point(&k, 0.25).unwrap();
        assert!((at_dip.z - 0.0695).abs() < 1e-4, "{}", at_dip.z);
        // the deepest point of the dip
        let low = quartic.evaluate_point(&k, t_low).unwrap();
        assert!((low.x + 0.0029).abs() < 1e-4 && (low.z + QUARTIC_C * QUARTIC_C).abs() < 1e-12);
        let uv = Point2::new(0.0, 0.0);
        assert!(!passes_through(&k, &quartic, 0.5, &plane, &domain, uv, tol).unwrap());
    }

    /// solidcraft#16806: a dip back from the crossing is a crossing's depth by the tolerance
    /// as any other is: the quartic of [`quartic_dip`] scaled so that its dip is 0.99 and 1
    /// times the tolerance deep touches the plane, 1.1 times passes through it. The model's
    /// deepest point stays over the plane by more than the tolerance (0.18 to 0.20 at
    /// x = -1/16). The dip is measured in the fifth piece of the points (x from -0.0022 to
    /// -0.0039, its eight points 4.9e-4 apart, the nearest to the bottom 3e-5 from it and
    /// within 1e-9 of its depth), where a dip 10 % past the tolerance is seen by more than
    /// 8e-8 at every point near the bottom.
    #[test]
    fn a_dip_back_from_the_crossing_passes_through_only_by_more_than_the_tolerance() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let tol = 1e-5;
        let uv = Point2::new(0.0, 0.0);
        for (depth, through) in [(0.99 * tol, false), (tol, false), (1.1 * tol, true)] {
            let (quartic, t_low) = quartic_dip(depth / (QUARTIC_C * QUARTIC_C));
            let low = quartic.evaluate_point(&k, t_low).unwrap();
            assert!((low.z + depth).abs() < 1e-12, "{depth}: {}", low.z);
            let at_dip = quartic.evaluate_point(&k, 0.25).unwrap();
            assert!(at_dip.z > 1e3 * tol, "{depth}: {}", at_dip.z);
            assert_eq!(
                passes_through(&k, &quartic, 0.5, &plane, &domain, uv, tol).unwrap(),
                through,
                "a dip of {depth}"
            );
        }
    }

    /// solidcraft#16806: the points measured are fixed ones in each of the pieces of the
    /// stretch, not a search that a dip can step around. `h`, a Bernstein polynomial of degree
    /// 16, is the dip's height under the plane z = 0 of `C(u) = (-u / 15, 0, -h(u))`, from
    /// `u` = 0, where it crosses the plane, to 1. At the crossing the model puts the deepest
    /// point at `u` = 1 (the slope is 2.0e-3 and the curvature 0.03), where the curve is 1e-3
    /// over the plane: no dip. Between, `h` is more than the tolerance (1e-5) only from
    /// `u` = 0.63 to 0.83, 2.4e-5 at most (2.3e-5 at 0.75), and 8.2e-6 at most at the points
    /// 1/2, 1/4, ... a halving towards the crossing measures. The first piece's third point,
    /// `u` = 0.6875, is 1.7e-5 under the plane: the crossing passes through.
    #[test]
    fn a_curve_with_a_narrow_dip_far_from_its_crossing_passes_through_a_surface() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let domain = about_the_curves();
        let tol = 1e-5;
        let h = [
            0.0,
            8.333_333_333_333_334e-6,
            1.611_111_111_111_111e-5,
            4e-6,
            4e-6,
            4e-6,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            4e-5,
            4e-5,
            4e-5,
            2e-4,
            -1e-3,
        ];
        // x = -u / 15: the control points of the Bezier curve are evenly spaced in x
        let pw = h
            .iter()
            .enumerate()
            .map(|(i, &h)| CPoint::new(-(i as f64) / 240.0, 0.0, -h, NOW))
            .collect::<Vec<_>>();
        let mut knots = vec![0.0; 17];
        knots.extend([1.0; 17]);
        let nl = NlCurve::new(pw, 16, knots).unwrap();
        let curve = Curve::from(BSplineCurve::from_nurb(nl, 3, false));
        assert!(curve.evaluate_point(&k, 0.0).unwrap().z.abs() < 1e-15);
        // the end, where the model puts the dip: over the plane
        let end = curve.evaluate_point(&k, 1.0).unwrap();
        assert!((end.z - 1e-3).abs() < 1e-12, "{}", end.z);
        // the dip: 2.3e-5 under the plane at u = 3/4, and 1.7e-5 at the first piece's third point
        let deep = curve.evaluate_point(&k, 0.75).unwrap();
        assert!((deep.z + 2.334e-5).abs() < 1e-8, "{}", deep.z);
        let witness = curve.evaluate_point(&k, 0.6875).unwrap();
        assert!((witness.z + 1.659e-5).abs() < 1e-8, "{}", witness.z);
        let uv = Point2::new(0.0, 0.0);
        assert!(passes_through(&k, &curve, 0.0, &plane, &domain, uv, tol).unwrap());
    }

    /// The points `dips_past` measures: eight in each piece of the stretch, from the far
    /// piece to the near one, the last at the piece's far end; those not measured are skipped;
    /// the pieces stop once the next one's far end is near the crossing; and the search
    /// stops when the kernel is cancelled.
    #[test]
    fn dips_past_measures_eight_points_in_each_piece() {
        use std::cell::{Cell, RefCell};
        let k = Kernel::default();
        // heights equal to the parameter, `shallow` up to 0.9: the seventh point of the first
        // piece (0.5 + 0.5 * 7 / 8 = 0.9375) is the first that is not
        let seen = RefCell::new(Vec::new());
        let height = |at: f64| {
            seen.borrow_mut().push(at);
            Ok(Some(at))
        };
        let found = dips_past(&k, 0.0, 1.0, |h| h <= 0.9, |_| Ok(false), height).unwrap();
        assert_eq!(found, Some(0.9375));
        assert_eq!(seen.take().len(), 7);
        // nothing deeper: three pieces (the next one's far end, 0.125, is near), 24 points
        let calls = Cell::new(0);
        let height = |_: f64| {
            calls.set(calls.get() + 1);
            Ok(Some(0.0))
        };
        let found = dips_past(&k, 0.0, 1.0, |_| true, |at| Ok(at <= 0.2), height).unwrap();
        assert_eq!(found, None);
        assert_eq!(calls.get(), 24);
        // never near: 52 pieces; points not measured are skipped
        let found = dips_past(&k, 0.0, 1.0, |_| false, |_| Ok(false), |_| Ok(None)).unwrap();
        assert_eq!(found, None);
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        token.cancel();
        let cancelled = dips_past(&k, 0.0, 1.0, |_| true, |_| Ok(false), |_| Ok(Some(0.0)));
        assert!(
            matches!(cancelled, Err(SolidError::Cancelled { .. })),
            "{cancelled:?}"
        );
    }

    /// The crossing test uses only the second-order jet. An implicit offset keeps
    /// its three-total-derivative limit, yet must classify the same plane's touch
    /// and shallow crossing (the unsupported request prevented #1818's rim mating).
    #[test]
    fn a_curve_passes_through_an_implicit_offset_using_only_second_order() {
        use crate::surface::offset_surface::OffsetSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let base = Surface::from(Plane::from_normal(Vec3::new(0.0, 0.0, -0.5), Vec3::Z));
        let surface = Surface::from(OffsetSurface::new(&k, 0.5, base, true, 0).unwrap());
        let uv = Point2::new(0.0, 0.0);
        assert!(surface.evaluate_point(&k, uv).unwrap().distance(Vec3::ZERO) < 1e-15);
        let e = surface
            .evaluate(&k, uv, 2, 2, EvaluateFlags::default())
            .unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(
            e.operation(),
            "surface::offset_surface::OffsetSurface::evaluate"
        );

        let domain = about_the_curves();
        let tol = 1e-5;
        let at = |e: f64| (1.0 + (6.0 * e).sqrt()) / 2.0;
        let touching = over_the_plane(1e-6, 1.0 / 3.0, true);
        assert!(!passes_through(&k, &touching, at(1e-6), &surface, &domain, uv, tol).unwrap());
        let lifted = over_the_plane(1e-3, 1.0 / 3.0, true);
        assert!(passes_through(&k, &lifted, at(1e-3), &surface, &domain, uv, tol).unwrap());
        let shallow = over_the_plane(det::tan(0.6_f64.to_radians()), 0.0, false);
        assert!(passes_through(&k, &shallow, 0.5, &surface, &domain, uv, tol).unwrap());
    }

    #[test]
    fn creation_defaults() {
        let g = OffsetGeometryCreation::new(0.25, 1e-5);
        assert_eq!(g.offset_distance(), 0.25);
        assert_eq!(g.this_approx_tol_3d(), 1e-5);
        assert!((g.tangency_tol_degrees() - 2.0).abs() < 1e-12);
        assert!((g.tangency_tol_radians() - 2.0 * PI / 180.0).abs() < 1e-18);
        assert!(g.make_analytics());
        let mut g = g;
        g.set_make_analytics(false);
        assert!(!g.make_analytics());
    }

    #[test]
    fn local_operation_clears_analytics() {
        let l: LocalOperationGeometryCreation<H> =
            LocalOperationGeometryCreation::new(1.0, 1e-4, &[H(1), H(2)], &[H(10), H(20)]);
        assert!(!l.base.make_analytics());
        assert_eq!(l.faces, vec![H(1), H(2)]);
        assert_eq!(l.surfaces, vec![H(10), H(20)]);
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct H(u32);

    impl ClassObject for H {
        fn class_kind(&self) -> crate::intersect::point_class::ClassObjectKind {
            crate::intersect::point_class::ClassObjectKind::Other
        }
    }

    impl SolutionObject for H {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            crate::geom::solution_array::ObjectKind::Other
        }
    }

    #[test]
    fn ssi_data_reset() {
        let mut d: SsiData<H> = SsiData::default();
        d.curves_3d.push(H(1));
        d.deviations.push(0.5);
        d.reset();
        assert!(d.curves_3d.is_empty() && d.deviations.is_empty());
    }

    #[test]
    fn exact_collinear_line_and_unit_reparameterization_use_control_nets_not_samples() {
        use crate::curve::line::Line;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;

        // 1. Exact `Line` and collinear 3D B-spline pass `exact_collinear_line`.
        let seg = Curve::from(Line::from_points(
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(5.0, -2.0, 7.0),
            3,
        ));
        let (pt, dir, eps) = exact_collinear_line(&seg).expect("exact line");
        assert_eq!(eps, 0.0);
        assert!((pt - Point3::new(1.0, 2.0, 3.0)).length() < 1e-15);
        assert!(dir.length() > 1.0);

        let collinear_bs = Curve::from(BSplineCurve::from_nurb(
            NlCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, 1.0),
                    CPoint::new(2.0, 4.0, 6.0, 2.0), // Euclidean `(1, 2, 3)`
                    CPoint::new(3.0, 6.0, 9.0, 1.0), // Euclidean `(3, 6, 9)`
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            true,
        ));
        let (_, _, eps_bs) = exact_collinear_line(&collinear_bs).expect("collinear rational net");
        assert!(eps_bs <= 1e-11);

        // 2. A shallow quadratic arc of sagitta `5e-5` (strictly below `10 * tau_e = 1e-4`
        //    where `cv.is_line(k, 10, line_tol)` previously collapsed it into a straight chord!)
        //    is rejected by `exact_collinear_line` so its curved geometry is preserved, and its
        //    `[0, 1]` knot reparameterization passes `is_exact_unit_reparameterization`.
        let shallow_arc_bs = BSplineCurve::from_nurb(
            NlCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(2.5, 5e-5, 0.0, NOW),
                    CPoint::new(7.5, 5e-5, 0.0, NOW),
                    CPoint::new(10.0, 0.0, 0.0, NOW),
                ],
                2,
                vec![2.0, 2.0, 2.0, 5.5, 9.0, 9.0, 9.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert!(exact_collinear_line(&Curve::from(shallow_arc_bs.clone())).is_none());
        let mut unit_bs = shallow_arc_bs.clone();
        unit_bs
            .edit_parameterization(&Extent1d::from_min_max(0.0, 1.0))
            .unwrap();
        assert!(is_exact_unit_reparameterization(&shallow_arc_bs, &unit_bs));

        // Perturbing an interior knot or control point invalidates the affine equivalence.
        let perturbed = BSplineCurve::from_nurb(
            NlCurve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(2.5, 5e-5, 0.0, NOW),
                    CPoint::new(7.5, 5e-5, 0.0, NOW),
                    CPoint::new(10.0, 0.0, 0.0, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 0.6, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            3,
            false,
        );
        assert!(!is_exact_unit_reparameterization(
            &shallow_arc_bs,
            &perturbed
        ));
    }

    /// Three arcs on the coordinate planes about the origin as a vertex's bounding edges,
    /// for `VertexOffset`'s three-edge sphere cap.
    struct ArcCorner {
        curves: Vec<Curve>,
        surfaces: Vec<Surface>,
    }

    impl VertexOffsetBrep<usize> for ArcCorner {
        fn brep_tolerance(&self, _vertex: usize) -> Result<f64> {
            Ok(1e-6)
        }
        fn vertex_point(&self, _vertex: usize) -> Result<Point3> {
            Ok(Point3::new(0.0, 0.0, 0.0))
        }
        fn vertex_is_lamina(&self, _vertex: usize) -> Result<bool> {
            Ok(false)
        }
        fn edge_faces(&self, _edge: usize) -> Result<Vec<usize>> {
            Ok(Vec::new())
        }
        fn edge_is_seam_of_face_surface(
            &mut self,
            _k: &Kernel,
            _edge: usize,
            _face: usize,
        ) -> Result<bool> {
            Ok(false)
        }
        fn edge_curve(&self, edge: usize) -> Result<Option<usize>> {
            Ok(Some(edge))
        }
        fn edge_interval(&self, edge: usize) -> Result<Extent1d> {
            Ok(self.curve(edge)?.natural_interval())
        }
        fn curve(&self, curve: usize) -> Result<&Curve> {
            self.curves
                .get(curve)
                .ok_or(SolidError::invalid_input("test", "no such curve"))
        }
        fn insert_curve(&mut self, curve: Curve) -> Result<usize> {
            self.curves.push(curve);
            Ok(self.curves.len() - 1)
        }
        fn insert_surface(&mut self, surface: Surface) -> Result<usize> {
            self.surfaces.push(surface);
            Ok(self.surfaces.len() - 1)
        }
    }

    #[test]
    fn vertex_offset_keeps_the_sphere_error_as_its_cause() {
        let k = Kernel::default();
        let o = Point3::new(0.0, 0.0, 0.0);
        let arc = |a: [f64; 3], b: [f64; 3]| {
            Curve::from(
                BSplineCurve::create_arc_from_points(
                    o,
                    Point3::new(a[0], a[1], a[2]),
                    Point3::new(b[0], b[1], b[2]),
                    NurbCircleParam::Quadratic,
                )
                .unwrap(),
            )
        };
        // each arc's ends lie on the other arcs' planes, but the third has radius 2: no
        // sphere is made from them
        let curves = vec![
            arc([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            arc([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            arc([0.0, 0.0, 2.0], [2.0, 0.0, 0.0]),
        ];
        let built = BSplineSurface::create_sphere_from_arcs(&k, &curves, 1e-6)
            .map(|_| ())
            .unwrap_err();
        let mut brep = ArcCorner {
            curves,
            surfaces: Vec::new(),
        };
        let e = OffsetGeometryCreation::new(1.0, 1e-6)
            .vertex_offset_with_backend(&k, &mut brep, Some(0), &[0, 1, 2])
            .map(|_| ())
            .unwrap_err();
        assert_eq!(
            e.offset_failure(),
            Some(&OffsetFailure::VertexArcsNotOneSphere)
        );
        // the sphere's error decides the class, never a defect of its own
        assert_eq!(e.is_defect(), built.is_defect());
        assert_eq!(e.is_refusal(), built.is_refusal());
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.cause(), Some(&built));
    }

    /// A vertex's bounding arcs for [`a_vertex_of_four_arcs_gets_a_cap_trimmed_by_them`]:
    /// [`ArcCorner`] with the vertex a lamina one or not.
    struct RingCorner {
        corner: ArcCorner,
        lamina: bool,
    }

    impl VertexOffsetBrep<usize> for RingCorner {
        fn brep_tolerance(&self, vertex: usize) -> Result<f64> {
            self.corner.brep_tolerance(vertex)
        }
        fn vertex_point(&self, vertex: usize) -> Result<Point3> {
            self.corner.vertex_point(vertex)
        }
        fn vertex_is_lamina(&self, _vertex: usize) -> Result<bool> {
            Ok(self.lamina)
        }
        fn edge_faces(&self, edge: usize) -> Result<Vec<usize>> {
            self.corner.edge_faces(edge)
        }
        fn edge_is_seam_of_face_surface(
            &mut self,
            k: &Kernel,
            edge: usize,
            face: usize,
        ) -> Result<bool> {
            self.corner.edge_is_seam_of_face_surface(k, edge, face)
        }
        fn edge_curve(&self, edge: usize) -> Result<Option<usize>> {
            self.corner.edge_curve(edge)
        }
        fn edge_interval(&self, edge: usize) -> Result<Extent1d> {
            self.corner.edge_interval(edge)
        }
        fn curve(&self, curve: usize) -> Result<&Curve> {
            self.corner.curve(curve)
        }
        fn insert_curve(&mut self, curve: Curve) -> Result<usize> {
            self.corner.insert_curve(curve)
        }
        fn insert_surface(&mut self, surface: Surface) -> Result<usize> {
            self.corner.insert_surface(surface)
        }
    }

    /// #33152: a vertex bounded by four arcs of its ball (a square pyramid's apex) gets a
    /// cap trimmed by the four, as one bounded by three does: four trim curves in a loop,
    /// each starting where the one before ends. A lamina vertex with four arcs, a vertex
    /// with five, and one whose four edges are not all arcs of its ball (its centre, the
    /// offset's radius) keep the whole ball without trims, as before.
    #[test]
    fn a_vertex_of_four_arcs_gets_a_cap_trimmed_by_them() {
        let k = Kernel::default();
        let o = Point3::new(0.0, 0.0, 0.0);
        // four points of the unit ball about the vertex, on its circle z = 0.6 of radius
        // 0.8, counter-clockwise about +z; arc `i` runs from point `i` to the next (a fifth
        // arc is the first again: five bounding edges are not read as arcs)
        let ring = |n: usize| -> Vec<Curve> {
            let points = [
                Point3::new(0.8, 0.0, 0.6),
                Point3::new(0.0, 0.8, 0.6),
                Point3::new(-0.8, 0.0, 0.6),
                Point3::new(0.0, -0.8, 0.6),
            ];
            (0..n)
                .map(|i| {
                    Curve::from(
                        BSplineCurve::create_arc_from_points(
                            o,
                            points[i % 4],
                            points[(i + 1) % 4],
                            NurbCircleParam::Quadratic,
                        )
                        .unwrap(),
                    )
                })
                .collect()
        };
        let creator = OffsetGeometryCreation::new(1.0, 1e-6);
        let build = |n: usize, lamina: bool| {
            let mut brep = RingCorner {
                corner: ArcCorner {
                    curves: ring(n),
                    surfaces: Vec::new(),
                },
                lamina,
            };
            let edges: Vec<usize> = (0..n).collect();
            let made = creator
                .vertex_offset_with_backend(&k, &mut brep, Some(0), &edges)
                .unwrap();
            (brep, made)
        };

        let (brep, made) = build(4, false);
        assert!(made.surface.is_some());
        assert_eq!(made.trimming_curves.len(), 4);
        assert_eq!(made.orients.len(), 4);
        let runs: Vec<(Point3, Point3)> = made
            .trimming_curves
            .iter()
            .zip(&made.orients)
            .map(|(&c, &orient)| {
                let ends = brep.curve(c).unwrap().ends(&k).unwrap();
                if orient == OrientType::Same {
                    (ends.start, ends.end)
                } else {
                    (ends.end, ends.start)
                }
            })
            .collect();
        for (i, &(start, end)) in runs.iter().enumerate() {
            let next = runs[(i + 1) % 4].0;
            assert!(
                distance(end, next) < 1e-9,
                "trim {i} does not meet the next"
            );
            // counter-clockwise about +z, the way from the vertex out to the arcs
            assert!(start.x * end.y - start.y * end.x > 0.0, "trim {i}");
        }

        for (n, lamina) in [(4, true), (5, false)] {
            let (_, made) = build(n, lamina);
            assert!(made.surface.is_some(), "{n} {lamina}");
            assert!(made.trimming_curves.is_empty(), "{n} {lamina}");
            assert!(made.orients.is_empty(), "{n} {lamina}");
        }

        // four edges of which one is a line (a shell's), or arcs of another radius than the
        // offset's, are not four arcs of the vertex's ball: the whole ball, as before
        let mut with_a_line = ring(4);
        with_a_line[3] = Curve::from(Line::from_points(
            Point3::new(0.0, -0.8, 0.6),
            Point3::new(0.8, 0.0, 0.6),
            3,
        ));
        for (curves, distance) in [(with_a_line, 1.0), (ring(4), 2.0)] {
            let mut brep = RingCorner {
                corner: ArcCorner {
                    curves,
                    surfaces: Vec::new(),
                },
                lamina: false,
            };
            let made = OffsetGeometryCreation::new(distance, 1e-6)
                .vertex_offset_with_backend(&k, &mut brep, Some(0), &[0, 1, 2, 3])
                .unwrap();
            assert!(made.surface.is_some(), "{distance}");
            assert!(made.trimming_curves.is_empty(), "{distance}");
        }
    }

    /// No vertex is the caller's argument (`SM_ERR_NULL_POINTER`, as upstream's `NER`); a
    /// vertex whose three bounding curves are not all arcs (two arcs and a line: no shell
    /// either) gets no sphere (`SM_ERR`).
    #[test]
    fn vertex_offset_names_no_vertex_and_a_bounding_curve_that_is_no_arc() {
        use crate::curve::line::Line;
        let k = Kernel::default();
        let o = Point3::new(0.0, 0.0, 0.0);
        let arc = |a: Point3, b: Point3| {
            Curve::from(
                BSplineCurve::create_arc_from_points(o, a, b, NurbCircleParam::Quadratic).unwrap(),
            )
        };
        let (x, y, z) = (
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 0.0, 1.0),
        );
        let mut brep = ArcCorner {
            curves: vec![
                arc(x, y),
                arc(y, z),
                Curve::from(Line::from_points(z, x, 3)),
            ],
            surfaces: Vec::new(),
        };
        let creator = OffsetGeometryCreation::new(1.0, 1e-6);
        let e = creator
            .vertex_offset_with_backend(&k, &mut brep, None, &[0, 1, 2])
            .map(|_| ())
            .unwrap_err();
        assert_eq!(e.offset_failure(), Some(&OffsetFailure::VertexNotGiven));
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        let e = creator
            .vertex_offset_with_backend(&k, &mut brep, Some(0), &[0, 1, 2])
            .map(|_| ())
            .unwrap_err();
        assert_eq!(e.offset_failure(), Some(&OffsetFailure::VertexCurveNotArc));
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.operation(), OP_VERTEX);
    }

    /// A curve that stops (no tangent) where it meets a surface leaves the crossing
    /// undecided, with the unit vector's error as its cause (`SM_ERR`).
    #[test]
    fn a_crossing_of_a_curve_that_stops_is_undecided() {
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let plane = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
        let point = Curve::from(BSplineCurve::create_degenerate_curve(3, Point3::ZERO).unwrap());
        let domain = about_the_curves();
        let e = passes_through(
            &k,
            &point,
            0.5,
            &plane,
            &domain,
            Point2::new(0.0, 0.0),
            1e-5,
        )
        .unwrap_err();
        assert_eq!(e.offset_failure(), Some(&OffsetFailure::CrossingUndecided));
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert!(e.cause().is_some(), "{e:?}");
    }

    /// The faces and surfaces of a local operation, over handles: the face use `fu` is on
    /// face `f`.
    struct LocalFaces {
        surfaces: Vec<Surface>,
    }

    impl FaceOffsetBrep<H> for LocalFaces {
        fn faceuse_orientation(&self, _faceuse: H) -> Result<OrientType> {
            Ok(OrientType::Same)
        }
        fn faceuse_face(&self, faceuse: H) -> Result<Option<H>> {
            Ok(Some(H(faceuse.0 + 100)))
        }
        fn face_surface(&self, _face: H) -> Result<Option<H>> {
            Ok(None)
        }
        fn surface(&self, surface: H) -> Result<&Surface> {
            self.surfaces
                .get(surface.0 as usize)
                .ok_or(SolidError::invalid_input("test", "no such surface"))
        }
        fn insert_surface(&mut self, surface: Surface) -> Result<H> {
            self.surfaces.push(surface);
            Ok(H(self.surfaces.len() as u32 - 1))
        }
        fn insert_curve(&mut self, _curve: Curve) -> Result<H> {
            Ok(H(0))
        }
    }

    /// A local operation's creator asked for the surface of a face it was not given: the
    /// caller's argument (`SM_ERR`); a listed face gets its listed surface.
    #[test]
    fn a_local_operation_refuses_a_face_it_was_not_given() {
        let mut brep = LocalFaces {
            surfaces: Vec::new(),
        };
        let creator =
            LocalOperationGeometryCreation::from_handles(1.0, 1e-6, vec![H(101)], vec![H(7)]);
        let (listed, _) = creator
            .faceuse_offset_with_backend(&mut brep, H(1))
            .unwrap();
        assert_eq!(listed, Some(H(7)));
        let e = creator
            .faceuse_offset_with_backend(&mut brep, H(2))
            .unwrap_err();
        assert_eq!(e.offset_failure(), Some(&OffsetFailure::LocalFaceNotListed));
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::StageFailed);
        assert!(e.is_defect(), "{e}");
    }
}
