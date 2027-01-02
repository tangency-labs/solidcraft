//! Fillet geometry, part 5: the fillet/fillet intersection vertex
//! (`CalcFilletIntFillet`), the fillet-edge curve calculators (`CalcCrossSection`,
//! `CalcFilletIntSideFace`, `CalcEdgeOnExtendedEdge`), the pseudo-B-rep edge and rail
//! builders (`MakeFilletEdge`, `MakeRailEdge`, `MakeRailEdgeuse`, the copy
//! constructor of `SmFilletGeom`), the end cross-section curve (`CreateEndCurve`),
//! the rail trims (`TrimRailCurves`, `TrimCliffRails`) and the split-face update of a
//! fillet geometry (`UpdateSplitFace`).
//!
//! Upstream: `source/SMLib/src/SmFilletGeom.cpp`, `source/SMLib/inc/SmFilletGeom.h`.
//!
//! | Rust                                              | Upstream                                         |
//! |---------------------------------------------------|--------------------------------------------------|
//! | [`FilletBrep::calc_fillet_int_fillet`]            | `SmFilletVertex::CalcFilletIntFillet`            |
//! | [`FilletBrep::calc_cross_section`]                | `SmFilletEdge::CalcCrossSection`                 |
//! | [`FilletBrep::calc_fillet_int_side_face`]         | `SmFilletEdge::CalcFilletIntSideFace`            |
//! | [`FilletBrep::calc_edge_on_extended_edge`]        | `SmFilletEdge::CalcEdgeOnExtendedEdge`           |
//! | `calc_edge_on_tangent_seam` (private)             | `SmFilletEdge::CalcEdgeOnTangentSeam` (fork 856b54e) |
//! | `definition_section_in_plane` (private)           | none (#2406: an End's rib on a round by its definition, its section in the End's plane) |
//! | [`FilletBrep::make_fillet_edge`]                  | `SmFilletEdge::MakeFilletEdge`                   |
//! | [`FilletGeom::new`] (in `blend.fillet_geom_p1`)   | `SmFilletGeom(SmFilletSolver*, SmFilletGeomType)` (CO-PORTED there) |
//! | [`FilletBrep::copy_fillet_geom`]                  | `SmFilletGeom(SmFilletGeom*)`                    |
//! | [`FilletBrep::make_rail_edge`]                    | `SmFilletGeom::MakeRailEdge`                     |
//! | [`FilletBrep::make_rail_edgeuse`]                 | `SmFilletGeom::MakeRailEdgeuse`                  |
//! | [`FilletBrep::create_end_curve`], [`FilletBrep::create_end_curve_with_solver`] | `SmFilletGeom::CreateEndCurve`                   |
//! | [`FilletBrep::trim_rail_curves`], [`FilletBrep::trim_rail_curves_with_solver`] | `SmFilletGeom::TrimRailCurves`                   |
//! | [`FilletBrep::trim_cliff_rails`]                  | `SmFilletGeom::TrimCliffRails`                   |
//! | [`FilletBrep::update_geom_split_face`]            | `SmFilletGeom::UpdateSplitFace`                  |
//!
//! Deviations:
//! - **Both ends of a bevel split (not upstream).** When both side-edge rail
//!   crossings separate, the fillet/fillet edge has two unprocessed ends. Each end
//!   is the crossing of its remaining rail with the opposite fillet surface; the
//!   surfaces are then intersected between those ends, without an endpoint dependency.
//! - **Tangent ends (WR-600, the fork's tangency-labs/smlib@856b54e).**
//!   `CalcFilletIntSideFace` builds the end rib of a
//!   fillet with a tangent end vertex from that end outward
//!   ([`super::tangent_end_rib`]) instead of intersecting the surfaces, and
//!   `CalcEdgeOnExtendedEdge` takes the cap edge on a tangent seam as the seam's own curve
//!   (`calc_edge_on_tangent_seam`). Its tangency check (`EvaluateBinormal` may make a
//!   missing UV trim) runs on a copy of the target, which the routine only reads.
//! - **A turned-back cap edge (not upstream).** `CalcEdgeOnExtendedEdge` intersects a
//!   turned-back rail's cap edge (`FilletCorner::turned_back_arcs`) from the foot edge N's
//!   vertex, against N's own tangent there, with `SrfSrfOptions::closed_by_start_direction`
//!   (`turned_back_arc`): a closed foot curve is taken the way round that continues N, of
//!   any length and also across the face's seam.
//! - **Near-knot rail trims (not upstream).** As the fork does (WR-664,
//!   tangency-labs/smlib@7d79866), `TrimRailCurves` trims a rail at its knot next to a
//!   vertex's drop when the rail between the two is no longer than the target B-rep's zone
//!   tolerance (`snap_rail_end_to_knot`), and past every further knot within it of the
//!   drop (not the fork's: the fork's nearest knot can leave the span to the next one as
//!   the rail's end span, shorter than the tolerance). The fork reads that tolerance through the solver's
//!   first edge use; it is read from `target`, where those edge uses live, so a solver
//!   without edge uses trims too. Where the snap moves a rail end, the geometry's end
//!   curves at that vertex follow it (`end_curves_follow_rail_end`); upstream's end curves
//!   stay where the vertex is.
//! - **A rail that passes an end twice (not upstream, solidcraft#41697).** Along the edge of
//!   a face that closes on itself a rail built on past both ends of its edge runs round
//!   again, and at a sharp closing corner it passes that corner twice. `TrimRailCurves` takes
//!   the nearest place, which rounding decides; the rail's ends are the pair whose section
//!   runs beside the edge (`rail_ends_on_one_pass`).
//! - **Exact rail lines (not upstream, solidcraft#10850).** The rail's UV line on the
//!   fillet surface that `TrimRailCurves` and `TrimCliffRails` make ends exactly on its
//!   interval (`iso_v_line`), and after its trim with the rail its ends are put back on the
//!   interval the trim kept (`trim_iso_v_line`). Upstream's `CreateLineSegment` and the
//!   trim's knot insertion leave the ends an ulp or so off that interval.
//! - **Object model.** As in `blend.fillet_geom_p1` / `_p4`, a fillet vertex, edge or
//!   geometry is an id of the [`FilletBrep`] (`self`, upstream's pseudo B-rep
//!   `pPseudoBrep`). `GetFilletSolver()` is an opaque [`FilletSolverId`] resolved in
//!   the caller's `solvers` table (index `id.0`). `trim_rail_curves_with_solver`
//!   uses its caller's single live solver at the actual id; both entries share the
//!   normal and cliff trimming bodies. An id not in the table is
//!   [`SolidError::InvalidInput`], a geometry without a solver `SM_ERR_NULL_POINTER`
//!   (upstream dereferences `NULL`). The target B-rep the original faces, edges and
//!   the solvers' edge uses refer to is `target`. The `SmContext` of a corner or
//!   solver is the [`Kernel`].
//! - **Fillet corners.** A vertex's or edge's `SmFilletCorner*` is a [`FilletCornerId`]
//!   that the caller's [`CornerLookup`] resolves to the [`FilletCorner`] (unit
//!   `blend.fillet_corner_p1`) whose corner type, flags, filleted vertex and tolerance
//!   the calculators read; the lookup also holds the executive's extended surfaces
//!   (`GetExtendedSurface`). The corner's error log (`RecordFilletError`, unit
//!   `blend.fillet_corner_p2`) records into the caller's [`ErrorInfo`] when supplied
//!   (a standalone caller without one notes into a scratch record). A `NULL` corner that upstream
//!   dereferences (`CalcFilletIntSideFace`, `MakeRailEdgeuse`) is
//!   `SM_ERR_NULL_POINTER`.
//! - **Topology links.** `SmOwningTopology::PreInsert` / `PostInsert` of a vertex use
//!   into a vertex and of an edge use into an edge are applied to the arena records
//!   directly (the use's back pointer and the owner's ordered list: `PreInsert`
//!   prepends, `PostInsert` appends), as the pseudo-B-rep model of
//!   `blend.fillet_geom_p1` links them; the generic list of
//!   `topology.proto_topology_p1` works on its own record store, not on [`Brep`]
//!   arenas. The edge uses come from [`FilletBrep::new_fillet_edgeuse`], which needs
//!   the pseudo B-rep's infinite region (created by [`FilletBrep::new`]) and its
//!   first shell (`MakeShellVertexTopology`, `topology.brep_p2`). A missing region
//!   returns `SM_ERR_NULL_POINTER`; an empty region receives a shell vertex through
//!   the real topology builder. Upstream's `SmObjDelete`
//!   clean-ups delete the new objects on a failure; the Rust arenas are append-only,
//!   so the records made before a failure stay, unreferenced by the edge list only
//!   when the edge was not made yet.
//! - **Curves.** Curves are values: upstream's pointer juggling (an edge use's UV curve
//!   released with `SetUVCurve(NULL, FALSE)` and set again later, the rail's original
//!   curve kept while its edge holds `NULL`) holds clones here. `SetCurve` on a fillet
//!   edge applies the `SM_NO_CHANGE_GEOMETRY` resets directly (as `blend.fillet_geom_p1`
//!   does). `SM_CAST_PTR(SmBSplineCurve, ..)` succeeds for the kinds derived from
//!   `SmBSplineCurve`; a curve of another kind is `NULL` there. The curve trims run
//!   without the owner notification (as `blend.fillet_geom_p1`'s `Trim`).
//! - **Statuses.** `SER`/`NER` failures are errors; statuses upstream ignores (`SE`,
//!   the `DropPoint` status in `TrimRailCurves`, `ConvertTo2D`, `SetMinMax`) are
//!   ignored, except that [`SolidError::Unported`] always propagates. A failed
//!   `DropPoint` counts as no drop point.
//! - **Failures (#15034).** A step that fails here through the kernel's fault (an object
//!   or record the kernel built that is not there, an end vertex not processed yet, a drop
//!   or solve of a point the kernel placed that found nothing, a rail out of step with its
//!   surface, an intersection that succeeded without a curve) is a
//!   [`BlendFailure::Defect`] whose reason (one of the named `const`s at the end of the
//!   file) says why, built where it happens (its origin is that file and line) and keeping
//!   upstream's status for the goldens: `SM_ERR_NULL_POINTER` for a `NER`, `SM_ERR`
//!   otherwise. A bevel's split end on a curved support is cut by that face's own
//!   surface; a side edge with one end off that face is a refusal at the face
//!   ([`BlendFailure::SplitEndSupportNotPlanar`],
//!   [`crate::error::ErrorKind::SplitEndNotPlanar`]). A kind of the body's geometry the
//!   routine cannot handle is an unsupported kind at that face or edge
//!   ([`crate::error::ErrorKind::Unsupported`]): an extended edge's face whose surface has no
//!   B-spline form ([`BlendFailure::SurfaceKindNotBuilt`]), a tangent seam whose curve is not
//!   of a B-spline class ([`BlendFailure::CurveKindNotBuilt`]). A
//!   split end's rail that misses the opposite fillet is an empty search
//!   ([`BlendFailure::SplitEndRailMissesFillet`]). The constructions not built are named:
//!   an N x 2 cross section on one geometry ([`BlendFailure::CrossSectionOnOneGeometry`]),
//!   an extended edge without two faces ([`BlendFailure::ExtendedEdgeFaceCount`]), a cliff
//!   rail whose vertices run against its curve ([`BlendFailure::CliffRailEndsReversed`]).
//!   Where the fillet/fillet intersection or the end rib fails with an error, that error
//!   is kept as the cause ([`BlendFailure::FilletsNotIntersected`],
//!   [`BlendFailure::EndRibNotBuilt`], `SM_ERR`) and decides the class.
//! - **Surface/surface intersection.** `sm_SrfSrfIntersection` (`blend.fillet_geom_p2`)
//!   runs through `blend.fillet_geom_p4`'s adapter: the fillet vertices go in as their
//!   points and the curves retain their actual B-spline-derived objects through p4.
//! - **Curve cache.** Upstream keeps one curve cache on the rail across the up to nine
//!   `DropPoint` calls and the `GlobalPointSolve` of `TrimRailCurves`
//!   (SmFilletGeom.cpp:10580-10645); [`Curve::drop_point`] and the solve here each build
//!   their own. The results are bit-identical in every difftest case; a future
//!   cache-dependent disagreement should look here first.
//! - **Unported callees.** `SmFilletExecutive::GetPseudoBrep`
//!   (`blend.fillet_executive_p1`); the corner members above. `FindEdgeTangentAtPoint`
//!   and `SmFilletGeom::Copy` are part 6's (`blend.fillet_geom_p6`). Each stub replaces only
//!   its call.
//! - **User pointers.** `MakeRailEdgeuse` stores the two faces' surface pointers in the
//!   new vertex use's `SmTsectPnt::m_apUserPointer`
//!   ([`TsectPnt::user_pointer`](crate::intersect::surface_intersector::p1::TsectPnt::user_pointer),
//!   a shared copy of each face's surface; a face without surface stores `NULL`); a
//!   missing face is `SM_ERR_NULL_POINTER`.
//! - **Arguments.** Out-params become return values; `iDebugLevel` and debug drawing
//!   are dropped. No recursion.

use super::p1::SplitHints;
use crate::blend::fillet_corner::p3::{ExecutiveErrorObject, FilletCorner};
use crate::blend::fillet_executive::p3::ErrorInfo;
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps, FilletSurfaceGenerator};
use crate::curve::curve::p1::{ApproximateCurveOptions, GlobalPointSolveOptions};
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::blend::BlendFailure;
use crate::error::{ignore_status, EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{SolutionArray, SolutionObject};
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::surface::plane::Plane;
use crate::surface::surface::p7::drop_vectors_at;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1::{self as eu1, primary_edgeuse};
use crate::topology::{
    edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, Vertex, VertexId, Vertexuse, VertexuseId,
};

use super::p1::{
    clean_up_noise, BoundaryTrimmingType, CornerLookup, CurveObjectHandle, EndRibKnee, FilStatus,
    FilletBrep, FilletCornerId, FilletCornerType, FilletEdgeType, FilletErrorType, FilletGeom,
    FilletGeomId, FilletGeomType, FilletSolverId, FilletVertex, FilletVertexType, FilletVertexuse,
};
use super::p4::{srf_srf_intersection, srf_srf_intersection_with_context, SrfSrfCurves};
use crate::query::brep::BrepFaceServices;
use crate::surface::surface::p1::SurfaceSolveContext;
use crate::topology::brep_cache::CacheObject;

const OP_INT_FILLET: &str = "blend::fillet_geom::p5::FilletBrep::calc_fillet_int_fillet";
const OP_CROSS: &str = "blend::fillet_geom::p5::FilletBrep::calc_cross_section";
const OP_SIDE: &str = "blend::fillet_geom::p5::FilletBrep::calc_fillet_int_side_face";

/// The bounds, in the round's tolerance, a cross section's trim on the other round of a pair is
/// proved within, the narrowest first ([`FilletBrep::section_trim_on_other_round`]): doubled up
/// to the tolerance its ends are dropped with. The first [`SECTION_STATED`] are within the
/// tolerance the edge's record states; a trim proved only within a later one may stand farther
/// from its edge than the edge states, up to 50 times the round's tolerance.
const SECTION_BOUNDS: [f64; 7] = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 50.0];

/// How many of [`SECTION_BOUNDS`] are within what the record of an edge states, twice its
/// tolerance (`record_check` in solidcore-ops, which this crate cannot name).
const SECTION_STATED: usize = 2;

/// `SER(SM_ERR)` at a step that fails through the kernel's fault: a
/// [`BlendFailure::Defect`] whose reason `why` (one of the named `const`s at the end of the
/// file) says why, keeping upstream's `SM_ERR`; its origin is the call's file and line.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// At a smooth seam the rail can stay within the modelling tolerance
/// of the other round for longer than the entire side cut. Refine the
/// crossings reported on the retained side and seed the small crossing
/// from the separation of the two rails at the seam.
fn tangent_rail_crossings(
    k: &Kernel,
    rail: &Curve,
    surface: &Surface,
    at: Point3,
    span: f64,
    forward: bool,
    tol: f64,
) -> Result<Vec<(f64, Point3)>> {
    use crate::surface::procedural_blend::NetScope;

    k.check_cancelled(OP_INT_FILLET)?;
    if !(span.is_finite() && span > 0.0) {
        return Err(SolidError::invalid_input(
            OP_INT_FILLET,
            "non-finite or empty separation of the two rails at the seam",
        ));
    }
    let _scope = NetScope::exact(k);
    let full = rail.natural_interval();
    let seam = rail.drop_point(k, &full, at, None, tol, None, SolverOperation::Minimize)?;
    if !(seam.success && seam.distance <= tol) {
        return Ok(Vec::new());
    }
    let t = seam.parameter;
    let derivs = rail.evaluate(k, t, 1, true, true)?;
    let interval = if forward {
        Extent1d::from_min_max(t, full.max())
    } else {
        Extent1d::from_min_max(full.min(), t)
    };
    if interval.length() <= 0.0 {
        return Ok(Vec::new());
    }
    let step = derivs
        .get(1)
        .map(|d| d.length())
        .filter(|s| s.is_finite() && *s > 0.0)
        .map_or(f64::INFINITY, |speed| span / speed)
        .min(interval.length() * 0.5);
    let near_seam = if forward { t + step } else { t - step };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let zero = EFF_ZERO * (1.0 + span);
    let seeds = super::p4::rail_crossings_in(k, rail, surface, &interval, tol)?;
    let mut crossings = Vec::new();
    for guess in std::iter::once(near_seam).chain(seeds.into_iter().map(|(t, _)| t)) {
        k.check_cancelled(OP_INT_FILLET)?;
        let foot = surface.drop_point::<crate::surface::surface::p4::NoObject>(
            k,
            rail.evaluate_point(k, guess)?,
            &domain,
            &crate::surface::surface::p5::DropPointOptions::default(),
        )?;
        if !foot.success {
            continue;
        }
        if let Some(hit) = surface.local_curve_intersect(
            k,
            &domain,
            rail,
            &interval,
            tol.min(zero),
            foot.result_uv,
            guess,
        )? {
            crossings.push((hit.t, rail.evaluate_point(k, hit.t)?));
        }
    }
    Ok(crossings)
}

/// `first`, the #14073 construction (a rail-limited pair with its ends' crossings on their
/// faces, or the split Turn's side cut by its rib from the tangent seam); where that is
/// refused for any reason but a cancel ([`SolidError::is_cancelled`], which takes a spent
/// fuel budget too) or an unported call, `mains_route`: the pair or side cut as main
/// builds it, so nothing main builds is refused (#14073 review). A refused certificate
/// ([`BlendFailure::NotCertified`]) falls back too: the rib's trim proof returns one for
/// a measured gap past tolerance, a geometric miss and no spent budget.
fn or_mains_route<T>(first: Result<T>, mains_route: impl FnOnce() -> Result<T>) -> Result<T> {
    match first {
        Err(err) if !err.is_cancelled() && !err.is_unported() => mains_route(),
        first => first,
    }
}

/// A rail-limited pair's ends, their fillets' geometries and surfaces, the ends' points
/// before the pair is solved, and the fillets' tolerances.
struct RailLimitedPair<'s> {
    ends: [VertexId; 2],
    geoms: [FilletGeomId; 2],
    surfaces: [&'s Surface; 2],
    from: [Point3; 2],
    tol: f64,
    angle_tol: f64,
}

impl RailLimitedPair<'_> {
    /// The tangent ends of the side cuts that start at either end on a tangent seam: the
    /// split Turn's (#14073).
    fn seam_ends(&self, fb: &FilletBrep, k: &Kernel) -> Result<Vec<VertexId>> {
        let mut out = Vec::new();
        for v in self.ends {
            if let Some((_, far)) = fb.tangent_seam_span(k, v)? {
                out.push(far);
            }
        }
        Ok(out)
    }
}

/// The crossing nearest `near` that `on_face` accepts (the first of equals). Where it
/// accepts none and `or_nearest` is set, the nearest of all, the crossing
/// [`super::p4::rail_crossing_nearest`] takes: a rail-limited pair off a tangent seam
/// then builds as it did before the face's own crossing was asked for (#14073). Where the
/// nearest of all is accepted, both answers are that crossing. With `or_nearest` a face
/// test that fails reads as "not on the face", since that pair never asked it before.
///
/// # Errors
///
/// Those of `on_face` without `or_nearest`; cancellation.
fn nearest_crossing_on_face(
    k: &Kernel,
    crossings: Vec<(f64, Point3)>,
    near: Point3,
    or_nearest: bool,
    mut on_face: impl FnMut(Point3) -> Result<bool>,
) -> Result<Option<Point3>> {
    let mut accepted: Option<(f64, Point3)> = None;
    let mut nearest: Option<(f64, Point3)> = None;
    for (_, crossing) in crossings {
        k.check_cancelled(OP_INT_FILLET)?;
        let gap = crossing.distance(near);
        if nearest.is_none_or(|(best, _)| gap < best) {
            nearest = Some((gap, crossing));
        }
        if accepted.is_some_and(|(best, _)| best <= gap) {
            continue;
        }
        let on = match on_face(crossing) {
            Err(e) if or_nearest && !e.is_cancelled() => false,
            on => on?,
        };
        if !on {
            continue;
        }
        accepted = Some((gap, crossing));
    }
    Ok(match (accepted, or_nearest) {
        (Some((_, crossing)), _) => Some(crossing),
        (None, true) => nearest.map(|(_, crossing)| crossing),
        (None, false) => None,
    })
}

/// The drop of a processed end vertex onto its rail that found no point: the last
/// attempt's error, where it returned one, kept as the cause of
/// [`BlendFailure::RailEndNotDropped`] (rule 6, its class deciding); a drop that found no
/// foot, a [`BlendFailure::Defect`]. Both keep upstream's `SM_ERR`.
#[track_caller]
fn rail_end_not_dropped(op: &'static str, last_err: Option<SolidError>) -> SolidError {
    match last_err {
        Some(e) => Failure::new(op, BlendFailure::RailEndNotDropped)
            .caused_by(e)
            .into_error(),
        None => defect(op, RAIL_END_NO_DROP),
    }
}

/// `NER(p)` on an object the kernel built or looked up that is not there: a
/// [`BlendFailure::Defect`] whose reason `why` says why, keeping upstream's
/// `SM_ERR_NULL_POINTER`; its origin is the call's file and line.
#[track_caller]
fn broken_link(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Not the fork's (#2406): where the plane `end` holds a section of the round
/// `fillet` by its definition (a [`SurfaceKind::ProceduralBlend`]) that runs from one of
/// `ends` (the rib's start, then its end) to the other, the end rib is that section: the
/// definition's rational quadratic arc of the ball's circle (`EvaluateDefinition`, order 1)
/// between its feet, its uv on the round the line along the section's t at its s, and on
/// the plane the arc's image. The section's s is the one whose middle lies on the plane
/// (Newton on the definition from the start's foot); it is taken when its feet are
/// within `tol` of the rib's ends and its points lie within `tol` of the plane. `None`
/// otherwise (the rib is then the surfaces' intersection, as the fork's).
///
/// # Errors
///
/// Those of the drop, the definition's evaluations and the curve constructions.
fn definition_section_in_plane(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    ends: [Point3; 2],
    tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
    let (SurfaceKind::ProceduralBlend(pb), SurfaceKind::Plane(plane)) = (fillet.kind(), end.kind())
    else {
        return Ok(None);
    };
    if pb.order() != 1 {
        return Ok(None);
    }
    let [start, finish] = ends;
    let (origin, normal, _) = plane.is_planar();
    let domain = fillet.natural_uv_domain_with_nurb(k)?;
    let foot = fillet.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        start,
        &domain,
        &crate::surface::surface::p5::DropPointOptions::default(),
    )?;
    if !foot.success {
        return Ok(None);
    }
    // the s whose section's middle is on the plane (at most 16 Newton steps)
    let mut s = pb.definition_parameters(foot.result_uv).x;
    for _ in 0..16 {
        let d = pb.evaluate_definition(k, s, 0.5, 1, 0)?;
        let (Some(p), Some(ds)) = (
            d.first().and_then(|r| r.first()).copied(),
            d.get(1).and_then(|r| r.first()).copied(),
        ) else {
            return Ok(None);
        };
        let slope = ds.dot(normal);
        if slope.abs() <= EFF_ZERO {
            return Ok(None);
        }
        let step = (p - origin).dot(normal) / slope;
        s -= step;
        if step.abs() <= EFF_ZERO * (1.0 + s.abs()) {
            break;
        }
    }
    let at = |t: f64| -> Result<Point3> {
        pb.evaluate_definition(k, s, t, 0, 0)?
            .first()
            .and_then(|r| r.first())
            .copied()
            .ok_or_else(|| broken_link(OP_SIDE, NO_DEFINITION_POINT))
    };
    let (a, mid, b) = (at(0.0)?, at(0.5)?, at(1.0)?);
    let forward = a.distance(start) <= tol && b.distance(finish) <= tol;
    if !(forward || (b.distance(start) <= tol && a.distance(finish) <= tol)) {
        return Ok(None);
    }
    for t in [0.25, 0.75] {
        if (at(t)? - origin).dot(normal).abs() > tol {
            return Ok(None);
        }
    }
    for p in [a, mid, b] {
        if (p - origin).dot(normal).abs() > tol {
            return Ok(None);
        }
    }
    // the ball's circle through the feet and the middle: its centre, the angle between the
    // feet, the arc's middle control point and weight cos(theta / 2)
    let (u, v) = (a - mid, b - mid);
    let w_axis = u.cross(v);
    let area = w_axis.dot(w_axis);
    if area <= EFF_ZERO {
        return Ok(None);
    }
    let centre = mid + (w_axis.cross(u) * v.dot(v) + v.cross(w_axis) * u.dot(u)) / (2.0 * area);
    let (ra, rb) = (a - centre, b - centre);
    let cos_theta = ra.dot(rb) / (ra.length() * rb.length());
    let half = 0.5 * (1.0 + cos_theta);
    if half <= EFF_ZERO {
        return Ok(None);
    }
    let weight = half.sqrt();
    let middle = centre + ((a + b) * 0.5 - centre) / half;
    let arc_mid = (a * 0.25 + middle * (0.5 * weight) + b * 0.25) / (0.5 + 0.5 * weight);
    if arc_mid.distance(mid) > tol {
        return Ok(None);
    }
    // from the rib's start: t runs with it, or against it
    let (p0, p2, t0, t1) = if forward {
        (a, b, 0.0, 1.0)
    } else {
        (b, a, 1.0, 0.0)
    };
    let arc = |dim: u64, cps: &[Point3]| -> Result<BSplineCurve> {
        BSplineCurve::create_canonical(&CanonicalData {
            dim,
            degree: 2,
            control_points: cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, weight, 1.0]),
            trim: None,
        })
    };
    let curve_3d = arc(3, &[p0, middle, p2])?;
    let on_plane = |p: Point3| {
        let uv = plane.project_point_to_uv_domain(p);
        Point3::new(uv.x, uv.y, 0.0)
    };
    let end_uv = arc(2, &[on_plane(p0), on_plane(middle), on_plane(p2)])?;
    // the round's (u, v) at the section's (s, t): the inverse of its definition map
    let (map_a, map_b, swapped) = pb.definition_map();
    let uv_at = |t: f64| -> Point3 {
        let p = (s - map_a[0]) / map_b[0];
        let q = (t - map_a[1]) / map_b[1];
        if swapped {
            Point3::new(q, p, 0.0)
        } else {
            Point3::new(p, q, 0.0)
        }
    };
    let fillet_uv = BSplineCurve::create_canonical(&CanonicalData {
        dim: 2,
        degree: 1,
        control_points: &[uv_at(t0), uv_at(t1)],
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[2, 2],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })?;
    Ok(Some(SrfSrfCurves {
        curve_3d: Some(Curve::from(curve_3d)),
        uv_curve1: Some(Curve::from(fillet_uv)),
        uv_curve2: Some(Curve::from(end_uv)),
    }))
}
/// The `SmBSplineCurve` of a curve that is one (`SM_CAST_PTR(SmBSplineCurve, ..)`).
fn b_spline_part(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(c) => Some(c),
        CurveKind::Line(c) => Some(&c.base),
        CurveKind::Ellipse(c) => Some(c.base()),
        CurveKind::Hyperbola(c) => Some(c.base()),
        CurveKind::Parabola(c) => Some(c.base()),
        _ => None,
    }
}

fn continued_curved_seam(
    k: &Kernel,
    b: &Brep,
    corner: &FilletCorner,
    edge: EdgeId,
    points: [Point3; 2],
) -> Result<Option<Curve>> {
    let Some(end_face) = corner.end_face else {
        return Ok(None);
    };
    let Some(end_use) = edge::edgeuse_of_face(b, edge, Some(end_face))? else {
        return Ok(None);
    };
    let Some(rail_use) = eu1::radial(b, end_use)? else {
        return Ok(None);
    };
    let Some(rail_face) = eu1::face(b, rail_use)? else {
        return Ok(None);
    };
    let (Some(rail), Some(uv)) = (
        b.face(rail_face)?.surface.as_ref(),
        eu1::uv_trim_curve(b, rail_use)?.0,
    ) else {
        return Ok(None);
    };
    if uv.is_linear(k, EFF_ZERO, false)?.linear {
        return Ok(None);
    }
    let Some(curve) = crate::blend::tangent_seam::continuation(
        k,
        b,
        rail_use,
        rail,
        corner.tangency_tol_radians,
    )?
    else {
        return Ok(None);
    };
    let old = edge::interval(b, edge)?;
    let tol = smax(edge::tolerance(b, edge)?, corner.this_approx_tol_3d());
    for point in points {
        let foot = curve.drop_point(
            k,
            &curve.natural_interval(),
            point,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if foot.success && foot.distance <= tol && !old.contains_value(foot.parameter, 0.0) {
            return Ok(Some(curve));
        }
    }
    Ok(None)
}

const OP_EXT_EDGE: &str = "blend::fillet_geom::p5::FilletBrep::calc_edge_on_extended_edge";

/// Whether two faces of `faces` can meet tangentially at `vertex`: the angle between their
/// surfaces' normal lines at the vertex (dropped onto each surface, read only) is at most
/// `bound_deg`. A necessary condition of `check_tangential_edgeuse_at_vertex` with a margin
/// in `bound_deg`, cheap enough to run before copying the B-rep for it; `true` wherever it
/// cannot tell (fewer than two faces, a missing surface, a drop that fails).
fn may_meet_tangentially(
    k: &Kernel,
    target: &Brep,
    faces: &[FaceId],
    vertex: VertexId,
    bound_deg: f64,
) -> Result<bool> {
    let (Some(&f1), Some(&f2)) = (faces.first(), faces.get(1)) else {
        return Ok(true);
    };
    let point = target.vertex(vertex)?.point;
    let mut normals = [Vec3::ZERO; 2];
    for (f, n) in [f1, f2].into_iter().zip(normals.iter_mut()) {
        let face = target.face(f)?;
        let Some(surface) = face.surface.as_ref() else {
            return Ok(true);
        };
        let dropped = surface.drop_point::<crate::surface::surface::p4::NoObject>(
            k,
            point,
            &face.uv_domain,
            &crate::surface::surface::p5::DropPointOptions::default(),
        );
        let Ok(dropped) = dropped else {
            return Ok(true);
        };
        if !dropped.success {
            return Ok(true);
        }
        match surface.evaluate_normal(k, dropped.result_uv, Side::Left, Side::Left) {
            Ok(normal) => *n = normal,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(true),
        }
    }
    let [n1, n2] = normals;
    let (l1, l2) = (n1.length(), n2.length());
    if l1 <= EFF_ZERO || l2 <= EFF_ZERO {
        return Ok(true);
    }
    let cos = (n1.dot(n2) / (l1 * l2)).abs().min(1.0);
    Ok(crate::math::rad_to_deg(det::acos(cos)) <= bound_deg)
}
const OP_MAKE_EDGE: &str = "blend::fillet_geom::p5::FilletBrep::make_fillet_edge";
const OP_COPY: &str = "blend::fillet_geom::p5::FilletBrep::copy_fillet_geom";
const OP_RAIL_EDGE: &str = "blend::fillet_geom::p5::FilletBrep::make_rail_edge";
const OP_RAIL_EU: &str = "blend::fillet_geom::p5::FilletBrep::make_rail_edgeuse";
const OP_END: &str = "blend::fillet_geom::p5::FilletBrep::create_end_curve";
const OP_TRIM: &str = "blend::fillet_geom::p5::FilletBrep::trim_rail_curves";
const OP_CLIFF: &str = "blend::fillet_geom::p5::FilletBrep::trim_cliff_rails";
const OP_SPLIT: &str = "blend::fillet_geom::p5::FilletBrep::update_geom_split_face";

// ---- helpers --------------------------------------------------------------------------

/// The global point solve options naming `curve` ([`CurveObjectHandle`]): the curve
/// itself (upstream `this`, id `0`) and the analytic replacement its curve cache may make
/// (id `1`). The replacement's handle carries the rail's own interval, which holds only
/// if the cache's analytic replacement keeps the B-spline's parameterisation (upstream
/// reads the replacement's own `GetNaturalInterval()`); the 300 generated cases agree
/// bit for bit under it.
fn rail_solve_options(curve: &Curve) -> GlobalPointSolveOptions<'static, CurveObjectHandle> {
    let ivl = curve.natural_interval();
    GlobalPointSolveOptions {
        handle: Some(CurveObjectHandle { id: 0, ivl }),
        analytic_handle: Some(CurveObjectHandle { id: 1, ivl }),
        ..GlobalPointSolveOptions::default()
    }
}

/// The places [`all_places_near`] finds.
type PlacesNear = SolutionArray<CurveObjectHandle>;

/// Every place on `rail`, within `ivl`, that is locally nearest to `point`.
fn all_places_near(
    k: &Kernel,
    rail: &Curve,
    ivl: &Extent1d,
    point: Point3,
    app_tol: f64,
) -> Result<PlacesNear> {
    rail.global_point_solve(
        k,
        ivl,
        SolverOperation::Minimize,
        point,
        app_tol,
        SolutionRequested::All,
        &rail_solve_options(rail),
    )
}

/// The solver of a fillet geometry in the caller's table (index `id.0`).
fn solver_of<'s>(
    solvers: &'s [FilletSolver],
    id: FilletSolverId,
    op: &'static str,
) -> Result<&'s FilletSolver> {
    usize::try_from(id.0)
        .ok()
        .and_then(|i| solvers.get(i))
        .ok_or_else(|| SolidError::invalid_input(op, "fillet solver id not in the solver table"))
}

/// `smos_Min`.
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max`.
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `SmPoint3d(SmPoint2d)`: `z = 0`.
const fn p3(uv: Point2) -> Point3 {
    Point3::new(uv.x, uv.y, 0.0)
}

/// A rail's UV curve on the fillet surface, the iso-v line `v = iso_v` over `ivl`
/// (`CreateLineSegment` from `(ivl.min(), iso_v)` to `(ivl.max(), iso_v)`, then
/// `EditParameterization(ivl)`), with its ends and knots exactly `ivl`'s ends. Not
/// upstream (solidcraft#10850): `CreateLineSegment` puts the far end at
/// `start + (end - start)`, which can round off `end` (`1.1 + (7.3 - 1.1)` is
/// 7.299999999999999), and `EditParameterization` leaves the knots as they are when the
/// interval is within its scaled zero of them. Here the far end is moved onto `end`
/// (`EditEndPoint`) and the knots set to `ivl` itself (`ScaleKnotVector`).
///
/// # Errors
///
/// Those of `CreateLineSegment` (ends closer than `SM_EFF_ZERO`).
fn iso_v_line(ivl: &Extent1d, iso_v: f64) -> Result<Curve> {
    let end = Point3::new(ivl.max(), iso_v, 0.0);
    let mut line = BSplineCurve::create_line_segment(2, Point3::new(ivl.min(), iso_v, 0.0), end)?;
    line.edit_end_point(end, false, None)?;
    line.scale_knot_vector(ivl.min(), ivl.max())?;
    Ok(Curve::from(line))
}

/// Trims `uv_curve`, an [`iso_v_line`] at `iso_v`, to `trim_ivl` as any curve is trimmed
/// (`Trim`: its ends may snap, and `trim_ivl` takes the snapped values), then puts the
/// line's ends exactly at `(min, iso_v)` and `(max, iso_v)` of the interval the trim kept
/// (its knots). Not upstream (solidcraft#10850): knot insertion puts each new end at an
/// affine combination of the old ends, whose `u` can round an ulp off the kept interval
/// (a line on [0, 30] cut to [2, 20] ended at 20.000000000000004); its `v` stays, as both
/// old ends have it. Upstream keeps those ends.
///
/// # Errors
///
/// Those of the trim and of `EditEndPoint`.
fn trim_iso_v_line(
    k: &Kernel,
    uv_curve: &mut Curve,
    trim_ivl: &mut Extent1d,
    zone_tol: f64,
    iso_v: f64,
) -> Result<()> {
    uv_curve.trim_with_zone_tol(k, trim_ivl, TrimMode::Notify, zone_tol)?;
    let kept = uv_curve.natural_interval();
    if let CurveKind::BSpline(line) = uv_curve.kind_mut() {
        line.edit_end_point(Point3::new(kept.min(), iso_v, 0.0), true, None)?;
        line.edit_end_point(Point3::new(kept.max(), iso_v, 0.0), false, None)?;
    }
    Ok(())
}

/// `SM_CAST_PTR(SmBSplineCurve, pCurve) != NULL`: the kinds derived from
/// `SmBSplineCurve` (`SmLine`, `SmEllipse`/`SmCircle`, `SmHyperbola`, `SmParabola`).
const fn is_b_spline(c: &Curve) -> bool {
    matches!(
        c.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

/// `SM_CAST_PTR(SmBSplineSurface, pSurf) != NULL`: a B-spline surface, a plane, a
/// surface of revolution, a cone, a sphere or a torus (as `blend.fillet_geom_p4`'s cast).
fn is_b_spline_surface(s: &Surface) -> bool {
    matches!(
        s.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::ProceduralBlend(_)
            | SurfaceKind::BallPatch(_)
    )
}

/// `SmVertex::SetPoint` on a fillet vertex: the `SM_NO_CHANGE_GEOMETRY` notification
/// resets the cached gaps of every vertex use of the vertex, then the point is stored
/// (as `blend.fillet_geom_p1` does).
fn set_vertex_point(brep: &mut Brep, v: VertexId, point: Point3) -> Result<()> {
    for vu in brep.vertex(v)?.vertexuses.clone() {
        let vu = brep.vertexuse_mut(vu)?;
        vu.vertex_edge_gap.reset();
        vu.vertex_face_gap.reset();
    }
    brep.vertex_mut(v)?.point = point;
    Ok(())
}

/// `SmEdge::SetCurve(pCurve, ..)` on a fillet edge: the `SM_NO_CHANGE_GEOMETRY`
/// notification clears each edge use's UV trim curve and drop-curve record and resets
/// its cached edge/face gap (its mate's too) and the cached gaps of the edge's vertex
/// uses; then the curve (possibly `NULL`) replaces the old one (as
/// `blend.fillet_geom_p1` / `_p4` do). The delete and leak-warning flags only decide
/// whether upstream frees the old curve.
fn set_edge_curve(brep: &mut Brep, e: EdgeId, curve: Option<Curve>) -> Result<()> {
    for eu in edge::edgeuses(brep, e, None, None)? {
        let mate_eu = eu1::mate(brep, eu)?;
        let rec = brep.edgeuse_mut(eu)?;
        rec.uv_trim_curve = None;
        rec.drop_curve_fail = None;
        rec.max_edge_face_gap.reset();
        let vu = rec.vertexuse;
        if let Some(m) = mate_eu {
            brep.edgeuse_mut(m)?.max_edge_face_gap.reset();
        }
        if let Some(vu) = vu {
            let vu = brep.vertexuse_mut(vu)?;
            vu.vertex_edge_gap.reset();
            vu.vertex_face_gap.reset();
        }
    }
    brep.edge_mut(e)?.curve = curve;
    Ok(())
}

/// Not upstream (solidcore-native): the curve from `ends[0]` to `ends[1]` of a turned-back
/// rail's cap edge (`FilletCorner::turned_back_arcs`, `nx1_end::TurnedBack`), where
/// `surfaces` meet: the foot edge N between them continued back past its vertex `far`, the
/// edge's start (`far_at_start`, rail 0's edge) or its end (rail 1's). `along_n` is N's
/// tangent leaving `far` (`nx1_end::tangent_leaving`).
///
/// The edge continues N through `far`, so it leaves `far` against `along_n`. That is the
/// heading `sm_SrfSrfIntersection` takes the curve by
/// (`SrfSrfOptions::closed_by_start_direction`), run from `far` and reversed where `far` is
/// the end. Where the surfaces meet in a closed curve (a boss's foot circle), the two ways
/// round from `far` to the rail's end leave `far` in opposite directions; N leaves along one,
/// so the edge is the other, whatever the angle it sweeps. (The chord from the rail's end
/// heads along a circle's arc only where the arc is shorter than a half turn.)
///
/// Every cap edge that continues N on N's own two faces is built so (solidcraft#36165). N's
/// curve may be fitted there, so with `side_only` the arc need only leave `far` on that side
/// of N's tangent, not within the angle tolerance of it
/// (`SrfSrfOptions::heading_side_only`).
///
/// # Errors
/// Those of the intersection (with no curve that leaves `far` against `along_n`,
/// [`crate::error::blend::BlendFailure::SrfSrfHeadingNotFollowed`], an empty search) and of
/// the reversal.
#[allow(clippy::too_many_arguments)] // the arc's ends, its heading, its surfaces and tolerances
pub(crate) fn turned_back_arc(
    k: &Kernel,
    ends: [Point3; 2],
    far_at_start: bool,
    along_n: Vec3,
    surfaces: [&Surface; 2],
    tol: f64,
    angle_tol: f64,
    side_only: bool,
) -> Result<Option<Curve>> {
    let [start, end] = ends;
    let (from, to) = if far_at_start {
        (start, end)
    } else {
        (end, start)
    };
    let [surface1, surface2] = surfaces;
    let mut heading = -along_n;
    let mut curve = super::p2::srf_srf_intersection(
        k,
        Some(from),
        Some(to),
        Some(&mut heading),
        None,
        surface1,
        surface2,
        tol,
        angle_tol,
        super::p2::SrfSrfOptions {
            skip_two_pnts_intersection: false,
            ref_point: None,
            closed_by_start_direction: true,
            heading_side_only: side_only,
        },
    )?
    .curve_3d;
    if !far_at_start {
        if let Some(c) = curve.as_mut() {
            let span = c.natural_interval();
            let _ = c.reverse_parameterization(k, &span)?;
        }
    }
    Ok(curve)
}

/// `SmVertex::PostInsert(pVertexuse)`: appends the use to the vertex's list and points
/// it at the vertex.
fn vertex_post_insert(brep: &mut Brep, v: VertexId, vu: VertexuseId) -> Result<()> {
    brep.vertex(v)?;
    brep.vertexuse_mut(vu)?.vertex = Some(v);
    brep.vertex_mut(v)?.vertexuses.push(vu);
    Ok(())
}

/// `SmEdge::PreInsert(pEdgeuse)` (`front`) / `PostInsert(pEdgeuse)`: puts the use at
/// the front / end of the edge's list and points it at the edge.
fn edge_insert(brep: &mut Brep, e: EdgeId, eu: EdgeuseId, front: bool) -> Result<()> {
    brep.edge(e)?;
    brep.edgeuse_mut(eu)?.edge = Some(e);
    let uses = &mut brep.edge_mut(e)?.edgeuses;
    if front {
        uses.insert(0, eu);
    } else {
        uses.push(eu);
    }
    Ok(())
}

/// `new (pPseudoBrep) SmFilletVertexuse()`: a vertex use record with its fillet
/// members.
fn new_fillet_vertexuse(fb: &mut FilletBrep) -> Result<VertexuseId> {
    let vu = fb.brep_mut().add_vertexuse_record(Vertexuse::default())?;
    fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
    Ok(vu)
}

/// `new (pPseudoBrep) SmFilletVertex()`: `SmVertex()` (point `(0, 0, 0)`, zone
/// tolerance `0`) with no corner.
fn new_fillet_vertex(k: &Kernel, fb: &mut FilletBrep) -> Result<VertexId> {
    let v = fb.brep_mut().add_vertex_record(Vertex {
        point: Point3::ZERO,
        tolerance: 0.0,
        ..Vertex::default()
    })?;
    fb.insert_fillet_vertex(v, FilletVertex::new(k, None));
    Ok(v)
}

/// The edge use's orientation (`SmEdgeuse::SetOrientation`).
fn set_eu_orientation(brep: &mut Brep, eu: EdgeuseId, o: OrientType) -> Result<()> {
    brep.edgeuse_mut(eu)?.orientation = o;
    Ok(())
}

/// The vertex of the vertex use of edge use `eu`.
fn eu_vertex(brep: &Brep, eu: EdgeuseId, op: &'static str) -> Result<VertexId> {
    let vu = brep
        .edgeuse(eu)?
        .vertexuse
        .ok_or_else(|| broken_link(op, EU_NO_VERTEXUSE))?;
    brep.vertexuse(vu)?
        .vertex
        .ok_or_else(|| broken_link(op, VU_NO_VERTEX))
}

// ---- unported callees -------------------------------------------------------------

/// `SmFilletCorner::RecordFilletError(SM_FILERR_BAD_INT, pFilletSurface1, pSurface,
/// pStartFV, pEndFV, ..)` (unit `blend.fillet_corner_p2`) into the executive's
/// [`ErrorInfo`].
fn corner_record_fillet_error(
    corner: &FilletCorner,
    error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    surface1: ExecutiveErrorObject,
    surface2: Option<ExecutiveErrorObject>,
    fv1: VertexId,
    fv2: VertexId,
) {
    // m_pExecutive->NoteFilletError: a caller without an executive record (a
    // standalone entry point) notes into a scratch record it does not keep.
    let mut scratch = ErrorInfo::default();
    let error_info = match error_info {
        Some(error_info) => error_info,
        None => &mut scratch,
    };
    corner.record_fillet_error_in(
        error_info,
        FilletErrorType::BadInt,
        corner
            .filleted_vertex()
            .map(ExecutiveErrorObject::TargetVertex),
        [Some(surface1), surface2],
        [
            Some(ExecutiveErrorObject::FilletVertex(fv1)),
            Some(ExecutiveErrorObject::FilletVertex(fv2)),
        ],
        Some(SIDE_FACE_INTERSECTION_FAILED),
    );
}

/// The comment `corner_record_fillet_error` notes: a corner edge where a round meets a side
/// face could not be computed. The executive sizes such a corner as it sizes a corner vertex
/// that failed at its edges (#10843).
pub const SIDE_FACE_INTERSECTION_FAILED: &str =
    "SmFilletEdge::CalcFilletIntSideFace(): failure to calculate intersection of fillet surface with side face";

/// `SmFilletEdge::UpdateSplitFace(pOrigFace, pNewFace)` (unit `blend.fillet_geom_p2`,
/// [`FilletBrep::update_edge_split_face`]); `SmFilletGeom::UpdateSplitFace` ignores
/// its status (SmFilletGeom.cpp:11865, 11877).
fn fillet_edge_update_split_face(
    fb: &mut FilletBrep,
    k: &Kernel,
    e: EdgeId,
    orig_face: Option<FaceId>,
    new_face: Option<FaceId>,
    target: &mut Brep,
    corners: &[FilletCorner],
    split: SplitHints<'_>,
) -> Result<()> {
    // fork 9b7cd48 passes this on (SER)
    fb.update_edge_split_face_apart_from(k, e, orig_face, new_face, target, corners, split)
}

/// Actual solver records and extended surfaces used by a corner edge calculation.
pub trait FilletEdgeContext {
    /// Resolve the retained solver for this geometry's actual ID.
    ///
    /// # Errors
    /// Missing or foreign solver identities.
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver>;

    /// Resolve the executive's actual extended surface for the original face.
    ///
    /// # Errors
    /// Missing executive context or actual surface-resolution errors.
    fn extended_surface(&self, corner: &FilletCorner, face: FaceId) -> Result<Option<&Surface>>;

    /// The concrete solvers `id1` and `id2` for a solve that changes them
    /// (`sm_CreateCubicRailRailInterpolant`'s `RailRailIntersect`), in that order.
    ///
    /// # Errors
    /// Missing or foreign solver identities; [`SolidError::InvalidInput`] when both
    /// name one solver or the context holds its solvers read-only.
    fn solver_pair_ops_mut(
        &mut self,
        id1: FilletSolverId,
        id2: FilletSolverId,
    ) -> Result<(&mut dyn FilletSolverOps, &mut dyn FilletSolverOps)>;
}

/// A caller's indexed solver table as a [`FilletEdgeContext`]; `op` names the
/// calculator in a missing-solver error.
pub(super) struct IndexedEdgeContext<'s, 'c> {
    pub(super) solvers: &'s [FilletSolver],
    pub(super) corners: CornerLookup<'c>,
    pub(super) op: &'static str,
}

impl FilletEdgeContext for IndexedEdgeContext<'_, '_> {
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        solver_of(self.solvers, id, self.op)
    }

    fn extended_surface(&self, corner: &FilletCorner, face: FaceId) -> Result<Option<&Surface>> {
        self.corners.extended_surface(corner, face)
    }

    fn solver_pair_ops_mut(
        &mut self,
        _id1: FilletSolverId,
        _id2: FilletSolverId,
    ) -> Result<(&mut dyn FilletSolverOps, &mut dyn FilletSolverOps)> {
        Err(SolidError::invalid_input(
            self.op,
            "indexed edge context holds its solvers read-only",
        ))
    }
}

// ---- the routines -----------------------------------------------------------------

impl FilletBrep {
    /// The fillet geometry of edge use `eu` (`GetFilletGeom`).
    fn eu_geom(&self, eu: EdgeuseId) -> Result<Option<FilletGeomId>> {
        Ok(self.fillet_edgeuse(eu)?.fillet_geom())
    }

    /// The solver of geometry `g` (`GetFilletSolver()`, dereferenced).
    fn geom_solver<'s>(
        &self,
        g: FilletGeomId,
        solvers: &'s [FilletSolver],
        op: &'static str,
    ) -> Result<&'s FilletSolver> {
        let sid = self
            .geom(g)?
            .fillet_solver()
            .ok_or_else(|| broken_link(op, GEOM_NO_SOLVER))?;
        solver_of(solvers, sid, op)
    }

    /// The primary edge use of `e` and its mate.
    fn p5_prim_mate(&self, e: EdgeId, op: &'static str) -> Result<(EdgeuseId, EdgeuseId)> {
        let prim =
            primary_edgeuse(self.brep(), e)?.ok_or_else(|| broken_link(op, FE_NO_PRIMARY_EU))?;
        let mate = eu1::mate(self.brep(), prim)?.ok_or_else(|| broken_link(op, EU_NO_MATE))?;
        Ok((prim, mate))
    }

    /// `GetVertex()` and `GetOtherVertex(GetVertex())` of fillet edge `e`.
    fn edge_ends(&self, e: EdgeId, op: &'static str) -> Result<(VertexId, VertexId)> {
        let start = edge::vertex(self.brep(), e)?.ok_or_else(|| broken_link(op, FE_NO_VERTEX))?;
        let end = edge::other_vertex(self.brep(), e, Some(start))?
            .ok_or_else(|| broken_link(op, FE_NO_VERTEX))?;
        Ok((start, end))
    }

    /// Whether fillet edge `e` runs along an extended edge (`SM_FE_ON_EXTEND_EDGE`) from a
    /// vertex not yet placed: a rail's end on the end face's surface
    /// (`SM_FV_RAIL_X_EXTENDED_EDGEUSE`), which [`Self::calc_rail_int_end_surface`] places
    /// only once the blend is traced. Its curve cannot be computed before then.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for an edge without both vertices; those of the lookups.
    pub(crate) fn extended_edge_awaits_rail(&self, e: EdgeId) -> Result<bool> {
        if self.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::OnExtendEdge {
            return Ok(false);
        }
        let (start, end) = self.edge_ends(e, OP_EXT_EDGE)?;
        for v in [start, end] {
            let fv = self.fillet_vertex(v)?;
            if !fv.is_processed()
                && fv.fillet_vertex_type() == FilletVertexType::RailXExtendedEdgeuse
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `pEdgeuse->SetUVCurve(pCurve)` with its defaults.
    pub(crate) fn set_uv(&mut self, eu: EdgeuseId, curve: Option<Curve>) -> Result<()> {
        self.set_edgeuse_uv_curve(eu, curve, false, true)
    }

    /// The remaining rail of a split bevel end, and its geometry. The end sits on a
    /// support face; the side cut stays on that face whether it is planar (the plane
    /// through the corner) or curved (the face's own surface, see
    /// [`FilletBrep::curved_split_end_support`]).
    fn split_end_rail(&self, v: VertexId, target: &Brep) -> Result<(EdgeId, FilletGeomId)> {
        let Some(EntityRef::Face(face)) = self.fillet_vertex(v)?.point_class_object() else {
            return Err(broken_link(OP_INT_FILLET, SPLIT_END_OFF_FACE));
        };
        target
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| broken_link(OP_INT_FILLET, SUPPORT_NO_SURFACE))?;
        let mut rail = None;
        for incident in vertex::edges(self.brep(), v, None)? {
            if self.fillet_edge(incident)?.fillet_edge_type() == FilletEdgeType::Rail
                && rail.replace(incident).is_some()
            {
                return Err(defect(OP_INT_FILLET, SPLIT_END_RAILS));
            }
        }
        let rail = rail.ok_or_else(|| broken_link(OP_INT_FILLET, SPLIT_END_NO_RAIL))?;
        let (prim, mate) = self.p5_prim_mate(rail, OP_INT_FILLET)?;
        let own = self
            .eu_geom(prim)?
            .or(self.eu_geom(mate)?)
            .ok_or_else(|| broken_link(OP_INT_FILLET, EU_NO_GEOM))?;
        Ok((rail, own))
    }

    /// If this side cut starts at a smooth seam, its other end gives the
    /// distance between the two rails at the seam; with that end, the tangent end.
    fn tangent_seam_span(&self, k: &Kernel, v: VertexId) -> Result<Option<(f64, VertexId)>> {
        k.check_cancelled(OP_INT_FILLET)?;
        for side in vertex::edges(self.brep(), v, None)? {
            k.check_cancelled(OP_INT_FILLET)?;
            if self.fillet_edge(side)?.fillet_edge_type() == FilletEdgeType::FilletXSideFace {
                let (a, b) = self.edge_ends(side, OP_INT_FILLET)?;
                let far = if a == v { b } else { a };
                if self.fillet_vertex(far)?.is_tangent_end() {
                    return Ok(Some((
                        self.vertex_point(far)?.distance(self.vertex_point(v)?),
                        far,
                    )));
                }
            }
        }
        Ok(None)
    }

    /// The curved face a split end of a side edge sits on: the face the side curve
    /// must stay on (#23831). None where no end is classified on a curved face (the
    /// plane through the corner then holds the curve).
    ///
    /// # Errors
    ///
    /// A refusal at the face ([`BlendFailure::SplitEndSupportNotPlanar`]) when an end
    /// of the edge is off that curved face; those of the face queries.
    fn curved_split_end_support(
        &self,
        k: &Kernel,
        target: &mut Brep,
        ends: [VertexId; 2],
        tol: f64,
    ) -> Result<Option<FaceId>> {
        for v in ends {
            let Some(EntityRef::Face(face)) = self.fillet_vertex(v)?.point_class_object() else {
                continue;
            };
            let Some(surface) = target.face(face)?.surface.as_ref() else {
                continue;
            };
            if crate::blend::fillet_cliff_overflow::plane_of(k, surface)?.is_some() {
                continue;
            }
            for end in ends {
                let point = self.vertex_point(end)?;
                if crate::query::face::p1::point_on_face(k, target, face, point, tol)?.is_none() {
                    // neither the plane through the corner nor the face's own surface
                    // holds the side curve: a fact of the body's support face
                    return Err(Failure::new(
                        OP_SIDE,
                        BlendFailure::SplitEndSupportNotPlanar { face },
                    )
                    .at(EntityRef::Face(face))
                    .into_error());
                }
            }
            return Ok(Some(face));
        }
        Ok(None)
    }

    /// A bevel whose two side-edge rail crossings both split has no known end of its
    /// fillet/fillet edge. Each new end still lies on its own rail: intersect that rail
    /// with the opposite fillet, then intersect the fillets between those two ends.
    /// This is the rail's end event, independent of the other end's processing order.
    ///
    /// Not upstream (#14073): the end is the crossing on its own face (the side face it is
    /// classified to), the one nearest its rail's crossing of the side edge. Across a
    /// tangent seam onto a face curving away (a drafted wall running into its upright
    /// round), the rail run on past the seam meets the opposite fillet a second time,
    /// about as far the other side of the seam, on the continuation of its face's surface
    /// over the wall: no end of this rail.
    fn calc_rail_limited_fillet_pair(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        context: &impl FilletEdgeContext,
        target: &mut Brep,
    ) -> Result<()> {
        let (start, end) = self.edge_ends(e, OP_INT_FILLET)?;
        let (prim, mate) = self.p5_prim_mate(e, OP_INT_FILLET)?;
        let g1 = self
            .eu_geom(prim)?
            .ok_or_else(|| broken_link(OP_INT_FILLET, EU_NO_GEOM))?;
        let g2 = self
            .eu_geom(mate)?
            .ok_or_else(|| broken_link(OP_INT_FILLET, EU_NO_GEOM))?;
        let surface = |g| {
            self.geom(g)?
                .fillet_surface(None)?
                .map(exact_surface)
                .transpose()
        };
        let (Some(s1), Some(s2)) = (surface(g1)?, surface(g2)?) else {
            return Ok(());
        };
        let fs1 = context.solver(
            self.geom(g1)?
                .fillet_solver()
                .ok_or_else(|| broken_link(OP_INT_FILLET, GEOM_NO_SOLVER))?,
        )?;
        let fs2 = context.solver(
            self.geom(g2)?
                .fillet_solver()
                .ok_or_else(|| broken_link(OP_INT_FILLET, GEOM_NO_SOLVER))?,
        )?;
        let tol = smin(fs1.approx_tol_3d, fs2.approx_tol_3d);
        let angle_tol = smin(fs1.ang_tol_rad, fs2.ang_tol_rad);
        let pair = RailLimitedPair {
            ends: [start, end],
            geoms: [g1, g2],
            surfaces: [&s1, &s2],
            from: [self.vertex_point(start)?, self.vertex_point(end)?],
            tol,
            angle_tol,
        };
        // Not upstream (#14073): where the pair's route with its ends' crossings on their
        // faces is refused (the split Turn's at a tangent seam, or an end off the seam
        // whose crossing on its face is not the nearest), the pair is built as before it:
        // each end the nearest crossing, the fillets intersected between them, and a side
        // cut's end at a seam no tangent end
        let seam = pair.seam_ends(self, k)?;
        let first = self.rail_limited_section(k, &pair, target, true);
        let curves = or_mains_route(first, || {
            for &far in &seam {
                self.fillet_vertex_mut(far)?.set_tangent_end(false);
            }
            self.rail_limited_section(k, &pair, target, false)
        })?;
        let curve = curves
            .curve_3d
            .ok_or_else(|| broken_link(OP_INT_FILLET, SSI_NO_CURVE))?;
        let interval = curve.natural_interval();
        set_edge_curve(self.brep_mut(), e, Some(curve))?;
        edge::set_interval(self.brep_mut(), e, &interval)?;
        self.set_uv(prim, curves.uv_curve1)?;
        self.set_uv(mate, curves.uv_curve2)?;
        self.fillet_edge_mut(e)?.set_status(FilStatus::Processed);
        for v in [start, end] {
            self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        }
        Ok(())
    }

    /// The ends and the curve of a rail-limited pair: each end its rail's crossing with
    /// the opposite fillet, the fillets intersected between them. With `split_turn`, an
    /// end at a tangent seam takes its crossing on its own face and the pair the split
    /// mitre (#14073), and an end off the seam the crossing on its face where there is one;
    /// without, each end the nearest crossing and the fillets' intersection, as before.
    fn rail_limited_section(
        &mut self,
        k: &Kernel,
        pair: &RailLimitedPair<'_>,
        target: &mut Brep,
        split_turn: bool,
    ) -> Result<SrfSrfCurves> {
        let [start, end] = pair.ends;
        let [g1, g2] = pair.geoms;
        let [s1, s2] = pair.surfaces;
        let tol = pair.tol;
        let mut points = pair.from;
        let mut section_on_second = None;
        for (v, point) in [start, end].into_iter().zip(points.iter_mut()) {
            let (rail, own) = self.split_end_rail(v, target)?;
            let opposite = if own == g1 {
                s2
            } else if own == g2 {
                s1
            } else {
                return Err(broken_link(OP_INT_FILLET, SPLIT_END_OTHER_GEOM));
            };
            let curve = edge::curve(self.brep(), rail)?
                .ok_or_else(|| broken_link(OP_INT_FILLET, RAIL_NO_CURVE))?;
            let Some(EntityRef::Face(face)) = self.fillet_vertex(v)?.point_class_object() else {
                return Err(broken_link(OP_INT_FILLET, SPLIT_END_OFF_FACE));
            };
            // an empty search: the rail may not reach the opposite fillet surface
            let found = if split_turn {
                let (crossings, or_nearest) =
                    if let Some((span, _)) = self.tangent_seam_span(k, v)? {
                        // Use the sections of the round cut by the face across the seam.
                        section_on_second = Some(own == g1);
                        let forward = edge::start_vertex(self.brep(), rail)? == Some(v);
                        let crossings =
                            tangent_rail_crossings(k, curve, opposite, *point, span, forward, tol)?;
                        (crossings, false)
                    } else {
                        (super::p4::rail_crossings(k, curve, opposite, tol)?, true)
                    };
                nearest_crossing_on_face(k, crossings, *point, or_nearest, |q| {
                    Ok(crate::query::face::p1::point_on_face(k, target, face, q, tol)?.is_some())
                })?
            } else {
                super::p4::rail_crossing_nearest(k, curve, opposite, *point, tol)?
                    .map(|(_, crossing)| crossing)
            };
            *point = found.ok_or_else(|| {
                SolidError::blend(
                    OP_INT_FILLET,
                    BlendFailure::SplitEndRailMissesFillet { tolerance: tol },
                )
            })?;
        }
        let [p, q] = points;
        set_vertex_point(self.brep_mut(), start, p)?;
        set_vertex_point(self.brep_mut(), end, q)?;
        if let Some(second) = section_on_second {
            return super::tangent_end_rib::split_mitre(k, [s1, s2], points, second, tol);
        }
        let mut direction = q - p;
        srf_srf_intersection(
            k,
            self,
            Some(start),
            Some(end),
            Some(&mut direction),
            None,
            s1,
            s2,
            tol,
            pair.angle_tol,
            true,
            None,
        )
    }

    /// `SmFilletVertex::CalcFilletIntFillet`: the vertex at the end of the
    /// fillet/fillet intersection curve leaving `v`, whose other end is already
    /// processed. An Nx2 corner that is not a bevel corner goes to
    /// [`FilletBrep::calc_nx2_vert_fillet_x_fillet`]. Without the intersection curve on
    /// the fillet/fillet edge, the two fillet surfaces are intersected first (nothing
    /// happens while either surface is missing); the curve and its UV curves are
    /// reversed when needed so that the edge runs from its start vertex, and the vertex
    /// gets the curve end away from the other vertex. When both bevel ends split,
    /// their rail/fillet crossings place both ends before the surfaces are intersected.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, fillet/fillet edge, edge uses, fillet
    /// geometries or solvers; `SM_ERR` when the other vertex is not processed or the
    /// intersection fails (vertex and edge get `SM_FIL_SURF_INT_FAILURE`); those of the
    /// evaluations and reversals; those of [`CornerLookup::corner`] (`corners` resolves the corner);
    /// [`SolidError::Unported`] for the intersection (`sm_SrfSrfIntersection`).
    pub fn calc_fillet_int_fillet(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_fillet_int_fillet_with_context(
            k,
            v,
            corners,
            &IndexedEdgeContext {
                solvers,
                corners,
                op: OP_INT_FILLET,
            },
            target,
        )
    }

    /// [`Self::calc_fillet_int_fillet`] resolving the geometries' solvers through
    /// `context` (a live executive's retained solvers).
    ///
    /// # Errors
    /// As [`Self::calc_fillet_int_fillet`], with `context`'s resolution failures.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn calc_fillet_int_fillet_with_context(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        context: &impl FilletEdgeContext,
        target: &mut Brep,
    ) -> Result<()> {
        // check state
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| broken_link(OP_INT_FILLET, VERTEX_NO_CORNER))?;

        // First, check if we have an adjusted Nx2 Concave corner (not a closed Turn, a blend
        // corner by type whose vertex ends its mitre on its common face, as the closed Nx1
        // corner's did: #2349)
        let the_corner = corners.corner(corner)?;
        if the_corner.corner_type() == FilletCornerType::NByTwo
            && !the_corner.is_bevel_corner()
            && !the_corner.is_closed_turn()
        {
            self.calc_nx2_vert_fillet_x_fillet_with_context(k, v, context)?;
            return Ok(());
        }

        // get CornerFillet->OrigVertex
        let filleted_vertex = the_corner.filleted_vertex();

        // find the filletEdge defined by the filletSurface/filletSurface intersection
        let mut curr_edge = None;
        for e in vertex::edges(self.brep(), v, None)? {
            if self.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::FilletXFillet {
                curr_edge = Some(e);
                break;
            }
        }
        let curr_edge = curr_edge.ok_or_else(|| broken_link(OP_INT_FILLET, NO_FXF_EDGE))?;

        // get filletFVertex->Point at other end of intersection curve
        let other_fv = edge::other_vertex(self.brep(), curr_edge, Some(v))?
            .ok_or_else(|| broken_link(OP_INT_FILLET, FE_NO_VERTEX))?;
        // Both sides of a four-face bevel may have different rail crossings. Its
        // adjustment then leaves two new ends, each constrained by its own rail.
        if the_corner.is_bevel_corner()
            && self.fillet_vertex(other_fv)?.fillet_vertex_type() == FilletVertexType::FilletXFillet
            && !self.fillet_vertex(other_fv)?.is_processed()
        {
            return self.calc_rail_limited_fillet_pair(k, curr_edge, context, target);
        }
        if !self.fillet_vertex(other_fv)?.is_processed() {
            return Err(defect(OP_INT_FILLET, OTHER_END_NOT_PROCESSED));
        }
        let other_pnt = self.vertex_point(other_fv)?;

        // locals from intersection FilletEdge
        let (prim, mate) = self.p5_prim_mate(curr_edge, OP_INT_FILLET)?;
        let has_curve = edge::curve(self.brep(), curr_edge)?.is_some_and(is_b_spline);

        // when intersection FilletEdge->Curve has not yet been computed
        if !has_curve {
            let g1 = self
                .eu_geom(prim)?
                .ok_or_else(|| broken_link(OP_INT_FILLET, EU_NO_GEOM))?;
            let g2 = self
                .eu_geom(mate)?
                .ok_or_else(|| broken_link(OP_INT_FILLET, EU_NO_GEOM))?;
            let sid1 = self.geom(g1)?.fillet_solver();
            let sid2 = self.geom(g2)?.fillet_solver();

            // check state - filletSurface must have been computed by now
            let (Some(surface1), Some(surface2)) = (
                self.geom(g1)?
                    .fillet_surface(None)?
                    .map(exact_surface)
                    .transpose()?,
                self.geom(g2)?
                    .fillet_surface(None)?
                    .map(exact_surface)
                    .transpose()?,
            ) else {
                return Ok(()); // Fillet surfaces have not yet been computed
            };
            let fs1 =
                context.solver(sid1.ok_or_else(|| broken_link(OP_INT_FILLET, GEOM_NO_SOLVER))?)?;
            let fs2 =
                context.solver(sid2.ok_or_else(|| broken_link(OP_INT_FILLET, GEOM_NO_SOLVER))?)?;

            // pick appoxTol and angTol as tightest filletSolver tolerances
            let approx_tol = smin(fs1.approx_tol_3d, fs2.approx_tol_3d);
            let ang_tol = smin(fs1.ang_tol_rad, fs2.ang_tol_rad);

            // Not upstream (#44221): the end of a bevel's crease on a side edge that lies on
            // the round it ends
            if the_corner.is_bevel_corner()
                && self.end_bevel_on_side_edge(k, v, target, approx_tol)?
            {
                return Ok(());
            }

            // set sDir = fillet chord (vector connecting intersection endPoints)
            let fv = filleted_vertex.ok_or_else(|| broken_link(OP_INT_FILLET, CORNER_NO_VERTEX))?;
            let mut dir = target.vertex(fv)?.point - other_pnt;

            // find the surface/surface intersection curve knowing only 1 end-point
            let result = srf_srf_intersection(
                k,
                self,
                Some(other_fv),
                None,
                Some(&mut dir),
                None,
                &surface1,
                &surface2,
                approx_tol,
                ang_tol,
                true,
                None,
            );
            let curves = match result {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(SrfSrfCurves {
                    curve_3d: Some(c),
                    uv_curve1,
                    uv_curve2,
                }) => (c, uv_curve1, uv_curve2),
                failed => {
                    // error: sm_SrfSrfIntersection() failed or failed to produce a p3DCurve
                    self.fillet_vertex_mut(v)?
                        .set_status(FilStatus::SurfIntFailure);
                    self.fillet_edge_mut(curr_edge)?
                        .set_status(FilStatus::SurfIntFailure);
                    return Err(match failed {
                        // the intersection's error is the cause, and decides the class
                        Err(e) => Failure::new(OP_INT_FILLET, BlendFailure::FilletsNotIntersected)
                            .caused_by(e)
                            .into_error(),
                        Ok(_) => defect(OP_INT_FILLET, SSI_NO_CURVE),
                    });
                }
            };

            // save outputs: Curve, Edgeuses->UVCurves, Status = processed
            let (curve, uv1, uv2) = curves;
            let ivl = curve.natural_interval();
            set_edge_curve(self.brep_mut(), curr_edge, Some(curve))?;
            edge::set_interval(self.brep_mut(), curr_edge, &ivl)?;
            self.set_uv(prim, uv1)?;
            self.set_uv(mate, uv2)?;
            self.fillet_edge_mut(curr_edge)?
                .set_status(FilStatus::Processed);
        }

        // get intersection curve endPoints
        let curve = edge::curve(self.brep(), curr_edge)?
            .ok_or_else(|| broken_link(OP_INT_FILLET, FXF_NO_CURVE))?;
        let ivl = curve.natural_interval();
        let pnt1 = curve.evaluate_point(k, ivl.min())?;
        let pnt2 = curve.evaluate_point(k, ivl.max())?;

        // use xSect point closest to this vertex to set vertex position and 3dCurve
        // direction
        let other_closer_to_pnt1 = other_pnt.distance(pnt1) < other_pnt.distance(pnt2);
        let vert_geom = if other_closer_to_pnt1 { pnt2 } else { pnt1 };
        let edge_start = edge::vertex(self.brep(), curr_edge)?;
        let reverse = (edge_start == Some(v) && other_closer_to_pnt1)
            || (edge_start != Some(v) && !other_closer_to_pnt1);

        // when 3dCurve needs to be reversed
        if reverse {
            // reverse it and its uvTrimCurves
            let k2 = k;
            let brep = self.brep_mut();
            brep.edge_mut(curr_edge)?
                .curve
                .as_mut()
                .ok_or_else(|| broken_link(OP_INT_FILLET, FXF_NO_CURVE))?
                .reverse_parameterization(k2, &ivl)?;
            for eu in [prim, mate] {
                brep.edgeuse_mut(eu)?
                    .uv_trim_curve
                    .as_mut()
                    .ok_or_else(|| broken_link(OP_INT_FILLET, FXF_NO_UV))?
                    .reverse_parameterization(k2, &ivl)?;
            }
        }

        // set this filletVertex point and status values
        set_vertex_point(self.brep_mut(), v, vert_geom)?;
        self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        Ok(())
    }

    /// Not upstream (#44221): ends the crease of a bevel corner on its side edge, at `v`, where
    /// the side edge itself lies on the round the rib from `v` cuts, within `tol`, between the
    /// two rails' crossings with it. That piece of the edge is then the round's cut by the side
    /// face: the rib runs along it, and `v` is where the other round's rail crosses it.
    ///
    /// The faces of a side edge that starts tangent at the corner's vertex (a loft from a
    /// rounded outline) still part so little at the rails that the round leaves the one face
    /// and enters the other along the edge. Its crossing with the side face is then no curve
    /// apart from the edge, and the point the two rounds share with that face is not fixed by
    /// their intersection. Returns `false`, with nothing changed, where the edge leaves the
    /// round (the rib is a curve of its own on the side face).
    ///
    /// # Errors
    /// Missing records of the corner's edges, and those of the evaluations.
    /// [`BlendFailure::FilletsNotIntersected`] where a trim of the rib is not proved within
    /// `tol` of the edge.
    fn end_bevel_on_side_edge(
        &mut self,
        k: &Kernel,
        v: VertexId,
        target: &Brep,
        tol: f64,
    ) -> Result<bool> {
        use crate::blend::blend_corner::proved_trim::{lifted_trim, proved_trim_gap};
        let mut rib = None;
        for e in vertex::edges(self.brep(), v, None)? {
            if self.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::FilletXSideFace {
                rib = Some(e);
            }
        }
        let Some(rib) = rib else {
            return Ok(false);
        };
        let far_fv = edge::other_vertex(self.brep(), rib, Some(v))?
            .ok_or_else(|| broken_link(OP_INT_FILLET, FE_NO_VERTEX))?;
        let far = self.fillet_vertex(far_fv)?;
        let Some(EntityRef::Edgeuse(side_eu)) = far.point_class_object() else {
            return Ok(false);
        };
        let far_param = far.original_t_param();
        let side_edge = eu1::edge(target, side_eu)?
            .ok_or_else(|| broken_link(OP_INT_FILLET, FE_NO_ORIGINAL_EDGE))?;
        let (Some(curve), Some(round)) = (
            edge::curve(target, side_edge)?,
            self.eu_geom(self.p5_prim_mate(rib, OP_INT_FILLET)?.0)?,
        ) else {
            return Ok(false);
        };
        let Some(round) = self.geom(round)?.fillet_surface(None)? else {
            return Ok(false);
        };
        // `v` stands where the other round's rail crosses the side edge until it is worked out
        let crossing = self.vertex_point(v)?;
        let near = curve.drop_point(
            k,
            &edge::interval(target, side_edge)?,
            crossing,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !near.success || near.distance > tol {
            return Ok(false);
        }
        let near_param = near.parameter;
        let domain = round.natural_uv_domain_with_nurb(k)?;
        for i in 0..=8 {
            let t = far_param + (near_param - far_param) * f64::from(i) / 8.0;
            let p = curve.evaluate_point(k, t)?;
            let on = round.drop_point::<crate::surface::surface::p4::NoObject>(
                k,
                p,
                &domain,
                &crate::surface::surface::p5::DropPointOptions::default(),
            )?;
            if !on.success || round.evaluate_point(k, on.result_uv)?.distance(p) > tol {
                return Ok(false);
            }
        }
        let at = curve.evaluate_point(k, near_param)?;

        // the rib: that piece of the side edge, from its edge's start to its end, with its
        // curves on the round and on the side face
        let mut piece = curve.copy(k)?;
        let (low, high) = (far_param.min(near_param), far_param.max(near_param));
        let mut ivl = Extent1d::from_min_max(low, high);
        piece.trim(k, &mut ivl, TrimMode::Notify)?;
        let starts_far = edge::vertex(self.brep(), rib)? == Some(far_fv);
        if starts_far != (far_param < near_param) {
            piece.reverse_parameterization(k, &ivl)?;
        }
        let ivl = piece.natural_interval();
        let side_face = self
            .fillet_edge(rib)?
            .original_face()
            .ok_or_else(|| broken_link(OP_INT_FILLET, FE_NO_ORIGINAL_FACE))?;
        let Some(face) = target.face(side_face)?.surface.as_ref() else {
            return Ok(false);
        };
        // the samples above chose this end; each trim is proved against the edge over all of it
        let proved = |surface: &Surface, domain: &Extent2d| -> Result<Curve> {
            let fitted =
                super::p2::surface_drop_curve(k, surface, domain, &piece, &ivl, tol)?.pop();
            if let Some(uv) = fitted {
                if proved_trim_gap(k, surface, &uv, &piece, ivl, tol)?.is_some() {
                    return Ok(uv);
                }
            }
            lifted_trim(k, surface, &piece, tol)?.ok_or_else(|| {
                Failure::new(OP_INT_FILLET, BlendFailure::FilletsNotIntersected).into_error()
            })
        };
        let on_round = Some(proved(round, &domain)?);
        let on_face = Some(proved(face, &face.natural_uv_domain_with_nurb(k)?)?);
        let (prim, mate) = self.p5_prim_mate(rib, OP_INT_FILLET)?;
        set_edge_curve(self.brep_mut(), rib, Some(piece))?;
        edge::set_interval(self.brep_mut(), rib, &ivl)?;
        self.set_uv(prim, on_round)?;
        self.set_uv(mate, on_face)?;

        set_vertex_point(self.brep_mut(), v, at)?;
        let end = self.fillet_vertex_mut(v)?;
        end.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side_eu)));
        end.set_original_t_param(near_param);
        end.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
        end.set_status(FilStatus::Processed);
        self.fillet_vertex_mut(far_fv)?.set_tangent_end(false);
        Ok(true)
    }

    /// `SmFilletEdge::CalcCrossSection(crContext, pCorner)`: the cross-section curve of
    /// fillet edge `e` on the fillet surface of its primary edge use's geometry (or on
    /// its original face's surface without one), joined between its two vertices by
    /// [`create_uv_curve`](super::p4::create_uv_curve) and lifted when only a UV curve
    /// results; the side curve on the mate's other fillet geometry is made the same
    /// way. Adjacent fillet geometries of an Nx2 or closed blending corner are first
    /// matched along their common edge (`sm_ExamineNFixFilletGeoms`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for missing uses, surfaces, solvers, original face or
    /// curves; those of the UV curve creation and the lift; those of [`CornerLookup::corner`] (`corners` resolves the corner);
    /// [`SolidError::Unported`] for the callees' gaps.
    pub fn calc_cross_section(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_cross_section_with_lookup_live(
            k,
            e,
            corner,
            corners,
            &|id| solver_of(solvers, id, OP_CROSS),
            target,
        )
    }

    /// Calculate a cross-section using borrowed records from the actual solver store,
    /// with read-only access to the target: the fast drop's trim test on the original
    /// face (`pFace->PointClassify` in `GlobalPointSolve`) can only reuse a trimmed
    /// cache the face's surface keeps ([`Self::calc_cross_section_with_lookup_live`]
    /// makes one).
    ///
    /// # Errors
    /// As [`Self::calc_cross_section`], including the caller's solver lookup errors.
    pub fn calc_cross_section_with_lookup<'solver>(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        resolve: &impl Fn(FilletSolverId) -> Result<&'solver FilletSolver>,
        target: &Brep,
    ) -> Result<()> {
        self.calc_cross_section_in(
            k,
            e,
            corner,
            corners,
            resolve,
            CrossSectionTarget::Shared(target),
        )
    }

    /// [`Self::calc_cross_section_with_lookup`] with the target at hand mutably: when the
    /// cross section lies on the original face's surface, its point drops
    /// (`sm_CreateUVCurve`'s `GlobalPointSolve`) classify on that face as upstream's
    /// face-owned surface does, making the face's trimmed surface cache when it has none.
    ///
    /// # Errors
    /// As [`Self::calc_cross_section`], including the caller's solver lookup errors.
    pub fn calc_cross_section_with_lookup_live<'solver>(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        resolve: &impl Fn(FilletSolverId) -> Result<&'solver FilletSolver>,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_cross_section_in(
            k,
            e,
            corner,
            corners,
            resolve,
            CrossSectionTarget::Live(target),
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn calc_cross_section_in<'solver>(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        resolve: &impl Fn(FilletSolverId) -> Result<&'solver FilletSolver>,
        mut target: CrossSectionTarget<'_>,
    ) -> Result<()> {
        // the original face whose surface the cross section lies on (`None` on a
        // fillet surface)
        let mut surface1_face: Option<FaceId> = None;
        let (start_fv, end_fv) = self.edge_ends(e, OP_CROSS)?;
        let (prim, mate) = self.p5_prim_mate(e, OP_CROSS)?;
        let g1 = self.eu_geom(prim)?;
        let g2 = self.eu_geom(mate)?;

        let mut surface1: Surface;
        // the other geometry, its solver's tolerance and its fillet surface, together
        let mut second: Option<(FilletGeomId, f64, Surface)> = None;
        // the round the section runs across short of its end (#23151)
        let mut crossed: Option<FilletGeomId> = None;
        let tol: f64;
        if let Some(g1) = g1 {
            let sid1 = self.geom(g1)?.fillet_solver();
            surface1 = self
                .geom(g1)?
                .fillet_surface(None)?
                .map(exact_surface)
                .transpose()?
                .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SURFACE))?;

            if let Some(g2) = g2.filter(|&g2| g2 != g1) {
                let fs2 = resolve(
                    self.geom(g2)?
                        .fillet_solver()
                        .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SOLVER))?,
                )?;
                let fs2_tol = fs2.approx_tol_3d;
                let surface2 = self
                    .geom(g2)?
                    .fillet_surface(None)?
                    .map(exact_surface)
                    .transpose()?
                    .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SURFACE))?;
                second = Some((g2, fs2_tol, surface2));
            }
            let fs1 = resolve(sid1.ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SOLVER))?)?;
            tol = fs1.approx_tol_3d;

            // Examine the connectivity between two adjacent fillet geoms.
            if let (Some(corner), Some(g2)) = (corner, g2) {
                if self.geom(g1)?.fillet_geom_type() != FilletGeomType::CliffRollover
                    && self.geom(g2)?.fillet_geom_type() != FilletGeomType::CliffRollover
                {
                    let mut at_start_of_geom1 = true;
                    let mut at_start_of_geom2 = false;
                    let mut check_connectivity = false;
                    let the_corner = corners.corner(corner)?;
                    let filleted_vertex = the_corner.filleted_vertex();
                    match the_corner.corner_type() {
                        // the fork's SM_FCR_BLEND (WR-697): a closed Join's one blend
                        // meets itself, its start its end (543d25a)
                        FilletCornerType::NByTwo if the_corner.is_closed_join() => {
                            check_connectivity = true;
                        }
                        FilletCornerType::NByTwo => {
                            at_start_of_geom1 = fs1.vertex(target.brep(), 0)? == filleted_vertex;
                            // pFilSolver2 stays NULL when both uses share the geometry: the
                            // matching of two geometries is not built for one
                            if g2 == g1 {
                                return Err(SolidError::blend(
                                    OP_CROSS,
                                    BlendFailure::CrossSectionOnOneGeometry,
                                ));
                            }
                            let fs2 = resolve(
                                self.geom(g2)?
                                    .fillet_solver()
                                    .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SOLVER))?,
                            )?;
                            at_start_of_geom2 = fs2.vertex(target.brep(), 0)? == filleted_vertex;
                            check_connectivity = true;
                        }
                        _ => {}
                    }

                    if check_connectivity {
                        // The status is ignored upstream (no `SER`). Each geometry's
                        // `GetFilletSolver()` is resolved here for the adjusting path.
                        let solver_of = |g: FilletGeomId| -> Result<Option<&FilletSolver>> {
                            self.geom(g)?.fillet_solver().map(resolve).transpose()
                        };
                        let solvers = [solver_of(g1)?, solver_of(g2)?];
                        // fork 9b7cd48 passes this on (SER)
                        crossed = super::p1::examine_n_fix_fillet_geoms_with_solvers(
                            k,
                            self,
                            g1,
                            at_start_of_geom1,
                            g2,
                            at_start_of_geom2,
                            start_fv,
                            end_fv,
                            tol,
                            solvers,
                        )?;

                        // At reversed seams the neighbouring strip owns the
                        // end section. Lift its arc onto the transferred strip.
                        for (geom, solver) in [g1, g2].into_iter().zip(solvers) {
                            if solver.is_some_and(|s| s.crossed_seams.is_some()) {
                                crossed = Some(geom);
                            }
                        }

                        // Upstream's `pSurface1` / `pSurface2` point at the fillet
                        // geometries' own surfaces, which the fix edits in place (a
                        // closed corner's end row becomes its start row); re-read them.
                        surface1 = self
                            .geom(g1)?
                            .fillet_surface(None)?
                            .map(exact_surface)
                            .transpose()?
                            .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SURFACE))?;
                        if let Some((g2, _, surface2)) = second.as_mut() {
                            *surface2 = self
                                .geom(*g2)?
                                .fillet_surface(None)?
                                .map(exact_surface)
                                .transpose()?
                                .ok_or_else(|| broken_link(OP_CROSS, GEOM_NO_SURFACE))?;
                        }
                    }
                }
            }
        } else {
            let orig_face = self
                .fillet_edge(e)?
                .original_face()
                .ok_or_else(|| broken_link(OP_CROSS, FE_NO_ORIGINAL_FACE))?;
            let face = target.brep().face(orig_face)?;
            surface1 = face
                .surface
                .as_ref()
                .map(exact_surface)
                .transpose()?
                .ok_or_else(|| broken_link(OP_CROSS, SUPPORT_NO_SURFACE))?;
            surface1_face = Some(orig_face);
            tol = crate::topology::face::p2::tolerance(target.brep(), orig_face)?;
        }

        // Not upstream (#23151): the section is the end row of one round and runs across
        // the other. Its curve is the first one's, so that round is taken first whichever
        // use of the edge is the primary one; the other's trim is the curve lifted onto it.
        let (prim, mate, g1, g2, tol) = match (crossed, g1, second.as_mut()) {
            (Some(across), Some(first), Some((other, other_tol, other_surface)))
                if across == first =>
            {
                std::mem::swap(&mut surface1, other_surface);
                let owner = std::mem::replace(other, first);
                let owner_tol = std::mem::replace(other_tol, tol);
                (mate, prim, Some(owner), Some(first), owner_tol)
            }
            _ => (prim, mate, g1, g2, tol),
        };

        // Drop start & end points onto pFilletSurface1, then join them with a uv-curve
        let mut create_two_boundary_curves = false;
        let closed_blending = match corner {
            Some(c) => {
                let c = corners.corner(c)?;
                // the fork's closed Join (543d25a, smlib#113 2ac7a17; WR-697): a closed edge
                // meeting itself G1, where upstream's closed Nx1 corner blends
                c.is_closed_join() && g1 == g2 && c.is_blending_corner()
            }
            None => false,
        };
        if closed_blending {
            create_two_boundary_curves = true;
        }
        // `pSurface1` of the original face is the face's own surface: its drops classify
        // on the face (with the target at hand)
        let on_face = match (&mut target, surface1_face) {
            (CrossSectionTarget::Live(b), Some(f)) => Some((&mut **b, f)),
            _ => None,
        };
        let uv = super::p4::create_uv_curve_on_face(
            k,
            self,
            start_fv,
            end_fv,
            create_two_boundary_curves,
            &surface1,
            50.0 * tol,
            on_face,
        )?;
        let uv_curve1 = uv.uv_curve1;
        let uv_curve2 = uv.uv_curve2;

        let curve_3d = if let Some(c) = uv.curve_3d {
            c
        } else {
            // Lift uv curve. `sm_CreateUVCurve` can succeed with neither curve, and
            // upstream then dereferences `*pUVCurve1` (UB-213).
            let uv1 = uv_curve1
                .clone()
                .ok_or_else(|| broken_link(OP_CROSS, SECTION_NO_CURVE))?;
            let lifted = surface1.lift_curve(
                k,
                &surface1.natural_uv_domain_with_nurb(k)?,
                &uv1,
                &uv1.natural_interval(),
                tol / 10.0,
                false,
            )?;
            lifted.curve
        };

        set_edge_curve(self.brep_mut(), e, Some(curve_3d))?; // side effect: delete current this->UVTrimCurves
        self.set_uv(prim, uv_curve1)?;

        // Need second UV curve when we had a closed fillet surface
        let closed = match corner {
            Some(c) => {
                let c = corners.corner(c)?;
                // the fork's closed Join (543d25a, smlib#113 2ac7a17; WR-697)
                c.is_closed_join() && g1 == g2
            }
            None => false,
        };
        if closed {
            let uv2 = uv_curve2.ok_or_else(|| broken_link(OP_CROSS, CLOSED_NO_SECOND_UV))?;
            self.set_uv(mate, Some(Curve::from(uv2)))?;
            let g1 = g1.ok_or_else(|| broken_link(OP_CROSS, CLOSED_NO_GEOM))?;
            self.geom_mut(g1)?.add_side_fillet_edgeuse(mate);
        }

        if let Some(g1) = g1 {
            self.geom_mut(g1)?.add_side_fillet_edgeuse(prim);
        }

        // See if we need to add side curve for the other solver
        if let Some((g2, tol, surface2)) = second {
            let trim = if crossed == Some(g2) {
                // Not upstream (#23151): two vertices do not say where the section runs
                // between them on a round it crosses; the edge's own curve does
                let section = self
                    .brep()
                    .edge(e)?
                    .curve
                    .clone()
                    .ok_or_else(|| broken_link(OP_CROSS, SECTION_NO_CURVE))?;
                let lifted = crate::blend::blend_corner::proved_trim::lifted_trim(
                    k, &surface2, &section, tol,
                )?
                .ok_or(SolidError::Unsupported {
                    operation: OP_CROSS,
                    reason: "two rounds that meet at a corner apart by more than the \
                             tolerance: the section they share is not proved to lie on \
                             the round it runs across",
                })?;
                Some(lifted)
            } else {
                let uv = super::p4::create_uv_curve(
                    k,
                    self,
                    start_fv,
                    end_fv,
                    false,
                    &surface2,
                    50.0 * tol,
                )?;
                // the duplicate 3D curve and an unexpected second UV curve are deleted
                match uv.uv_curve1 {
                    Some(line) => {
                        Some(self.section_trim_on_other_round(k, e, &surface2, line, tol)?)
                    }
                    None => None,
                }
            };
            self.set_uv(mate, trim)?;
            self.geom_mut(g2)?.add_side_fillet_edgeuse(mate);
        } else if g2.is_none() {
            self.rolled_piece_side_curve(k, mate, g1, start_fv, end_fv, resolve)?;
        }

        Ok(())
    }

    /// Not upstream (T-4812): the trim of the cross section `e` on the other round of the pair,
    /// `surface2`, from `line`, the UV line joining the section's ends on that round. The
    /// section's curve is the first round's section, lifted at that round's own parameters, and
    /// the line is a trim of it only where the round puts the line's point at each parameter on
    /// the edge's point at the same one. Two rounds parametrise the section they share alike
    /// only where their sections are built alike: beside a round kept as its definition (its
    /// section an arc in one rational span), a round built exactly (an arc in two) puts the
    /// line's points up to 0.15 mm from the edge's at the same parameter, though both lie on the
    /// same arc, and the face is cut where the trim runs (its mesh left the face out).
    ///
    /// So a trim is proved against the edge at the edge's own parameters, over the whole
    /// interval: a record whose trim stands farther from its edge than the edge states is
    /// refused when it is read. It states the intersection tolerance, `2 tol` (two rounds within
    /// `tol` each of the one ball the corner turns stand up to that apart, so a section lifted
    /// from the first can have no trim on the second within `tol`). Within that, the narrower
    /// bound first, the trim is
    /// - the line, where it is proved ([`proved_trim_gap`]), else
    /// - the line run at the edge's pace ([`paced_trim`]): the face is still cut where the line
    ///   runs, along a side of the round's domain when it does. An edge lifted freely onto the
    ///   round wanders off that side by its distance from the round, and leaves a sliver.
    ///
    /// Elsewhere the trim may stand farther from the edge than the edge states. It is the edge
    /// lifted onto the round ([`lifted_trim`], as for a section running across a round, #23151),
    /// or one of those two again, at the first of [`SECTION_BOUNDS`] one is proved within: up to
    /// 50 `tol`. As a last resort, where none is proved at any (a point of the section with no
    /// foot on the round), it is the line with nothing proved about its distance: the rounds of
    /// a roll-over that replaces the section later pass through here, so it is not refused. No
    /// tolerance is raised for either, so whether the finished edge agrees with its trim is for
    /// the check of the body's record to say.
    /// Bounded: the bounds, each with the two trims' own.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, the drops, the fits and the enclosures.
    ///
    /// [`lifted_trim`]: crate::blend::blend_corner::proved_trim::lifted_trim
    /// [`paced_trim`]: crate::blend::blend_corner::proved_trim::paced_trim
    /// [`proved_trim_gap`]: crate::blend::blend_corner::proved_trim::proved_trim_gap
    fn section_trim_on_other_round(
        &self,
        k: &Kernel,
        e: EdgeId,
        surface2: &Surface,
        line: Curve,
        tol: f64,
    ) -> Result<Curve> {
        use crate::blend::blend_corner::proved_trim::{lifted_trim, paced_trim, proved_trim_gap};
        let section = self
            .brep()
            .edge(e)?
            .curve
            .clone()
            .ok_or_else(|| broken_link(OP_CROSS, SECTION_NO_CURVE))?;
        let ivl = section.natural_interval();
        let on_line = |within: f64| -> Result<Option<Curve>> {
            if proved_trim_gap(k, surface2, &line, &section, ivl, within)?.is_some() {
                return Ok(Some(line.clone()));
            }
            paced_trim(k, surface2, &line, &section, within)
        };
        for times in SECTION_BOUNDS.into_iter().take(SECTION_STATED) {
            if let Some(trim) = on_line(times * tol)? {
                return Ok(trim);
            }
        }
        for (nth, times) in SECTION_BOUNDS.into_iter().enumerate() {
            if let Some(lifted) = lifted_trim(k, surface2, &section, times * tol)? {
                return Ok(lifted);
            }
            if nth >= SECTION_STATED {
                if let Some(trim) = on_line(times * tol)? {
                    return Ok(trim);
                }
            }
        }
        Ok(line)
    }

    /// Not upstream (#15767): the side curve on a tangent roll-over's rolled piece of
    /// the cross section that `SmFilletGeom::TopologySplit` put between it and the piece
    /// after it. The split gives the section's mate use no fillet geometry (its
    /// "Do NOT add this line" warning), so the step above never drops the section onto
    /// the rolled piece, and that use reads its primary's UV curve, which lies on the
    /// other piece's surface. The rolled piece is traced again on the faces it rolls
    /// onto, so its surface is parametrised differently: its face then caps the section
    /// with iso lines of its own domain instead of using the shared edge, and that cap
    /// can run along the domain boundary away from the section (#20757). The section is
    /// dropped onto the rolled piece's surface as the step above drops it onto `g2`'s.
    fn rolled_piece_side_curve<'solver>(
        &mut self,
        k: &Kernel,
        mate: EdgeuseId,
        g1: Option<FilletGeomId>,
        start_fv: VertexId,
        end_fv: VertexId,
        resolve: &impl Fn(FilletSolverId) -> Result<&'solver FilletSolver>,
    ) -> Result<()> {
        let rolled = self.geoms().iter().enumerate().find_map(|(i, g)| {
            (g.fillet_geom_type() == FilletGeomType::TangentRollover && g.side_eus.contains(&mate))
                .then(|| u32::try_from(i).ok().map(FilletGeomId))
                .flatten()
        });
        let Some(rolled) = rolled.filter(|&r| Some(r) != g1) else {
            return Ok(());
        };
        let Some(surface) = self
            .geom(rolled)?
            .fillet_surface(None)?
            .map(exact_surface)
            .transpose()?
        else {
            return Ok(());
        };
        // `TopologySplit` gives the rolled piece the split solver; a geometry without one is
        // only a caller's (`add_geom`, `set_fillet_geom_type` are public)
        let solver = self
            .geom(rolled)?
            .fillet_solver()
            .ok_or(SolidError::invalid_input(
                OP_CROSS,
                "a tangent roll-over's rolled piece has no fillet solver",
            ))?;
        let tol = resolve(solver)?.approx_tol_3d;
        let uv =
            super::p4::create_uv_curve(k, self, start_fv, end_fv, false, &surface, 50.0 * tol)?;
        self.set_uv(mate, uv.uv_curve1)
    }

    /// `SmFilletEdge::CalcFilletIntSideFace(crContext, pCorner)`: the side curve of
    /// fillet edge `e` between its two processed vertices, the intersection of the
    /// fillet surface with the end face (the corner's extended side surface, or the
    /// plane through the corner's vertex and the edge's end points) when the edge has
    /// no curve yet; the primary edge use joins the fillet geometry's side uses.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when a vertex is not processed or the intersection fails (the edge gets
    /// `SM_FIL_SURF_INT_FAILURE`); `SM_ERR_NULL_POINTER` without uses, fillet
    /// geometry, solver, surface or corner; those of [`CornerLookup::corner`] (`corners` resolves the corner) and of
    /// [`CornerLookup::extended_surface`]; [`SolidError::Unported`] from the
    /// intersection (`sm_SrfSrfIntersection`).
    pub fn calc_fillet_int_side_face(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_fillet_int_side_face_with_error_info(k, e, corner, corners, solvers, target, None)
    }

    /// [`Self::calc_fillet_int_side_face`] with an optional [`ErrorInfo`] sink for
    /// `SmFilletCorner::RecordFilletError`.
    ///
    /// # Errors
    /// As [`Self::calc_fillet_int_side_face`].
    #[allow(clippy::too_many_arguments)]
    pub fn calc_fillet_int_side_face_with_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        self.calc_fillet_int_side_face_with_context_and_error_info(
            k,
            e,
            corner,
            corners,
            &IndexedEdgeContext {
                solvers,
                corners,
                op: OP_SIDE,
            },
            target,
            error_info,
        )
    }

    /// Calculate a side-face end rib using actual borrowed solver/surface context,
    /// with an optional [`ErrorInfo`] sink for `SmFilletCorner::RecordFilletError`.
    ///
    /// # Errors
    /// As [`Self::calc_fillet_int_side_face`], including actual context failures.
    #[allow(clippy::too_many_arguments)]
    pub fn calc_fillet_int_side_face_with_context_and_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        context: &impl FilletEdgeContext,
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        // get filletEdge->vertices
        let (start_fv, end_fv) = self.edge_ends(e, OP_SIDE)?;

        // check state - both vertices must be processed
        if !self.fillet_vertex(start_fv)?.is_processed()
            || !self.fillet_vertex(end_fv)?.is_processed()
        {
            return Err(defect(OP_SIDE, ENDS_NOT_PROCESSED));
        }

        // get vertex endPoints
        let start_pnt = self.vertex_point(start_fv)?;
        let end_pnt = self.vertex_point(end_fv)?;

        // locals: PrimEU connected to FilletSurface, MateEU connected to endFace
        let (prim, mate) = self.p5_prim_mate(e, OP_SIDE)?;
        let g1 = self
            .eu_geom(prim)?
            .ok_or_else(|| broken_link(OP_SIDE, EU_NO_GEOM))?;
        let fs1 = context.solver(
            self.geom(g1)?
                .fillet_solver()
                .ok_or_else(|| broken_link(OP_SIDE, GEOM_NO_SOLVER))?,
        )?;
        let has_curve = edge::curve(self.brep(), e)?.is_some_and(is_b_spline);

        // get tolerance
        let approx_tol = fs1.approx_tol_3d;
        let chamfer = matches!(fs1.fsg, Some(FilletSurfaceGenerator::Linear));
        let mut new_curves: Option<SrfSrfCurves> = None;
        // (not upstream) the knee of the end rib built here, if it has one
        let mut rib_knee: Option<EndRibKnee> = None;

        // when filletEdge does not yet have a 3DCurve
        if !has_curve {
            let fillet_surface1 = self
                .geom(g1)?
                .fillet_surface(None)?
                .map(exact_surface)
                .transpose()?
                .ok_or_else(|| broken_link(OP_SIDE, GEOM_NO_SURFACE))?;
            // upstream calls `pCorner->IsExtendedSurfacePatch()` on the missing corner
            // (UB-214: a null dereference, tested only four lines later)
            let corner = corner.ok_or_else(|| broken_link(OP_SIDE, NO_CORNER))?;

            // when endFace->Surface is defined by sideFace->ExtendedSurface; the face's
            // surface may be missing (`pFace->GetSurface()` has no `NER`): upstream hands
            // the `NULL` on to `sm_SrfSrfIntersection`, whose `NER(pSurf2)` takes the
            // failure branch below
            let the_corner = corners.corner(corner)?;
            let (surface, surface2_id): (Option<Surface>, Option<ExecutiveErrorObject>) =
                if let Some(cap) = the_corner.end_cap.as_ref() {
                    // SolidCraft change (the fork's 41a39ec): an End at a smooth vertex is
                    // cut by its plane square to its edge there
                    (
                        Some(exact_surface(cap)?),
                        Some(ExecutiveErrorObject::EndCap(e)),
                    )
                } else if the_corner.is_extended_surface_patch() {
                    let face = self
                        .fillet_edge(e)?
                        .original_face()
                        .ok_or_else(|| broken_link(OP_SIDE, FE_NO_ORIGINAL_FACE))?;
                    if let Some(s) = context.extended_surface(the_corner, face)? {
                        (
                            Some(exact_surface(s)?),
                            Some(ExecutiveErrorObject::TargetFaceSurface {
                                face,
                                extended: true,
                            }),
                        )
                    } else {
                        let orig = target
                            .face(face)?
                            .surface
                            .as_ref()
                            .map(exact_surface)
                            .transpose()?;
                        let id = orig
                            .as_ref()
                            .map(|_| ExecutiveErrorObject::TargetFaceSurface {
                                face,
                                extended: false,
                            });
                        (orig, id)
                    }
                } else if let Some(face) =
                    self.curved_split_end_support(k, target, [start_fv, end_fv], approx_tol)?
                {
                    // Not upstream (#23831): a split end on a curved support face. The
                    // plane through the corner leaves that face between the edge's ends,
                    // so the side curve is the fillet's crossing with the face's own
                    // surface, which both ends lie on
                    let own = target
                        .face(face)?
                        .surface
                        .as_ref()
                        .map(exact_surface)
                        .transpose()?;
                    let id = own
                        .as_ref()
                        .map(|_| ExecutiveErrorObject::TargetFaceSurface {
                            face,
                            extended: false,
                        });
                    (own, id)
                } else {
                    // endFace->Surface = plane through corner->OriginalVertex,
                    // edge->EndPoints
                    let fv = the_corner
                        .filleted_vertex()
                        .ok_or_else(|| broken_link(OP_SIDE, CORNER_NO_VERTEX))?;
                    let origin = target.vertex(fv)?.point;
                    let mut x_vector = self.vertex_point(start_fv)? - origin;
                    let mut y_vector = self.vertex_point(end_fv)? - origin;
                    let x_len = x_vector.length();
                    let y_len = y_vector.length();
                    let uv_scale = Vec2::new(1.0, 1.0);
                    x_vector /= x_len;
                    y_vector /= y_len;
                    y_vector = x_vector.cross(y_vector).cross(x_vector);
                    y_vector = y_vector.unitize_or_z();
                    let uv_domain = Extent2d::from_bounds(-x_len, -y_len, 2.0 * x_len, 2.0 * y_len);
                    let mut plane = Plane::new(origin, x_vector, y_vector, uv_scale, &uv_domain);
                    // fork 9b7cd48 passes this on (SER)
                    plane.make_nurb()?;
                    (
                        Some(Surface::from(plane)),
                        Some(ExecutiveErrorObject::TempEndPlane(e)),
                    )
                };
            // do Surface/surface xSect
            let ang_tol = fs1.ang_tol_rad;
            let mut dir = end_pnt - start_pnt;
            // WR-600 (the fork's tangency-labs/smlib@856b54e, the blend corner's End): at a
            // tangent end
            // (`make_nx1_corner_topology`) the fillet surface and the end face touch where
            // the rail crosses the seam, and the end rib is built from that end outward
            // (`tangent_end_rib`), never intersected into it.
            let start_tangent = self.fillet_vertex(start_fv)?.is_tangent_end();
            let end_tangent = self.fillet_vertex(end_fv)?.is_tangent_end();
            let mut split_turn_rib = false;
            let intersection = if start_tangent || end_tangent {
                if start_tangent && end_tangent {
                    // an end rib between two tangent ends
                    return Err(defect(OP_SIDE, TWO_TANGENT_ENDS));
                }
                // Not upstream (#10876): the rib's piece on the end face of an End across the
                // cliff's tangent seam runs from the tangent end to S, between the rails; the
                // other rail's end (the corner's rail end on the wall's rim) orients it
                let other_fv = if start_tangent { end_fv } else { start_fv };
                // Not upstream (#14073): a bevel's kept end on a tangent seam is a tangent
                // end (`FilletCorner::adjust_topology_nx2_with`); its rib runs from there to
                // the split end on the side face, where the smaller round's rail crosses this
                // round, between this round's rails: that is the stop, and the section's
                // other rail end orients it
                let bevel_split = the_corner.is_bevel_corner()
                    && matches!(
                        self.fillet_vertex(other_fv)?.point_class_object(),
                        Some(EntityRef::Face(_))
                    );
                split_turn_rib = bevel_split;
                let tangent_point = if start_tangent { start_pnt } else { end_pnt };
                // The rib's inputs: the section's contact order, the other end and the stop,
                // the standoff. Where main's tangent end cannot work them out, the corner
                // stops as it did; the split Turn's go to main's side cut below with every
                // error of its rib (#14073 review)
                let rib_inputs = (|| -> Result<_> {
                    let order = match fs1.fillet_surface_generator() {
                        // the fork's G^n section (WR-685): the order found at the rail's station
                        Some(FilletSurfaceGenerator::GnSection(g)) => {
                            let geom = self.geom(g1)?;
                            let center = geom
                                .center_line_curve()
                                .ok_or_else(|| broken_link(OP_SIDE, NO_CENTRE_LINE))?;
                            let face = |r: usize| -> Result<&Surface> {
                                Ok(fs1
                                    .surface(r)?
                                    .ok_or_else(|| broken_link(OP_SIDE, SOLVER_NO_SURFACE))?
                                    .surface
                                    .base_surface())
                            };
                            let rail = |r: usize| -> Result<(&Curve, &Curve)> {
                                let e = geom
                                    .rail(r)
                                    .ok_or_else(|| broken_link(OP_SIDE, GEOM_NO_RAIL))?;
                                let c = edge::curve(self.brep(), e)?
                                    .ok_or_else(|| broken_link(OP_SIDE, RAIL_NO_CURVE))?;
                                let uv = self
                                    .original_uv_curve(e)?
                                    .ok_or_else(|| broken_link(OP_SIDE, RAIL_NO_UV))?;
                                Ok((c, uv))
                            };
                            let (c0, uv0) = rail(0)?;
                            let (c1, uv1) = rail(1)?;
                            super::tangent_end_rib::gn_section_contact_order(
                                k,
                                g,
                                [face(0)?, face(1)?],
                                center,
                                [c0, c1],
                                [uv0, uv1],
                                fs1.approx_tol_3d,
                                if start_tangent { start_pnt } else { end_pnt },
                            )?
                        }
                        _ => super::tangent_end_rib::section_contact_order(fs1)?,
                    };
                    let (other_end, stop) = match the_corner.seam_cap {
                        Some(cap) if cap.split_vertex == other_fv => (
                            self.vertex_point(cap.rail_vertex)?,
                            Some(self.vertex_point(other_fv)?),
                        ),
                        _ if bevel_split => (
                            super::tangent_end_rib::section_other_rail_end(
                                k,
                                &fillet_surface1,
                                if start_tangent { start_pnt } else { end_pnt },
                                approx_tol,
                            )?,
                            Some(self.vertex_point(other_fv)?),
                        ),
                        _ => (if start_tangent { end_pnt } else { start_pnt }, None),
                    };
                    // Not upstream: what the model allows between the tangent end's seam T (the
                    // side edge its rail crosses) and the end face, the gap the edge's check takes
                    // (`SmEdge::AssertValid` test 13, `edge_form`): the standoff the end rib may
                    // be built with where the seam is a touch (`tangent_end_rib::Standoff`).
                    // None where the end surface is not a face's.
                    let (standoff_tol, continued_seam) = match surface2_id {
                        Some(ExecutiveErrorObject::TargetFaceSurface { face, .. }) => {
                            let tangent_fv = if start_tangent { start_fv } else { end_fv };
                            let seam = match self
                                .fillet_vertex(tangent_fv)?
                                .point_classification()
                                .object()
                            {
                                Some(EntityRef::Edgeuse(eu)) => eu1::edge(target, eu)?,
                                _ => None,
                            };
                            match seam {
                                Some(seam) => {
                                    use crate::geom::tol::{xsect_tol_3d_from_zones, zone_tol3d};
                                    let tol = xsect_tol_3d_from_zones(
                                        k,
                                        zone_tol3d(k, edge::tolerance(target, seam)?),
                                        zone_tol3d(
                                            k,
                                            crate::topology::face::p2::tolerance(target, face)?,
                                        ),
                                    );
                                    let continued = continued_curved_seam(
                                        k,
                                        target,
                                        the_corner,
                                        seam,
                                        [tangent_point; 2],
                                    )?
                                    .is_some();
                                    (tol, continued)
                                }
                                None => (0.0, false),
                            }
                        }
                        _ => (0.0, false),
                    };
                    Ok((order, other_end, stop, standoff_tol, continued_seam))
                })();
                let rib_inputs = match rib_inputs {
                    Err(err) if !bevel_split => return Err(err),
                    inputs => inputs,
                };
                rib_inputs.and_then(|(order, other_end, stop, standoff_tol, continued_seam)| {
                    match &surface {
                        Some(surface) => super::tangent_end_rib::tangent_end_rib_at_seam(
                            k,
                            &fillet_surface1,
                            surface,
                            order,
                            tangent_point,
                            other_end,
                            stop,
                            !start_tangent,
                            approx_tol,
                            standoff_tol,
                            continued_seam,
                        )
                        .and_then(|rib| {
                            if bevel_split {
                                super::tangent_end_rib::prove_rib_trims(
                                    k,
                                    &rib,
                                    [&fillet_surface1, surface],
                                    [approx_tol; 2],
                                )?;
                            }
                            // Not upstream: a rib that leaves the tangent end through a knee
                            // (`TangentEndRib::knee`) is noted with the point where the knee
                            // ends, for its edge to be cut there once it is in the target
                            // (a knee whose point cannot be evaluated is not noted: the rib
                            // is kept uncut, as it was built before the cut)
                            rib_knee = match rib.knee.map(|t| rib.curve_3d.evaluate_point(t)) {
                                Some(Ok(at)) => Some(EndRibKnee {
                                    tangent_end: tangent_point,
                                    at,
                                }),
                                Some(Err(e)) if e.is_cancelled() => return Err(e),
                                Some(Err(_)) | None => None,
                            };
                            Ok(SrfSrfCurves {
                                curve_3d: Some(Curve::from(rib.curve_3d)),
                                uv_curve1: Some(Curve::from(rib.fillet_uv)),
                                uv_curve2: Some(Curve::from(rib.end_uv)),
                            })
                        }),
                        // NER(pEnd)
                        None => Err(broken_link(OP_SIDE, END_FACE_NO_SURFACE)),
                    }
                })
            } else if let Some(section) = match &surface {
                // Not the fork's (#2406): an End's plane that holds a section of a round
                // by its definition through both rail ends cuts the round in that section
                Some(surface) if the_corner.end_cap.is_some() => definition_section_in_plane(
                    k,
                    &fillet_surface1,
                    surface,
                    [start_pnt, end_pnt],
                    approx_tol,
                )?,
                _ => None,
            } {
                Ok(section)
            } else {
                self.side_face_intersection(
                    k,
                    [start_fv, end_fv],
                    &mut dir,
                    &fillet_surface1,
                    surface.as_ref(),
                    surface2_id,
                    target,
                    [approx_tol, ang_tol],
                    chamfer,
                )
            };
            // Not upstream (#14073): where the split Turn's rib from a tangent seam is
            // refused, or its inputs, for any reason but a cancel or an unported call, the
            // side cut is the fillet's intersection with the side face, as before the Turn's
            // kept end was made a tangent end
            let intersection = if split_turn_rib {
                or_mains_route(intersection, || {
                    for fv in [start_fv, end_fv] {
                        self.fillet_vertex_mut(fv)?.set_tangent_end(false);
                    }
                    self.side_face_intersection(
                        k,
                        [start_fv, end_fv],
                        &mut dir,
                        &fillet_surface1,
                        surface.as_ref(),
                        surface2_id,
                        target,
                        [approx_tol, ang_tol],
                        chamfer,
                    )
                })
            } else {
                intersection
            };
            match intersection {
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Ok(c) if c.curve_3d.is_some() => new_curves = Some(c),
                failed => {
                    self.fillet_edge_mut(e)?
                        .set_status(FilStatus::SurfIntFailure);
                    corner_record_fillet_error(
                        the_corner,
                        error_info,
                        ExecutiveErrorObject::FilletGeomSurface(g1),
                        surface2_id,
                        start_fv,
                        end_fv,
                    );
                    return Err(match failed {
                        // the stage's error (the intersection's, the tangent end rib's, or
                        // the end face's missing surface) is the cause, and decides the class
                        Err(err) => Failure::new(OP_SIDE, BlendFailure::EndRibNotBuilt)
                            .caused_by(err)
                            .into_error(),
                        Ok(_) => defect(OP_SIDE, SSI_NO_CURVE),
                    });
                }
            }
        }

        // when a new 3DCurve was constructed by surf/surf intersection
        if let Some(mut c) = new_curves {
            if let Some(uv) = c.uv_curve1.as_mut() {
                let capped = corner.map_or(Ok(false), |id| {
                    Ok::<_, SolidError>(corners.corner(id)?.end_cap.is_some())
                })?;
                if capped {
                    self.keep_rib_on_rails_side_of_seam(k, g1, [start_fv, end_fv], uv, approx_tol)?;
                }
            }
            // save 3DCurve and UVTrimCurves, and set the owner
            set_edge_curve(self.brep_mut(), e, c.curve_3d)?;
            self.set_uv(prim, c.uv_curve1)?;
            self.set_uv(mate, c.uv_curve2)?;
            if let Some(knee) = rib_knee {
                self.note_end_rib_knee(knee);
            }
        }

        // connect the sideFilletEdge to the FilletSurfaceFace
        self.geom_mut(g1)?.add_side_fillet_edgeuse(prim);
        Ok(())
    }

    /// Not upstream: the rib of an End's plane where the round meets itself. A round carried
    /// on round its whole circle closes there, so the rib lies on the surface's seam and has a
    /// uv at both ends of its length: `uv`, its curve on the round of geometry `g`, goes to the
    /// end where the rail of `ends` ends (the rails run the surface's u, so the low end where
    /// the rail starts and the high end where it stops). A rib off the seam is one curve only
    /// and stays as it is.
    ///
    /// # Errors
    /// Those of the topology walks, the evaluations and the move.
    fn keep_rib_on_rails_side_of_seam(
        &self,
        k: &Kernel,
        g: FilletGeomId,
        ends: [VertexId; 2],
        uv: &mut Curve,
        tol: f64,
    ) -> Result<()> {
        let mut at_high = None;
        for fv in ends {
            let Some(rail) = self.first_rail_at(fv)? else {
                continue;
            };
            let (prim, mate) = self.p5_prim_mate(rail, OP_SIDE)?;
            let starts = eu_vertex(self.brep(), prim, OP_SIDE)? == fv;
            let stops = eu_vertex(self.brep(), mate, OP_SIDE)? == fv;
            if starts != stops {
                at_high = Some(stops);
                break;
            }
        }
        let (Some(at_high), Some(surface)) = (at_high, self.geom(g)?.fillet_surface(None)?) else {
            return Ok(());
        };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let (low, high) = (domain.min().x, domain.max().x);
        let step = if at_high { high - low } else { low - high };
        let interval = uv.natural_interval();
        for part in [0.0, 0.5, 1.0] {
            let p = uv.evaluate_point(k, interval.evaluate(part))?;
            let here = surface.evaluate_point(k, Point2::new(p.x, p.y))?;
            let moved = Point2::new((p.x + step).max(low).min(high), p.y);
            // the same point at the other end, and not the one end's own
            if (moved.x - p.x).abs() < 0.5 * (high - low)
                || surface.evaluate_point(k, moved)?.distance(here) > tol
            {
                return Ok(());
            }
        }
        uv.transform(
            k,
            &Axis2Placement::new(Vec3::new(step, 0.0, 0.0), Vec3::X, Vec3::Y),
            None,
        )
    }

    /// The side cut of fillet edge `ends` as the fillet surface's intersection with the
    /// side face's surface `surface` (`sm_SrfSrfIntersection`), leaving the start along
    /// `dir`; an original face's own surface with its trimmed surface cache.
    ///
    /// Not upstream: a chamfer round a rim of radius `r` ends on an older chamfer of all but its
    /// own size. The cone and the plane touch along a line of the cone, or cross at the angle
    /// `sqrt(2 e / r)` beside it, `e` the difference of the sizes. A point of the rail at the
    /// distance `x` from that line is `x^2 / (2 r)` off the side edge, so a rail end placed to `tol`
    /// lies anywhere within `sqrt(2 r tol)` of the line, far more than `tol`, and the curve the
    /// intersector finds need not pass through it. Between two such ends the edge is the line on
    /// one of the surfaces, taken only where all of it is proved to lie on the other within `tol`
    /// ([`Self::line_on_both_fillets`]); an end further off, or a strip that runs past the side
    /// face, has no such line and stays refused. Only a chamfer's (`chamfer`): straight from rail
    /// to rail is its cross-section, never a round's. A round without a curve here is one too large
    /// for the faces beside it, and is refused as that.
    #[allow(clippy::too_many_arguments)]
    fn side_face_intersection(
        &mut self,
        k: &Kernel,
        [start_fv, end_fv]: [VertexId; 2],
        dir: &mut Vec3,
        fillet_surface: &Surface,
        surface: Option<&Surface>,
        surface2_id: Option<ExecutiveErrorObject>,
        target: &mut Brep,
        [approx_tol, ang_tol]: [f64; 2],
        chamfer: bool,
    ) -> Result<SrfSrfCurves> {
        match surface {
            Some(surface) => {
                // the original face's own surface (`pFace->GetSurface()`): its
                // trimmed surface cache is the face's, made with its boundary
                let mut services;
                let face_context = match surface2_id {
                    Some(ExecutiveErrorObject::TargetFaceSurface {
                        face,
                        extended: false,
                    }) => {
                        services = BrepFaceServices::new(target);
                        Some((
                            &mut services as &mut dyn SurfaceSolveContext<CacheObject>,
                            [None, Some(CacheObject::Surface(face))],
                        ))
                    }
                    _ => None,
                };
                let traced = srf_srf_intersection_with_context(
                    k,
                    self,
                    Some(start_fv),
                    Some(end_fv),
                    Some(dir),
                    None,
                    fillet_surface,
                    surface,
                    approx_tol,
                    ang_tol,
                    false,
                    None,
                    face_context,
                );
                match traced {
                    Err(err)
                        if chamfer
                            && matches!(
                                err.blend_failure(),
                                Some(BlendFailure::SrfSrfNoCurveThroughEnds { .. })
                            ) =>
                    {
                        let surfaces = [fillet_surface, surface];
                        let line =
                            self.line_on_both_fillets(k, [start_fv, end_fv], surfaces, approx_tol);
                        Self::line_or(line, err).map(|line| SrfSrfCurves {
                            curve_3d: line.curve_3d,
                            uv_curve1: line.uv_curve1,
                            uv_curve2: line.uv_curve2,
                        })
                    }
                    traced => traced,
                }
            }
            // NER(pSurf2)
            None => Err(broken_link(OP_SIDE, END_FACE_NO_SURFACE)),
        }
    }

    /// `SmFilletEdge::CalcEdgeOnExtendedEdge(crContext, pOptCorner)`: the curve of
    /// fillet edge `e` along its extended original edge, the intersection of the
    /// (extended) surfaces of the original edge's first two faces between the edge's
    /// processed vertices.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner or original edge, or for a surface that is
    /// not an `SmBSplineSurface`; `SM_ERR` when a vertex is not processed or the
    /// original edge has fewer than two faces; those of [`CornerLookup::corner`] (`corners` resolves the corner) and of
    /// [`CornerLookup::extended_surface`]; [`SolidError::Unported`] for the
    /// intersection (`sm_SrfSrfIntersection`).
    pub fn calc_edge_on_extended_edge(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        target: &Brep,
    ) -> Result<()> {
        self.calc_edge_on_extended_edge_with_surfaces(k, e, corner, corners, target, |c, f| {
            corners
                .extended_surface(c, f)?
                .map(exact_surface)
                .transpose()
        })
    }

    /// [`Self::calc_edge_on_extended_edge`] resolving the extended surfaces through the
    /// caller's live executive objects.
    ///
    /// # Errors
    /// As [`Self::calc_edge_on_extended_edge`]; those of `context`.
    pub fn calc_edge_on_extended_edge_with_context(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        context: &impl FilletEdgeContext,
        target: &Brep,
    ) -> Result<()> {
        self.calc_edge_on_extended_edge_with_surfaces(k, e, corner, corners, target, |c, f| {
            context
                .extended_surface(c, f)?
                .map(exact_surface)
                .transpose()
        })
    }

    fn calc_edge_on_extended_edge_with_surfaces(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        target: &Brep,
        extended_surface: impl Fn(&FilletCorner, FaceId) -> Result<Option<Surface>>,
    ) -> Result<()> {
        let corner = corner.ok_or_else(|| broken_link(OP_EXT_EDGE, NO_CORNER))?;
        let (start_fv, end_fv) = self.edge_ends(e, OP_EXT_EDGE)?;
        if !self.fillet_vertex(start_fv)?.is_processed()
            || !self.fillet_vertex(end_fv)?.is_processed()
        {
            return Err(defect(OP_EXT_EDGE, ENDS_NOT_PROCESSED));
        }

        // Edge need to be extended by recomputing the SSI
        let orig_edge = self
            .fillet_edge(e)?
            .original_edge()
            .ok_or_else(|| broken_link(OP_EXT_EDGE, FE_NO_ORIGINAL_EDGE))?;
        let mut faces = edge::faces(target, orig_edge, None)?;
        if faces.len() < 2 {
            // the extension is where the edge's two faces meet: none is built for an edge
            // of one face (a sheet's boundary)
            return Err(Failure::new(
                OP_EXT_EDGE,
                BlendFailure::ExtendedEdgeFaceCount {
                    edge: orig_edge,
                    faces: faces.len(),
                },
            )
            .at(EntityRef::Edge(orig_edge))
            .into_error());
        }
        let the_corner = corners.corner(corner)?;
        // WR-600 (the fork's tangency-labs/smlib@856b54e, the blend corner's End): a
        // tangent seam T, the edge whose faces meet
        // tangentially, where a tangent end's rail crosses it
        // (`make_nx1_corner_topology`). The cap edge from that end to the corner's vertex
        // is a piece of T, on the edge or on its continuation past the vertex: the edge's
        // own curve, continued as itself. Its faces' surfaces touch along T, so it is
        // never their intersection.
        if let (Some(&seam_eu), Some(vertex)) = (
            edge::edgeuses(target, orig_edge, None, None)?.first(),
            the_corner.vertex,
        ) {
            let tol_deg = crate::math::rad_to_deg(the_corner.tangency_tol_radians);
            // `EvaluateBinormal` may build a missing UV trim (a cached member upstream), so
            // the check runs on a scratch copy of the target, which stays as it is. Only
            // where the faces can meet tangentially at the vertex at all: their surfaces'
            // normal lines there within the tolerance and a degree more, the margin for
            // the trim's accuracy the check's normals come from.
            if may_meet_tangentially(k, target, &faces, vertex, tol_deg + 1.0)? {
                let mut scratch = target.clone_standing_for_self()?;
                if crate::blend::fillet_corner::topology::check_tangential_edgeuse_at_vertex(
                    k,
                    &mut scratch,
                    seam_eu,
                    vertex,
                    tol_deg,
                )? {
                    return self.calc_edge_on_tangent_seam(k, e, the_corner, target, orig_edge);
                }
            }
        }
        // Past a tangent side edge (`make_nx1_corner_topology`), the extended edge
        // bounds the end face and a face that is not the side face this edge runs in:
        // its extension is where that side face meets the end face's extension
        // (tangency-labs/smlib@d5ebcb3, WR-457). The end face is the one the corner's topology
        // picked: the fork takes the edge's first face with an extended surface, which is the
        // other face where another corner of the session ends on it (#17605).
        let mut on_own_faces = true;
        if let Some(side) = self.fillet_edge(e)?.original_face() {
            if !faces.contains(&side) {
                on_own_faces = false;
                let end_face = the_corner
                    .end_face
                    .ok_or_else(|| broken_link(OP_EXT_EDGE, NO_EXTENDED_END_FACE))?;
                faces = vec![side, end_face];
            }
        }
        let mut tol = edge::tolerance(target, orig_edge)?;
        tol = smax(tol, the_corner.this_approx_tol_3d());
        // The edge runs past the original edge's end: a face the corner did not extend whose
        // surface does not reach an end of the edge (bounded to its face, as a record or STEP
        // body's back face where a round's cliff overflow runs its rail past the rim, the case
        // `fillets/12342-round-wall-edge-r5-past-the-wall-refused`) is continued as itself
        // (its definition, a plane as a plane) past each side of its box by twice the edge's
        // chord, so its surface holds the whole edge.
        let ends = [self.vertex_point(start_fv)?, self.vertex_point(end_fv)?];
        let chord = ends[1].distance(ends[0]);
        let mut surfaces: Vec<(FaceId, Option<Surface>)> = Vec::with_capacity(2);
        for &f in faces.iter().take(2) {
            let surf = match extended_surface(the_corner, f)? {
                Some(s) => Some(s),
                None => match target.face(f)?.surface.as_ref() {
                    Some(own) if !holds(k, own, &ends, tol)? => Some(exact_surface(
                        &own.extended_sides(
                            k,
                            &crate::surface::side::BoxSide::ALL,
                            crate::surface::extend::Continuity::Natural,
                            2.0 * chord,
                        )?
                        .surface,
                    )?),
                    own => own.map(exact_surface).transpose()?,
                },
            };
            surfaces.push((f, surf));
        }

        let mut dir = self.vertex_point(end_fv)? - self.vertex_point(start_fv)?;
        let angle_tol = 2.0 * PI / 180.0;
        // SM_CAST_PTR(SmBSplineSurface, pSurf): a kind without a B-spline form is one the
        // intersection is not built on, a face of the body's (`faces` holds two)
        let b_spline_surface = |i: usize| -> Result<Surface> {
            match surfaces.get(i) {
                Some((_, Some(s))) if is_b_spline_surface(s) => Ok(s.clone()),
                Some((face, Some(s))) => Err(Failure::new(
                    OP_EXT_EDGE,
                    BlendFailure::SurfaceKindNotBuilt {
                        face: *face,
                        kind: s.type_string(),
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .at(EntityRef::Face(*face))
                .into_error()),
                _ => Err(broken_link(OP_EXT_EDGE, EXTENDED_FACE_NO_SURFACE)),
            }
        };
        let surface1 = b_spline_surface(0)?;
        let surface2 = b_spline_surface(1)?;
        // Not upstream (solidcore-native): the cap edge of a rail ending inside the face it
        // rolled onto (`FilletCorner::turned_back_arcs`) runs along the end face's foot edge N
        // on that face, continued back past N's vertex at the rolled-over edge, an end of the
        // cap edge (`SM_FV_ON_VERTEX`): it leaves that vertex against N's own tangent there
        // (`turned_back_arc`).
        let turned_back = the_corner.turned_back_arcs.contains(&Some(e));
        // Any other cap edge from a rail's end past the original edge N to N's vertex, on N's own
        // two faces, is N's curve continued past that vertex: it leaves the vertex the same way,
        // against N. The chord does not say which way that is where the faces meet in a closed
        // curve: with the curve's start (a cylinder's seam) between the cap edge's ends, the span
        // between their parameters is the long way round, back over N (solidcraft#36165). On
        // another pair of faces (`on_own_faces`, the side face past a tangent side edge) the cap
        // edge leaves N's line, and N's tangent says nothing of it; a closed N leaves its vertex
        // both ways. There the chord stands.
        let one_way =
            edge::start_vertex(target, orig_edge)? != edge::end_vertex(target, orig_edge)?;
        let mut leaving = None;
        for (fv, rail_end, far_at_start) in [(start_fv, end_fv, true), (end_fv, start_fv, false)] {
            let continues = on_own_faces
                && one_way
                && self.fillet_vertex(rail_end)?.fillet_vertex_type()
                    == FilletVertexType::RailXExtendedEdgeuse;
            if !(turned_back || continues) {
                continue;
            }
            let on = self.fillet_vertex(fv)?.point_classification().object();
            if let Some(EntityRef::Vertex(far)) = on {
                if let Some(along_n) =
                    crate::blend::fillet_corner::topology::nx1_end::tangent_leaving(
                        k, target, orig_edge, far,
                    )?
                {
                    leaving = Some((far_at_start, along_n));
                    break;
                }
            }
        }
        if turned_back && leaving.is_none() {
            // (the cap edge is made with an end on N's vertex: a defect otherwise)
            return Err(defect(OP_EXT_EDGE, TURNED_BACK_OFF_N));
        }
        let curve_3d = if let Some((far_at_start, along_n)) = leaving {
            turned_back_arc(
                k,
                ends,
                far_at_start,
                along_n,
                [&surface1, &surface2],
                tol,
                angle_tol,
                !turned_back,
            )?
        } else {
            srf_srf_intersection(
                k,
                self,
                Some(start_fv),
                Some(end_fv),
                Some(&mut dir),
                None,
                &surface1,
                &surface2,
                tol,
                angle_tol,
                false,
                None,
            )?
            .curve_3d
        };
        let curve = curve_3d.ok_or_else(|| broken_link(OP_EXT_EDGE, SSI_NO_CURVE))?;
        // both UV curves are deleted
        set_edge_curve(self.brep_mut(), e, Some(curve))?;
        Ok(())
    }

    /// `SmFilletEdge::CalcEdgeOnTangentSeam` (the fork's tangency-labs/smlib@856b54e,
    /// WR-600): the curve of an
    /// `SM_FE_ON_EXTEND_EDGE` fillet edge `e` on a tangent seam T, the cap edge from a
    /// tangent end (where a rail crosses T) to the corner's vertex. It is T's own curve
    /// (`orig_edge`'s) between the edge's two vertices, continued as itself
    /// (`SM_CT_CINFINITY`, by twice the farther vertex's distance from T's nearer end)
    /// where a vertex lies past T's ends.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without vertices or curve, or for a curve that is not an
    /// `SmBSplineCurve`; `SM_ERR` (with the edge's status `SM_FE_END_PNT_DROP_FAILURE`)
    /// when a vertex lies off T by more than the larger of T's tolerance and the
    /// corner's approximation tolerance; those of the trims, extensions and drops.
    fn calc_edge_on_tangent_seam(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: &FilletCorner,
        target: &Brep,
        orig_edge: EdgeId,
    ) -> Result<()> {
        let (start_fv, end_fv) = self.edge_ends(e, OP_SEAM)?;
        let seam_curve =
            edge::curve(target, orig_edge)?.ok_or_else(|| broken_link(OP_SEAM, SEAM_NO_CURVE))?;
        // SM_CAST_PTR(SmBSplineCurve, pCopyCurve): a kind of the body's seam curve the cap
        // edge is not built on
        if !matches!(
            seam_curve.kind(),
            CurveKind::BSpline(_)
                | CurveKind::Line(_)
                | CurveKind::Ellipse(_)
                | CurveKind::Hyperbola(_)
                | CurveKind::Parabola(_)
        ) {
            return Err(Failure::new(
                OP_SEAM,
                BlendFailure::CurveKindNotBuilt {
                    edge: orig_edge,
                    kind: seam_curve.type_string(),
                },
            )
            .with_status(SM_ERR_NULL_POINTER)
            .at(EntityRef::Edge(orig_edge))
            .into_error());
        }
        let points = [self.vertex_point(start_fv)?, self.vertex_point(end_fv)?];
        let tol = smax(
            edge::tolerance(target, orig_edge)?,
            corner.this_approx_tol_3d(),
        );
        if let Some((_, foot)) = corner
            .continued_foot
            .as_deref()
            .filter(|(id, _)| *id == orig_edge)
        {
            return self.trim_tangent_cap(k, e, foot.clone(), points, tol);
        }
        let mut seam = seam_curve.clone();

        // Continue T at both ends by as far as the farther vertex lies from the edge's ends.
        let ivl = edge::interval(target, orig_edge)?;
        let ends = [
            seam.evaluate_point(k, ivl.min())?,
            seam.evaluate_point(k, ivl.max())?,
        ];
        let mut reach = 0.0;
        for p in points {
            reach = smax(reach, smin(p.distance(ends[0]), p.distance(ends[1])));
        }
        // A curved seam can already run on in the end face's surface. Use the same
        // curve whose projection gave the rail vertex, rather than extrapolating the
        // trimmed 3D edge independently of the two faces.
        let continuation = continued_curved_seam(k, target, corner, orig_edge, points)?;
        let curve = if let Some(continuation) = continuation {
            continuation
        } else if reach > EFF_ZERO {
            let mut trim = ivl;
            seam.trim(k, &mut trim, TrimMode::Notify)?;
            let mut extended = seam;
            for end in [
                crate::nurbs::crv_adv::p1::CurveEnd::Start,
                crate::nurbs::crv_adv::p1::CurveEnd::End,
            ] {
                let base = b_spline_part(&extended)
                    .ok_or_else(|| broken_link(OP_SEAM, EXTENDED_NOT_B_SPLINE))?;
                let longer = base
                    .create_extended_curve_by_distance(
                        2.0 * reach,
                        end,
                        crate::geom::geom_utility::p2::ContinuityType::CInfinity,
                    )?
                    .ok_or_else(|| broken_link(OP_SEAM, NO_EXTENSION))?;
                extended = Curve::from(longer);
            }
            extended
        } else {
            seam
        };

        self.trim_tangent_cap(k, e, curve, points, tol)
    }

    /// Cut the seam between the vertex on the old edge and the new contact.
    fn trim_tangent_cap(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        curve: Curve,
        points: [Point3; 2],
        tol: f64,
    ) -> Result<()> {
        // T's points at the two vertices: both lie on it, to the fillet's tolerance.
        let curve_ivl = curve.natural_interval();
        let mut params = [0.0_f64; 2];
        for (param, p) in params.iter_mut().zip(points) {
            let drop =
                curve.drop_point(k, &curve_ivl, p, None, tol, None, SolverOperation::Minimize)?;
            if !drop.success || drop.distance > tol {
                self.fillet_edge_mut(e)?
                    .set_status(FilStatus::EndPntDropFailure);
                return Err(defect(OP_SEAM, SEAM_END_OFF));
            }
            *param = drop.parameter;
        }

        let mut new_curve = curve;
        let [p0, p1] = params;
        let mut trim = Extent1d::from_min_max(smin(p0, p1), smax(p0, p1));
        new_curve.trim(k, &mut trim, TrimMode::Notify)?;
        if p0 > p1 {
            // ReverseParameterization(sTrimIvl, sTrimIvl): the interval stays the same
            let _ = new_curve.reverse_parameterization(k, &trim)?;
        }

        // side effect: delete current this->UVTrimCurves
        set_edge_curve(self.brep_mut(), e, Some(new_curve))?;
        Ok(())
    }

    /// `SmFilletEdge::MakeFilletEdge(pPseudoBrep, pStartVertex, pEndVertex,
    /// rpNewFilletEdge, cpCorner)`: a new fillet edge (no curve) from `start` to `end`
    /// with two edge uses (primary `SM_OT_SAME` at the start, mate `SM_OT_OPPOSITE` at
    /// the end) and their fillet vertex uses.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a missing vertex; those of the edge use constructor
    /// ([`FilletBrep::new_fillet_edgeuse`]); [`SolidError::NotFound`] for dangling ids.
    pub fn make_fillet_edge(
        &mut self,
        start: Option<VertexId>,
        end: Option<VertexId>,
        corner: Option<FilletCornerId>,
    ) -> Result<EdgeId> {
        // Check input
        let start = start.ok_or_else(|| broken_link(OP_MAKE_EDGE, NO_EDGE_VERTEX))?;
        let end = end.ok_or_else(|| broken_link(OP_MAKE_EDGE, NO_EDGE_VERTEX))?;
        self.fillet_vertex(start)?;
        self.fillet_vertex(end)?;

        // allocate the FilletEdge
        let new_e = self.new_fillet_edge(start, end, corner)?;
        // allocate 1st and 2nd FilletEdgeuse
        let eu1_id = self.new_fillet_edgeuse()?;
        let eu2_id = self.new_fillet_edgeuse()?;
        // allocate the FilletVertexuses - connect them to the FilletEdgeuses
        let vu1 = new_fillet_vertexuse(self)?;
        self.set_vertexuse_property(vu1, eu1_id)?;
        let vu2 = new_fillet_vertexuse(self)?;
        self.set_vertexuse_property(vu2, eu2_id)?;

        // Put VU1 into start vertex list and VU2 into end vertex
        vertex_post_insert(self.brep_mut(), start, vu1)?;
        vertex_post_insert(self.brep_mut(), end, vu2)?;

        // Put EU1 and EU2 into edge - Make EU1 the Primary Edgeuse
        set_eu_orientation(self.brep_mut(), eu1_id, OrientType::Same)?;
        set_eu_orientation(self.brep_mut(), eu2_id, OrientType::Opposite)?;
        edge_insert(self.brep_mut(), new_e, eu1_id, true)?;
        edge_insert(self.brep_mut(), new_e, eu2_id, false)?;

        // Attach edgeuses to vertexuses (2nd half of backpointer set)
        self.set_edgeuse_fillet_vertexuse(eu1_id, Some(vu1))?;
        self.set_edgeuse_fillet_vertexuse(eu2_id, Some(vu2))?;
        Ok(new_e)
    }

    /// `SmFilletGeom(SmFilletGeom* pFilletGeomToCopy)`: a new fillet geometry with the
    /// source's solver and type, two new rails (`MakeRailEdge` in the executive's
    /// pseudo B-rep, statuses ignored) and the source's data (`Copy`, status ignored).
    /// The copy is added to this B-rep's geometries.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a source without solver or a solver without executive
    /// (upstream dereferences them).
    pub fn copy_fillet_geom(
        &mut self,
        k: &Kernel,
        src: FilletGeomId,
        solvers: &[FilletSolver],
    ) -> Result<FilletGeomId> {
        let solver_id = self.geom(src)?.fillet_solver();
        let solver = solver_of(
            solvers,
            solver_id.ok_or_else(|| broken_link(OP_COPY, GEOM_NO_SOLVER))?,
            OP_COPY,
        )?;
        if solver.executive.is_none() {
            return Err(broken_link(OP_COPY, SOLVER_NO_EXECUTIVE));
        }
        // m_eType is assigned last; the members are as SmFilletGeom(NULL, ..) leaves
        // them, with the source's solver (its offset surfaces are not copied here)
        let mut geom = FilletGeom::new(k, None, FilletGeomType::Default)?;
        geom.solver = solver_id;
        let g = self.add_geom(geom);

        // Create Rails: `m_pExecutive->GetPseudoBrep()` is the executive's pseudo B-rep,
        // the `FilletBrep` the geometries live in (`self`).
        for i in 0..2 {
            ignore_status(self.make_rail_edge(k, g, i))?;
        }
        ignore_status(self.copy_geom(k, g, src, solvers))?;
        let gtype = self.geom(src)?.fillet_geom_type();
        self.geom_mut(g)?.set_fillet_geom_type(gtype);
        Ok(g)
    }

    /// `SmFilletGeom::MakeRailEdge(pPseudoBrep, lRailIndex, rpNewRail)`: a new rail
    /// edge (`SM_FE_RAIL`, no curve) of geometry `g` between two new fillet vertices,
    /// with two edge uses and their vertex uses; it becomes the geometry's rail
    /// `rail_index` and its vertices join the geometry's vertices.
    ///
    /// # Errors
    ///
    /// Those of the edge use constructor ([`FilletBrep::new_fillet_edgeuse`]);
    /// [`SolidError::InvalidInput`] for a rail index above 1.
    pub fn make_rail_edge(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        rail_index: usize,
    ) -> Result<EdgeId> {
        self.geom(g)?;
        if rail_index > 1 {
            return Err(SolidError::invalid_input(
                OP_RAIL_EDGE,
                "rail index above 1",
            ));
        }
        // the edge's vertices are its uses' (SmFilletEdge(pPseudoBrep) has none); the
        // two fillet vertices are made first so that the edge record can name them
        let start_vert = new_fillet_vertex(k, self)?;
        let end_vert = new_fillet_vertex(k, self)?;
        let rail = self.new_fillet_edge(start_vert, end_vert, None)?;
        self.fillet_edge_mut(rail)?
            .set_fillet_edge_type(FilletEdgeType::Rail);

        let new_eu1 = self.new_fillet_edgeuse()?;
        let new_eu2 = self.new_fillet_edgeuse()?;
        let vu1 = new_fillet_vertexuse(self)?;
        self.set_vertexuse_property(vu1, new_eu1)?;
        let vu2 = new_fillet_vertexuse(self)?;

        // Put VU1 into start vertex list and VU2 into end vertex
        vertex_post_insert(self.brep_mut(), start_vert, vu1)?;
        vertex_post_insert(self.brep_mut(), end_vert, vu2)?;
        self.set_vertexuse_property(vu2, new_eu2)?;
        edge_insert(self.brep_mut(), rail, new_eu1, true)?;
        edge_insert(self.brep_mut(), rail, new_eu2, false)?;
        self.set_edgeuse_fillet_vertexuse(new_eu1, Some(vu1))?;
        self.set_edgeuse_fillet_vertexuse(new_eu2, Some(vu2))?;

        let geom = self.geom_mut(g)?;
        geom.set_rail(rail_index, Some(rail));
        geom.vertices.push(start_vert);
        geom.vertices.push(end_vert);
        Ok(rail)
    }

    /// `SmFilletGeom::MakeRailEdgeuse(pPseudoBrep, lRailIndex, pFilletVertex,
    /// rpNewEdgeuse, eOrient, pOptBelongingRail)`: a new edge use of geometry `g` on its
    /// rail `rail_index` (or `belonging_rail`; a new rail edge when it has none) at
    /// fillet vertex `fv`. Its orientation is `orient`, or, for `SM_OT_UNKNOWN`,
    /// `SM_OT_SAME` unless the solver's (non-closed) edge use runs the other way at the
    /// corner's vertex; a `SM_OT_SAME` use goes first in the rail's list.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without solver, vertex, solver edge uses, faces, corner;
    /// those of the edge use constructor; those of [`CornerLookup::corner`] (`corners` resolves the corner) of a
    /// non-closed rail.
    #[allow(clippy::too_many_arguments)]
    pub fn make_rail_edgeuse(
        &mut self,
        g: FilletGeomId,
        rail_index: usize,
        fv: Option<VertexId>,
        orient: OrientType,
        belonging_rail: Option<EdgeId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &Brep,
    ) -> Result<EdgeuseId> {
        // Check input
        let solver = self.geom_solver(g, solvers, OP_RAIL_EU)?;
        self.make_rail_edgeuse_on(
            g,
            rail_index,
            fv,
            orient,
            belonging_rail,
            corners,
            solver,
            target,
        )
    }

    /// [`FilletBrep::make_rail_edgeuse`] with geometry `g`'s solver already resolved
    /// (`GetFilletSolver()`, checked non-`NULL` by the caller).
    ///
    /// # Errors
    ///
    /// Those of [`FilletBrep::make_rail_edgeuse`] after its solver lookup.
    #[allow(clippy::too_many_arguments)]
    pub fn make_rail_edgeuse_on(
        &mut self,
        g: FilletGeomId,
        rail_index: usize,
        fv: Option<VertexId>,
        orient: OrientType,
        belonging_rail: Option<EdgeId>,
        corners: CornerLookup<'_>,
        solver: &FilletSolver,
        target: &Brep,
    ) -> Result<EdgeuseId> {
        let fv = fv.ok_or_else(|| broken_link(OP_RAIL_EU, NO_RAIL_VERTEX))?;
        self.fillet_vertex(fv)?;
        if rail_index > 1 {
            return Err(SolidError::invalid_input(OP_RAIL_EU, "rail index above 1"));
        }
        let base_eu = solver.edgeuse(rail_index)?;
        let base_eu1 = solver.edgeuse(1 - rail_index)?;

        // 1. allocate new FilletEdgeuse->FilletVertexuse pair
        let new_eu = self.new_fillet_edgeuse()?;
        let new_vu = new_fillet_vertexuse(self)?;
        self.set_vertexuse_property(new_vu, new_eu)?;

        // 2. connect filletVertexuse to filletEdgeuse
        self.set_edgeuse_fillet_vertexuse(new_eu, Some(new_vu))?;
        vertex_post_insert(self.brep_mut(), fv, new_vu)?;
        self.set_edgeuse_fillet_geom(new_eu, Some(g))?;

        // 3. Get or make rail FilletEdge
        let mut rail_e = belonging_rail;
        if rail_e.is_none() {
            rail_e = self.geom(g)?.rail(rail_index);
        }
        let rail_e = if let Some(r) = rail_e {
            r
        } else {
            // Create a new one; SmFilletEdge(pPseudoBrep) has no vertices, the
            // record names the fillet vertex at both ends until uses are added. The
            // placeholder is only the arena record's `vertices` field: every topology
            // accessor (`edge::vertex`, `start_end_vertices`, `vertices`) derives the
            // vertices from the edge uses' vertex uses, as upstream's `GetVertex(es)`
            // do, so it is never returned as the rail's vertex; the difftest export
            // reads that field; its native counterpart preserves creation order
            // rather than using orientation-dependent GetVertices ordering.
            let r = self.new_fillet_edge(fv, fv, None)?;
            self.fillet_edge_mut(r)?
                .set_fillet_edge_type(FilletEdgeType::Rail);
            self.geom_mut(g)?.set_rail(rail_index, Some(r));
            r
        };

        // 4. set topology pointers
        let base_eu = base_eu.ok_or_else(|| broken_link(OP_RAIL_EU, SOLVER_NO_EU))?;
        let base_face = rolled_face(solver, rail_index)?.or(eu1::face(target, base_eu)?);
        self.fillet_edge_mut(rail_e)?.set_original_face(base_face);

        // Set srf ptrs in FilletVertexuse's TsectPnt.
        let face = base_face.ok_or_else(|| broken_link(OP_RAIL_EU, RAIL_EU_NO_FACE))?;
        target.face(face)?;
        if let Some(slot) = self
            .fillet_vertexuse_mut(new_vu)?
            .tsect_pnt_mut()
            .user_pointer
            .get_mut(rail_index)
        {
            *slot = user_surface(target, face)?;
        }
        let base_eu1 = base_eu1.ok_or_else(|| broken_link(OP_RAIL_EU, SOLVER_NO_EU))?;
        let face1 = rolled_face(solver, 1 - rail_index)?
            .or(eu1::face(target, base_eu1)?)
            .ok_or_else(|| broken_link(OP_RAIL_EU, RAIL_EU_NO_FACE))?;
        target.face(face1)?;
        if let Some(slot) = self
            .fillet_vertexuse_mut(new_vu)?
            .tsect_pnt_mut()
            .user_pointer
            .get_mut(1 - rail_index)
        {
            *slot = user_surface(target, face1)?;
        }

        // set new Edgeuse->m_eOrientation
        if orient == OrientType::Unknown {
            set_eu_orientation(self.brep_mut(), new_eu, OrientType::Same)?;
            // when edge is not closed
            let base_v = eu_vertex(target, base_eu, OP_RAIL_EU)?;
            let base_mate = eu1::mate(target, base_eu)?
                .ok_or_else(|| broken_link(OP_RAIL_EU, SOLVER_EU_NO_MATE))?;
            if Some(base_v) != Some(eu_vertex(target, base_mate, OP_RAIL_EU)?) {
                // Non-closed rails: the original vertex of the pFilletVertex
                let corner = self
                    .fillet_vertex(fv)?
                    .fillet_corner()
                    .ok_or_else(|| broken_link(OP_RAIL_EU, VERTEX_NO_CORNER))?;
                let orig_v = corners.corner(corner)?.filleted_vertex();
                let base_orient = target.edgeuse(base_eu)?.orientation;
                if (base_orient == OrientType::Same && orig_v != Some(base_v))
                    || (base_orient == OrientType::Opposite && orig_v == Some(base_v))
                {
                    set_eu_orientation(self.brep_mut(), new_eu, OrientType::Opposite)?;
                }
            }
        } else {
            set_eu_orientation(self.brep_mut(), new_eu, orient)?;
        }

        // 5. Put FEU into rail edge as the mate of the pRailE
        let same = self.brep().edgeuse(new_eu)?.orientation == OrientType::Same;
        edge_insert(self.brep_mut(), rail_e, new_eu, same)?;
        Ok(new_eu)
    }

    /// `SmFilletGeom::CreateEndCurve(lEndIndex, eTrimType, pPseudoBrep)`: the end
    /// cross-section of geometry `g` at end `end_index` between its two rails' end
    /// vertices, a UV line (or, for `SM_BT_BLEND` with an edge tangent at either
    /// end, a UV Hermite curve along the dropped tangents) lifted onto the fillet
    /// surface, as a new `SM_FE_CROSS_SECTION` fillet edge whose primary use joins the
    /// geometry's side uses.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without surface, rails, uses, solver; those of the
    /// curve creations, the lift, [`FilletBrep::make_fillet_edge`] and (for
    /// `SM_BT_BLEND`) `FindEdgeTangentAtPoint`, which reads the rail end vertices'
    /// classification edges in `target`.
    pub fn create_end_curve(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        end_index: usize,
        trim_type: BoundaryTrimmingType,
        solvers: &[FilletSolver],
        target: &Brep,
    ) -> Result<EdgeId> {
        self.create_end_curve_resolved(
            k,
            g,
            end_index,
            trim_type,
            &|id, op| solver_of(solvers, id, op),
            [target, target],
        )
    }

    /// `CreateEndCurve` using the actual live solver of geometry `g` (its
    /// `SplitFilletGeom` caller is that solver).
    ///
    /// # Errors
    /// The errors of [`Self::create_end_curve`]; [`SolidError::InvalidInput`] if the
    /// geometry names a solver other than `solver_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_end_curve_with_solver(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        end_index: usize,
        trim_type: BoundaryTrimmingType,
        solver_id: FilletSolverId,
        solver: &FilletSolver,
        bases: [&Brep; 2],
    ) -> Result<EdgeId> {
        self.create_end_curve_resolved(
            k,
            g,
            end_index,
            trim_type,
            &|id, op| {
                if id == solver_id {
                    Ok(solver)
                } else {
                    Err(SolidError::invalid_input(op, "unresolved geometry solver"))
                }
            },
            bases,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn create_end_curve_resolved<'s>(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        end_index: usize,
        trim_type: BoundaryTrimmingType,
        resolve: &impl Fn(FilletSolverId, &'static str) -> Result<&'s FilletSolver>,
        bases: [&Brep; 2],
    ) -> Result<EdgeId> {
        // rail ii's end vertices are classified on base B-rep ii: the target for
        // both rails, or a surface/surface fillet's second base for its second rail
        let [base0, base1] = bases;
        // Create a line between the two UV points and lift the curve.
        let fillet_surface = self
            .geom(g)?
            .fillet_surface(None)?
            .map(exact_surface)
            .transpose()?
            .ok_or_else(|| broken_link(OP_END, GEOM_NO_SURFACE))?;
        // rail i's edge use at the end
        let end_eu = |fb: &Self, i: usize| -> Result<EdgeuseId> {
            let rail = fb
                .geom(g)?
                .rail(i)
                .ok_or_else(|| broken_link(OP_END, GEOM_NO_RAIL))?;
            let prim = primary_edgeuse(fb.brep(), rail)?
                .ok_or_else(|| broken_link(OP_END, FE_NO_PRIMARY_EU))?;
            Ok(if end_index == 0 {
                prim
            } else {
                eu1::mate(fb.brep(), prim)?.ok_or_else(|| broken_link(OP_END, EU_NO_MATE))?
            })
        };
        let eus = [end_eu(self, 0)?, end_eu(self, 1)?];
        let vu_of = |fb: &Self, eu: EdgeuseId| -> Result<VertexuseId> {
            fb.brep()
                .edgeuse(eu)?
                .vertexuse
                .ok_or_else(|| broken_link(OP_END, EU_NO_VERTEXUSE))
        };
        let vu0 = vu_of(self, eus[0])?;
        let vu1 = vu_of(self, eus[1])?;
        let fv_start = self
            .brep()
            .vertexuse(vu0)?
            .vertex
            .ok_or_else(|| broken_link(OP_END, VU_NO_VERTEX))?;
        let fv_end = self
            .brep()
            .vertexuse(vu1)?
            .vertex
            .ok_or_else(|| broken_link(OP_END, VU_NO_VERTEX))?;
        let p_start = self.fillet_vertexuse(vu0)?.uv_point();
        let p_end = self.fillet_vertexuse(vu1)?.uv_point();
        let sid = self
            .geom(g)?
            .fillet_solver()
            .ok_or_else(|| broken_link(OP_END, GEOM_NO_SOLVER))?;
        let solver = resolve(sid, OP_END)?;

        let uv_curve: Curve = if trim_type == BoundaryTrimmingType::Blend {
            let mut uv_tan1 = Vec2::new(0.0, 1.0);
            let mut uv_tan2 = Vec2::new(0.0, 1.0);
            let dist = self
                .vertex_point(fv_start)?
                .distance(self.vertex_point(fv_end)?);

            // Find Edge Tangents
            // (rbFound, rTangent): a tangent not found leaves SmVector3d() undefined
            let found = |t: Option<Vec3>| (t.is_some(), t.unwrap_or(Vec3::UNDEF));
            let (found1, mut tangent1) =
                found(self.find_edge_tangent_at_point(k, g, 0, end_index, base0)?);
            let (found2, mut tangent2) =
                found(self.find_edge_tangent_at_point(k, g, 1, end_index, base1)?);

            // when 1st tangent was found
            if found1 {
                tangent1 = tangent1.unitize_or_z();
                tangent1 *= dist;
                uv_tan1 = drop_vector(k, &fillet_surface, p_start, tangent1)?;
                if uv_tan1.y < 0.0 {
                    uv_tan1 = -uv_tan1;
                }
                if uv_tan1.y < 0.1 {
                    // If angle is too small then difficult to blend just skip it
                    uv_tan1.x = 0.0;
                    uv_tan1.y = 1.0;
                }
            }
            // when second tangent was found
            if found2 {
                tangent2 = tangent2.unitize_or_z();
                tangent2 *= dist;
                uv_tan2 = drop_vector(k, &fillet_surface, p_end, tangent2)?;
                if uv_tan2.y < 0.0 {
                    uv_tan2 = -uv_tan2;
                }
                if uv_tan2.y < 0.1 {
                    uv_tan2.x = 0.0;
                    uv_tan2.y = 1.0;
                }
            }

            if !found1 && !found2 {
                // just make a line segment
                Curve::from(BSplineCurve::create_line_segment(
                    2,
                    p3(p_start),
                    p3(p_end),
                )?)
            } else {
                // some tangent was found - make a hermite curve between the end points
                uv_tan1 = (uv_tan1 * solver.edge_blend_factor) * 1.5;
                uv_tan2 = (uv_tan2 * solver.edge_blend_factor) * 1.5;
                let herm = Curve::from(HermiteCurve::new(
                    p3(p_start),
                    Vec3::new(uv_tan1.x, uv_tan1.y, 0.0),
                    p3(p_end),
                    Vec3::new(uv_tan2.x, uv_tan2.y, 0.0),
                    2,
                ));
                let breaks = [0.0, 1.0];
                let approx = herm.approximate_curve(
                    k,
                    &breaks,
                    solver.approx_tol_3d / 10.0,
                    &ApproximateCurveOptions {
                        create_analytics: true,
                        match_parameterization: false,
                        just_copy_bsplines: false,
                    },
                )?;
                let mut c = approx.curve;
                // fork 9b7cd48 passes this on (SER)
                c.convert_to_2d(k)?;
                c
            }
        } else {
            // just make a line segment
            Curve::from(BSplineCurve::create_line_segment(
                2,
                p3(p_start),
                p3(p_end),
            )?)
        };

        // next - Lift pUVCurve to p3DCurve
        let lifted = fillet_surface.lift_curve(
            k,
            &fillet_surface.natural_uv_domain_with_nurb(k)?,
            &uv_curve,
            &uv_curve.natural_interval(),
            solver.approx_tol_3d / 4.0,
            false,
        )?;
        let curve_3d = lifted.curve;

        // make pFilletEdge in pPseudoBrep
        let fillet_edge = self.make_fillet_edge(Some(fv_start), Some(fv_end), None)?;
        self.fillet_edge_mut(fillet_edge)?
            .set_fillet_edge_type(FilletEdgeType::CrossSection);
        let ivl = curve_3d.natural_interval();
        set_edge_curve(self.brep_mut(), fillet_edge, Some(curve_3d))?;
        edge::set_interval(self.brep_mut(), fillet_edge, &ivl)?;
        let eu = primary_edgeuse(self.brep(), fillet_edge)?
            .ok_or_else(|| broken_link(OP_END, FE_NO_PRIMARY_EU))?;
        self.set_uv(eu, Some(uv_curve))?;

        // save results in SmFilletGeom arrays
        let geom = self.geom_mut(g)?;
        geom.side_eus.push(eu);
        geom.edges.push(fillet_edge);
        Ok(fillet_edge)
    }

    /// `SmFilletGeom::TrimRailCurves`: trims each rail of geometry `g` (and its UV
    /// curves) to its end vertices: the rail's UV curve on the fillet surface becomes
    /// the iso-v line of the matching surface side, the start vertex is dropped onto
    /// the rail and the end vertex solved for; a rail whose end points coincide is
    /// trimmed at its single self-intersection (closed and degenerate rails are left
    /// alone). A cliff-rollover geometry goes to [`FilletBrep::trim_cliff_rails`].
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without fillet surface, rails, uses or rail curve;
    /// `SM_ERR` when the rail does not follow either v side of the surface, the start
    /// vertex does not drop, the start use is not `SM_OT_SAME` or the end vertex has
    /// no solution; those of the evaluations, solves and trims.
    pub fn trim_rail_curves(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solvers: &[FilletSolver],
        target: &Brep,
    ) -> Result<()> {
        self.trim_rail_curves_resolved(k, g, &|id, op| solver_of(solvers, id, op), target)
    }

    /// `TrimRailCurves` using the actual live solver of geometry `g`, without
    /// copying it or assuming its id is zero. The indexed-table entry is unchanged.
    ///
    /// # Errors
    /// The errors of [`Self::trim_rail_curves`]; [`SolidError::InvalidInput`] if
    /// the geometry names a solver other than `solver_id`.
    pub fn trim_rail_curves_with_solver(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solver_id: FilletSolverId,
        solver: &FilletSolver,
        target: &Brep,
    ) -> Result<()> {
        self.trim_rail_curves_resolved(
            k,
            g,
            &|id, op| {
                if id == solver_id {
                    Ok(solver)
                } else {
                    Err(SolidError::invalid_input(op, "unresolved geometry solver"))
                }
            },
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn trim_rail_curves_resolved<'s>(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        resolve: &impl Fn(FilletSolverId, &'static str) -> Result<&'s FilletSolver>,
        target: &Brep,
    ) -> Result<()> {
        // handle CliffRollover separately
        if self.geom(g)?.fillet_geom_type() == FilletGeomType::CliffRollover {
            self.trim_cliff_rails_resolved(k, g, resolve, target)?;
            return Ok(());
        }

        // check state
        let fillet_surface = self
            .geom(g)?
            .fillet_surface(None)?
            .map(exact_surface)
            .transpose()?
            .ok_or_else(|| broken_link(OP_TRIM, GEOM_NO_SURFACE))?;

        // locals: FilletSurface Natural domain and current tolerance
        let uv_domain = fillet_surface.natural_uv_domain_with_nurb(k)?;
        let sid = self
            .geom(g)?
            .fillet_solver()
            .ok_or_else(|| broken_link(OP_TRIM, GEOM_NO_SOLVER))?;
        let app_tol = resolve(sid, OP_TRIM)?.approx_tol_3d;
        // WR-664 (the fork's tangency-labs/smlib@7d79866): the target B-rep's zone
        // tolerance. The fork reads it as `SmTol::GetZoneTol3d(GetEdgeuse(0)->GetBrep())`;
        // the solver's edge uses live in `target`, so it is read from `target` directly
        // and a solver without edge uses trims as one with them.
        let zone_tol = crate::geom::tol::brep_zone_tol_3d(
            k,
            target,
            crate::geom::tol::SmallTopoType::NormalSize,
        );

        // for both rail curves
        for ii in 0..2 {
            let rail = self
                .geom(g)?
                .rail(ii)
                .ok_or_else(|| broken_link(OP_TRIM, GEOM_NO_RAIL))?;
            let (prim, mate) = self.p5_prim_mate(rail, OP_TRIM)?;
            let vu0 = self
                .brep()
                .edgeuse(prim)?
                .vertexuse
                .ok_or_else(|| broken_link(OP_TRIM, EU_NO_VERTEXUSE))?;
            let vu1 = self
                .brep()
                .edgeuse(mate)?
                .vertexuse
                .ok_or_else(|| broken_link(OP_TRIM, EU_NO_VERTEXUSE))?;
            let v0 = eu_vertex(self.brep(), prim, OP_TRIM)?;
            let v1 = eu_vertex(self.brep(), mate, OP_TRIM)?;

            // get rail->vertex->points
            let v0_processed = self.fillet_vertex(v0)?.is_processed();
            let v1_processed = self.fillet_vertex(v1)?.is_processed();
            let mut pnt0 = Point3::new(-1000.0, 9999.0, 2000.0);
            if v0_processed {
                pnt0 = self.vertex_point(v0)?;
            }
            let mut pnt1 = Point3::new(3456.0, 8901.0, 4521.0);
            if v1_processed {
                pnt1 = self.vertex_point(v1)?;
            }

            // get rail->Curve
            let rail_curve = match edge::curve(self.brep(), rail)? {
                Some(c) if is_b_spline(c) => c.clone(),
                _ => return Err(broken_link(OP_TRIM, RAIL_NOT_B_SPLINE)),
            };

            // init Trim interval = 3DCurve->NaturalInterval
            let mut trim_ivl = rail_curve.natural_interval();

            // Pick a point out in the middle.
            let param = trim_ivl.evaluate(0.34567);
            let curve_pnt = rail_curve.evaluate_point(k, param)?;
            let mut iso_v = uv_domain.min().y;
            let mut test_uv = Point2::new(param, iso_v);
            let mut surf_pnt = fillet_surface.evaluate_point(k, test_uv)?;
            if curve_pnt.distance(surf_pnt) > app_tol {
                // check the other edge of the fillet surface
                iso_v = uv_domain.max().y;
                test_uv.y = iso_v;
                surf_pnt = fillet_surface.evaluate_point(k, test_uv)?;
                if curve_pnt.distance(surf_pnt) > app_tol {
                    // Rail is not syncronizing with the parametrization of the fillet
                    // surface
                    return Err(defect(OP_TRIM, RAIL_NOT_ISO));
                }
            }

            // the other rail's side of the fillet surface
            let far_v = if iso_v == uv_domain.min().y {
                uv_domain.max().y
            } else {
                uv_domain.min().y
            };

            // clean out existing primaryEdgeuse->UVTrimCurve; create the filletSurface
            // UV-Min/Max Line for this rail->PrimaryEdgeuse->UVTrimCurve, from
            // (trim_ivl.min(), v) to (trim_ivl.max(), v), exact (#10850)
            self.set_edgeuse_uv_curve(prim, None, true, true)?;
            let uv_curve = iso_v_line(&trim_ivl, test_uv.y)?;

            // Save UV curve in rail->PrimaryEdgeuse->UVTrimCurve
            self.set_uv(prim, Some(uv_curve))?;

            // when the two trim points differ by more than tolerance
            let mut param1 = trim_ivl.min();
            let mut param2 = trim_ivl.max();
            if pnt0.distance(pnt1) > app_tol {
                // Not upstream (solidcraft#41697): the rail's two ends on the pass its edge runs
                // along, where the ends found by their points alone lie on two passes
                let mut one_pass: Option<[f64; 2]> = None;
                let mut end_found: Option<PlacesNear> = None;
                if v0_processed {
                    // drop V0->point to rail->Curve over sequence of ranges until we
                    // get a hit
                    let mut t = 0.0;
                    let mut success = false;
                    // the last attempt's error, if it returned one
                    let mut last_err = None;
                    let mut dropping_tol = app_tol;
                    let mut scale = 10.0;
                    while scale < 100.0 {
                        match rail_curve.drop_point(
                            k,
                            &trim_ivl,
                            pnt0,
                            None,
                            dropping_tol,
                            None,
                            SolverOperation::Minimize,
                        ) {
                            Ok(d) => {
                                success = d.success;
                                last_err = None;
                                if d.success {
                                    t = d.parameter;
                                }
                            }
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            // TrimRailCurve(): Suffered a SmCurve::DropPoint() failure
                            Err(e) => {
                                success = false;
                                last_err = Some(e);
                            }
                        }
                        if success {
                            break;
                        }
                        dropping_tol = app_tol * scale;
                        scale += 10.0;
                    }
                    if !success {
                        return Err(rail_end_not_dropped(OP_TRIM, last_err));
                    }

                    if v1_processed {
                        let found = all_places_near(k, &rail_curve, &trim_ivl, pnt1, app_tol)?;
                        one_pass = rail_ends_on_one_pass(
                            k,
                            &rail_curve,
                            &trim_ivl,
                            ([pnt0, pnt1], &found),
                            t,
                            || solver_edge_middle(k, resolve(sid, OP_TRIM)?, target),
                            app_tol,
                        )?;
                        end_found = Some(found);
                        if let Some([start, _]) = one_pass {
                            t = start;
                        }
                    }

                    // clean up dT value from 3.000000001 to 3.0
                    t = clean_up_noise(t);

                    // fork 7d79866: no end span shorter than the zone tolerance
                    let rail_tol = held_curve_zone_tol_3d(k, self.brep(), Some(rail))?;
                    let dropped = t;
                    t = snap_rail_end(
                        k,
                        &rail_curve,
                        rail_tol,
                        &trim_ivl,
                        zone_tol,
                        true,
                        t,
                        (&fillet_surface, far_v),
                        app_tol,
                    )?;

                    // set Vertexuse0->UVPoint on filletSurface
                    self.fillet_vertexuse_mut(vu0)?
                        .set_uv_point(Point2::new(t, iso_v));
                    if t != dropped {
                        self.end_curves_follow_rail_end(k, g, rail, v0, Point2::new(t, iso_v))?;
                    }

                    // save V0 to d3Curve dropPoint parameter
                    if self.brep().edgeuse(prim)?.orientation == OrientType::Same {
                        param1 = t;
                    } else {
                        return Err(defect(OP_TRIM, START_USE_AGAINST_RAIL));
                    }
                }

                // when V1 vertex is processed
                if v1_processed {
                    // find 3DCurve points close to V1
                    let sols = match end_found {
                        Some(found) => found,
                        None => all_places_near(k, &rail_curve, &trim_ivl, pnt1, app_tol)?,
                    };
                    param2 = match one_pass {
                        Some([_, end]) => end,
                        None => rail_end_beyond(&sols, param1)
                            .ok_or_else(|| defect(OP_TRIM, RAIL_END_NO_SOLUTION))?,
                    };

                    // fork 7d79866: no end span shorter than the zone tolerance
                    let mut from_start = Extent1d::default();
                    from_start.set_min_max(param1, trim_ivl.max())?;
                    let rail_tol = held_curve_zone_tol_3d(k, self.brep(), Some(rail))?;
                    let solved = param2;
                    param2 = snap_rail_end(
                        k,
                        &rail_curve,
                        rail_tol,
                        &from_start,
                        zone_tol,
                        false,
                        param2,
                        (&fillet_surface, far_v),
                        app_tol,
                    )?;

                    // set Vertexuse1->UVPoint on filletSurface
                    self.fillet_vertexuse_mut(vu1)?
                        .set_uv_point(Point2::new(param2, iso_v));
                    if param2 != solved {
                        self.end_curves_follow_rail_end(
                            k,
                            g,
                            rail,
                            v1,
                            Point2::new(param2, iso_v),
                        )?;
                    }
                }

                // (not upstream, solidcraft#25137) the corners at the rail's two ends cut it
                // back past each other: the end lies before the start along the rail, where
                // upstream's interval would be negative. Named, with how far they pass.
                if v0_processed && v1_processed && param2 < param1 {
                    let mut passed = Extent1d::default();
                    passed.set_min_max(param2, param1)?;
                    let overlap = rail_curve.length(k, &passed, EFF_ZERO)?;
                    return Err(SolidError::blend(
                        OP_TRIM,
                        BlendFailure::RailEndsCross { overlap },
                    ));
                }
                // clip the interval to drop points; fork 9b7cd48 passes this on (SER)
                trim_ivl.set_min_max(param1, param2)?;

                // Trim 3D curve and both UVTrimCurves (each may snap sIvl by tol to
                // existing knots)
                self.trim_rail_and_uv_curves(k, rail, prim, mate, &mut trim_ivl, iso_v)?;
            } else {
                // Rail could be either closed, degenerate or self-intersected
                // No further processing if closed or degenerate
                if rail_curve.is_closed(k, &trim_ivl, app_tol)?
                    || rail_curve.is_degenerate(k, EFF_ZERO, None)?
                {
                    continue;
                }

                // Check if rail self-intersect
                let opts = rail_solve_options(&rail_curve);
                let sols = rail_curve.global_curve_self_intersect(
                    k,
                    &trim_ivl,
                    app_tol * 10.0,
                    opts.handle,
                    opts.analytic_handle,
                )?;

                // when there is just 1 selfIntersection solution
                if sols.len() == 1 {
                    // get nonSelfIntersecting interval
                    let sol = sols
                        .get(0)
                        .ok_or_else(|| broken_link(OP_TRIM, SELF_INTERSECTION_GONE))?;
                    param1 = sol.start.parameters[0];
                    param2 = sol.start.parameters[1];
                    ignore_status(trim_ivl.set_min_max(param1, param1))?;
                    trim_ivl.add_value(param2);

                    // trim curve and UVTrimCurves to interval
                    self.trim_rail_and_uv_curves(k, rail, prim, mate, &mut trim_ivl, iso_v)?;
                }
                // else: more than 1 self intersection found on rail curve - case not
                // handled yet
            }
        }
        Ok(())
    }

    /// Not upstream (WR-664): the UV trim curves of geometry `g` on its fillet surface that
    /// end at the rail's end vertex `v` (its end curves and cross sections; none of its
    /// rails, `rail` among them) end at `uv`, the rail's end the near-knot snap moved. They
    /// were built before `TrimRailCurves` and end at the vertex; the drop of the vertex onto
    /// the rail finds that end to the solve's accuracy, and the snap then moves the rail's
    /// end along it by a rail length of about the zone tolerance (the snap's length test is
    /// accurate to 1 % of it). A curve left at the vertex opens the fillet
    /// face's loop at that corner by as much: the face builder closes a loop corner on
    /// whichever side it meets first (`sm_FixUVTrimCurves`), and a rail's UV curve is
    /// later dropped again from its trimmed 3D curve, so only a curve that ends where the
    /// rail does keeps the loop closed.
    ///
    /// # Errors
    /// [`SolidError::NotFound`] for a dangling id; `SM_ERR_NULL_POINTER` for an edge use
    /// without vertex use or vertex; those of the curve edit (a UV curve that is not a
    /// B-spline or line); cancellation.
    fn end_curves_follow_rail_end(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        rail: EdgeId,
        v: VertexId,
        uv: Point2,
    ) -> Result<()> {
        let geom = self.geom(g)?;
        let mut rails: Vec<EdgeId> = vec![rail];
        rails.extend([geom.rail(0), geom.rail(1)].into_iter().flatten());
        rails.extend(geom.other_rails1.iter().chain(&geom.other_rails2));
        let side = geom.side_eus.clone();
        let mut uses = side.clone();
        // (a side curve's pseudo edge use has no loop use, so no face: its UV curve is on the
        // fillet surface, where its end move is judged, #21226)
        let fillet_surface = geom.fillet_surface(None)?.map(exact_surface).transpose()?;
        for &eu in &geom.ref_eus {
            if !uses.contains(&eu) {
                uses.push(eu);
            }
        }
        for eu in uses {
            k.check_cancelled(OP_TRIM)?;
            let rec = self.brep().edgeuse(eu)?;
            let Some(e) = rec.edge.filter(|e| !rails.contains(e)) else {
                continue;
            };
            if rec.uv_trim_curve.is_none() {
                continue;
            }
            let same = rec.orientation == OrientType::Same;
            let start = eu_vertex(self.brep(), eu, OP_TRIM)?;
            let end = edge::other_vertex(self.brep(), e, Some(start))?;
            // the curve runs along the edge: the use's start is its first end when the use
            // is `SM_OT_SAME`
            let edit_start = match (start == v, end == Some(v)) {
                (true, false) => same,
                (false, true) => !same,
                // a closed edge at v, or one not at v
                _ => continue,
            };
            // (the move judged on the use's face's surface too, #21226)
            let surface = match crate::topology::face::p2::edgeuse_surface_copy(self.brep(), eu)? {
                Some(s) => Some(s),
                None if side.contains(&eu) => {
                    fillet_surface.as_ref().map(exact_surface).transpose()?
                }
                None => None,
            };
            let Some(curve) = self.brep_mut().edgeuse_mut(eu)?.uv_trim_curve.as_mut() else {
                continue;
            };
            crate::topology::face::p2::edit_uv_end_point(
                k,
                curve,
                uv,
                edit_start,
                surface.as_ref(),
            )?;
        }
        Ok(())
    }

    /// The trims at the end of `TrimRailCurves`: the rail's curve, then its mate's UV
    /// curve (the original face's, when it has one), then its primary use's UV curve,
    /// each with the (possibly snapped) interval. Each trim reads
    /// `SmTol::GetZoneTol3d(curve)` of the curve's holder ([`held_curve_zone_tol_3d`]).
    /// The primary use's UV curve is the iso-v line `v = iso_v` `TrimRailCurves` made; it
    /// is built again on the interval its trim kept ([`trim_iso_v_line`]).
    fn trim_rail_and_uv_curves(
        &mut self,
        k: &Kernel,
        rail: EdgeId,
        prim: EdgeuseId,
        mate: EdgeuseId,
        trim_ivl: &mut Extent1d,
        iso_v: f64,
    ) -> Result<()> {
        let rail_tol = held_curve_zone_tol_3d(k, self.brep(), Some(rail))?;
        let mate_edge = self.brep().edgeuse(mate)?.edge;
        let mate_tol = held_curve_zone_tol_3d(k, self.brep(), mate_edge)?;
        let prim_edge = self.brep().edgeuse(prim)?.edge;
        let prim_tol = held_curve_zone_tol_3d(k, self.brep(), prim_edge)?;
        self.brep_mut()
            .edge_mut(rail)?
            .curve
            .as_mut()
            .ok_or_else(|| broken_link(OP_TRIM, RAIL_NO_CURVE))?
            .trim_with_zone_tol(k, trim_ivl, TrimMode::Notify, rail_tol)?;
        if let Some(c) = self
            .brep_mut()
            .edgeuse_mut(mate)?
            .uv_trim_curve
            .as_mut()
            .filter(|c| is_b_spline(c))
        {
            c.trim_with_zone_tol(k, trim_ivl, TrimMode::Notify, mate_tol)?;
        }
        let prim_uv = self
            .brep_mut()
            .edgeuse_mut(prim)?
            .uv_trim_curve
            .as_mut()
            .ok_or_else(|| broken_link(OP_TRIM, PRIM_NO_UV))?;
        trim_iso_v_line(k, prim_uv, trim_ivl, prim_tol, iso_v)
    }

    /// `SmFilletGeom::TrimCliffRails`: the rails of a cliff-rollover geometry `g`: for
    /// each rail and its other rails, unprocessed cliff vertices are computed
    /// (`CalcCliffRailIntEdge`), a cliff rail becomes the intersection of the fillet
    /// surface with its side surface, and a plain rail a copy of the original rail
    /// curve (with the iso-v UV line and the base UV curve) trimmed to its vertices.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a geometry of another type, a rail that follows neither v side of
    /// the surface, a vertex that does not drop or solve, or reversed trim parameters;
    /// `SM_ERR_NULL_POINTER` for missing solver, surface, rails, uses, curves, faces;
    /// those of the evaluations, solves, copies and trims; [`SolidError::Unported`] for
    /// the intersection (`sm_SrfSrfIntersection`) and the cliff vertices' callees.
    pub fn trim_cliff_rails(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solvers: &[FilletSolver],
        target: &Brep,
    ) -> Result<()> {
        self.trim_cliff_rails_resolved(k, g, &|id, op| solver_of(solvers, id, op), target)
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn trim_cliff_rails_resolved<'s>(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        resolve: &impl Fn(FilletSolverId, &'static str) -> Result<&'s FilletSolver>,
        target: &Brep,
    ) -> Result<()> {
        if self.geom(g)?.fillet_geom_type() != FilletGeomType::CliffRollover {
            return Err(defect(OP_CLIFF, NOT_A_CLIFF_ROLLOVER));
        }
        let sid = self
            .geom(g)?
            .fillet_solver()
            .ok_or_else(|| broken_link(OP_CLIFF, GEOM_NO_SOLVER))?;
        let solver = resolve(sid, OP_CLIFF)?;
        let tolerance = solver.approx_tol_3d;
        let angle_tol = solver.ang_tol_rad;
        let fillet_surface = self
            .geom(g)?
            .fillet_surface(None)?
            .map(exact_surface)
            .transpose()?
            .ok_or_else(|| broken_link(OP_CLIFF, GEOM_NO_SURFACE))?;
        let fil_srf_domain = fillet_surface.natural_uv_domain_with_nurb(k)?;

        for rail_idx in 0..2 {
            let main_rail = self
                .geom(g)?
                .rail(rail_idx)
                .ok_or_else(|| broken_link(OP_CLIFF, GEOM_NO_RAIL))?;
            let (rail_eu, rail_mate_eu) = self.p5_prim_mate(main_rail, OP_CLIFF)?;
            let orig_rail_curve = edge::curve(self.brep(), main_rail)?
                .cloned()
                .ok_or_else(|| broken_link(OP_CLIFF, RAIL_NO_CURVE))?;
            let orig_rail_ivl = orig_rail_curve.natural_interval();
            let base_uv_trim_curve = self
                .brep()
                .edgeuse(rail_mate_eu)?
                .uv_trim_curve
                .clone()
                .filter(is_b_spline);

            self.set_edgeuse_uv_curve(rail_eu, None, true, true)?;
            self.set_edgeuse_uv_curve(rail_mate_eu, None, false, false)?;
            set_edge_curve(self.brep_mut(), main_rail, None)?;

            // build pFilletUVCurve = IsoLineTrimCurve for pRailEU
            let (fillet_uv_curve, iso_v) = {
                let t = orig_rail_ivl.evaluate(0.34567);
                let mut iso_v = fil_srf_domain.min().y;
                let mut test_uv = Point2::new(t, iso_v);
                let curve_pnt = orig_rail_curve.evaluate_point(k, t)?;
                let mut surf_pnt = fillet_surface.evaluate_point(k, test_uv)?;
                if curve_pnt.distance(surf_pnt) > tolerance {
                    iso_v = fil_srf_domain.max().y;
                    test_uv.y = iso_v;
                    surf_pnt = fillet_surface.evaluate_point(k, test_uv)?;
                    if curve_pnt.distance(surf_pnt) > tolerance {
                        return Err(defect(OP_CLIFF, RAIL_NOT_ISO));
                    }
                }
                // from (min, v) to (max, v) of the rail's interval, exact (#10850)
                (iso_v_line(&orig_rail_ivl, iso_v)?, iso_v)
            };

            let mut all_curves_this_rail = vec![main_rail];
            if rail_idx == 0 {
                all_curves_this_rail.extend_from_slice(&self.geom(g)?.other_rails1);
            } else {
                all_curves_this_rail.extend_from_slice(&self.geom(g)?.other_rails2);
            }

            for rail in all_curves_this_rail {
                let rail_type = self.fillet_edge(rail)?.fillet_edge_type();
                let prim = primary_edgeuse(self.brep(), rail)?
                    .ok_or_else(|| broken_link(OP_CLIFF, FE_NO_PRIMARY_EU))?;
                let (start_v, end_v) = self.edge_ends(rail, OP_CLIFF)?;
                let mate = eu1::mate(self.brep(), prim)?
                    .ok_or_else(|| broken_link(OP_CLIFF, EU_NO_MATE))?;

                for v in [start_v, end_v] {
                    let fv = self.fillet_vertex(v)?;
                    if !fv.is_processed()
                        && fv.fillet_vertex_type() == FilletVertexType::CliffRailXEdge
                    {
                        self.calc_cliff_rail_int_edge(k, v, target, &fillet_surface, tolerance)?;
                    }
                }

                let start_pnt = self.vertex_point(start_v)?;
                let end_pnt = self.vertex_point(end_v)?;

                if rail_type == FilletEdgeType::CliffRail {
                    let side_fg = if Some(start_v) == Some(eu_vertex(self.brep(), prim, OP_CLIFF)?)
                    {
                        self.eu_geom(prim)?
                    } else {
                        self.eu_geom(mate)?
                    };
                    let side_surface = if let Some(sg) = side_fg.filter(|&s| s != g) {
                        self.geom(sg)?
                            .fillet_surface(None)?
                            .map(exact_surface)
                            .transpose()?
                    } else {
                        let face = self
                            .fillet_edge(rail)?
                            .original_face()
                            .ok_or_else(|| broken_link(OP_CLIFF, FE_NO_ORIGINAL_FACE))?;
                        target
                            .face(face)?
                            .surface
                            .as_ref()
                            .map(exact_surface)
                            .transpose()?
                    }
                    .ok_or_else(|| broken_link(OP_CLIFF, CLIFF_SIDE_NO_SURFACE))?;

                    let mut dir = end_pnt - start_pnt;
                    let curves = srf_srf_intersection(
                        k,
                        self,
                        Some(start_v),
                        Some(end_v),
                        Some(&mut dir),
                        None,
                        &fillet_surface,
                        &side_surface,
                        tolerance,
                        angle_tol,
                        false,
                        None,
                    )?;
                    let curve = curves
                        .curve_3d
                        .ok_or_else(|| broken_link(OP_CLIFF, SSI_NO_CURVE))?;
                    let ivl = curve.natural_interval();
                    set_edge_curve(self.brep_mut(), rail, Some(curve))?;
                    edge::set_interval(self.brep_mut(), rail, &ivl)?;
                    self.set_uv(prim, curves.uv_curve1)?;
                    self.set_uv(mate, None)?;
                } else if rail_type == FilletEdgeType::Rail {
                    if start_v == end_v {
                        set_edge_curve(self.brep_mut(), rail, Some(orig_rail_curve.clone()))?;
                        self.set_uv(prim, Some(fillet_uv_curve.clone()))?;
                        self.set_uv(mate, base_uv_trim_curve.clone())?;
                        continue;
                    }

                    let mut trim_ivl = orig_rail_ivl;
                    let mut param1 = trim_ivl.min();
                    let mut param2 = trim_ivl.max();
                    let tol = solver.approx_tol_3d;

                    if self.fillet_vertex(start_v)?.is_processed() {
                        // the parameter, or the drop's error (`None`: it found no point)
                        let drop = |dist_tol: f64| -> Result<core::result::Result<f64, Option<SolidError>>> {
                            match orig_rail_curve.drop_point(
                                k,
                                &trim_ivl,
                                start_pnt,
                                None,
                                dist_tol,
                                None,
                                SolverOperation::Minimize,
                            ) {
                                Ok(d) if d.success => Ok(Ok(d.parameter)),
                                Ok(_) => Ok(Err(None)),
                                Err(e) if e.is_unported_or_cancelled() => Err(e),
                                Err(e) => Ok(Err(Some(e))),
                            }
                        };
                        param1 = match drop(tol)? {
                            Ok(t) => t,
                            Err(_) => drop(10.0 * tol)?
                                .map_err(|last_err| rail_end_not_dropped(OP_CLIFF, last_err))?,
                        };
                    }

                    if self.fillet_vertex(end_v)?.is_processed() {
                        let opts = rail_solve_options(&orig_rail_curve);
                        let sols = orig_rail_curve.global_point_solve(
                            k,
                            &trim_ivl,
                            SolverOperation::Minimize,
                            end_pnt,
                            tol,
                            SolutionRequested::All,
                            &opts,
                        )?;
                        let first = sols
                            .get(0)
                            .ok_or_else(|| defect(OP_CLIFF, RAIL_END_NO_SOLUTION))?;
                        param2 = first.start.parameters[0];
                        let mut best = first.start.solution_value;
                        for s in sols.as_slice().iter().skip(1) {
                            if s.start.parameters[0] > param1
                                && s.start.solution_value < best + EFF_ZERO
                            {
                                param2 = s.start.parameters[0];
                                best = s.start.solution_value;
                            }
                        }
                    }

                    if param1 > param2 {
                        // the rail's vertices run against its curve: no reversed trim
                        return Err(SolidError::blend(
                            OP_CLIFF,
                            BlendFailure::CliffRailEndsReversed {
                                start: param1,
                                end: param2,
                            },
                        ));
                    }
                    // fork 9b7cd48 passes this on (SER)
                    trim_ivl.set_min_max(param1, param2)?;
                    let mut copy_curve = orig_rail_curve.copy(k)?;
                    copy_curve.trim(k, &mut trim_ivl, TrimMode::Notify)?;
                    set_edge_curve(self.brep_mut(), rail, Some(copy_curve))?;
                    edge::set_interval(self.brep_mut(), rail, &trim_ivl)?;

                    let mut copy_fillet_uv = fillet_uv_curve.copy(k)?;
                    let zone_tol = crate::geom::tol::zone_tol_3d(
                        k,
                        crate::geom::tol::SmallTopoType::NormalSize,
                    );
                    trim_iso_v_line(k, &mut copy_fillet_uv, &mut trim_ivl, zone_tol, iso_v)?;
                    self.set_uv(prim, Some(copy_fillet_uv))?;
                    if let Some(base) = &base_uv_trim_curve {
                        let mut copy_base = base.copy(k)?;
                        copy_base.trim(k, &mut trim_ivl, TrimMode::Notify)?;
                        self.set_uv(mate, Some(copy_base))?;
                    }
                }
            }
        }
        Ok(())
    }

    /// `SmFilletGeom::UpdateSplitFace(pOrigFace, pNewFace)`: updates the split faces
    /// of every rail, other rail and side edge of geometry `g`
    /// (`SmFilletEdge::UpdateSplitFace`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a missing rail (upstream calls through `NULL`); those of
    /// `SmFilletEdge::UpdateSplitFace` (`blend.fillet_geom_p2`, wired; its status is
    /// ignored upstream, so only [`SolidError::Unported`] propagates). `target` and
    /// `corners` are those of [`FilletBrep::update_edge_split_face`].
    pub fn update_geom_split_face(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        orig_face: Option<FaceId>,
        new_face: Option<FaceId>,
        target: &mut Brep,
        corners: &[FilletCorner],
    ) -> Result<()> {
        self.update_geom_split_face_apart_from(
            k,
            g,
            orig_face,
            new_face,
            target,
            corners,
            SplitHints::default(),
        )
    }

    /// [`Self::update_geom_split_face`] with a proved box holding the split-off face: a
    /// rail apart from it stays on its original face without classifying a point (a
    /// saving only, #2811; [`FilletBrep::should_swap_faces`]).
    pub(crate) fn update_geom_split_face_apart_from(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        orig_face: Option<FaceId>,
        new_face: Option<FaceId>,
        target: &mut Brep,
        corners: &[FilletCorner],
        split: SplitHints<'_>,
    ) -> Result<()> {
        // For both rails:
        for ii in 0..2 {
            // Collect all extra rails for this rail.
            let geom = self.geom(g)?;
            let mut all_rails = vec![geom
                .rail(ii)
                .ok_or_else(|| broken_link(OP_SPLIT, GEOM_NO_RAIL))?];
            all_rails.extend_from_slice(if ii == 0 {
                &geom.other_rails1
            } else {
                &geom.other_rails2
            });
            for rail in all_rails {
                fillet_edge_update_split_face(
                    self, k, rail, orig_face, new_face, target, corners, split,
                )?;
            }
        }

        // Also SideEUs.
        for feu in self.geom(g)?.side_eus.clone() {
            if let Some(fe) = self.brep().edgeuse(feu)?.edge {
                if self.fillet_edge(fe).is_ok() {
                    fillet_edge_update_split_face(
                        self, k, fe, orig_face, new_face, target, corners, split,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// The target of [`FilletBrep::calc_cross_section_with_lookup`]: read-only, or at hand
/// mutably so that a face's trimmed surface cache can be made.
enum CrossSectionTarget<'a> {
    Shared(&'a Brep),
    Live(&'a mut Brep),
}

impl CrossSectionTarget<'_> {
    fn brep(&self) -> &Brep {
        match self {
            Self::Shared(b) => b,
            Self::Live(b) => b,
        }
    }
}

/// Whether `surface`, within its natural domain, holds each of `points` within `tol`.
///
/// # Errors
/// Those of the drops but a drop that finds no foot (which does not hold).
fn holds(k: &Kernel, surface: &Surface, points: &[Point3], tol: f64) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for &p in points {
        let dropped = match surface.drop_point::<crate::surface::surface::p4::NoObject>(
            k,
            p,
            &domain,
            &crate::surface::surface::p5::DropPointOptions::default(),
        ) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        if !dropped.success || dropped.gap > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The surface upstream's pointer (`GetFilletSurface()`, `pFace->GetSurface()`, an
/// extended surface) stands for, as a copy: the knots exactly as they are (the copy
/// constructor's `sm_FixupKnotVector` can move near-coincident knots) and the owner
/// kept, as the pointer has it (a face-owned copy's solves classify on its face where
/// upstream's do).
fn exact_surface(s: &Surface) -> Result<Surface> {
    s.clone_for_evaluation()
}

/// `DropVectors(uv, TRUE, TRUE, 1, &direction, &uv_dir)`.
fn drop_vector(k: &Kernel, surface: &Surface, uv: Point2, direction: Vec3) -> Result<Vec2> {
    let dropped = drop_vectors_at(k, surface, uv, Side::Left, Side::Left, &[direction])?;
    dropped
        .first()
        .copied()
        .ok_or_else(|| broken_link(OP_END, NO_DROPPED_VECTOR))
}

/// `(void*)pFace->GetSurface()` as an intersection point's user pointer (`None` for a
/// face without surface).
fn user_surface(
    target: &Brep,
    face: FaceId,
) -> Result<Option<crate::intersect::surface_intersector::p1::UserSurface>> {
    Ok(target
        .face(face)?
        .surface
        .clone()
        .map(|s| crate::intersect::surface_intersector::p1::UserSurface(std::sync::Arc::new(s))))
}

/// The middle of the edge `solver` rounds, over its interval in `target`: `None` for a solver
/// without an edge use, or an edge without a curve.
///
/// # Errors
/// Those of the topology lookups and the evaluation.
fn solver_edge_middle(k: &Kernel, solver: &FilletSolver, target: &Brep) -> Result<Option<Point3>> {
    let Some(eu) = solver.edgeuses.iter().flatten().next() else {
        return Ok(None);
    };
    let Some(e) = eu1::edge(target, *eu)? else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, e)?;
    Ok(Some(curve.evaluate_point(k, ivl.evaluate(0.5))?))
}

/// `TrimRailCurves`' choice among the end vertex's solutions `sols` on a rail whose start is at
/// `start`: the first, or the nearest of the later ones beyond `start` that is no farther than
/// it. `None` where there is no solution.
fn rail_end_beyond<O>(sols: &SolutionArray<O>, start: f64) -> Option<f64>
where
    O: SolutionObject,
{
    let (first, later) = sols.as_slice().split_first()?;
    let mut end = first.start.parameters[0];
    let mut best = first.start.solution_value;
    for s in later {
        // Check only those beyond dParam1
        if s.start.parameters[0] > start && s.start.solution_value <= best {
            end = s.start.parameters[0];
            best = s.start.solution_value;
        }
    }
    Some(end)
}

/// Not upstream (solidcraft#41697): the parameters on `rail` of its two ends (`ends`, start then
/// end, and the end's places [`all_places_near`] it), where the end found by its point alone
/// ([`rail_end_beyond`]) lies before the start found so (`start`).
///
/// A rail is built on past both ends of its edge, and along the edge of a face that closes on
/// itself it runs round again. Where the face closes in a sharp corner the round ends at that
/// corner, and its rail passes the end's point twice, a whole turn apart and equally near: which
/// of the two a search by the point alone returns is its rounding's, so it changed with the
/// part's place. The section the edge rounds is the one that runs beside the edge: the nearest
/// point to the edge's middle (`middle`), over the whole rail, lies inside it. Two corners that
/// truly cut the rail back past each other leave no such section, since the way round between
/// them does not pass the edge.
///
/// `None` where the ends are in order as found, and where no pair of the ends' places holds the
/// middle's nearest point: the caller goes on as it did.
///
/// # Errors
/// Those of the point solves, the evaluations and `middle`.
fn rail_ends_on_one_pass(
    k: &Kernel,
    rail: &Curve,
    ivl: &Extent1d,
    (ends, ends_found): ([Point3; 2], &PlacesNear),
    start: f64,
    middle: impl FnOnce() -> Result<Option<Point3>>,
    app_tol: f64,
) -> Result<Option<[f64; 2]>> {
    // the places of `solved` where the rail passes `p`
    let places = |solved: &SolutionArray<_>, p: Point3| -> Result<Vec<f64>> {
        let mut at = Vec::new();
        for s in solved.as_slice() {
            let t = s.start.parameters[0];
            if rail.evaluate_point(k, t)?.distance(p) <= app_tol {
                at.push(t);
            }
        }
        Ok(at)
    };
    let [start_pnt, end_pnt] = ends;
    // (written to go on only for an end before the start: a NaN keeps the ends as found)
    if !rail_end_beyond(ends_found, start).is_some_and(|end| end < start) {
        return Ok(None);
    }
    let to = places(ends_found, end_pnt)?;
    let from = places(
        &all_places_near(k, rail, ivl, start_pnt, app_tol)?,
        start_pnt,
    )?;
    if from.len() < 2 && to.len() < 2 {
        return Ok(None);
    }
    let Some(middle) = middle()? else {
        return Ok(None);
    };
    let nearest = |over: &Extent1d| {
        rail.drop_point(
            k,
            over,
            middle,
            None,
            app_tol,
            None,
            SolverOperation::Minimize,
        )
    };
    let beside = nearest(ivl)?;
    if !beside.success {
        return Ok(None);
    }
    let mut found: Option<[f64; 2]> = None;
    for &a in &from {
        for &b in to.iter().filter(|&&b| b > a) {
            let over = Extent1d::from_min_max(a, b);
            let foot = nearest(&over)?;
            let at = rail.evaluate_point(k, foot.parameter)?;
            let holds = foot.success
                && foot.distance <= beside.distance + app_tol
                && at.distance(start_pnt) > app_tol
                && at.distance(end_pnt) > app_tol;
            if holds && found.is_none_or(|[from, to]| b - a < to - from) {
                found = Some([a, b]);
            }
        }
    }
    Ok(found)
}

/// Not upstream (#32353): where a rail of the fillet surface `across.0` ends for a vertex found
/// at `param`, the surface's section there running to the other rail at `v = across.1`:
/// [`snap_rail_end_to_knot`]'s answer, unless the section would end more than the zone tolerance
/// from its place on the other rail. A rail 2e-5 off the axis its section turns about, beside
/// one 4000 off it, moves the other end 2e8 times as far as its own. Then:
///
/// - an end within its point's rounding (`EFF_ZERO * (1 + |point|)`) of the rail's own end is
///   that end;
/// - a knot is not taken: one within the zone tolerance along the short rail can be 11 degrees
///   round the axis.
///
/// Where the other rail is itself no wider than the part resolves (two approximation tolerances
/// `app_tol`, as [`crate::blend::fillet_exact::rail_below_resolution`] reads it), its ends are
/// one place to the part, and the knot is taken.
///
/// An end that takes no such knot goes to one the rail turns a corner at within `app_tol`
/// ([`snap_rail_end_to_corner`], #18859), where the section's other end moves no farther.
///
/// # Errors
///
/// Those of the evaluations, of [`snap_rail_end_to_knot`] and of [`snap_rail_end_to_corner`].
#[allow(clippy::too_many_arguments)]
fn snap_rail_end(
    k: &Kernel,
    rail: &Curve,
    rail_tol: f64,
    trim_ivl: &Extent1d,
    zone_tol: f64,
    start: bool,
    param: f64,
    across: (&Surface, f64),
    app_tol: f64,
) -> Result<f64> {
    let (surface, far_v) = across;
    let far_move = |u: f64| -> Result<f64> {
        let far = |u: f64| surface.evaluate_point(k, Point2::new(u, far_v));
        Ok(far(param)?.distance(far(u)?))
    };
    let whole = rail.natural_interval();
    let own_end = if start { whole.min() } else { whole.max() };
    let end_pnt = rail.evaluate_point(k, own_end)?;
    let gap = rail.evaluate_point(k, param)?.distance(end_pnt);
    if gap <= EFF_ZERO * (1.0 + end_pnt.max_dimension()) && far_move(own_end)? > zone_tol {
        return Ok(own_end);
    }
    let knot = snap_rail_end_to_knot(k, rail, rail_tol, trim_ivl, zone_tol, start, param)?;
    if knot == param {
        let corner = snap_rail_end_to_corner(k, rail, trim_ivl, app_tol, start, param)?;
        if corner != param && far_move(corner)? <= app_tol {
            return Ok(corner);
        }
    }
    // (written to refuse only a move past the tolerance: a NaN keeps the knot)
    if knot != param && far_move(knot)? > zone_tol {
        let width = far_move(whole.min())?.max(far_move(whole.max())?);
        if width > 2.0 * app_tol {
            return Ok(param);
        }
    }
    Ok(knot)
}

/// `SmTol::GetZoneTol3d(pCurve)` for a curve held by an edge, or by an edge use (a UV
/// trim curve, whose `SmCurve::GetEdge` is the edge use's owning edge): that edge's
/// tolerance (`SmEdge::GetTolerance`, zero on a fillet B-rep's rails); the system zone
/// tolerance when there is no edge. `SmBSplineCurve::Trim` maps it to parameter space
/// to find degenerate end spans to remove.
/// The fork's `sm_SnapRailEndToKnot` (tangency-labs/smlib@7d79866, WR-664), not
/// upstream: where a rail is trimmed
/// at an end vertex, the parameter `param` found for the vertex, or the farthest of the
/// rail's knots inside `trim_ivl` past it (above it for the trim's start, below it for its
/// end) that the rail reaches from `param` within `zone_tol`. A trim at `param` would leave
/// an end span shorter than the zone tolerance with coincident control points: an internal
/// point singularity of the rail and of the face curves trimmed with it. The fork takes the
/// nearest such knot only; where a second one lies within the zone tolerance (two knots
/// 2^-20 apart on `sphere_diff_3cylinders`' rails), that left the span between them as the
/// end span (#19075). A knot past the zone tolerance from `param` can still lie closer
/// than it to the one taken: the end moves at most `zone_tol` along the rail, as in the
/// fork. `rail_tol` is the rail edge's zone tolerance, read by the length
/// (`SmTol::GetZoneTol3d` of the curve).
///
/// # Errors
///
/// Those of the rail's knots (`GetKnots`), its points, the interval and the length, and
/// a cancellation.
#[allow(clippy::too_many_arguments)]
fn snap_rail_end_to_knot(
    k: &Kernel,
    rail: &Curve,
    rail_tol: f64,
    trim_ivl: &Extent1d,
    zone_tol: f64,
    start: bool,
    param: f64,
) -> Result<f64> {
    let (knots, _) = rail.knots(k, None)?;
    // the rail's knots inside the trim past param, nearest first
    let mut inward: Vec<f64> = knots
        .iter()
        .copied()
        .filter(|&kn| {
            if start {
                kn > param && kn < trim_ivl.max()
            } else {
                kn < param && kn > trim_ivl.min()
            }
        })
        .collect();
    inward.sort_by(|a, b| (a - param).abs().total_cmp(&(b - param).abs()));
    inward.dedup();
    if inward.is_empty() {
        return Ok(param);
    }
    // (not the fork's, #19075) the farthest of them the rail reaches from param within the
    // zone tolerance: a knot within it of the one the fork takes would leave the span
    // between the two, shorter than the zone tolerance, as the rail's end span. Every
    // length is measured from param, so the end moves no farther than the fork's bound;
    // the length grows with the distance from param, so the first knot past the tolerance
    // ends the walk. The chord is never longer than the rail between its ends, so a chord
    // past the tolerance ends it without the length.
    let start_pnt = rail.evaluate_point(k, param)?;
    let mut snapped = param;
    for kn in inward {
        k.check_cancelled(OP_TRIM)?;
        // (written to accept: a NaN chord goes on to the length)
        let chord_past = start_pnt.distance(rail.evaluate_point(k, kn)?) > zone_tol;
        if chord_past {
            break;
        }
        let mut between = Extent1d::default();
        // smos_Min / smos_Max
        let (lo, hi) = if param < kn { (param, kn) } else { (kn, param) };
        between.set_min_max(lo, hi)?;
        let length = rail.length_with_zone_tol(k, &between, 0.01 * zone_tol, Some(rail_tol))?;
        // (written to accept: a NaN length takes no knot)
        let within = length <= zone_tol;
        if !within {
            break;
        }
        snapped = kn;
    }
    Ok(snapped)
}

/// Not upstream (#18859): where a rail is trimmed at an end vertex found at `param`, the
/// farthest of the rail's knots past it (as [`snap_rail_end_to_knot`] looks for them) that
/// lies within `app_tol` and turns the rail there by more than the validity check admits
/// ([`crate::nurbs::b_spline_curve::p3::COSINE_TOL`]); else `param`.
///
/// Two rounds that meet at an edge of a wall end there where their rails cross. Where the wall
/// is not quite the same on both sides (points given to four decimals), a rail runs a hair past
/// the wall's edge first, onto the wall's extension, and turns at the edge. Trimmed at the
/// crossing it keeps that hair as its end span, and a body with such an edge is refused. The
/// crossing itself is placed to `app_tol` only, so the rail may as well end at the wall's edge.
///
/// # Errors
///
/// Those of the rail's knots and evaluations, and a cancellation.
fn snap_rail_end_to_corner(
    k: &Kernel,
    rail: &Curve,
    trim_ivl: &Extent1d,
    app_tol: f64,
    start: bool,
    param: f64,
) -> Result<f64> {
    use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
    let (knots, _) = rail.knots(k, None)?;
    let end = rail.evaluate_point(k, param)?;
    let past = |kn: f64| {
        if start {
            kn > param && kn < trim_ivl.max()
        } else {
            kn < param && kn > trim_ivl.min()
        }
    };
    let mut snapped = param;
    for kn in knots.into_iter().filter(|&kn| past(kn)) {
        k.check_cancelled(OP_TRIM)?;
        // (written to refuse: a NaN takes no knot)
        let within = end.distance(rail.evaluate_point(k, kn)?) <= app_tol;
        if !within || (kn - param).abs() <= (snapped - param).abs() {
            continue;
        }
        let side = |from_left: bool| -> Result<Option<Vec3>> {
            let at = rail.evaluate(k, kn, 1, from_left, true)?;
            Ok(at.get(1).and_then(|d| d.unitize().ok()))
        };
        if let (Some(before), Some(after)) = (side(true)?, side(false)?) {
            if before.dot(after) < COSINE_TOL {
                snapped = kn;
            }
        }
    }
    Ok(snapped)
}

pub(super) fn held_curve_zone_tol_3d(k: &Kernel, b: &Brep, holder: Option<EdgeId>) -> Result<f64> {
    Ok(match holder {
        Some(e) => edge::tolerance(b, e)?,
        None => crate::geom::tol::zone_tol_3d(k, crate::geom::tol::SmallTopoType::NormalSize),
    })
}

/// Not upstream (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): the face a solver's rail `rail` rolls on when
/// its offset surface is owned by another face than its edge use's (a whole rail rolled over a
/// smooth far edge before the trace, [`crate::blend::fillet_tangent_rollover`]), else `None`.
/// Only that construction gives an offset surface another face before the rails are made: the
/// rollover recovery re-homes a rail itself, and a rim support keeps its face.
fn rolled_face(solver: &FilletSolver, rail: usize) -> Result<Option<FaceId>> {
    let Some(slot) = solver.surface(rail)? else {
        return Ok(None);
    };
    let crate::blend::fillet_custom_solver::SurfaceId::Face(face) = slot.surface.base_id else {
        return Ok(None);
    };
    Ok(solver
        .rolled_faces
        .get(rail)
        .copied()
        .flatten()
        .filter(|f| *f == face))
}

// Why each step that fails here is the kernel's fault (`BlendFailure::Defect`).

/// Why the round's definition has no point at a section ([`definition_section_in_plane`]).
const NO_DEFINITION_POINT: &str = "the round's definition evaluated at a section returned no \
     point, though it returns one row per order asked, the point first";
/// Why an edge use has no vertex use.
const EU_NO_VERTEXUSE: &str = "an edge use has no vertex use, though the kernel makes every \
     edge use with its vertex use";
/// Why a vertex use has no vertex.
const VU_NO_VERTEX: &str = "a vertex use has no vertex, though the kernel inserts every vertex \
     use into its vertex";
/// Why a fillet geometry has no solver.
const GEOM_NO_SOLVER: &str = "the fillet geometry has no solver, though every geometry is made \
     by its solver and keeps it";
/// Why a fillet edge has no primary edge use.
const FE_NO_PRIMARY_EU: &str = "a fillet edge has no primary edge use, though the kernel makes \
     every fillet edge with its edge uses";
/// Why an edge use has no mate.
const EU_NO_MATE: &str = "an edge use of a fillet edge has no mate, though the kernel makes the \
     edge uses of a fillet edge in mated pairs";
/// Why a fillet edge has no vertex.
const FE_NO_VERTEX: &str = "a fillet edge has no vertex at an end, though the kernel builds \
     every fillet edge between two fillet vertices";
/// Why a bevel's split end is not on its support face.
const SPLIT_END_OFF_FACE: &str = "the bevel's split end is not classified to a support face, \
     though the corner places each split end on the support its remaining rail rolls on";
/// Why an original face has no surface.
const SUPPORT_NO_SURFACE: &str = "the original face has no surface, though the solver traced \
     the fillet's rail on that face's surface";
/// Why more than one rail ends at a split end.
const SPLIT_END_RAILS: &str = "more than one rail ends at the bevel's split end, though a split \
     end lies on its one remaining rail";
/// Why no rail ends at a split end.
const SPLIT_END_NO_RAIL: &str = "no rail ends at the bevel's split end, though a split end lies \
     on its remaining rail";
/// Why an edge use has no fillet geometry.
const EU_NO_GEOM: &str = "an edge use has no fillet geometry, though the solver or corner that \
     made it assigns the geometry it lies on";
/// Why a split end's rail is of neither fillet.
const SPLIT_END_OTHER_GEOM: &str = "the split end's rail belongs to neither fillet geometry of \
     the fillet/fillet edge, though it bounds one of the two fillets that edge joins";
/// Why a rail has no curve.
const RAIL_NO_CURVE: &str = "a rail has no curve, though the solver gives every rail its curve \
     before the edges between rails are calculated";
/// Why an intersection gave no curve.
const SSI_NO_CURVE: &str = "the surfaces' intersection succeeded but gave no curve of a \
     B-spline class, though its intersectors build their curves as B-splines, lines or conics \
     and it fails rather than return a curve of another kind";
/// Why a fillet vertex has no corner.
const VERTEX_NO_CORNER: &str = "the fillet vertex has no corner, though the executive makes \
     these vertices at a corner and records it on them";
/// Why no fillet/fillet edge ends at the vertex.
const NO_FXF_EDGE: &str = "no fillet/fillet edge ends at the corner's fillet/fillet vertex, \
     though the corner makes the vertex as that edge's end";
/// Why the other end of a fillet/fillet edge is not processed.
const OTHER_END_NOT_PROCESSED: &str = "the other end of the fillet/fillet edge is not \
     processed yet, though the corner calculates this end only once the other end is placed";
/// Why a corner has no vertex.
const CORNER_NO_VERTEX: &str = "the corner has no vertex of the body, though every corner is \
     built at a vertex of the body";
/// Why a fillet/fillet edge has no curve.
const FXF_NO_CURVE: &str = "the fillet/fillet edge has no curve, though it either had one or \
     was just given the intersection's";
/// Why a fillet/fillet edge use has no UV curve to reverse.
const FXF_NO_UV: &str = "an edge use of the fillet/fillet edge has no UV curve to reverse, \
     though the edge's UV curves on the two fillet surfaces were set with its curve";
/// Why a fillet geometry has no fillet surface.
const GEOM_NO_SURFACE: &str = "the fillet geometry has no fillet surface, though the solver \
     gives every geometry its surface before its edges are calculated";
/// Why a fillet edge has no original face.
pub(crate) const FE_NO_ORIGINAL_FACE: &str =
    "the fillet edge has no original face, though the kernel \
     sets one on every fillet edge it makes on a face of the body";
/// Why the UV curve creation gave no curve.
const SECTION_NO_CURVE: &str = "the cross section's UV curve creation succeeded with neither a \
     3D nor a UV curve, though it joins the two vertices by a UV curve";
/// Why a closed cross section has no second UV curve.
const CLOSED_NO_SECOND_UV: &str = "the cross section on a closed fillet surface has no second \
     UV curve, though the UV curve creation makes one at each of the surface's closing edges";
/// Why a closed cross section has no geometry.
const CLOSED_NO_GEOM: &str = "the cross section of a closed join has no fillet geometry, though \
     a closed join's cross section lies on its own fillet surface";
/// Why an edge's end vertices are not processed.
const ENDS_NOT_PROCESSED: &str = "an end vertex of the fillet edge is not processed yet, though \
     the corner calculates its edges only after placing both their vertices";
/// Why a corner's edge has no corner.
const NO_CORNER: &str = "the fillet edge's curve was asked for without its corner, though the \
     corners calculate these edges, each passing itself";
/// Why both ends of a side edge are tangent ends.
const TWO_TANGENT_ENDS: &str = "both ends of the side edge are tangent ends, though a corner \
     marks as tangent only the end where its rail crosses the tangent seam";
/// Why a G^n geometry has no centre line.
const NO_CENTRE_LINE: &str = "the G^n fillet geometry has no centre line, though the solver \
     builds it with the fillet surface";
/// Why a solver has no surface for a rail.
const SOLVER_NO_SURFACE: &str = "the solver has no surface for a rail, though it traced each \
     rail on its own support's surface";
/// Why a geometry has no rail.
const GEOM_NO_RAIL: &str = "the fillet geometry has no rail at an index below two, though the \
     solver gives every geometry its two rails";
/// Why a rail has no UV curve on its face.
const RAIL_NO_UV: &str = "the rail has no UV curve on its original face, though the solver \
     traced it on that face";
/// Why the end face has no surface.
const END_FACE_NO_SURFACE: &str = "the face the end rib is cut on has no surface, though the \
     rail ends on that face of the body, whose surface the solver traced it on";
/// Why an extended edge has no original edge.
const FE_NO_ORIGINAL_EDGE: &str = "the fillet edge has no original edge, though the kernel sets \
     one on every fillet edge it makes along an edge of the body";
/// Why the corner names no end face.
const NO_EXTENDED_END_FACE: &str = "the corner names no end face, though past a tangent side \
     edge its topology picks the end face this edge bounds and extends it";
/// Why a face of the extended edge has no surface.
const EXTENDED_FACE_NO_SURFACE: &str = "a face of the extended edge has no surface, though the \
     edge's curve was made where its faces' surfaces meet";
/// Why a turned-back cap edge does not end at the foot edge's vertex.
const TURNED_BACK_OFF_N: &str = "neither end of the turned-back cap edge is on the foot edge's \
     vertex, though the corner makes the cap edge with an end there";
/// Source of errors constructing and trimming a tangent seam.
const OP_SEAM: &str = "blend::fillet_geom::p5::FilletBrep::calc_edge_on_tangent_seam";
/// Why the tangent seam has no curve.
const SEAM_NO_CURVE: &str = "the tangent seam has no curve, though the corner found it tangent \
     by evaluating its curve at the vertex";
/// Why the extended seam curve has no B-spline.
const EXTENDED_NOT_B_SPLINE: &str = "the extended seam curve has no B-spline, though the seam's \
     kind is of a B-spline class and its extension is a B-spline";
/// Why the seam curve's extension is not there.
const NO_EXTENSION: &str = "the extension of the seam curve by a positive distance returned no \
     curve, though a B-spline curve extends by any distance";
/// Why an end of the cap edge is off the seam.
const SEAM_END_OFF: &str = "an end of the cap edge does not drop onto the tangent seam within \
     the larger of the seam's and the corner's tolerances, though the corner placed both ends \
     on the seam (the tangent end where its rail crosses it, the other at its vertex)";
/// Why a fillet edge is asked for without a vertex.
const NO_EDGE_VERTEX: &str = "a fillet edge was asked for without a vertex at an end, though \
     every caller makes it between two fillet vertices it holds";
/// Why the copied geometry's solver has no executive.
const SOLVER_NO_EXECUTIVE: &str = "the copied geometry's solver has no executive, though the \
     executive copies only the geometries of its own solvers";
/// Why a rail edge use is asked for without its vertex.
const NO_RAIL_VERTEX: &str = "a rail edge use was asked for without its fillet vertex, though \
     every caller makes it at a fillet vertex it holds";
/// Why a solver has no edge use.
pub(crate) const SOLVER_NO_EU: &str =
    "the solver has no edge use on the rail's side, though a solver is \
     built on the two edge uses its rails roll along";
/// Why a rail's edge use has no face.
const RAIL_EU_NO_FACE: &str = "the solver's edge use has no face and its rail rolled on none, \
     though the solver's edge uses are uses of the body's faces its rails roll on";
/// Why the solver's edge use has no mate.
const SOLVER_EU_NO_MATE: &str = "the solver's edge use has no mate, though the edge its rails \
     roll along is a manifold edge of the body, whose uses are mated";
/// Why a rail has no B-spline curve.
const RAIL_NOT_B_SPLINE: &str = "the rail has no curve of a B-spline class, though the solver \
     builds every rail's curve as a B-spline";
/// Why a rail runs along neither iso line.
const RAIL_NOT_ISO: &str = "the rail runs along neither v iso line of its fillet surface, \
     though the solver builds the fillet surface with its two rails at the ends of its v \
     domain";
/// Why an end vertex does not drop onto its rail.
const RAIL_END_NO_DROP: &str = "the drop of a processed end vertex onto its rail found no point \
     within the widened tolerances tried, though the kernel placed that vertex on that rail";
/// Why a rail's primary use runs against its curve.
const START_USE_AGAINST_RAIL: &str = "the rail's primary edge use runs against its curve, \
     though the kernel puts a rail's use that runs with its curve first, as its primary use";
/// Why an end vertex has no solution on its rail.
const RAIL_END_NO_SOLUTION: &str = "the point solve of a processed end vertex on its rail found \
     no solution, though the kernel placed that vertex on that rail";
/// Why the rail's one self-intersection is not there.
const SELF_INTERSECTION_GONE: &str = "the rail's self-intersection is not there, though exactly \
     one was found";
/// Why the rail's primary use has no UV curve.
const PRIM_NO_UV: &str = "the rail's primary use has no UV curve, though it was just given its \
     iso line on the fillet surface";
/// Why a cliff trim was asked for on another geometry.
const NOT_A_CLIFF_ROLLOVER: &str = "the cliff rails were asked to be trimmed on a geometry that \
     is not a cliff rollover, though the rail trim sends only those here";
/// Why a cliff rail's side has no surface.
const CLIFF_SIDE_NO_SURFACE: &str = "the cliff rail's side (the other fillet geometry's surface \
     or the original face's) has no surface, though the cliff rail was found where the fillet \
     surface meets it";
/// Why a vector dropped into a surface's UV space is not there ([`drop_vector`]).
const NO_DROPPED_VECTOR: &str = "the drop of one vector into the surface's UV space succeeded \
     but returned no vector, though it returns one per vector given";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::blend::BlendFailure;
    use crate::error::{SM_ERR, SM_ERR_NULL_POINTER};

    /// The typed blend failure of `e` and the upstream status it keeps (#13790).
    fn failure(e: &SolidError) -> (Option<&BlendFailure>, Option<i32>) {
        (e.blend_failure(), e.upstream_status())
    }

    fn kernel() -> Kernel {
        Kernel::default()
    }

    /// #14073 review: a rail-limited pair off a tangent seam takes the crossing main took
    /// whenever that one lies on the split end's face or no crossing does. Three crossings 1,
    /// 2 and 3 from the old end (listed out of order): with every one on the face, or the
    /// nearest on it, the pick is the nearest, as main's; with none on the face, the nearest
    /// still where main's fallback is asked, none where it is not (the seam's own search);
    /// with only the farthest on the face, that one, the face filter's own answer.
    #[test]
    fn a_rail_limited_end_takes_mains_crossing_unless_the_face_holds_another() {
        let k = kernel();
        let near = Point3::ZERO;
        let at = |d: f64| Point3::new(d, 0.0, 0.0);
        let crossings = || vec![(0.2, at(2.0)), (0.1, at(1.0)), (0.3, at(3.0))];
        let pick = |or_nearest: bool, on: &[f64]| {
            nearest_crossing_on_face(&k, crossings(), near, or_nearest, |q| Ok(on.contains(&q.x)))
                .unwrap()
        };
        for or_nearest in [true, false] {
            assert_eq!(pick(or_nearest, &[1.0, 2.0, 3.0]), Some(at(1.0)));
            assert_eq!(pick(or_nearest, &[1.0]), Some(at(1.0)));
            assert_eq!(pick(or_nearest, &[3.0]), Some(at(3.0)));
            assert_eq!(pick(or_nearest, &[2.0, 3.0]), Some(at(2.0)));
        }
        assert_eq!(pick(true, &[]), Some(at(1.0)));
        assert_eq!(pick(false, &[]), None);
        assert_eq!(
            nearest_crossing_on_face(&k, Vec::new(), near, true, |_| Ok(true)).unwrap(),
            None
        );
        // off a tangent seam a failed face test reads as off the face, so the pick is
        // main's; on the seam's own search it is the pick's error; a cancel always stops
        let failed = |or_nearest: bool, on: Option<f64>| {
            nearest_crossing_on_face(&k, crossings(), near, or_nearest, |q| {
                if on == Some(q.x) {
                    Ok(true)
                } else {
                    Err(SolidError::invalid_input(OP_INT_FILLET, "face test"))
                }
            })
        };
        assert_eq!(failed(true, None).unwrap(), Some(at(1.0)));
        assert_eq!(failed(true, Some(3.0)).unwrap(), Some(at(3.0)));
        let e = failed(false, None).unwrap_err();
        assert!(!e.is_cancelled(), "{e:?}");
        for or_nearest in [true, false] {
            let e = nearest_crossing_on_face(&k, crossings(), near, or_nearest, |_| {
                Err(SolidError::cancelled(OP_INT_FILLET))
            })
            .unwrap_err();
            assert!(e.is_cancelled(), "{e:?}");
        }
    }

    /// #14073 review: a refused rail-limited pair is built by main's route whatever refused
    /// it, seam or not (an end off the seam whose crossing on its face is not main's), and
    /// only a cancel, an unported call or a spent budget stops without it; a pair built
    /// never runs main's route.
    #[test]
    fn a_refused_rail_limited_pair_is_built_by_mains_route() {
        let mut ran = 0;
        let refused = |why| {
            Err::<i32, _>(SolidError::blend(
                OP_INT_FILLET,
                BlendFailure::SplitEndRailMissesFillet { tolerance: why },
            ))
        };
        assert_eq!(
            or_mains_route(refused(4e-5), || {
                ran += 1;
                Ok(2)
            })
            .unwrap(),
            2
        );
        assert_eq!(
            or_mains_route(Err(SolidError::invalid_input(OP_INT_FILLET, "ssi")), || {
                ran += 1;
                Ok(3)
            })
            .unwrap(),
            3
        );
        assert_eq!(ran, 2);
        // main's own refusal is the pair's
        let e = or_mains_route(refused(4e-5), || refused(1e-3)).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::SplitEndRailMissesFillet { tolerance: 1e-3 })
        );
        for stop in [
            SolidError::cancelled(OP_INT_FILLET),
            SolidError::unported("sm_SrfSrfIntersection", "fillet_geom"),
        ] {
            let e = or_mains_route(Err::<i32, _>(stop), || {
                ran += 1;
                Ok(4)
            })
            .unwrap_err();
            assert!(e.is_unported_or_cancelled(), "{e:?}");
        }
        assert_eq!(
            or_mains_route(Ok(1), || {
                ran += 1;
                Ok(5)
            })
            .unwrap(),
            1
        );
        assert_eq!(ran, 2);
    }

    /// #14073 review (krev-n15): the split Turn's side cut is main's intersection with the
    /// side face whatever refused its rib or the rib's inputs: the trim proof's refused
    /// certificate for a measured gap past tolerance (`prove_rib_trims`), a rib point not
    /// dropped and the defects of the section's other rail end (`section_other_rail_end`),
    /// a broken link, an invalid input. Only a cancel, a spent fuel budget or an unported
    /// call stops without it.
    #[test]
    fn a_refused_split_turn_rib_takes_mains_side_cut() {
        use crate::error::blend::RibPoint;
        let refusals = [
            SolidError::blend(
                OP_SIDE,
                BlendFailure::NotCertified {
                    halvings: 0,
                    stations: 7,
                },
            ),
            SolidError::blend(
                OP_SIDE,
                BlendFailure::RibPointNotDropped {
                    point: RibPoint::TangentEnd,
                    onto_end: false,
                    tolerance: 1e-6,
                },
            ),
            defect(OP_SIDE, "an end of the rib lies off the fillet"),
            broken_link(OP_SIDE, SOLVER_NO_SURFACE),
            SolidError::invalid_input(OP_SIDE, "rib"),
        ];
        for refused in refusals {
            let mut ran = false;
            let cut = or_mains_route(Err::<i32, _>(refused.clone()), || {
                ran = true;
                Ok(7)
            });
            assert_eq!(cut.ok(), Some(7), "{refused:?}");
            assert!(ran, "{refused:?}");
        }
        let stops = [
            SolidError::cancelled(OP_SIDE),
            SolidError::OutOfFuel {
                operation: OP_SIDE,
                spent: 10,
                limit: 10,
            },
            SolidError::unported("sm_SrfSrfIntersection", "fillet_geom"),
        ];
        for stop in stops {
            let mut ran = false;
            let e = or_mains_route(Err::<i32, _>(stop), || {
                ran = true;
                Ok(7)
            })
            .unwrap_err();
            assert!(e.is_cancelled() || e.is_unported(), "{e:?}");
            assert!(!ran, "{e:?}");
        }
    }

    fn fb_with_points(k: &Kernel, pts: &[Point3]) -> (FilletBrep, Vec<VertexId>) {
        let mut fb = FilletBrep::new();
        let mut ids = Vec::new();
        for &p in pts {
            let v = fb.brep_mut().add_vertex(p).unwrap();
            fb.insert_fillet_vertex(v, FilletVertex::new(k, None));
            ids.push(v);
        }
        (fb, ids)
    }

    /// A failed split Turn rib leaves a cut through the two support planes' common segment.
    #[test]
    fn a_split_turn_rib_whose_trim_cannot_be_proved_uses_the_side_intersection() {
        let k = kernel();
        let [start, end] = [Point3::ZERO, Point3::X];
        let (mut fb, ends) = fb_with_points(&k, &[start, end]);
        let domain = Extent2d::from_bounds(-2.0, -2.0, 2.0, 2.0);
        let plane = |v| {
            Surface::from(Plane::new(
                Point3::ZERO,
                Vec3::X,
                v,
                Vec2::new(1.0, 1.0),
                &domain,
            ))
        };
        let tol = 1e-6;
        let failed_trim = SolidError::blend(
            OP_SIDE,
            BlendFailure::NotCertified {
                halvings: 0,
                stations: 2,
            },
        );
        let curves = or_mains_route(Err(failed_trim), || {
            fb.side_face_intersection(
                &k,
                [ends[0], ends[1]],
                &mut (end - start),
                &plane(Vec3::Y),
                Some(&plane(Vec3::Z)),
                None,
                &mut Brep::new(),
                [tol; 2],
                false,
            )
        })
        .unwrap();
        let curve = curves.curve_3d.unwrap();
        let span = curve.natural_interval();
        for (t, want) in [
            (span.min(), start),
            (span.min().midpoint(span.max()), Point3::new(0.5, 0.0, 0.0)),
            (span.max(), end),
        ] {
            assert!(curve.evaluate_point(&k, t).unwrap().distance(want) <= tol);
        }
    }

    /// #21226 review: a side curve's pseudo edge use has no loop use, so no face to read a
    /// surface from; its UV curve is on the fillet surface, and the end move that follows the
    /// rail's end is judged there. On a fillet surface `(u, 100 v, 0)` a two-piece trim (end
    /// legs 4e-5, then 0.0156) whose start moves by a 32nd of its end leg across it: in (u, v)
    /// alone the start control point moves alone; judged on the fillet surface the move is
    /// spread to the first control point past the short piece, as `spread_end_move` spreads
    /// it on that surface.
    #[test]
    fn a_side_curves_end_move_is_judged_on_the_fillet_surface() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::topology::edge::primary_edgeuse;
        let k = kernel();
        let (mut fb, v) = fb_with_points(
            &k,
            &[
                Point3::ZERO,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
        );
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        fb.geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(Surface::from(Plane::new(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec2::new(1.0, 100.0),
                &Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0),
            ))));
        let side = fb.make_fillet_edge(Some(v[0]), Some(v[1]), None).unwrap();
        let rail = fb.make_fillet_edge(Some(v[2]), Some(v[3]), None).unwrap();
        let eu = primary_edgeuse(fb.brep(), side).unwrap().unwrap();
        assert!(
            crate::topology::face::p2::edgeuse_surface_copy(fb.brep(), eu)
                .unwrap()
                .is_none()
        );
        let (s, l) = (4e-5, 0.0156);
        let mut x = vec![0.0];
        for leg in [s, s, s, l, l, l] {
            x.push(x.last().unwrap() + leg);
        }
        let pw: Vec<CPoint> = x.iter().map(|&x| CPoint::new(x, 0.0, 0.0, NOW)).collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 0.01, 0.01, 0.01, 1.0, 1.0, 1.0, 1.0];
        let trim = Curve::from(BSplineCurve::from_data(2, 6, 10, 3, &pw, &knots).unwrap());
        fb.set_uv(eu, Some(trim)).unwrap();
        fb.geom_mut(g).unwrap().side_eus.push(eu);
        let start_at_v0 = eu_vertex(fb.brep(), eu, "test").unwrap() == v[0];
        let same = fb.brep().edgeuse(eu).unwrap().orientation == OrientType::Same;
        assert!(start_at_v0 && same, "the use runs from v0 along its trim");
        let gap = s / 32.0;
        fb.end_curves_follow_rail_end(&k, g, rail, v[0], Point2::new(0.0, gap))
            .unwrap();
        let curve = fb
            .brep()
            .edgeuse(eu)
            .unwrap()
            .uv_trim_curve
            .clone()
            .unwrap();
        let CurveKind::BSpline(c) = curve.kind() else {
            panic!()
        };
        let p = c.control_polygon().unwrap().0;
        let d_j = 3.0 * s + l;
        for (i, d) in [0.0, s, 2.0 * s, 3.0 * s].into_iter().enumerate() {
            assert!(
                (p[i].y - gap * (1.0 - d / d_j)).abs() < 1e-18,
                "{i}: {:?}",
                p[i]
            );
        }
        assert!(p[4..].iter().all(|q| q.y == 0.0), "{p:?}");
    }

    /// A degree-1 UV line's two control points and its knot interval.
    fn line_ends(c: &Curve) -> (Point3, Point3, [f64; 2]) {
        let CurveKind::BSpline(b) = c.kind() else {
            panic!("not a B-spline: {c:?}")
        };
        assert_eq!(b.degree().unwrap(), 1);
        let (p, _) = b.control_polygon().unwrap();
        assert_eq!(p.len(), 2, "{p:?}");
        let ivl = c.natural_interval();
        (p[0], p[1], [ivl.min(), ivl.max()])
    }

    fn interval(lo: f64, hi: f64) -> Extent1d {
        let mut ivl = Extent1d::default();
        ivl.set_min_max(lo, hi).unwrap();
        ivl
    }

    /// solidcraft#10850 item 3: a rail's UV line `v = 0.25` on the fillet surface, made on
    /// the rail's interval [0, 30] and cut with the rail to [2, 20]. Knot insertion puts the
    /// cut line's far end at `alf * 30 + (1 - alf) * 2` with `alf = 18 / 28`, which rounds
    /// to 20.000000000000004 (`v` stays exact: both old ends have it). The line is built
    /// again on the interval the trim kept: its ends are exactly (2, 0.25) and (20, 0.25),
    /// on knots 2 and 20.
    #[test]
    fn a_trimmed_rail_line_ends_exactly_on_its_interval() {
        let k = kernel();
        let zone = crate::geom::tol::zone_tol_3d(&k, crate::geom::tol::SmallTopoType::NormalSize);
        let line = iso_v_line(&interval(0.0, 30.0), 0.25).unwrap();
        // the trim alone (upstream's line)
        let mut cut = interval(2.0, 20.0);
        let mut knot_inserted = line.clone();
        knot_inserted
            .trim_with_zone_tol(&k, &mut cut, TrimMode::Notify, zone)
            .unwrap();
        let (_, end, ivl) = line_ends(&knot_inserted);
        assert_eq!(
            (end.x, end.y, ivl),
            (20.000_000_000_000_004, 0.25, [2.0, 20.0])
        );
        // the line built again on the kept interval
        let mut cut = interval(2.0, 20.0);
        let mut exact = line;
        trim_iso_v_line(&k, &mut exact, &mut cut, zone, 0.25).unwrap();
        let (start, end, ivl) = line_ends(&exact);
        assert_eq!(
            (start.x, start.y, end.x, end.y, ivl),
            (2.0, 0.25, 20.0, 0.25, [2.0, 20.0])
        );
        assert_eq!((cut.min(), cut.max()), (2.0, 20.0));
    }

    /// solidcraft#10850 item 3: the line itself is made exact. On the rail interval
    /// [1.1, 7.3], `CreateLineSegment`'s far end `1.1 + (7.3 - 1.1)` rounds to
    /// 7.299999999999999; [`iso_v_line`] ends at 7.3 exactly, on knots 1.1 and 7.3.
    #[test]
    fn a_rail_line_is_made_exactly_on_its_interval() {
        let far = Point3::new(7.3, 0.75, 0.0);
        let plain = BSplineCurve::create_line_segment(2, Point3::new(1.1, 0.75, 0.0), far).unwrap();
        let (_, end, _) = line_ends(&Curve::from(plain));
        assert_eq!((end.x, end.y), (7.299_999_999_999_999, 0.75));
        let (start, end, ivl) = line_ends(&iso_v_line(&interval(1.1, 7.3), 0.75).unwrap());
        assert_eq!(
            (start.x, start.y, end.x, end.y, ivl),
            (1.1, 0.75, 7.3, 0.75, [1.1, 7.3])
        );
    }

    /// The copies stand for upstream's pointers (`pFace->GetSurface()`,
    /// `GetFilletSurface()`), so they keep the surface's owner.
    #[test]
    fn exact_surface_keeps_the_owner() {
        use crate::geom::assert_array::labels::FACE_TYPE;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::ObjectRef;
        let mut plane = Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let owner = ObjectRef {
            type_code: FACE_TYPE,
            key: ObjectKey(7),
        };
        plane.set_owner(Some(owner));
        let copy = exact_surface(&plane).unwrap();
        assert_eq!(copy.owner(), Some(owner));
    }

    #[test]
    fn int_fillet_without_corner_is_null() {
        let k = kernel();
        let (mut fb, v) = fb_with_points(&k, &[Point3::ZERO]);
        let e = fb
            .calc_fillet_int_fillet(&k, v[0], CornerLookup::default(), &[], &mut Brep::new())
            .unwrap_err();
        assert_eq!(
            failure(&e),
            (
                Some(&BlendFailure::Defect {
                    why: VERTEX_NO_CORNER
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    #[test]
    fn int_fillet_with_corner_reads_the_corner() {
        let k = kernel();
        let (mut fb, v) = fb_with_points(&k, &[Point3::ZERO]);
        fb.fillet_vertex_mut(v[0])
            .unwrap()
            .set_fillet_corner(Some(FilletCornerId(0)));
        // without a corner store: an empty table
        let e = fb
            .calc_fillet_int_fillet(&k, v[0], CornerLookup::default(), &[], &mut Brep::new())
            .unwrap_err();
        // a typed blend failure keeps the status of the bare `Upstream` (#13790)
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        // a corner in the table: no fillet/fillet edge at the vertex
        let corners = [FilletCorner::new(
            crate::blend::fillet_corner::p3::FilletCornerKind::FourByThree,
            None,
            None,
            None,
            1e-6,
            1e-3,
        )];
        let e = fb
            .calc_fillet_int_fillet(
                &k,
                v[0],
                CornerLookup::table(&corners),
                &[],
                &mut Brep::new(),
            )
            .unwrap_err();
        assert_eq!(
            failure(&e),
            (
                Some(&BlendFailure::Defect { why: NO_FXF_EDGE }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    #[test]
    fn make_fillet_edge_needs_vertices_then_region() {
        let k = kernel();
        let (mut fb, v) = fb_with_points(&k, &[Point3::ZERO, Point3::new(1.0, 0.0, 0.0)]);
        assert_eq!(
            failure(&fb.make_fillet_edge(None, Some(v[1]), None).unwrap_err()),
            (
                Some(&BlendFailure::Defect {
                    why: NO_EDGE_VERTEX
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
        // FilletBrep::new has its infinite region (SmBrep(), topology.brep_p3)
        fb.make_fillet_edge(Some(v[0]), Some(v[1]), None).unwrap();
    }

    #[test]
    fn make_rail_edgeuse_checks_solver_and_vertex_then_allocates() {
        let k = kernel();
        let (mut fb, v) = fb_with_points(&k, &[Point3::ZERO]);
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        let target = Brep::new();
        // NER(pFilletSolver)
        assert_eq!(
            failure(
                &fb.make_rail_edgeuse(
                    g,
                    0,
                    Some(v[0]),
                    OrientType::Same,
                    None,
                    CornerLookup::default(),
                    &[],
                    &target
                )
                .unwrap_err()
            ),
            (
                Some(&BlendFailure::Defect {
                    why: GEOM_NO_SOLVER
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
        let solvers = [FilletSolver::new(1e-6, 1e-3, 1e-3)];
        fb.geom_mut(g).unwrap().solver = Some(FilletSolverId(0));
        // NER(pFilletVertex)
        assert_eq!(
            failure(
                &fb.make_rail_edgeuse(
                    g,
                    0,
                    None,
                    OrientType::Same,
                    None,
                    CornerLookup::default(),
                    &solvers,
                    &target
                )
                .unwrap_err()
            ),
            (
                Some(&BlendFailure::Defect {
                    why: NO_RAIL_VERTEX
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
        // the edge use is allocated in the infinite region (SmBrep(), topology.brep_p3);
        // the bare fillet geometry then fails upstream, no longer as Unported
        assert_eq!(
            failure(
                &fb.make_rail_edgeuse(
                    g,
                    0,
                    Some(v[0]),
                    OrientType::Same,
                    None,
                    CornerLookup::default(),
                    &solvers,
                    &target
                )
                .unwrap_err()
            ),
            (
                Some(&BlendFailure::Defect { why: SOLVER_NO_EU }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    #[test]
    fn trim_cliff_rails_rejects_other_types() {
        let k = kernel();
        let mut fb = FilletBrep::new();
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        assert_eq!(
            failure(&fb.trim_cliff_rails(&k, g, &[], &Brep::new()).unwrap_err()),
            (
                Some(&BlendFailure::Defect {
                    why: NOT_A_CLIFF_ROLLOVER
                }),
                Some(SM_ERR)
            )
        );
    }

    /// The body's face `surface` (no loops: the routines below read only its surface).
    fn face_with(target: &mut Brep, surface: Surface) -> FaceId {
        target
            .add_face_record(crate::topology::Face {
                surface: Some(surface),
                uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                ..crate::topology::Face::new(crate::topology::ShellId::from_index(0))
            })
            .unwrap()
    }

    /// A split end on a curved support is cut by that face's surface, so a side edge
    /// whose other end is off the face cannot be built there: a refusal at the support
    /// face, no size deciding it, keeping upstream's `SM_ERR`. A planar support keeps
    /// the plane through the corner (and the rail search then fails on the missing
    /// rail, a defect).
    #[test]
    fn a_side_edge_leaving_a_curved_split_end_support_is_refused_at_the_face() {
        use crate::intersect::point_class::PointClassType;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = kernel();
        let p = Point3::new;
        let mut target = Brep::new();
        let twisted = BSplineSurface::create_bilinear_surface(
            p(0.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(0.0, 1.0, 0.0),
            p(1.0, 1.0, 1.0),
        )
        .unwrap();
        let curved = face_with(&mut target, Surface::from(twisted));
        let flat = BSplineSurface::create_bilinear_surface(
            p(0.0, 0.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(0.0, 1.0, 0.0),
            p(1.0, 1.0, 0.0),
        )
        .unwrap();
        let planar = face_with(&mut target, Surface::from(flat));
        // one end on the twisted face, the other far above it
        let (mut fb, v) = fb_with_points(&k, &[Point3::ZERO, p(0.5, 0.5, 3.0)]);
        fb.fillet_vertex_mut(v[0])
            .unwrap()
            .set_point_class(PointClassType::Face, Some(EntityRef::Face(curved)));
        let err = fb
            .curved_split_end_support(&k, &mut target, [v[0], v[1]], 1e-3)
            .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::SplitEndSupportNotPlanar { face: curved }),
            "{err:?}"
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::SplitEndNotPlanar);
        assert!(err.is_refusal() && !err.is_defect() && !err.sized());
        assert_eq!(err.upstream_status(), Some(SM_ERR));
        assert_eq!(err.entity(), Some(EntityRef::Face(curved)));

        // a planar support keeps the plane through the corner
        fb.fillet_vertex_mut(v[0])
            .unwrap()
            .set_point_class(PointClassType::Face, Some(EntityRef::Face(planar)));
        assert_eq!(
            fb.curved_split_end_support(&k, &mut target, [v[0], v[1]], 1e-3)
                .unwrap(),
            None
        );
        let err = fb.split_end_rail(v[0], &target).unwrap_err();
        assert_eq!(
            failure(&err),
            (
                Some(&BlendFailure::Defect {
                    why: SPLIT_END_NO_RAIL
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    /// A fillet edge between two processed vertices along the body's edge `orig_edge`.
    fn edge_along(k: &Kernel, orig_edge: EdgeId) -> (FilletBrep, EdgeId) {
        let (mut fb, v) = fb_with_points(k, &[Point3::ZERO, Point3::new(1.0, 0.0, 0.0)]);
        let e = fb.make_fillet_edge(Some(v[0]), Some(v[1]), None).unwrap();
        for &v in &v {
            fb.fillet_vertex_mut(v)
                .unwrap()
                .set_status(FilStatus::Processed);
        }
        fb.fillet_edge_mut(e)
            .unwrap()
            .set_original_edge(Some(orig_edge));
        (fb, e)
    }

    /// An edge of the body with one face or none (a sheet's boundary) has no extension
    /// where two faces meet: the construction is not built, named at the edge with its
    /// face count, keeping upstream's `SM_ERR`.
    #[test]
    fn an_extended_edge_without_two_faces_is_not_built() {
        let k = kernel();
        let mut target = Brep::new();
        let a = target.add_vertex(Point3::ZERO).unwrap();
        let b = target.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let te = target.add_edge(a, b).unwrap();
        let (mut fb, e) = edge_along(&k, te);
        let corners = [FilletCorner::new(
            crate::blend::fillet_corner::p3::FilletCornerKind::NByOne,
            Some(a),
            None,
            None,
            1e-3,
            1e-6,
        )];
        let err = fb
            .calc_edge_on_extended_edge(
                &k,
                e,
                Some(FilletCornerId(0)),
                CornerLookup::table(&corners),
                &target,
            )
            .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::ExtendedEdgeFaceCount { edge: te, faces: 0 }),
            "{err:?}"
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::Unsupported);
        assert!(!err.is_refusal() && !err.is_defect());
        assert_eq!(err.upstream_status(), Some(SM_ERR));
        assert_eq!(err.entity(), Some(EntityRef::Edge(te)));
    }

    /// A tangent seam whose curve is not of a B-spline class (a Hermite curve here): the cap
    /// edge, a trimmed B-spline copy of it, is not built on that kind. An unsupported kind
    /// at the seam naming the kind, keeping the `SM_ERR_NULL_POINTER` of the `NER` it replaces.
    #[test]
    fn a_tangent_seam_of_a_kind_without_b_spline_is_an_unsupported_kind() {
        let k = kernel();
        let mut target = Brep::new();
        let (p0, p1) = (Point3::ZERO, Point3::new(1.0, 0.0, 0.0));
        let a = target.add_vertex(p0).unwrap();
        let b = target.add_vertex(p1).unwrap();
        let te = target.add_edge(a, b).unwrap();
        let hermite = Curve::from(HermiteCurve::new(
            p0,
            Vec3::new(1.0, 0.0, 0.0),
            p1,
            Vec3::new(1.0, 0.0, 0.0),
            3,
        ));
        let kind = hermite.type_string();
        target.edge_mut(te).unwrap().curve = Some(hermite);
        let (mut fb, e) = edge_along(&k, te);
        let corner = FilletCorner::new(
            crate::blend::fillet_corner::p3::FilletCornerKind::NByOne,
            Some(a),
            None,
            None,
            1e-3,
            1e-6,
        );
        let err = fb
            .calc_edge_on_tangent_seam(&k, e, &corner, &target, te)
            .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::CurveKindNotBuilt { edge: te, kind }),
            "{err:?}"
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::Unsupported);
        assert!(!err.is_refusal() && !err.is_defect());
        assert_eq!(err.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(err.entity(), Some(EntityRef::Edge(te)));
    }

    #[test]
    fn update_split_face_without_rail_is_null() {
        let k = kernel();
        let mut fb = FilletBrep::new();
        let g = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        assert_eq!(
            failure(
                &fb.update_geom_split_face(&k, g, None, None, &mut Brep::new(), &[])
                    .unwrap_err()
            ),
            (
                Some(&BlendFailure::Defect { why: GEOM_NO_RAIL }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    /// The degree-1 rail (0,0,0) (1,0,0) (2,0,0), knots 0, 1, 2.
    fn polyline_rail() -> Curve {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let control = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
        ];
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &control,
                form: BSplineCurveForm::default(),
                knot_multiplicities: &[2, 1, 2],
                knots: &[0.0, 1.0, 2.0],
                knot_type: KnotType::default(),
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    /// Fork tangency-labs/smlib@7d79866 (`sm_SnapRailEndToKnot`, WR-664): a vertex that
    /// drops 1e-8 before the rail's knot (SolidCraft's fillets/1207 r0.5 drop) trims at
    /// the knot, as one that drops 1e-8 after it from the other end does; 1e-3 away (more
    /// than the zone tolerance 1e-6) the drop stays, as does one with the knot outside
    /// the trim.
    #[test]
    fn rail_end_snaps_to_a_knot_within_the_zone_tolerance() {
        let k = kernel();
        let rail = polyline_rail();
        let whole = Extent1d::from_min_max(0.0, 2.0);
        let snap = |ivl: &Extent1d, start: bool, t: f64| {
            snap_rail_end_to_knot(&k, &rail, 1e-6, ivl, 1e-6, start, t).unwrap()
        };
        assert_eq!(snap(&whole, true, 1.0 - 1e-8), 1.0);
        assert_eq!(snap(&whole, false, 1.0 + 1e-8), 1.0);
        assert_eq!(snap(&whole, true, 1.0 - 1e-3), 1.0 - 1e-3);
        assert_eq!(snap(&whole, false, 1.0 + 1e-3), 1.0 + 1e-3);
        // the knot past the drop only: a start looks up, an end down
        assert_eq!(snap(&whole, true, 1.0 + 1e-8), 1.0 + 1e-8);
        assert_eq!(snap(&whole, false, 1.0 - 1e-8), 1.0 - 1e-8);
        // a knot at the trim's other end is not inside it
        let to_knot = Extent1d::from_min_max(0.0, 1.0);
        assert_eq!(snap(&to_knot, true, 1.0 - 1e-8), 1.0 - 1e-8);
        let from_knot = Extent1d::from_min_max(1.0, 2.0);
        assert_eq!(snap(&from_knot, false, 1.0 + 1e-8), 1.0 + 1e-8);
    }

    /// The degree-1 rail along x with knots at 0, `inner` and 2, at x = `speed` times each:
    /// its arc length is `speed` times its parameter.
    fn knot_rail(inner: &[f64], speed: f64) -> Curve {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let mut ts = vec![0.0];
        ts.extend_from_slice(inner);
        ts.push(2.0);
        let control: Vec<Point3> = ts
            .iter()
            .map(|&t| Point3::new(speed * t, 0.0, 0.0))
            .collect();
        let mut multiplicities = vec![1; ts.len()];
        multiplicities[0] = 2;
        multiplicities[ts.len() - 1] = 2;
        Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &control,
                form: BSplineCurveForm::default(),
                knot_multiplicities: &multiplicities,
                knots: &ts,
                knot_type: KnotType::default(),
                weights: None,
                trim: None,
            })
            .unwrap(),
        )
    }

    /// #19075: where two knots lie within the zone tolerance of the drop (2^-20 apart, as
    /// on `sphere_diff_3cylinders`' rails), the trim goes to the farther one; snapping to
    /// the nearer one left the 2^-20 span between them as the rail's end span. A drop
    /// 2.2e-8 past the second knot trims at x = 1 for an end, and one 2.2e-8 before the
    /// first knot at x = 1 + 2^-20 for a start: the rail from the drop to either knot is at
    /// most 9.8e-7 long, below the zone tolerance 1e-5. Where the farther knot is past the
    /// zone tolerance (2e-5 away) the trim stays on the nearer one, as before.
    ///
    /// Every length is the rail's from the drop, not the parameter's and not the step from
    /// the last knot taken: on a rail of speed 2 with knots 0.3 z apart in parameter
    /// (0.6 z along the rail), an end dropped 1e-9 past the third knot goes to the second
    /// (0.6 z + 2e-9 along the rail from the drop) and not to the first (1.2 z + 2e-9),
    /// where a parameter distance (0.6 z) or a step from the second (0.6 z) would take it;
    /// a start dropped before the first goes to the second too. A NaN drop takes no knot.
    #[test]
    fn rail_end_snaps_past_every_knot_within_the_zone_tolerance() {
        let k = kernel();
        let gap = 1.0 / 1_048_576.0; // 2^-20
        let close = knot_rail(&[1.0, 1.0 + gap], 1.0);
        let whole = Extent1d::from_min_max(0.0, 2.0);
        let zone = 1e-5;
        let snap = |rail: &Curve, start: bool, t: f64| {
            snap_rail_end_to_knot(&k, rail, 0.0, &whole, zone, start, t).unwrap()
        };
        assert_eq!(snap(&close, false, 1.0 + gap + 2.2e-8), 1.0);
        assert_eq!(snap(&close, true, 1.0 - 2.2e-8), 1.0 + gap);
        let apart = knot_rail(&[1.0, 1.0 + 2e-5], 1.0);
        assert_eq!(snap(&apart, false, 1.0 + 2e-5 + 2.2e-8), 1.0 + 2e-5);
        assert_eq!(snap(&apart, true, 1.0 - 2.2e-8), 1.0);

        let (first, second, third) = (1.0, 1.0 + 0.3 * zone, 1.0 + 0.6 * zone);
        let fast = knot_rail(&[first, second, third], 2.0);
        assert_eq!(snap(&fast, false, third + 1e-9), second);
        assert_eq!(snap(&fast, true, first - 1e-9), second);
        assert!(snap(&fast, false, f64::NAN).is_nan());
    }

    /// #32353: a rail of radius 2e-5 beside one of radius 4000, on one surface of revolution (a
    /// full turn, u from 0 to 1, a knot at each quarter), so the other rail's end moves 2e8 times
    /// as far as this one's. An end found 4e-6 along the small rail past the half turn stays: the
    /// knot there is within the zone tolerance 1e-5 along that rail, but 800 away along the
    /// other. One found 1e-11 along it (2e-3) stays too, and 2e-14 (4e-6) takes the knot. An end
    /// 1e-12 along it from the rail's own end, within the point's rounding, is that end.
    /// Where the part resolves nothing as wide as the other rail, every knot is taken.
    #[test]
    fn a_rail_far_shorter_than_the_other_takes_a_knot_only_with_the_whole_section() {
        use crate::curve::line::Line;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        let k = kernel();
        let (r, far_r) = (2e-5, 4000.0);
        let mut line = Line::from_points(Point3::new(r, 0.0, 1.0), Point3::new(far_r, 0.0, 0.0), 3);
        line.make_nurb().unwrap();
        let surface = Surface::from(
            SurfOfRevolution::create_canonical(&k, Curve::from(line), Point3::ZERO, Vec3::Z, false)
                .unwrap(),
        );
        let uv = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let rail = surface
            .create_iso_parametric_curve(&k, SurfParamType::V, uv.min.y, 0.0, None, false)
            .unwrap()
            .curve;
        let whole = rail.natural_interval();
        assert_eq!((whole.min(), whole.max()), (0.0, 1.0));
        let zone = 1e-5;
        let snap = |start: bool, t: f64, app_tol: f64| {
            let across = (&surface, uv.max.y);
            snap_rail_end(&k, &rail, 0.0, &whole, zone, start, t, across, app_tol).unwrap()
        };
        let along = |d: f64| d / (2.0 * std::f64::consts::PI * r);
        for d in [4e-6, 1e-11] {
            assert_eq!(snap(false, 0.5 + along(d), zone), 0.5 + along(d));
            assert_eq!(snap(true, 0.5 - along(d), zone), 0.5 - along(d));
            assert_eq!(snap(false, 0.5 + along(d), 4000.0), 0.5);
        }
        assert_eq!(snap(false, 0.5 + along(2e-14), zone), 0.5);
        assert_eq!(snap(true, 0.5 - along(2e-14), zone), 0.5);
        // the rail's own ends (the point's rounding is 2e-12)
        assert_eq!(snap(false, 1.0 - along(1e-12), zone), 1.0);
        assert_eq!(snap(true, along(1e-12), zone), 0.0);
        assert_eq!(snap(false, 1.0 - along(1e-10), zone), 1.0 - along(1e-10));
    }

    /// The read-only pre-filter of the tangent-seam check on an extended edge: a box's
    /// edge meets its faces at 90 degrees, so it never can be a tangent seam and the
    /// B-rep is not copied for it; the edge where a round runs tangentially into a face
    /// can, and is checked in full.
    #[test]
    fn only_faces_meeting_near_tangentially_are_checked_in_full() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 4.0, 3.0, 2.0)
                .unwrap();
        let top_x = crate::topology::brep::p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let [s, f] = b.edge(e).unwrap().vertices;
                let (s, f) = (b.vertex(s).unwrap().point, b.vertex(f).unwrap().point);
                s.z == 2.0 && f.z == 2.0 && s.y == 0.0 && f.y == 0.0
            })
            .unwrap();
        let sharp = |k: &Kernel, b: &Brep, e: EdgeId| {
            let faces = edge::faces(b, e, None).unwrap();
            let v = b.edge(e).unwrap().vertices[0];
            may_meet_tangentially(k, b, &faces, v, 11.0).unwrap()
        };
        assert!(!sharp(&k, &b, top_x));
        crate::blend::fillet_executive::api::fillet_edges(&mut k, &mut b, &[top_x], 0.5, 1, 1, 1.0)
            .unwrap();
        // the round's edge on the top face z = 2 (the line y = 0.5) meets it tangentially
        let seam = crate::topology::brep::p1::edges(&b, None)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let [s, f] = b.edge(e).unwrap().vertices;
                let (s, f) = (b.vertex(s).unwrap().point, b.vertex(f).unwrap().point);
                (s.z - 2.0).abs() < 1e-9
                    && (f.z - 2.0).abs() < 1e-9
                    && (s.y - 0.5).abs() < 1e-9
                    && (f.y - 0.5).abs() < 1e-9
            })
            .unwrap();
        assert!(sharp(&k, &b, seam));
    }

    /// The cylinder of radius 10 about z, its seam at `seam_deg` degrees about z, and the
    /// plane z = 5: they meet in the circle a boss's foot edge lies on, closed, whose
    /// parameter starts and ends at the cylinder's seam.
    fn boss_and_floor(k: &Kernel, seam_deg: f64) -> [Surface; 2] {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let t = seam_deg.to_radians();
        let frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(det::cos(t), det::sin(t), 0.0),
            Vec3::new(-det::sin(t), det::cos(t), 0.0),
        );
        let mut cylinder = Cone::create_canonical_cylinder(k, &frame, 10.0).unwrap();
        let mut domain = Extent2d::default();
        domain.set_min_max_coords(0.0, 0.0, 360.0, 40.0).unwrap();
        cylinder.adjust_step_uv_domain(k, &domain).unwrap();
        let frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 5.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let mut plane = Plane::create_canonical(&frame).unwrap();
        let mut domain = Extent2d::default();
        domain.set_min_max_coords(-30.0, -30.0, 30.0, 30.0).unwrap();
        plane.adjust_step_uv_domain(&domain).unwrap();
        [Surface::from(cylinder), Surface::from(plane)]
    }

    /// The point at `deg` degrees on the circle of [`boss_and_floor`].
    fn on_foot(deg: f64) -> Point3 {
        let t = deg.to_radians();
        Point3::new(10.0 * det::cos(t), 10.0 * det::sin(t), 5.0)
    }

    /// A turned-back rail's cap edge (`turned_back_arc`, not upstream) continues the foot edge
    /// N back past its vertex `far` (here at 0 degrees): it leaves `far` against N's tangent
    /// there. So it does at either end of the edge (rail 0's edge starts at `far`, rail 1's
    /// ends there), with N leaving either way round, with the seam at `far`, inside the edge
    /// or away from it, and for every angle the edge sweeps: also past a half turn, where the
    /// chord from the rail's end heads the short way round (the cap edge's heading before
    /// this). The edge is checked by its ends, by lying on the circle and by its length, 10
    /// times the angle it sweeps (the other way round differs by 10 (2 pi - 2 angles), at
    /// least 0.35 here).
    #[test]
    fn a_turned_back_cap_edge_continues_the_foot_edge_whatever_angle_it_sweeps() {
        let k = kernel();
        for seam in [0.0, 90.0, 200.0, 357.0] {
            let [cylinder, plane] = boss_and_floor(&k, seam);
            for n_way in [1.0, -1.0] {
                // N's tangent at `far`, at 0 degrees: along +y for N running up the angles
                let along_n = Vec3::new(0.0, n_way, 0.0);
                for swept in [10.0, 120.0, 179.0, 181.0, 240.0, 300.0, 350.0] {
                    // the rail's end, `swept` degrees from `far` the other way round from N
                    let rail_end = on_foot(-n_way * swept);
                    for far_at_start in [true, false] {
                        let ends = if far_at_start {
                            [on_foot(0.0), rail_end]
                        } else {
                            [rail_end, on_foot(0.0)]
                        };
                        let what = format!(
                            "seam {seam}, N {n_way:+}, swept {swept}, far at start {far_at_start}"
                        );
                        let curve = turned_back_arc(
                            &k,
                            ends,
                            far_at_start,
                            along_n,
                            [&cylinder, &plane],
                            1e-5,
                            2.0 * PI / 180.0,
                            false,
                        )
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"))
                        .unwrap_or_else(|| panic!("{what}: no curve"));
                        let ivl = curve.natural_interval();
                        let start = curve.evaluate_point(&k, ivl.min()).unwrap();
                        let end = curve.evaluate_point(&k, ivl.max()).unwrap();
                        assert!(
                            start.distance(ends[0]) <= 1e-9,
                            "{what}: starts at {start:?}"
                        );
                        assert!(end.distance(ends[1]) <= 1e-9, "{what}: ends at {end:?}");
                        let n = 2000;
                        let mut last = start;
                        let mut length = 0.0;
                        for i in 1..=n {
                            let p = curve
                                .evaluate_point(&k, ivl.evaluate(f64::from(i) / f64::from(n)))
                                .unwrap();
                            let off = (det::hypot(p.x, p.y) - 10.0).abs().max((p.z - 5.0).abs());
                            assert!(off <= 1e-9, "{what}: {p:?} off the circle by {off}");
                            length += p.distance(last);
                            last = p;
                        }
                        let want = 10.0 * f64::to_radians(swept);
                        assert!(
                            (length - want).abs() <= 1e-4,
                            "{what}: length {length}, want {want}"
                        );
                    }
                }
            }
        }
    }
}
