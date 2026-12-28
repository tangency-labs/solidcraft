//! `SmSurfaceIntersector`, part 3: the start points on the natural boundaries
//! ([`SurfaceIntersector::find_boundary_start_points`]), the tracing step
//! ([`SurfaceIntersector::compute_next_point`]), the end-of-trace test with its
//! snapping to through, start and end points ([`SurfaceIntersector::test_point`],
//! [`SurfaceIntersector::update_tsect_point`]) and the fillet-law span split
//! ([`SurfaceIntersector::split_span`]).
//!
//! Upstream: `source/SMLib/src/SmSurfaceIntersector.cpp`.
//!
//! | Rust                                                  | Upstream                                   |
//! |-------------------------------------------------------|--------------------------------------------|
//! | [`SurfaceIntersector::find_boundary_start_points`], [`SurfaceIntersector::find_boundary_start_points_with_caches`], [`SurfaceIntersector::find_boundary_start_points_with_queries`] | `FindBoundaryStartPoints` |
//! | [`SurfaceIntersector::compute_next_point`], [`NextPoint`] | `ComputeNextPoint`                     |
//! | [`SurfaceIntersector::update_tsect_point`], [`update_tsect_point_with`] | `sm_UpdateTsectPoint` (static) |
//! | [`SurfaceIntersector::test_point`], [`test_point_with`] | `TestPoint`                              |
//! | [`SurfaceIntersector::split_span`], [`split_span_with`] | `SplitSpan`                              |
//! | [`TsectPnt::zeroed`]                                  | a point fresh from `m_vTSPntMgr` (zero-filled) |
//!
//! Deviations:
//! - **Virtual calls.** `TestPoint` and `sm_UpdateTsectPoint` are generic over the
//!   intersector (`intersect::surface_intersector::p4::IntersectorVirtuals`), so the
//!   `ComputePointValues` of `sm_UpdateTsectPoint` is the derived intersector's when
//!   `TraceCurve` runs on one ([`test_point_with`], [`update_tsect_point_with`]); the
//!   methods run them on the basic intersector. `SplitSpan` is generic the same way
//!   ([`split_span_with`]), for the virtual calls of `ComputeLawPointValues`.
//! - **Points.** Points are arena ids ([`TsectId`]), as in part 1: `rNextTSP`, the
//!   previous point and the snap targets of `TestPoint` / `sm_UpdateTsectPoint` are
//!   points of the arena (`TraceCurve` takes `rNextTSP` from `m_vTSPntMgr` too). A next
//!   point that is also the previous point (the last curve point) is rejected with
//!   [`SolidError::InvalidInput`]: upstream would evaluate a point onto itself
//!   through two aliases. Every other alias (a snap target that is the next point)
//!   behaves as upstream: the arena is re-read after each write.
//! - **Null previous point.** `TestPoint` dereferences the last curve point
//!   whenever there are through points, a start point (`m_pStartPoint`) or an end
//!   point; with an empty curve list that is a null dereference upstream and
//!   [`SolidError::InvalidInput`] here.
//! - **Outputs.** Out-params become return values. `TestPoint`'s `rbDone` is
//!   `None` when upstream leaves it unchanged (a through point was hit);
//!   `ComputeNextPoint`'s deviation and angle are `None` when upstream leaves them
//!   unset. `SplitSpan` returns the new point's id. `FindBoundaryStartPoints`'
//!   output arrays are a [`TsectCurves`] (part 2).
//! - **Surface caches.** `smsurf_GetSurfaceCache` ([`surface_cache`]) builds a
//!   fresh cache per call (the cache store keeps none), so the one of each surface
//!   is fetched once per call (once for a self intersection, where upstream gets
//!   the same cache twice); a surface without one is `SM_ERR_NULL_POINTER` (`NER`).
//!   Their `process_boundary_curves` flags are set as upstream's
//!   `SmTemporaryChangeValue`s set them; a callee that fetches its own cache does not
//!   see them. [`SurfaceIntersector::find_boundary_start_points_with_caches`] takes
//!   the caches from the caller instead. Their iso boundary curves are read, and
//!   `GlobalCurveIntersect`, which upstream runs on the other surface's one cache
//!   (`smsurf_GetSurfaceCache` returns the intersector's), runs on a copy of the
//!   caller's cache whose handles name the curve and surface objects of the solve
//!   ([`Surface::global_curve_intersect_in`], `SurfaceCache::map_handles`), so its
//!   line and tree solves see the same tree. The temporary removal of the other surface's owner (point validation)
//!   has no counterpart: Rust surfaces have no owner.
//! - **Points of `FindBoundaryStartPoints`.** Upstream takes a point from the block
//!   manager for every solution and leaks those it does not keep; here a solution's
//!   point is a local [`TsectPnt::zeroed`] value that gets its arena slot when it
//!   becomes a start point.
//! - **Touching points on a start point** (not upstream). `FindBoundaryStartPoints`
//!   drops a touching point on a start point for good; here it is kept aside, and
//!   `DoIntersection` adds it at the end when no curve found covers it
//!   ([`SurfaceIntersector::add_deferred_touching_points`]). A crossing curve through
//!   it that runs along the boundary curve it lies on is that touch and gives way to it
//!   ([`SurfaceIntersector::runs_along_boundary`]).
//! - **Points on a seam** (not upstream, solidcraft#19261). A point of a traced curve lies
//!   on the seam of a closed direction only where the intersection does. A boundary
//!   solution that is the seam's closest approach to the other surface, which it passes
//!   without meeting, is no start point (`BoundaryPointClass::beside_seam`, part 2; a
//!   degenerate one is a touching point as upstream). A corrected point of
//!   `ComputeNextPoint` on a seam the curve runs along is solved again to rounding, and
//!   the root inside the domain is taken (`root_beside_seam`).
//! - **Dead code.** The face edge branch of `FindBoundaryStartPoints`
//!   (`static constexpr bGWCAddEdgeThroughPoints = FALSE`: target curves beyond the
//!   four natural boundaries, `ApproximateCurve` of non-B-spline targets, through
//!   points, `RefinePoint` of edge crossings) and the parts of `TestPoint` behind
//!   `static bStopAtSingularity = FALSE` (stop at singular points, the final through
//!   and end point snapping of a boundary point) are unreachable upstream and not
//!   ported. The cycle back-edges of the plan (`topology.edge`, `topology.edgeuse_p1`,
//!   `topology.edgeuse_p3`, `topology.face_p4`) are all in the face edge branch.
//! - **Previous UVs.** `ComputeNextPoint` hands `RefinePoint` the address of the
//!   previous point's first UV position, which the callee may read as the array
//!   `m_vUVCurvePV` (`[uv0, duv0, uv1, duv1]`); that array is passed.
//! - **A step to a pole past a boundary it does not reach** (not upstream). Where the
//!   curve runs into a pole at the corner of a domain (a sphere's pole on its seam
//!   meridian), `ComputeNextPoint` clipped the step at the seam, short of the pole, though
//!   the refined point was not on the seam; the following short step to the pole left the
//!   pole point with an ill-conditioned UV tangent and singular parameter, and the trims
//!   failed the body check. Such a step goes on to the pole
//!   ([`SurfaceIntersector::pole_corner_step`]).
//! - **Boundary curve intervals** (not upstream). `FindBoundaryStartPoints` intersects
//!   each iso boundary curve with the other surface over the domain's interval
//!   (`sIntervals`), though the curve's trim to that domain can end it at a knot just
//!   inside it (a short end span of a rational curve snapped to the knot, or a
//!   degenerate one removed). The solve then returned range ends outside the curve, and
//!   trimming the curve to them failed (#17450). The interval is the domain's within
//!   the curve's own, so its ends are the curve's where the curve is the shorter.
//! - **Unported callees.**
//!   `SmSurface::DropAndTrimCurve`'s trace (`intersect.surface_drop_curve`, through
//!   [`Surface::drop_and_trim_curve`]) return [`SolidError::Unported`], which always propagates (also where upstream
//!   ignores the status).
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks (graphics, dumps), the
//!   `SM_ASSERT`s (no-ops in release builds) and the user pointers
//!   (`m_apUserPointer`, not modelled by [`TsectPnt`]).

use crate::blend::blend_corner::on_face::{bezier_pieces, pieces_rounding, Hom};
use crate::blend::fillet_law::FilletLaw;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::intersect::IntersectFailure;
use crate::error::{Failure, Result, SolidError};
use crate::geom::axis2_placement::axes_are_orthonormal;
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionEnd, SolutionObject, SolutionType,
};
use crate::geom::tol::{is_zero, ZONE_TOL_3D};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_drop_lib::knot_lines::{KnotLine, KnotLines};
use crate::kernel::Kernel;
use crate::math::{max2, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::surface::implicit::AnalyticSupport::{self, Cylinder, Torus};
use crate::surface::surface::p1::{
    evaluate_1st_derivatives, LentSurfaceCache, SurfaceSolveContext,
};
use crate::surface::surface::p2::surface_cache;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::surface::surface_cache::p1::{read_caches, CacheReader, SurfaceCacheState};
use crate::surface::surface_cache::{SolveModes, SurfaceCache};
use crate::topology::ObjectHandle;
use std::sync::Arc;

use super::p1::{
    compute_curve_type, is_point_on_tsect_curve, IntersectionPointType, SrfIndex,
    SurfaceIntersector, TsectId, TsectPnt, MAX_USER_DOUBLES,
};
use super::p2::{LawPointOptions, TsectCurves};
use super::tangent_curves::remove_curve;

const OP_FBSP: &str =
    "intersect::surface_intersector::p3::SurfaceIntersector::find_boundary_start_points";
const OP_NEXT: &str = "intersect::surface_intersector::p3::SurfaceIntersector::compute_next_point";
const OP_UPDATE: &str =
    "intersect::surface_intersector::p3::SurfaceIntersector::update_tsect_point";
const OP_TEST: &str = "intersect::surface_intersector::p3::SurfaceIntersector::test_point";
const OP_ALONG: &str =
    "intersect::surface_intersector::p3::SurfaceIntersector::runs_along_boundary";

/// What the traces on this thread do where they cross a `C0` knot line
/// ([`SurfaceIntersector::cross_knot_line`], [`SurfaceIntersector::corner_at_crossing`],
/// [`SurfaceIntersector::crossing_at_smooth_knot`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KnotStops {
    /// They stop on it; whether one has since [`noting_knot_stops`] began.
    Made(bool),
    /// They run on over it, as they did before they stopped there (#32914).
    None,
}

std::thread_local! {
    static KNOT_STOPS: core::cell::Cell<KnotStops> =
        const { core::cell::Cell::new(KnotStops::Made(false)) };
}

/// `f` with [`KNOT_STOPS`] at `during`, put back as it was afterwards, also by a panic; and what
/// it was at the end of `f`.
fn with_knot_stops<T>(during: KnotStops, f: impl FnOnce() -> T) -> (T, KnotStops) {
    struct Restore(KnotStops);
    impl Drop for Restore {
        fn drop(&mut self) {
            // (a stop made meanwhile is one of the run around it too)
            KNOT_STOPS.with(|c| {
                if !(matches!(self.0, KnotStops::Made(_)) && c.get() == KnotStops::Made(true)) {
                    c.set(self.0);
                }
            });
        }
    }
    let before = KNOT_STOPS.with(|c| c.replace(during));
    let _restore = Restore(before);
    let out = f();
    (out, KNOT_STOPS.with(core::cell::Cell::get))
}

/// `f`, and whether a trace on this thread stopped on a `C0` knot line in it.
pub fn noting_knot_stops<T>(f: impl FnOnce() -> T) -> (T, bool) {
    if KNOT_STOPS.with(core::cell::Cell::get) == KnotStops::None {
        return (f(), false);
    }
    let (out, stops) = with_knot_stops(KnotStops::Made(false), f);
    (out, stops == KnotStops::Made(true))
}

/// `f`, with the traces on this thread running on over `C0` knot lines: for a curve that was not
/// found with the stops there (#37198). Beside a rail a round and the face it touches are almost
/// tangent, and the step after a stop can end on the round's boundary, short of the curve's end.
pub fn without_knot_stops<T>(f: impl FnOnce() -> T) -> T {
    with_knot_stops(KnotStops::None, f).0
}

/// Solved `C0` knot-line crossing: UV positions on both surfaces, 3D point, and arriving
/// evaluation sides.
struct KnotCrossing {
    uvs: [Point2; 2],
    pos: Point3,
    sides: [(Side, Side); 2],
}

/// How near along the curve a start point or a step's end is taken for a point of a `C0` knot
/// line, in tolerances (tangency-labs/solidcraft#36906): the span between the two is too short
/// for an edge.
const KNOT_LINE_REACH: f64 = 10.0;

/// [`KNOT_LINE_REACH`] along a curve that runs as `along` in the domain at the speed `speed` in
/// space, in `u` and in `v`; at most a thousandth of the domain, for a tolerance so coarse that
/// the reach is no longer near.
fn knot_line_uv_reach(tol: f64, along: Vec2, speed: f64, domain: &Extent2d) -> [f64; 2] {
    let reach = |d: f64, size: f64| (d.abs() / speed * KNOT_LINE_REACH * tol).min(size * 1e-3);
    [
        reach(along.x, domain.u_interval().length()),
        reach(along.y, domain.v_interval().length()),
    ]
}

/// One evaluation of the crossing surface (along the knot line) and the other surface.
struct KnotEval {
    pc: Point3,
    dc_dw: Vec3,
    po: Point3,
    duo: Vec3,
    dvo: Vec3,
}

/// The step to a pole of [`SurfaceIntersector::pole_corner_step`] (not upstream) and the
/// degenerate boundary it reaches.
#[derive(Debug, Clone, Copy)]
struct PoleCorner {
    /// The step along the UV tangents.
    step: f64,
    /// The surface with the pole.
    srf: SrfIndex,
    /// Whether the degenerate boundary is one of constant v (else of constant u).
    on_v_boundary: bool,
    /// The parameter of the degenerate boundary.
    bound: f64,
    /// The UV tolerance "on the boundary" is measured with.
    uv_tol: f64,
    /// The pole: the surface's point at the corner its singularity was tested at.
    pole: Point3,
}

impl PoleCorner {
    /// The refined UV point `uvs` on the surface with the pole.
    fn uv(&self, uvs: [Point2; 2]) -> Point2 {
        let [uv0, uv1] = uvs;
        if self.srf == SrfIndex::First {
            uv0
        } else {
            uv1
        }
    }

    /// Whether the refined UV points `uvs` are on the degenerate boundary.
    fn on_boundary(&self, uvs: [Point2; 2]) -> bool {
        let uv = self.uv(uvs);
        let at = if self.on_v_boundary { uv.y } else { uv.x };
        (at - self.bound).abs() <= self.uv_tol
    }
}

/// The outputs of [`SurfaceIntersector::compute_next_point`].
#[allow(clippy::struct_excessive_bools)] // step flags propagated directly to the tracer
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NextPoint {
    /// `rbFoundGoodPoint`: the next point passed the direction, angle and deviation
    /// tests.
    pub found_good_point: bool,
    /// `rdDeviationFound`: the largest curve/surface distance of the span test
    /// points; `None` when upstream leaves it unset.
    pub deviation_found: Option<f64>,
    /// `rdAngleFoundRad`: the angle between the two curve tangents; `None` when
    /// upstream leaves it unset.
    pub angle_found_rad: Option<f64>,
    /// `rbClipped`: the step was shortened at a domain boundary or a C0 knot line.
    pub clipped: bool,
    /// `rbBoundaryHit`: the step leaves a domain (or the next point could not be
    /// evaluated); the trace ends.
    pub boundary_hit: bool,
    /// The previous point already reached a terminal singular contact (such as a
    /// torus-cylinder tacnode); end the trace without step-halving retries.
    pub terminal_contact: bool,
}

impl TsectPnt {
    /// A point as `m_vTSPntMgr.GetNewElement()` hands it out: zero-filled memory,
    /// never constructed (type `SM_IP_UNDEFINED`, parameter types `SM_EP_START`,
    /// every vector and value zero).
    #[must_use]
    pub const fn zeroed() -> Self {
        Self {
            point_type: IntersectionPointType::Undefined,
            uv_param_type: [[ExtentPointType::Start; 2]; 2],
            uv_curve_pv: [[Vec2::new(0.0, 0.0); 2]; 2],
            surface_pv: [[[Vec3::ZERO; 3]; 3]; 2],
            curve_pv: [Vec3::ZERO; 2],
            curve_parameter: 0.0,
            tangent_plane_angle_rad: 0.0,
            deviation: 0.0,
            start_gap: 0.0,
            user_doubles: [0.0; MAX_USER_DOUBLES],
            user_pointer: [None, None],
            corner: false,
        }
    }
}

/// `rSol.m_vStart[i]` / `m_vEnd[i]`.
fn par(e: &SolutionEnd, i: usize) -> f64 {
    e.parameters.get(i).copied().unwrap_or(0.0)
}

/// Removes `id` from a point list (`SmTList::Remove`).
fn unlink(list: &mut Vec<TsectId>, id: TsectId) {
    if let Some(pos) = list.iter().position(|&x| x == id) {
        list.remove(pos);
    }
}

/// A status upstream ignores (`Unported` propagates).
fn ignored<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// How far along a side of a surface's domain, as a part of its length, [`shared_boundary_end`]
/// looks whether the side runs on along the other surface's: far enough that two circles that
/// touch are apart by more than the tolerance.
const SHARED_SIDE_STEP: f64 = 1.0 / 32.0;

/// The least sine of the angle at which two surfaces' sides count as crossing in a point
/// ([`shared_boundary_end`]), 5.7 degrees: two circles that touch within the tolerance still
/// meet at the square root of tolerance over radius (0.03 at 4e-5 on a radius of 0.1).
const SIDES_CROSS_SINE: f64 = 0.1;

/// The unit tangent at `uv` of the side of `surface`'s domain that runs through it, along v
/// where `along_v` and else along u; `None` where the side is collapsed into a point there or
/// the surface has no first partial.
///
/// # Errors
///
/// [`SolidError::Unported`] and a cancellation.
fn side_tangent(k: &Kernel, surface: &Surface, uv: Point2, along_v: bool) -> Result<Option<Vec3>> {
    let (du, dv) = (usize::from(!along_v), usize::from(along_v));
    let partials = ignored(surface.evaluate(k, uv, du, dv, EvaluateFlags::default()))?;
    Ok(partials
        .as_ref()
        .and_then(|rows| rows.get(du)?.get(dv))
        .and_then(|d| d.unitize().ok()))
}

/// Not upstream (tangency-labs/solidcore#3718): the end of a trace that runs into a side of one
/// surface's domain whose curve lies on the other surface: a boundary the two surfaces share.
///
/// Both surfaces contain such a boundary curve, so it is itself a branch of their intersection,
/// and a crossing branch meets it at a junction where the surfaces are tangent. Within the
/// tolerance of the junction the two surfaces are within the tolerance of each other along the
/// boundary, and the trace's steps creep along it in that band without reaching the side to
/// rounding, which the boundary test needs: on a loft's circular end and the tapered wall
/// extruded from it, two more steps of 9.2e-5 together, their tangents zig-zagging by 2e-5 in
/// height, a span the validity check refuses as a cusp. Splitting the boundary edge at the
/// first of those steps then left a stub edge and a second vertex beside the junction's.
///
/// The step `next` ends the trace when it comes within `tol` of a side of a surface's domain
/// from farther than `tol` (`prev` beyond it: a trace that runs along the side is left as it
/// was), and the side's point there lies on a side of the other surface's domain within `tol`; ten times `tol`
/// where `next` is a tangent or singular point, which the corrector solves to that (the
/// issue's step lands 1.25e-5 above the circle at a tolerance of 5e-6, the surfaces' planes
/// 5e-7 rad apart). And the two sides run along each other from there, or cross there: two
/// circles that only touch there are no shared boundary, and the trace runs on. Where the
/// sides cross (a round's rail that ends on the edge of the wall it runs into, on a thickened
/// loft, #36577), the trace goes through the point where they do and runs along at most one of
/// them, so it leaves the domain of the other there: the corner is its end. The end is that
/// point, with both surfaces' parameters and `prev`'s tangent, the branch the trace is on (at
/// the junction the surfaces' normals are parallel and give none), as at a junction of two
/// traced branches ([`super::p4`]'s `end_on_previous_tangent`, #26766). `None` otherwise.
///
/// # Errors
///
/// [`SolidError::Unported`] and a cancellation; an unknown point id is
/// [`SolidError::InvalidInput`].
fn shared_boundary_end<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    next: TsectId,
    tol: f64,
) -> Result<Option<TsectId>> {
    if !(tol.is_finite() && tol > 0.0) {
        return Ok(None);
    }
    let prev_tsp = v.intersector().point(prev)?.clone();
    let next_tsp = v.intersector().point(next)?.clone();
    let tangent = prev_tsp.crv_deriv();
    let len = tangent.length();
    if len <= EFF_ZERO {
        return Ok(None);
    }
    // a point where the surfaces are tangent is solved to ten times the tolerance
    // (`refine_point`), and so is its distance to the side read
    let tangent_there = matches!(
        next_tsp.point_type,
        IntersectionPointType::Singularity
            | IntersectionPointType::TangentPoint
            | IntersectionPointType::TangentCurve
    );
    let tol = if tangent_there { 10.0 * tol } else { tol };
    // outward directions of a domain's sides, in the order `sides_of` gives them
    let outward = [
        Vec2::new(-1.0, 0.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, -1.0),
        Vec2::new(0.0, 1.0),
    ];
    for (s, o) in [
        (SrfIndex::First, SrfIndex::Second),
        (SrfIndex::Second, SrfIndex::First),
    ] {
        let domain = *at(&v.intersector().uv_domains, s);
        let other_domain = *at(&v.intersector().uv_domains, o);
        let surface = v.intersector().surface(s);
        let other = v.intersector().surface(o);
        // the point of each side of `d` nearest to a parameter point: u or v held on the side
        let sides_of = |d: &Extent2d, uv: Point2| {
            let (lo, hi) = (d.min(), d.max());
            [
                Point2::new(lo.x, uv.y),
                Point2::new(hi.x, uv.y),
                Point2::new(uv.x, lo.y),
                Point2::new(uv.x, hi.y),
            ]
        };
        let sides = |uv: Point2| sides_of(&domain, uv);
        let near = |uv: Point2, at: Point3| -> Result<Option<Point3>> {
            Ok(ignored(surface.evaluate_point(k, uv))?.filter(|on| on.distance(at) <= tol))
        };
        // the trace's direction in this domain: its own at `next`, or the previous point's
        // where the surfaces are tangent and `next`'s gives no reliable one
        let heading = if tangent_there {
            prev_tsp.uv_deriv(s)
        } else {
            next_tsp.uv_deriv(s)
        };
        let heading_len = heading.length();
        for ((side, prev_side), out) in sides(next_tsp.uv_pos(s))
            .into_iter()
            .zip(sides(prev_tsp.uv_pos(s)))
            .zip(outward)
        {
            // heading out through the side: a curve that only grazes it and turns back
            // (along the side at `next`) runs on, and is no end
            if !(heading_len > EFF_ZERO && heading.dot(out) > EFF_ZERO_SQRT * heading_len) {
                continue;
            }
            let Some(on_side) = near(side, next_tsp.crv_pos())? else {
                continue;
            };
            if near(prev_side, prev_tsp.crv_pos())?.is_some() {
                continue;
            }
            let solved = super::p1::surface_local_point_solve(
                k,
                other,
                &other_domain,
                on_side,
                next_tsp.uv_pos(o),
            );
            let Some((true, [a, b])) = ignored(solved)? else {
                continue;
            };
            let other_uv = Point2::new(a, b);
            if ignored(other.evaluate_point(k, other_uv))?.is_none_or(|q| q.distance(on_side) > tol)
            {
                continue;
            }
            // a side of the other surface's domain too: a curve only one surface bounds there
            // (a round's contact edge on the cylinder it leaves, #15417's G2 joins) is a curve
            // the trace may run beside, not an end
            let mut on_other_side = false;
            // whether one of them crosses this side there, rather than runs along or touches it
            let mut crosses = false;
            let own = side_tangent(k, surface, side, out.x != 0.0)?;
            for (q, across) in sides_of(&other_domain, other_uv).into_iter().zip(outward) {
                if ignored(other.evaluate_point(k, q))?.is_none_or(|q| q.distance(on_side) > tol) {
                    continue;
                }
                on_other_side = true;
                if let (Some(own), Some(its)) = (own, side_tangent(k, other, q, across.x != 0.0)?) {
                    crosses |= own.cross(its).length() > SIDES_CROSS_SINE;
                }
            }
            if !on_other_side {
                continue;
            }
            // and the side runs on along it: two sides that only touch at this point (a round's
            // foot circle that just reaches the foot of the boss beside it) are no boundary the
            // surfaces share, and the trace crosses there
            let mut runs_on = crosses;
            for step in [-SHARED_SIDE_STEP, SHARED_SIDE_STEP] {
                if runs_on {
                    break;
                }
                let mut uv = side;
                if out.x == 0.0 {
                    uv.x += step * (domain.max().x - domain.min().x);
                } else {
                    uv.y += step * (domain.max().y - domain.min().y);
                }
                if !domain.contains_point(uv, 0.0) {
                    continue;
                }
                // a side collapsed into a point (a cone's apex) runs along nothing
                let Some(further) =
                    ignored(surface.evaluate_point(k, uv))?.filter(|q| q.distance(on_side) > tol)
                else {
                    continue;
                };
                let solved = super::p1::surface_local_point_solve(
                    k,
                    other,
                    &other_domain,
                    further,
                    other_uv,
                );
                let Some((true, [a, b])) = ignored(solved)? else {
                    continue;
                };
                for q in sides_of(&other_domain, Point2::new(a, b)) {
                    runs_on |= ignored(other.evaluate_point(k, q))?
                        .is_some_and(|q| q.distance(further) <= tol);
                }
            }
            if !runs_on {
                continue;
            }
            let uvs = match s {
                SrfIndex::First => [side, other_uv],
                SrfIndex::Second => [other_uv, side],
            };
            let mut end_tsp = TsectPnt::zeroed();
            end_tsp.point_type = IntersectionPointType::Unknown;
            if ignored(v.compute_point_values(k, uvs, &mut end_tsp, Some(&prev_tsp), None))?
                .is_none()
            {
                continue;
            }
            // the branch the trace is on, not the one the junction's values name: the trace's
            // tangent at `prev` reflected across the chord to the end, the end tangent of a
            // circular arc through both (exact there, and the same tangent on a straight run).
            // `prev`'s own tangent at the end bent a curved branch's last span: on two sweeps
            // of one circle meeting past their tangent point (#17223's test), a 0.66 mm chord
            // of a 20 mm arc came out 0.01004 off, over the body's 0.01 tolerance.
            let start = tangent / len;
            let chord = end_tsp.crv_pos() - prev_tsp.crv_pos();
            let chord_len = chord.length();
            *end_tsp.crv_deriv_mut() = if chord_len > EFF_ZERO {
                let along = chord / chord_len;
                along * (2.0 * along.dot(start)) - start
            } else {
                start
            };
            if ignored(super::p2::drop_crv_deriv(&mut end_tsp))?.is_none() {
                continue;
            }
            end_tsp.curve_parameter =
                prev_tsp.curve_parameter + end_tsp.crv_pos().distance(prev_tsp.crv_pos());
            return Ok(Some(v.intersector_mut().alloc_point(end_tsp)));
        }
    }
    Ok(None)
}

/// `a[srf]`.
const fn at<T>(a: &[T; 2], s: SrfIndex) -> &T {
    match s {
        SrfIndex::First => &a[0],
        SrfIndex::Second => &a[1],
    }
}

/// `a[srf]`, mutable.
fn at_mut<T>(a: &mut [T; 2], s: SrfIndex) -> &mut T {
    match s {
        SrfIndex::First => &mut a[0],
        SrfIndex::Second => &mut a[1],
    }
}

/// The cache of surface `i` (0 or 1) among `caches`: the last one when there are fewer
/// (a self intersection passes one), [`IntersectFailure::NoSurfaceCaches`] for none.
fn cache_mut<T>(caches: &mut [T], i: usize) -> Result<&mut T> {
    match caches.split_last_mut() {
        Some((last, init)) => Ok(init.get_mut(i).unwrap_or(last)),
        None => Err(SolidError::intersect(
            OP_FBSP,
            IntersectFailure::NoSurfaceCaches,
        )),
    }
}

/// As [`cache_mut`], shared.
fn cache_ref<T>(caches: &[T], i: usize) -> Result<&T> {
    match caches.split_last() {
        Some((last, init)) => Ok(init.get(i).unwrap_or(last)),
        None => Err(SolidError::intersect(
            OP_FBSP,
            IntersectFailure::NoSurfaceCaches,
        )),
    }
}

/// `SrfIndex` of `m_cpSurface[i]`.
const fn srf(i: usize) -> SrfIndex {
    if i == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    }
}

/// A boundary start point waiting for classification: the point, the boundary curve
/// point and the index of the other surface (`sDegeneratePoints`, `s3DPoints`,
/// `sSurfIndex`), and the boundary curve itself (not upstream; for
/// [`SurfaceIntersector::add_deferred_touching_points`]).
struct DegeneratePoint {
    point: TsectPnt,
    curve_point: Point3,
    surf_index: SrfIndex,
    boundary: Curve,
}

/// A touching point [`SurfaceIntersector::find_boundary_start_points`] left out because
/// a start point lies on it. Upstream drops it for good, on the premise that the curve
/// traced from that start point covers it;
/// [`SurfaceIntersector::add_deferred_touching_points`] checks that premise once every
/// curve is found.
#[derive(Debug, Clone)]
pub(crate) struct DeferredTouching {
    /// The touching point: its 3D point (the average of the boundary curve point and
    /// the other surface's point) and the intersection point it came from.
    point: Point3,
    tsp: TsectPnt,
    /// The boundary curve the point lies on.
    boundary: Curve,
}

#[cfg(test)]
impl DeferredTouching {
    /// A deferred touching point at `point` from `tsp`, on the boundary curve
    /// `boundary`.
    pub(crate) fn new(point: Point3, tsp: TsectPnt, boundary: Curve) -> Self {
        Self {
            point,
            tsp,
            boundary,
        }
    }
}

/// Appends the touching curve of `tsp` to `out`: degenerate 3D and UV curves at
/// `point` and the UV points of `tsp`, of type touching, deviated by the distance
/// between `tsp`'s surface points (the degenerate point branch of
/// `FindBoundaryStartPoints`).
pub(crate) fn push_touching_curve(
    out: &mut TsectCurves,
    point: Point3,
    tsp: &TsectPnt,
) -> Result<()> {
    // 3D curve, then the UV curves
    let c3 = BSplineCurve::create_degenerate_curve(3, point)?;
    out.curves_3d.push(Curve::from(c3));
    let c0 = BSplineCurve::create_degenerate_curve(2, Vec3::from(tsp.uv_pos(SrfIndex::First)))?;
    out.uv_curves[0].push(Curve::from(c0));
    let c1 = BSplineCurve::create_degenerate_curve(2, Vec3::from(tsp.uv_pos(SrfIndex::Second)))?;
    out.uv_curves[1].push(Curve::from(c1));

    // deviation and type: the two surfaces' points apart, and (#34749 review) at least the
    // emitted point's distance from each of them, so it lies within its deviation of both
    // surfaces wherever the caller put it (a degenerate contact emits a midpoint)
    let (first, second) = (tsp.srf_pos(SrfIndex::First), tsp.srf_pos(SrfIndex::Second));
    let dist = first
        .distance(second)
        .max(point.distance(first))
        .max(point.distance(second));
    out.deviations.push(dist);
    out.curve_types.push(TsectCurveType::Touching);
    Ok(())
}

/// The working lists of [`SurfaceIntersector::find_boundary_start_points`].
#[derive(Default)]
struct BoundaryWork {
    /// `sEdgeCrossings`.
    edge_crossings: Vec<TsectPnt>,
    /// `sDegeneratePoints`, `s3DPoints`, `sSurfIndex`.
    degenerate: Vec<DegeneratePoint>,
}

/// Certify the narrow case of a polynomial quadratic boundary against an
/// axis-aligned bilinear grid. Both parameters must be on the same monotone
/// side of the quadratic's turning point, and a better solve must witness
/// the only plane root on that side. Anything outside this case is unchanged.
fn redundant_quadratic_grid_seed(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    boundary: &Curve,
    interval: &Extent1d,
    seed: &Solution<()>,
    solutions: &[Solution<()>],
    mut admitted_crossing: impl FnMut(f64, Point2) -> bool,
) -> Option<bool> {
    let SurfaceKind::BSpline(grid) = surface.kind() else {
        return None;
    };
    let net = grid.gw_nurb()?;
    if net.degrees() != (1, 1) {
        return None;
    }
    let points = net.cpts();
    let mut points = points.iter().flatten();
    let first = points.next()?.to_array();
    let unit = |p: [f64; 4]| {
        p.iter().all(|x| x.is_finite())
            && p[2] != crate::nurbs::math::NOZ
            && (p[3] == 1.0 || p[3] == crate::nurbs::math::NOW)
    };
    if !unit(first) {
        return None;
    }
    let mut constant = [true; 3];
    for p in points {
        let q = p.to_array();
        if !unit(q) {
            return None;
        }
        for ((same, x), f) in constant.iter_mut().zip(q).zip(first) {
            *same &= x == f;
        }
    }
    let mut axes = (0..3).filter(|&i| constant.get(i).copied().unwrap_or(false));
    let axis = axes.next()?;
    if axes.next().is_some() {
        return None;
    }
    let pieces = crate::blend::blend_corner::on_face::bezier_spans(k, boundary).ok()??;
    let [([lo, hi], points)] = pieces.as_slice() else {
        return None;
    };
    let [a, b, c] = points.as_slice() else {
        return None;
    };
    if *lo != interval.min() || *hi != interval.max() || hi <= lo {
        return None;
    }
    if [a, b, c].into_iter().any(|p| p[3] != 1.0) {
        return None;
    }
    let plane = *first.get(axis)?;
    let [a0, a1, a2] = [*a.get(axis)?, *b.get(axis)?, *c.get(axis)?];
    let eps = 128.0
        * f64::EPSILON
        * plane
            .abs()
            .max(a0.abs())
            .max(a1.abs())
            .max(a2.abs())
            .max(1.0);
    let [p0, p1, p2] = [a0 - plane, a1 - plane, a2 - plane];
    let (d0, d1) = (p1 - p0, p2 - p1);
    if d0.abs() <= eps || d1.abs() <= eps || d0.is_sign_positive() == d1.is_sign_positive() {
        return None;
    }
    let pivot = d0 / (d0 - d1);
    let norm = |t: f64| (t - *lo) / (*hi - *lo);
    let s = norm(par(&seed.start, 0));
    // Neither an endpoint nor a seed at the turning point is considered here.
    let margin = EFF_ZERO_SQRT;
    if !(s > margin && s < 1.0 - margin && (s - pivot).abs() > margin) {
        return None;
    }
    let offset = |t: f64| (1.0 - t) * ((1.0 - t) * p0 + t * p1) + t * ((1.0 - t) * p1 + t * p2);
    let pivot_offset = offset(pivot);
    let side_offset = if s < pivot { p0 } else { p2 };
    if !(offset(s).abs() > eps
        && seed.start.solution_value > eps
        && pivot_offset.abs() > eps
        && side_offset.abs() > eps
        && pivot_offset.is_sign_positive() != side_offset.is_sign_positive())
    {
        return None;
    }
    Some(solutions.iter().any(|hit| {
        if hit.solution_type != SolutionType::SingleValue || hit.start.solution_value.abs() > eps {
            return false;
        }
        let t = par(&hit.start, 0);
        let u = norm(t);
        if !(u > margin
            && u < 1.0 - margin
            && (u - pivot).abs() > margin
            && (u < pivot) == (s < pivot)
            && offset(u).abs() <= eps)
        {
            return false;
        }
        let uv = Point2::new(par(&hit.start, 1), par(&hit.start, 2));
        if !domain.contains_point(uv, EFF_ZERO) {
            return false;
        }
        match (boundary.evaluate_point(k, t), surface.evaluate_point(k, uv)) {
            (Ok(p), Ok(q)) => p.distance(q) <= eps && admitted_crossing(t, uv),
            _ => false,
        }
    }))
}

impl SurfaceIntersector<'_> {
    // ---- boundary start points ---------------------------------------------------------

    /// Finds intersection start points on the natural boundaries
    /// (`FindBoundaryStartPoints`): for each surface whose edges are used
    /// (`use_surface_edges`), each non-degenerate boundary iso curve of its domain
    /// (minimum u, minimum v, maximum u, maximum v, within `this_approx_tol_3d / 3` of
    /// the surface) whose box, expanded by `this_approx_tol_3d`, meets
    /// `intersection_box` is intersected with the other surface.
    ///
    /// A point solution (or a range shorter than a hundredth of the boundary, refined
    /// by a local curve solve) off the surface singularities is evaluated; a
    /// degenerate one (touching, [`SurfaceIntersector::classify_boundary_start_point_intersection`])
    /// becomes a degenerate output curve of type touching unless it is on an output
    /// curve or a start point (one on a start point is kept aside for
    /// [`SurfaceIntersector::add_deferred_touching_points`]); else, unless it is on an output curve, it becomes a
    /// start point (crossings on the other surface's boundary last). A longer range
    /// whose end deviations differ by less than a factor of 100 and whose middle is on
    /// no output curve becomes an output curve: the boundary curve trimmed to it and
    /// dropped onto both surfaces, kept when within `this_approx_tol_3d` of both, with
    /// its type; start points and crossings on it are then dropped.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a surface without a surface cache; those of the iso
    /// curves, the bounding boxes, the evaluations, the trims and the curve solves;
    /// [`SolidError::Unported`] from unported callees.
    pub fn find_boundary_start_points(
        &mut self,
        k: &Kernel,
        intersection_box: &Extent3d,
        out: &mut TsectCurves,
    ) -> Result<()> {
        // get surface caches (NER: no cache is SM_ERR_NULL_POINTER)
        let get = |i: SrfIndex| match surface_cache::<SrfIndex>(k, self.surface(i), Some(i)) {
            Ok(c) => Ok(c),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(e) => Err(
                Failure::new(OP_FBSP, IntersectFailure::SurfaceCacheNotBuilt)
                    .caused_by(e)
                    .into_error(),
            ),
        };
        let mut caches = vec![get(SrfIndex::First)?];
        if !self.doing_self_intersection {
            caches.push(get(SrfIndex::Second)?);
        }

        self.find_boundary_start_points_with_caches(k, &mut caches, intersection_box, out)
    }

    /// [`SurfaceIntersector::find_boundary_start_points`] with the given surface
    /// caches: `caches[0]` of the first surface, `caches[1]` (or `caches[0]` when only
    /// one is given, as for a self intersection) of the second. Their iso boundary
    /// curves are used, and the boundary curve solves on them run with boundary curve
    /// processing on (upstream sets the caches' flag for the call,
    /// `SmTemporaryChangeValue`); the caches keep their flags.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without a cache; else as
    /// [`SurfaceIntersector::find_boundary_start_points`].
    pub fn find_boundary_start_points_with_caches<O: Copy + PartialEq>(
        &mut self,
        k: &Kernel,
        caches: &mut [SurfaceCache<O>],
        intersection_box: &Extent3d,
        out: &mut TsectCurves,
    ) -> Result<()> {
        self.find_boundary_start_points_with_queries(k, caches, intersection_box, out, None)
    }

    /// [`SurfaceIntersector::find_boundary_start_points_with_caches`] with the face
    /// classifications of the caller's context for trimmed caches: the boundary
    /// curve intersections' point solves test their fast-drop solutions against the
    /// face of a trimmed cache with point testing on (`GlobalPointSolve` reaching
    /// `pFace->PointClassify`).
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::find_boundary_start_points_with_caches`], and those of
    /// the classifications.
    pub fn find_boundary_start_points_with_queries<O: Copy + PartialEq>(
        &mut self,
        k: &Kernel,
        caches: &mut [SurfaceCache<O>],
        intersection_box: &Extent3d,
        out: &mut TsectCurves,
        queries: Option<&dyn FaceQueries<O>>,
    ) -> Result<()> {
        // Turn on boundary curve processing to force LocalSolve to look for drop
        // points on boundary curves: the solves run with it on, each cache's point
        // testing as it is (the caches keep their flags).
        // (without a cache the body fails before any solve: its modes are not read)
        let boundary_on = |c: &SurfaceCache<O>| SolveModes {
            process_boundary_curves: true,
            ..c.solve_modes()
        };
        let first = caches.first().map_or(
            SolveModes {
                point_test_enabled: false,
                process_boundary_curves: true,
            },
            boundary_on,
        );
        let second = caches.get(1).map_or(first, boundary_on);
        read_caches(caches, |caches| {
            self.find_boundary_start_points_under(
                k,
                caches,
                [first, second],
                intersection_box,
                out,
                queries,
            )
        })
    }

    /// (not upstream, solidcraft#38812) Whether the boundary curve with box `bbox`, one of the
    /// surface's four `boundaries`, is a point but for rounding: a cone extended to its tip
    /// has one there, whose points come out some 1e-11 apart where its rim is 100 out, and
    /// [`Curve::is_degenerate`] measures them against the tip's own coordinates only. The
    /// surface's points carry rounding of the size of its largest coordinates, so the box is
    /// measured against those. A solve on such a curve finds no span in it and fails.
    ///
    /// # Errors
    ///
    /// Those of the boundaries' boxes.
    fn is_rounding_of_a_point(
        &self,
        k: &Kernel,
        bbox: &Extent3d,
        boundaries: &[Curve],
    ) -> Result<bool> {
        let size = bbox.min().distance(bbox.max());
        if size > self.this_approx_tol_3d {
            return Ok(false);
        }
        let mut largest = 0.0_f64;
        for curve in boundaries {
            let request = BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            };
            let boxes =
                curve.calculate_bounding_box(k, &curve.natural_interval(), request, true)?;
            if let Some(b) = boxes.normal {
                for p in [b.min(), b.max()] {
                    largest = largest.max(p.x.abs()).max(p.y.abs()).max(p.z.abs());
                }
            }
        }
        Ok(size <= EFF_ZERO * (1.0 + largest))
    }

    /// [`SurfaceIntersector::find_boundary_start_points_with_queries`] whose solves
    /// on `caches[i]` run in `modes[i]` (indexed as the caches are), not in the
    /// caches' own modes; the caches are only read, their iso boundary curves kept by
    /// their readers.
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::find_boundary_start_points_with_queries`].
    #[allow(clippy::too_many_lines)]
    pub(crate) fn find_boundary_start_points_under<O: Copy + PartialEq>(
        &mut self,
        k: &Kernel,
        caches: &mut [CacheReader<'_, O>],
        modes: [SolveModes; 2],
        intersection_box: &Extent3d,
        out: &mut TsectCurves,
        queries: Option<&dyn FaceQueries<O>>,
    ) -> Result<()> {
        if caches.is_empty() {
            return Err(SolidError::intersect(
                OP_FBSP,
                IntersectFailure::NoSurfaceCaches,
            ));
        }
        let mut work = BoundaryWork::default();
        self.deferred_touching.clear();
        // sIntervals keeps its values from surface to surface (SetMinMax failures)
        let mut intervals = [Extent1d::new(); 4];

        // for both surfaces - gather and intersect surf NaturalBoundaryCurves with
        // the other surface
        for l_srf in 0..2_usize {
            let this = srf(l_srf);
            let other = srf(1 - l_srf);

            // skip surfaces marked as not using Surface edges
            if !*at(&self.use_surface_edges, this) {
                continue;
            }

            let domain = *at(&self.uv_domains, this);
            let other_domain = *at(&self.uv_domains, other);

            // Get thisSurface->3DBoundaryCurves: [0] min u, [1] min v, [2] max u,
            // [3] max v
            let cache = cache_mut(caches, l_srf)?;
            let iso = cache.iso_boundary_curves(k, &domain, self.this_approx_tol_3d / 3.0)?;

            // add the intervals of the iso curves (statuses ignored upstream, passed on
            // as the fork does, bcc6f01)
            for (ii, ivl) in intervals.iter_mut().enumerate() {
                if ii % 2 == 1 {
                    ivl.set_min_max(domain.min().x, domain.max().x)?;
                } else {
                    ivl.set_min_max(domain.min().y, domain.max().y)?;
                }
            }

            // (not upstream, #26359) the one copy of OtherSurface's cache that the solves
            // of this surface's boundary curves read: nothing changes that cache while
            // they run (the caches are only read below)
            let mut lent = None;

            // for every TargetCurve - intersect ThisSurface->BoundaryCurves with
            // OtherSurface
            for (l_crv, tgt) in iso.curves.iter().enumerate() {
                let norm_param = if l_crv < 2 { 0.0 } else { 1.0 };
                let l_coord = l_crv % 2;
                let l_side = usize::from(l_crv >= 2);
                // the boundary curve's own interval within the domain's: its trim to the
                // domain may end it at a knot just inside (a short end span kept or removed),
                // and a solve over the domain's interval then finds ends outside the curve
                let Ok(bsc_ivl) = intervals
                    .get(l_crv)
                    .copied()
                    .unwrap_or_default()
                    .intersect(&tgt.natural_interval())
                else {
                    continue;
                };

                // skip degenerate TargetCurves
                if tgt.is_degenerate(k, EFF_ZERO, Some(&bsc_ivl))? {
                    continue;
                }

                // BoundaryCurve BBox + Tol
                let boxes = tgt.calculate_bounding_box(
                    k,
                    &bsc_ivl,
                    BoundingBoxRequest {
                        normal: true,
                        pseudo: false,
                        polar: false,
                    },
                    true,
                )?;
                let mut bbox = boxes.normal.unwrap_or_default();
                if self.is_rounding_of_a_point(k, &bbox, &iso.curves)? {
                    continue;
                }
                bbox.expand_absolute(self.this_approx_tol_3d);

                // when the intersection box meets the boundary curve box, intersect
                // OtherSurface with ThisSurface->BoundaryCurve
                let tgt_curve = tgt.clone();
                let solutions = if bbox.are_disjoint(intersection_box, 0.0) {
                    Vec::new()
                } else {
                    // on OtherSurface's cache: upstream's GlobalCurveIntersect fetches
                    // that same cache (smsurf_GetSurfaceCache) and solves on its tree
                    let other_index = (1 - l_srf).min(caches.len() - 1);
                    let other_cache = cache_ref(caches, other_index)?;
                    let [first_modes, second_modes] = modes;
                    let other_modes = if other_index == 0 {
                        first_modes
                    } else {
                        second_modes
                    };
                    surface_global_curve_intersect(
                        k,
                        self.surface(other),
                        other_cache,
                        other_modes,
                        &other_domain,
                        &tgt_curve,
                        &bsc_ivl,
                        self.this_approx_tol_3d,
                        queries,
                        &mut lent,
                    )?
                };

                // for every intersection solution
                for sol in &solutions {
                    let mut sol = *sol;
                    let iso_uv = domain.evaluate(norm_param, norm_param);
                    // the uv point on this surface of curve parameter t
                    let this_uv = |t: f64| {
                        if l_coord == 0 {
                            Point2::new(iso_uv.x, t)
                        } else {
                            Point2::new(t, iso_uv.y)
                        }
                    };

                    // a point for this solution (from the block manager upstream)
                    let mut tsp = TsectPnt::zeroed();
                    tsp.point_type = IntersectionPointType::Unknown;

                    // For single intersection points
                    if sol.solution_type == SolutionType::SingleValue {
                        // (not upstream, #34749) the curve's parameter names a point of the
                        // boundary only where the curve is the boundary's iso curve: the
                        // boundary's own parameter is used for this surface's UV, while the
                        // solution keeps the curve's, which names the curve's point (a
                        // touching point's `curve_point` in `use_boundary_point`)
                        let this_t = self
                            .boundary_parameter(
                                k,
                                this,
                                &tgt_curve,
                                par(&sol.start, 0),
                                &bsc_ivl,
                                this_uv,
                            )
                            // a surface that cannot be evaluated there (a collapsed pole)
                            // keeps the curve's parameter, as before, and reaches the
                            // singular-start check below; a cancelled or unported
                            // evaluation stops the solve
                            ;
                        let solver_t = par(&sol.start, 0);
                        let other_uv = Point2::new(par(&sol.start, 1), par(&sol.start, 2));
                        // the boundary's parameter is taken only where its point is also
                        // nearer the other surface's point than the solver's was: the
                        // solution's deviation, kept for the start point, then still bounds
                        // the gap between the two (#34749 review)
                        let this_t = match ignored(this_t)?.flatten() {
                            Some(t)
                                if ignored(self.nearer_other(
                                    k,
                                    [this, other],
                                    other_uv,
                                    [this_uv(t), this_uv(solver_t)],
                                ))? == Some(true) =>
                            {
                                k.contact_readings().offset_edges().note_changed();
                                t
                            }
                            _ => solver_t,
                        };
                        let mut uvs = [Point2::new(0.0, 0.0); 2];
                        *at_mut(&mut uvs, other) = other_uv;
                        *at_mut(&mut uvs, this) = this_uv(this_t);

                        // skip start points which are on surface singularities
                        if surface_is_singularity(k, self.surface(this), *at(&uvs, this))?
                            || surface_is_singularity(k, self.surface(other), *at(&uvs, other))?
                        {
                            continue;
                        }

                        // Compute xsect point values for the mated UVPoints (a start
                        // point: no previous point)
                        if ignored(self.compute_point_values(k, uvs, &mut tsp, None, None))?
                            .is_none()
                        {
                            continue;
                        }

                        if tsp.point_type == IntersectionPointType::Crossing
                            && sol.start.solution_value > self.this_approx_tol_3d / 100.0
                            && redundant_quadratic_grid_seed(
                                k,
                                self.surface(other),
                                &other_domain,
                                &tgt_curve,
                                &bsc_ivl,
                                &sol,
                                &solutions,
                                |t, uv| {
                                    let mut witness_uvs = [Point2::new(0.0, 0.0); 2];
                                    *at_mut(&mut witness_uvs, this) = this_uv(t);
                                    *at_mut(&mut witness_uvs, other) = uv;
                                    // An exact solve is only a witness if the normal
                                    // crossing-admission checks would keep it.
                                    let regular = |side| {
                                        matches!(
                                            surface_is_singularity(
                                                k,
                                                self.surface(side),
                                                *at(&witness_uvs, side),
                                            ),
                                            Ok(false)
                                        )
                                    };
                                    if !regular(this) || !regular(other) {
                                        return false;
                                    }
                                    let mut witness = TsectPnt::zeroed();
                                    witness.point_type = IntersectionPointType::Unknown;
                                    if !matches!(
                                        ignored(self.compute_point_values(
                                            k,
                                            witness_uvs,
                                            &mut witness,
                                            None,
                                            None,
                                        )),
                                        Ok(Some(()))
                                    ) || witness.point_type != IntersectionPointType::Crossing
                                    {
                                        return false;
                                    }
                                    matches!(self.classify_boundary_point(k, &witness),
                                        Ok(class) if !class.degenerate && !class.beside_seam)
                                },
                            ) == Some(true)
                            && !self.classify_boundary_point(k, &tsp)?.degenerate
                        {
                            continue;
                        }
                        // the start point's own gap between the two surfaces, measured at the
                        // UVs it keeps: `use_boundary_point` stores the
                        // larger of it and the solution's value as its deviation, so the
                        // deviation bounds the gap whichever parameter was taken; a gap that
                        // cannot be measured gives no bound, and the point is not taken
                        // (#34749 review)
                        let Some(gap) = ignored(self.gap_at(k, [this, other], uvs))? else {
                            continue;
                        };
                        tsp.deviation = gap;
                        tsp.start_gap = gap;

                        self.use_boundary_point(
                            k,
                            tgt,
                            &sol,
                            uvs,
                            tsp,
                            other,
                            &other_domain,
                            out,
                            &mut work,
                        )?;
                    }
                    // For interval intersections
                    else if sol.solution_type == SolutionType::RangeOfValues {
                        let size = par(&sol.end, 0) - par(&sol.start, 0);
                        let ivl_size = bsc_ivl.max() - bsc_ivl.min();

                        if size > ivl_size / 100.0 {
                            // Large intersection: a coincident boundary curve
                            if sol.end.solution_value < EFF_ZERO {
                                sol.end.solution_value = EFF_ZERO;
                            }
                            if sol.start.solution_value < EFF_ZERO {
                                sol.start.solution_value = EFF_ZERO;
                            }
                            let size_ratio = sol.start.solution_value / sol.end.solution_value;

                            // Skip curves whose deviation changes too much
                            if size_ratio > 100.00 || size_ratio < 0.01 {
                                continue;
                            }

                            // skip curves that are already found
                            let test_param = (par(&sol.start, 0) + par(&sol.end, 0)) / 2.0;
                            let test_pnt = tgt.evaluate_point(k, test_param)?;
                            if self.is_point_on_curve(k, test_pnt, &out.curves_3d, None)? {
                                continue;
                            }

                            self.add_boundary_curve(k, caches, tgt, &sol, l_side, out, &mut work)?;
                        } else {
                            // Small intersection - just use as start points
                            let mut t = par(&sol.start, 0);
                            let mut uv = Point2::new(par(&sol.start, 1), par(&sol.start, 2));
                            let mut uv_ivl2 =
                                Extent1d::from_min_max(par(&sol.start, 0), par(&sol.end, 0));
                            uv_ivl2.expand_absolute(ivl_size * EFF_ZERO_SQRT);
                            // (status ignored upstream, passed on as the fork does)
                            uv_ivl2 = uv_ivl2.intersect(&tgt.natural_interval())?;

                            // use the better end unless the start is on a boundary
                            if sol.start.solution_value > sol.end.solution_value
                                && !other_domain.is_point_on_boundary(uv, EFF_ZERO).0
                            {
                                sol.start = sol.end;
                            }

                            // refine the point
                            let found = self.surface(other).local_curve_solve(
                                k,
                                &other_domain,
                                &tgt_curve,
                                &uv_ivl2,
                                SolverOperation::Normalize,
                                self.this_approx_tol_3d,
                                &[],
                                uv,
                                t,
                            )?;
                            if let Some(s) = found {
                                if s.distance < sol.start.solution_value {
                                    sol.start.solution_value = s.distance;
                                    if let Some(p) = sol.start.parameters.get_mut(0) {
                                        *p = s.t;
                                    }
                                    if let Some(p) = sol.start.parameters.get_mut(1) {
                                        *p = s.uv.x;
                                    }
                                    if let Some(p) = sol.start.parameters.get_mut(2) {
                                        *p = s.uv.y;
                                    }
                                }
                            }
                            t = par(&sol.start, 0);
                            uv = Point2::new(par(&sol.start, 1), par(&sol.start, 2));
                            // (#34749 review) this surface's UV of the start is the boundary's own
                            // parameter where it is nearer the other surface's point, as for a
                            // single-value solution above: a start met by both kinds of solution is
                            // then the same point
                            let t = match ignored(
                                self.boundary_parameter(k, this, &tgt_curve, t, &bsc_ivl, this_uv),
                            )?
                            .flatten()
                            {
                                Some(bt)
                                    if ignored(self.nearer_other(
                                        k,
                                        [this, other],
                                        uv,
                                        [this_uv(bt), this_uv(t)],
                                    ))? == Some(true) =>
                                {
                                    k.contact_readings().offset_edges().note_changed();
                                    bt
                                }
                                _ => t,
                            };

                            let mut uvs = [Point2::new(0.0, 0.0); 2];
                            *at_mut(&mut uvs, this) = this_uv(t);
                            *at_mut(&mut uvs, other) = uv;

                            // skip start points on surface singularities
                            if surface_is_singularity(k, self.surface(SrfIndex::First), uvs[0])?
                                || surface_is_singularity(
                                    k,
                                    self.surface(SrfIndex::Second),
                                    uvs[1],
                                )?
                            {
                                continue;
                            }

                            if ignored(self.compute_point_values(k, uvs, &mut tsp, None, None))?
                                .is_some()
                            {
                                // (#34749 review) the gap between the two surfaces at the UVs
                                // kept, as the single-value branch measures it: the deviation
                                // then bounds that gap, not only the midpoint's distance; a gap
                                // that cannot be measured keeps the values computed above
                                if let Some(gap) = ignored(self.gap_at(k, [this, other], uvs))? {
                                    tsp.deviation = tsp.deviation.max(gap);
                                    tsp.start_gap = tsp.deviation;
                                }
                                self.use_boundary_point(
                                    k,
                                    tgt,
                                    &sol,
                                    uvs,
                                    tsp,
                                    other,
                                    &other_domain,
                                    out,
                                    &mut work,
                                )?;
                            }
                        }
                    }
                }
            }
        }

        // Add the surface-edge crossings last (statuses ignored)
        for p in core::mem::take(&mut work.edge_crossings) {
            let id = self.alloc_point(p);
            self.add_start_point(k, id)?;
        }

        // make degenerate curves of the touching points
        for d in &work.degenerate {
            let tsp = &d.point;
            let degenerate_point = (d.curve_point + tsp.srf_pos(d.surf_index)) / 2.0;

            // skip points that are on a curve already
            if self.is_point_on_curve(k, degenerate_point, &out.curves_3d, None)? {
                continue;
            }
            // and, for now, points on a start point: the curve traced from it should
            // cover them, which DoIntersection checks once all curves are found
            let starts = self.start_points().to_vec();
            if self.is_point_on_start_point(tsp, &starts, None)? {
                self.deferred_touching.push(DeferredTouching {
                    point: degenerate_point,
                    tsp: tsp.clone(),
                    boundary: d.boundary.clone(),
                });
                continue;
            }

            push_touching_curve(out, degenerate_point, tsp)?;
        }
        Ok(())
    }

    /// Adds the touching points [`SurfaceIntersector::find_boundary_start_points`]
    /// left out for a start point on them (in the order it found them) whose two
    /// surface points are closer than `this_approx_tol_3d` and which are on none of
    /// the curves `out` holds; the list is emptied. `DoIntersection` calls it last,
    /// on the curves left once it has removed degenerate curves that lie on others, so
    /// a removed curve covers nothing.
    ///
    /// Upstream drops a touching point on a start point for good, as the curve traced
    /// from that start point is to cover it ("due to seams"). A start point that traces
    /// nothing, or a curve that leaves the point behind, then loses the only report of
    /// that contact: two plane patches 9.9 apart at their corners, with a tolerance of
    /// 2785, gave no curve at all. A point whose surface points are not within the
    /// tolerance is no contact and stays dropped.
    ///
    /// A crossing curve (type crossing or near tangent) through a contact that runs along
    /// the boundary curve the contact lies on ([`SurfaceIntersector::runs_along_boundary`])
    /// is that contact (not upstream; #11749): it is removed and the touching point takes
    /// its place. The boundary curve's own solve with the other surface gave a point
    /// there (a single solution, or a range shorter than a hundredth of the boundary
    /// refined to one), and the curve never leaves the tolerance of that boundary: an
    /// edge on it would cut from the face a sliver along its boundary edge narrower than
    /// the tolerance. Such a curve is traced when the start point on the contact lands
    /// just inside the domain (1.4e-12 inside a half pipe's cap, against 3e-15 outside
    /// it at another length of the same cut), and the boolean kept or dropped a whole
    /// corner of the cut with it. Tangent, coincident and region boundary curves stay.
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::is_point_on_curve`],
    /// [`SurfaceIntersector::runs_along_boundary`] and of the degenerate curves.
    pub(crate) fn add_deferred_touching_points(
        &mut self,
        k: &Kernel,
        out: &mut TsectCurves,
    ) -> Result<()> {
        for d in core::mem::take(&mut self.deferred_touching) {
            // the curve's deviation; NaN is no contact
            let gap = d
                .tsp
                .srf_pos(SrfIndex::First)
                .distance(d.tsp.srf_pos(SrfIndex::Second));
            let contact = gap < self.this_approx_tol_3d;
            if !contact {
                continue;
            }
            // the crossing curves through the point that run along its boundary curve
            // are the point
            let mut along = Vec::new();
            for (ii, c) in out.curves_3d.iter().enumerate() {
                let crossing = matches!(
                    out.curve_types.get(ii),
                    Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
                );
                if crossing
                    && self.is_point_on_curve(k, d.point, core::slice::from_ref(c), None)?
                    && self.runs_along_boundary(k, c, &d.boundary)?
                {
                    along.push(ii);
                }
            }
            for &ii in along.iter().rev() {
                remove_curve(out, ii);
            }
            if self.is_point_on_curve(k, d.point, &out.curves_3d, None)? {
                continue;
            }
            push_touching_curve(out, d.point, &d.tsp)?;
        }
        Ok(())
    }

    /// True when `curve` is proved to stay within `this_approx_tol_3d` of `boundary` over
    /// its whole length, decided on control points, never at sample points
    /// (`docs/definitions-and-certificates.md` §7.6). A rational Bézier piece with positive
    /// weights lies in the convex hull of its control points (Farin), and the distance to a
    /// segment is convex, so a piece of the curve whose control points are within `d` of a
    /// chord `[a, b]` stays within `d` of it. A piece of the boundary from `a` to `b` whose
    /// control points are within `e` of the line through them passes within `e` of each
    /// point of the chord (its foot on the line runs from `a` to `b`). Where the computed
    /// points are within `r` of the exact ones ([`pieces_rounding`]), the boundary piece is
    /// within `e + r` of the line and its exact ends within `r` of `a` and `b`, so within
    /// `e + 2 r` of each point of the chord. Each piece of the curve needs one piece of the
    /// boundary with `d + e`, the curve's `r` and twice the boundary's below the tolerance,
    /// the sum rounded up by `gamma(4)`. False otherwise: also for a curve or boundary
    /// [`bezier_pieces`] does not cut (another kind, a weight not positive, a failed
    /// decomposition) or whose rounding is not bounded. A boundary piece whose ends coincide
    /// gives no chord, and one that bends away from its chord by the tolerance gives none a
    /// curve piece is near, so a curve along an arc of the boundary is kept.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and a cancellation.
    fn runs_along_boundary(&self, k: &Kernel, curve: &Curve, boundary: &Curve) -> Result<bool> {
        match self.hulls_near_boundary(k, curve, boundary) {
            Ok(along) => Ok(along),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// The test of [`SurfaceIntersector::runs_along_boundary`], with every failure an
    /// error.
    fn hulls_near_boundary(&self, k: &Kernel, curve: &Curve, boundary: &Curve) -> Result<bool> {
        let tol = self.this_approx_tol_3d;
        let (Some(pieces), Some(along)) = (bezier_pieces(k, curve)?, bezier_pieces(k, boundary)?)
        else {
            return Ok(false);
        };
        let (Some(r_curve), Some(r_boundary)) =
            (pieces_rounding(k, curve)?, pieces_rounding(k, boundary)?)
        else {
            return Ok(false);
        };
        // each boundary piece's chord and how far the piece strays from it, its rounding
        // counted twice (its points off the line, its ends off the chord's)
        let mut chords = Vec::new();
        for piece in &along {
            k.check_cancelled(OP_ALONG)?;
            let Some(points) = euclidean(piece) else {
                return Ok(false);
            };
            let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
                continue;
            };
            let stray = points
                .iter()
                .map(|&q| distance_to_chord(q, a, b, false))
                .try_fold(0.0f64, |m, d| d.map(|d| m.max(d)));
            if let Some(stray) = stray {
                chords.push((a, b, stray + 2.0 * r_boundary));
            }
        }
        for piece in &pieces {
            let Some(points) = euclidean(piece) else {
                return Ok(false);
            };
            let mut near = false;
            for &(a, b, stray) in &chords {
                k.check_cancelled(OP_ALONG)?;
                let far = points
                    .iter()
                    .map(|&p| distance_to_chord(p, a, b, true))
                    .try_fold(0.0f64, |m, d| d.map(|d| m.max(d)));
                if far.is_some_and(|far| (far + r_curve + stray) * (1.0 + gamma(4)) < tol) {
                    near = true;
                    break;
                }
            }
            if !near {
                return Ok(false);
            }
        }
        Ok(!pieces.is_empty())
    }

    /// (#34749) Whether surface `this`'s point at `moved` lies nearer surface `other`'s point
    /// at `other_uv` than its point at `was` does.
    ///
    /// # Errors
    ///
    /// Those of the three evaluations.
    fn nearer_other(
        &self,
        k: &Kernel,
        [this, other]: [SrfIndex; 2],
        other_uv: Point2,
        [moved, was]: [Point2; 2],
    ) -> Result<bool> {
        let there = self.surface(other).evaluate_point(k, other_uv)?;
        let surface = self.surface(this);
        Ok((surface.evaluate_point(k, moved)? - there).length()
            < (surface.evaluate_point(k, was)? - there).length())
    }

    /// (#34749) The distance between surface `this`'s point and surface `other`'s point at
    /// their UVs in `uvs`: the gap the two evaluations measure there. No allowance is added for
    /// their rounding: the surface evaluators give no error bound, so an allowance would be an
    /// estimate stored as a bound, one taken at the points' size would grow with the distance
    /// from the origin, and it pushed every start whose two points coincide past the rounding
    /// the cylinder-start order asks of a seed (`p5::grazes_multiple_sides`), which the start's
    /// own solution value meets (#34749 review).
    /// Pinned by `a_coincident_boundary_start_keeps_its_measured_gap`.
    ///
    /// # Errors
    ///
    /// Those of the two evaluations.
    fn gap_at(&self, k: &Kernel, [this, other]: [SrfIndex; 2], uvs: [Point2; 2]) -> Result<f64> {
        let p = self.surface(this).evaluate_point(k, *at(&uvs, this))?;
        let q = self.surface(other).evaluate_point(k, *at(&uvs, other))?;
        Ok((p - q).length())
    }

    /// The parameter along this surface's boundary of the point at `t` on the boundary
    /// curve `curve`, where the surface at `uv_at(t)` is not that point; `None` where it is
    /// (within a hundredth of the tolerance), or where no better parameter is found.
    ///
    /// Not upstream (#34749). A boundary curve that approximates its iso curve (an offset
    /// surface's, `iso_boundary_curves`) lies within the tolerance of the boundary in space,
    /// not in parameter: its `t` names a point of the boundary up to micrometres along it
    /// from the one the curve is at (5.6 um on a 1 mm offset of the dome of #34749, where a
    /// unit of `u` spans 171 mm). The start point then lies off the intersection, and its
    /// trace stalls where it starts, a point curve in place of the section. An exact iso
    /// curve (a B-spline's) is the boundary itself, so its points are kept as they are.
    ///
    /// Newton steps along the boundary on the surface itself, from `t`, bounded by the
    /// curve's interval `ivl` and by eight steps; the answer is taken only where it is
    /// nearer the curve's point than `uv_at(t)` is.
    ///
    /// Pinned by `a_plane_meeting_an_offset_wall_on_its_boundary_traces_one_curve`, and by the
    /// dome of #34749 shelled with its small end open at 0.5 and 1 mm, which `main` refuses.
    fn boundary_parameter(
        &self,
        k: &Kernel,
        this: SrfIndex,
        curve: &Curve,
        t: f64,
        ivl: &Extent1d,
        uv_at: impl Fn(f64) -> Point2,
    ) -> Result<Option<f64>> {
        // (an operation refused with this is done again without it)
        if k.contact_readings().offset_edges().are_as_traced() {
            return Ok(None);
        }
        let target = curve.evaluate_point(k, t)?;
        let surface = self.surface(this);
        let start_gap = (surface.evaluate_point(k, uv_at(t))? - target).length();
        if start_gap <= self.this_approx_tol_3d / 100.0 {
            return Ok(None);
        }
        // the boundary's direction is the coordinate `uv_at` varies
        let along_u = (uv_at(t + 1.0).x - uv_at(t).x).abs() > 0.5;
        let (du, dv) = if along_u { (1, 0) } else { (0, 1) };
        let mut s = t;
        let mut gap = start_gap;
        for _ in 0..8 {
            let d = surface.evaluate(k, uv_at(s), du, dv, EvaluateFlags::default())?;
            let point = d.first().and_then(|row| row.first()).copied();
            let tangent = if along_u {
                d.get(1).and_then(|row| row.first()).copied()
            } else {
                d.first().and_then(|row| row.get(1)).copied()
            };
            let (Some(point), Some(tangent)) = (point, tangent) else {
                break;
            };
            let speed = tangent.dot(tangent);
            if speed.is_nan() || speed <= EFF_ZERO {
                break;
            }
            let step = -(point - target).dot(tangent) / speed;
            let next = s + step;
            let next = if next < ivl.min() {
                ivl.min()
            } else if next > ivl.max() {
                ivl.max()
            } else {
                next
            };
            let next_gap = (surface.evaluate_point(k, uv_at(next))? - target).length();
            if next_gap.is_nan() || next_gap >= gap {
                break;
            }
            s = next;
            gap = next_gap;
            if gap <= self.this_approx_tol_3d / 100.0 {
                break;
            }
        }
        Ok((gap < start_gap).then_some(s))
    }

    /// The tail of a boundary point solution (single value or small range): the
    /// degenerate classification and the start point lists.
    #[allow(clippy::too_many_arguments)]
    fn use_boundary_point(
        &mut self,
        k: &Kernel,
        tgt: &Curve,
        sol: &Solution<()>,
        uvs: [Point2; 2],
        mut tsp: TsectPnt,
        other: SrfIndex,
        other_domain: &Extent2d,
        out: &TsectCurves,
        work: &mut BoundaryWork,
    ) -> Result<()> {
        // boundary curve point (status ignored upstream, an uninitialised point;
        // passed on as the fork does, bcc6f01)
        let pt = tgt
            .evaluate(k, par(&sol.start, 0), 1, true, true)?
            .first()
            .copied()
            .unwrap_or(Vec3::UNDEF);

        // Set bIsDegenerate = TRUE: a degenerate point xsect curve (status ignored
        // upstream, passed on as the fork does)
        let class = self.classify_boundary_point(k, &tsp)?;
        let is_degenerate = class.degenerate;
        // Not upstream (solidcraft#19261): a seam's closest approach to the other surface
        // is no point of the intersection, so no start point. Taken for one, the trace
        // passed through it (`TestPoint` snaps to a start point on a boundary the curve
        // runs along), and the curve's UV image then lay on the seam at a point the
        // intersection never reaches. The curve it runs beside is traced from its own
        // start points, or found as an interior curve. A degenerate one stays the touching
        // point upstream makes of it.
        if class.beside_seam && !is_degenerate {
            return Ok(());
        }

        // (#34749) at least the start point's measured gap, where its caller measured one, on a
        // degenerate contact queued below as on a start point (#34749 review)
        tsp.deviation = sol.start.solution_value.max(tsp.deviation);
        tsp.start_gap = tsp.deviation;
        // when a degenerate point not on an output curve yet: classify it at the end
        if is_degenerate && !self.is_point_on_curve(k, tsp.crv_pos(), &out.curves_3d, None)? {
            work.degenerate.push(DegeneratePoint {
                point: tsp,
                curve_point: pt,
                surf_index: other,
                boundary: tgt.clone(),
            });
            return Ok(());
        }

        // when the point is not on an output curve already
        if !self.is_point_on_curve(k, tsp.crv_pos(), &out.curves_3d, None)? {
            if other_domain
                .is_point_on_boundary(*at(&uvs, other), EFF_ZERO * 100.0)
                .0
            {
                // a crossing on the other surface's edge: added last
                work.edge_crossings.push(tsp);
            } else {
                // add the point to the list of start points (status ignored upstream,
                // passed on as the fork does)
                let id = self.alloc_point(tsp);
                self.add_start_point(k, id)?;
            }
        }
        Ok(())
    }

    /// A long range solution of a boundary curve: the curve trimmed to it, dropped
    /// onto both surfaces, becomes an output curve when close to both.
    #[allow(clippy::too_many_arguments)]
    fn add_boundary_curve<O: Copy + PartialEq>(
        &mut self,
        k: &Kernel,
        caches: &[CacheReader<'_, O>],
        tgt: &Curve,
        sol: &Solution<()>,
        l_side: usize,
        out: &mut TsectCurves,
        work: &mut BoundaryWork,
    ) -> Result<()> {
        let tol = self.this_approx_tol_3d;

        // copy and trim the boundary curve (may snap the interval to knots)
        // (`new SmBSplineCurve(*pTgtBSC)`: a plain B-spline copy)
        let mut result = crate::surface::surface_cache::p1::copy_as_bspline(tgt)?;
        let mut trim_ivl = Extent1d::from_min_max(par(&sol.start, 0), par(&sol.end, 0));
        result.trim(k, &mut trim_ivl, TrimMode::Notify)?;
        // A retry skips curves already in out. Keep the candidate local until
        // both projections, the type and the point tests have succeeded.
        let Some((mut first, d1)) = boundary_projection(
            k,
            self.surface(SrfIndex::First),
            caches.first(),
            &self.uv_domains[0],
            &result,
            l_side,
            tol,
        )?
        else {
            return Ok(());
        };
        // Limit the second projection to the part that reached the first face.
        let model = result.natural_interval();
        let Ok(mut overlap) = model.intersect(&first.natural_interval()) else {
            return Ok(());
        };
        if overlap.is_degenerate(0.) {
            return Ok(());
        }
        if overlap != model {
            result.trim(k, &mut overlap, TrimMode::Notify)?;
        }

        let Some((mut second, d2)) = boundary_projection(
            k,
            self.surface(SrfIndex::Second),
            caches.get(1).or_else(|| caches.first()),
            &self.uv_domains[1],
            &result,
            l_side,
            tol,
        )?
        else {
            return Ok(());
        };
        let Some(deviation) = trim_boundary_curves(
            k,
            &mut result,
            [
                (self.surface(SrfIndex::First), &mut first, d1),
                (self.surface(SrfIndex::Second), &mut second, d2),
            ],
            tol,
        )?
        else {
            return Ok(());
        };
        let curve_type = compute_curve_type(
            k,
            self.surface(SrfIndex::First),
            self.surface(SrfIndex::Second),
            &first,
            &second,
        )?;

        // Test the same curves in the same order as the completed output.
        let on_output = |p| -> Result<bool> {
            Ok(self.is_point_on_curve(k, p, &out.curves_3d, None)?
                || self.is_point_on_curve(k, p, core::slice::from_ref(&result), None)?)
        };
        let mut starts = Vec::new();
        starts
            .try_reserve_exact(self.start_points.len())
            .map_err(|_| {
                SolidError::invalid_input(OP_FBSP, "cannot allocate the retained start points")
            })?;
        for &id in self.start_points() {
            if !on_output(self.point(id)?.crv_pos())? {
                starts.push(id);
            }
        }
        let mut kept = Vec::with_capacity(work.edge_crossings.len());
        for p in &work.edge_crossings {
            if !on_output(p.crv_pos())? {
                kept.push(p.clone());
            }
        }

        self.start_points = starts;
        work.edge_crossings = kept;
        if matches!(
            curve_type,
            TsectCurveType::Coincident | TsectCurveType::RegionBoundary
        ) {
            self.check_for_interior_curves = false;
        }
        out.curves_3d.push(result);
        out.uv_curves[0].push(first);
        out.uv_curves[1].push(second);
        out.deviations.push(deviation);
        out.curve_types.push(curve_type);
        Ok(())
    }

    // ---- tracing step --------------------------------------------------------------------

    /// Steps from the point `prev` by `step_size` along its UV tangents to the next
    /// intersection point, evaluated into `next` (`ComputeNextPoint`).
    ///
    /// The step is clipped to both domains (`clipped`); a zero step is a boundary
    /// hit. A step clipped short of a pole at a boundary the curve does not reach goes on
    /// to the pole (not upstream, [`SurfaceIntersector::pole_corner_step`]). The guesses
    /// are refined ([`SurfaceIntersector::refine_point`] with
    /// boundary testing, then without when the step collapses below a hundredth),
    /// the step scaled by the refinement's UV step on the first surface. A failed
    /// evaluation is a boundary hit; a tangent or coincident next point, or one behind
    /// `prev` on the first surface's UV tangent line (a singular one becomes a
    /// crossing), is not good. Else the curve parameter advances by the 3D distance
    /// and [`SurfaceIntersector::test_span_accuracy`] decides.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `prev` is outside a domain (by `SM_EFF_ZERO`); `InvalidInput`
    /// when `next` is `prev` or an id is unknown; those of the span test;
    /// [`SolidError::Unported`] from unported callees.
    ///
    /// Not upstream (tangency-labs/solidcraft#36906): on surfaces with `C0` knot lines a step
    /// is also tried past the clip ([`SurfaceIntersector::step_past_clip`]) and on to a line
    /// just ahead of its end ([`SurfaceIntersector::step_onto_knot_line`]).
    pub fn compute_next_point(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
    ) -> Result<NextPoint> {
        let res = self.next_point_for_step(k, prev, step_size, next, true)?;
        if self.point(prev)?.point_type != IntersectionPointType::Crossing {
            return Ok(res);
        }
        let lines = self.trace_knot_lines(k)?;
        if lines.iter().all(KnotLines::is_empty) || self.knot_departure.is_some() {
            return Ok(res);
        }
        let res = self.step_past_clip(k, prev, step_size, next, &lines, res)?;
        self.step_onto_knot_line(k, prev, next, &lines, res)
    }

    /// Not upstream (tangency-labs/solidcraft#36906): the full step from `prev`, where `res`
    /// was clipped to a domain side the curve does not leave there.
    ///
    /// The clip cuts a step where its UV *tangent line* leaves a domain. Where the curve
    /// touches a side (a domain trimmed at the curve's own extreme), the line meets that side
    /// about half way to the touch, from however near: every step halves what is left, and
    /// the trace ends short of its end by more than the tolerance. So the full step is tried
    /// too, from its guess clamped into the domains, and is taken when it gets further by more
    /// than the tolerance, passes the same tests and reaches the touch: a knot line, or a side
    /// other than the one that cut it. Elsewhere the curve may have left over that side and come
    /// back, and the step would run past the part outside.
    ///
    /// Only on surfaces with `C0` knot lines, whose stops leave the short steps that run into
    /// this; every other trace keeps its steps.
    fn step_past_clip(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
        lines: &[KnotLines; 2],
        res: NextPoint,
    ) -> Result<NextPoint> {
        let near = self.point(next)?.clone();
        let reached = if res.clipped && res.found_good_point {
            if Self::on_knot_line(lines, &near) {
                return Ok(res);
            }
            near.curve_parameter
        } else if res.boundary_hit && !res.found_good_point {
            self.point(prev)?.curve_parameter
        } else {
            return Ok(res);
        };
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        // the first side the tangent line leaves over: its surface, and whether it bounds u
        let from = self.point(prev)?;
        let mut cut: Option<(f64, SrfIndex, bool)> = None;
        for s in surfaces {
            let (p, d, domain) = (from.uv_pos(s), from.uv_deriv(s), at(&self.uv_domains, s));
            for (x, dx, lo, hi, is_u) in [
                (p.x, d.x, domain.u_min(), domain.u_max(), true),
                (p.y, d.y, domain.v_min(), domain.v_max(), false),
            ] {
                let reached = (if dx > 0.0 { hi - x } else { lo - x }) / dx;
                if dx != 0.0 && cut.is_none_or(|(first, ..)| reached < first) {
                    cut = Some((reached, s, is_u));
                }
            }
        }
        let Some((_, cut_srf, cut_u)) = cut else {
            return Ok(res);
        };
        let full = ignored(self.next_point_for_step(k, prev, step_size, next, false))?;
        if let Some(mut full) = full {
            let far = self.point(next)?;
            let uv_tol = self.trace_uv_tolerances();
            let on_other_side = surfaces.into_iter().any(|s| {
                let (uv, domain, tol) = (far.uv_pos(s), at(&self.uv_domains, s), *at(&uv_tol, s));
                let on = |x: f64, lo: f64, hi: f64| (x - lo).abs() <= tol || (hi - x).abs() <= tol;
                let other = |is_u: bool| s != cut_srf || is_u != cut_u;
                (other(true) && on(uv.x, domain.u_min(), domain.u_max()))
                    || (other(false) && on(uv.y, domain.v_min(), domain.v_max()))
            });
            let inside = surfaces
                .into_iter()
                .all(|s| at(&self.uv_domains, s).contains_point(far.uv_pos(s), *at(&uv_tol, s)));
            if full.found_good_point
                && inside
                && (on_other_side || Self::on_knot_line(lines, far))
                && far.curve_parameter > reached + self.this_approx_tol_3d
            {
                full.clipped |= surfaces.into_iter().any(|s| far.is_on_domain_side(s));
                return Ok(full);
            }
        }
        self.knot_departure = None;
        *self.point_mut(next)? = near;
        Ok(res)
    }

    /// Not upstream (tangency-labs/solidcraft#36906): a good step that ends up to
    /// [`KNOT_LINE_REACH`] short of a `C0` knot line the trace stops on goes on to the line,
    /// where that span passes the same tests: the next step would stop there, on a span too
    /// short for an edge.
    fn step_onto_knot_line(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        next: TsectId,
        lines: &[KnotLines; 2],
        res: NextPoint,
    ) -> Result<NextPoint> {
        if !res.found_good_point || self.knot_departure.is_some() {
            return Ok(res);
        }
        let near = self.point(next)?.clone();
        let speed = near.crv_deriv().length();
        if near.point_type != IntersectionPointType::Crossing
            || is_zero(speed)
            || Self::on_knot_line(lines, &near)
        {
            return Ok(res);
        }
        let prev_tsp = self.point(prev)?.clone();
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        for (s, lines) in surfaces.into_iter().zip(lines) {
            let (from, along) = (near.uv_pos(s), near.uv_deriv(s));
            let tol = self.this_approx_tol_3d;
            let uv_reach = knot_line_uv_reach(tol, along, speed, at(&self.uv_domains, s));
            let Some(line) = lines.ahead_within(from, along, uv_reach) else {
                continue;
            };
            let rate = if line.direction == SurfParamType::U {
                along.x
            } else {
                along.y
            };
            // as far past the line as the step ends before it
            let step = -2.0 * line.offset(from) / rate;
            let past = surfaces.map(|s| {
                at(&self.uv_domains, s).clamp_point(near.uv_pos(s) + near.uv_deriv(s) * step)
            });
            let Some(KnotCrossing { uvs, pos, sides }) =
                self.cross_knot_line(k, &prev_tsp, past)?
            else {
                continue;
            };
            let mut on_line = near.clone();
            on_line.point_type = IntersectionPointType::Unknown;
            let step = Some(pos.distance(prev_tsp.crv_pos()));
            let placed =
                self.compute_point_values_on(k, uvs, &mut on_line, Some(&prev_tsp), step, sides);
            if ignored(placed)?.is_none() || on_line.point_type != IntersectionPointType::Crossing {
                continue;
            }
            let to_line = NextPoint {
                found_good_point: false,
                clipped: true,
                ..res
            };
            let tested = self.check_next_span(k, prev, next, &prev_tsp, on_line, to_line);
            if let Some(tested) = ignored(tested)?.filter(|t| t.found_good_point) {
                return Ok(tested);
            }
            *self.point_mut(next)? = near.clone();
        }
        Ok(res)
    }

    /// Whether `point` lies on one of the knot lines `lines`, within their parameter zero.
    fn on_knot_line(lines: &[KnotLines; 2], point: &TsectPnt) -> bool {
        [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(lines)
            .any(|(s, lines)| lines.within_zero(point.uv_pos(s)) != [None; 2])
    }

    /// Not upstream (tangency-labs/solidcraft#36906): puts each boundary start point that lies
    /// beside a `C0` knot line, where the curve only touches the domain's side, onto the line.
    ///
    /// Where a curve touches a side, its start point there is found only to the square root of
    /// the solver's accuracy along the curve. When the touch is on a knot line, the trace stops
    /// on the line as well, a few tolerances from the start point, and the two leave a span too
    /// short for an edge, or a curve of one point. They are one point of the curve: the line's.
    ///
    /// Beside a corner of the domain (a closed wall's joint, half way round from such a line)
    /// it is put on the corner's other side in the same way: the trace ends there, and a closed
    /// curve that starts beside it does not close.
    ///
    /// A start point the curve leaves the side at stays: moved, the curve would end short of
    /// the side. One it leaves at a small angle, short of the line by less than the tolerance,
    /// is moved, and a trace that comes to it ends there as at any other start point: gone past,
    /// the curve would end twice within the tolerance (tangency-labs/solidcraft#38881).
    pub(crate) fn put_starts_on_knot_lines(&mut self, k: &Kernel) -> Result<()> {
        self.knot_line_starts.clear();
        let lines = self.trace_knot_lines(k)?;
        if lines.iter().all(KnotLines::is_empty) {
            return Ok(());
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        for id in self.start_points.clone() {
            k.check_cancelled(OP_NEXT)?;
            let start = self.point(id)?.clone();
            let speed = start.crv_deriv().length();
            if start.point_type != IntersectionPointType::Crossing
                || !surfaces.into_iter().any(|s| start.is_on_domain_side(s))
                || is_zero(speed)
            {
                continue;
            }
            let reach = KNOT_LINE_REACH * self.this_approx_tol_3d;
            let mut moved = None;
            for (s, lines) in surfaces.into_iter().zip(&lines) {
                let (from, along) = (start.uv_pos(s), start.uv_deriv(s));
                let tol = self.this_approx_tol_3d;
                let uv_reach = knot_line_uv_reach(tol, along, speed, at(&self.uv_domains, s));
                let knots = [1.0, -1.0]
                    .into_iter()
                    .filter_map(|sign| lines.ahead_within(from, along * sign, uv_reach))
                    .map(|line| (line, true));
                let domain = at(&self.uv_domains, s);
                let side = |direction, knot| (KnotLine { direction, knot }, false);
                let sides = [
                    side(SurfParamType::U, domain.u_min()),
                    side(SurfParamType::U, domain.u_max()),
                    side(SurfParamType::V, domain.v_min()),
                    side(SurfParamType::V, domain.v_max()),
                ];
                let near_sides = sides.into_iter().filter(|(line, _)| {
                    let (on, reach) = if line.direction == SurfParamType::U {
                        (start.u_param_type(s), uv_reach[0])
                    } else {
                        (start.v_param_type(s), uv_reach[1])
                    };
                    on == ExtentPointType::Inside && line.offset(from).abs() <= reach
                });
                for (line, knot) in knots.chain(near_sides) {
                    let rate = if line.direction == SurfParamType::U {
                        along.x
                    } else {
                        along.y
                    };
                    if rate == 0.0 {
                        continue;
                    }
                    // twice as far as the line is from the start point
                    let step = -2.0 * line.offset(from) / rate;
                    // the crossing is looked for ahead of a point: the start point facing the line
                    let mut facing = start.clone();
                    *facing.crv_deriv_mut() = start.crv_deriv() * step.signum();
                    let target = surfaces.map(|s| {
                        let uv = start.uv_pos(s) + start.uv_deriv(s) * step;
                        at(&self.uv_domains, s).clamp_point(uv)
                    });
                    let Some((uvs, pos)) =
                        self.solve_knot_line_crossing(k, &facing, target, s, line, 0.5)?
                    else {
                        continue;
                    };
                    if (!knot || line.jumps_at(k, self.surface(s), *at(&uvs, s))?)
                        && self.touches_sides(k, &start, uvs, pos, reach)?
                    {
                        moved = Some((uvs, knot));
                    }
                }
            }
            let Some((uvs, knot)) = moved else {
                continue;
            };
            let mut on_line = start.clone();
            let placed = self.compute_point_values(k, uvs, &mut on_line, Some(&start), None);
            if ignored(placed)?.is_some() && on_line.point_type == IntersectionPointType::Crossing {
                *self.point_mut(id)? = on_line;
                if knot {
                    self.knot_line_starts.push(id);
                }
            }
        }
        Ok(())
    }

    /// Whether the curve from the boundary start point `start` to its point `uvs` (at `pos`),
    /// within `reach`, runs along every domain side `start` lies on: `pos` is within the
    /// tolerance of the side, and within a tenth of its distance from `start`.
    fn touches_sides(
        &self,
        k: &Kernel,
        start: &TsectPnt,
        uvs: [Point2; 2],
        pos: Point3,
        reach: f64,
    ) -> Result<bool> {
        let moved = pos.distance(start.crv_pos());
        if moved > reach {
            return Ok(false);
        }
        let limit = self.this_approx_tol_3d.min(moved / 10.0).max(EFF_ZERO);
        let inside = |on: ExtentPointType| on == ExtentPointType::Inside;
        for s in [SrfIndex::First, SrfIndex::Second] {
            let (from, uv) = (start.uv_pos(s), *at(&uvs, s));
            let mut beside = uv;
            if !inside(start.u_param_type(s)) {
                beside.x = from.x;
            }
            if !inside(start.v_param_type(s)) {
                beside.y = from.y;
            }
            if beside == uv {
                continue;
            }
            let Some(side) = ignored(self.surface(s).evaluate_point(k, beside))? else {
                return Ok(false);
            };
            if side.distance(pos) > limit {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Drops the start points [`SurfaceIntersector::put_starts_on_knot_lines`] moved that lie
    /// on one of the curves found, `curves_3d`: a trace that only touches the side may go on past
    /// them.
    pub(super) fn drop_found_knot_line_starts(
        &mut self,
        k: &Kernel,
        curves_3d: &[Curve],
    ) -> Result<()> {
        for id in core::mem::take(&mut self.knot_line_starts) {
            if !self.start_points.contains(&id) {
                continue;
            }
            let p = self.point(id)?.crv_pos();
            if self.is_point_on_curve(k, p, curves_3d, None)? {
                unlink(&mut self.start_points, id);
            } else {
                self.knot_line_starts.push(id);
            }
        }
        Ok(())
    }

    /// [`SurfaceIntersector::compute_next_point`] with the step clipped to the domains
    /// (`clip`), as upstream, or with the full step's guess clamped into them.
    fn next_point_for_step(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        step_size: f64,
        next: TsectId,
        clip: bool,
    ) -> Result<NextPoint> {
        if prev == next {
            return Err(SolidError::invalid_input(
                OP_NEXT,
                "the next point is the previous point",
            ));
        }
        self.knot_departure = None;
        self.start_past_line = None;
        let mut prev_tsp = self.point(prev)?.clone();
        self.point(next)?;
        let s0 = SrfIndex::First;
        let s1 = SrfIndex::Second;

        // init output
        let mut res = NextPoint {
            found_good_point: false,
            deviation_found: None,
            angle_found_rad: None,
            clipped: false,
            boundary_hit: false,
            terminal_contact: false,
        };

        // check state - both surfaces contain rPrevTSP
        if !self.uv_domains[0].contains_point(prev_tsp.uv_pos(s0), EFF_ZERO)
            || !self.uv_domains[1].contains_point(prev_tsp.uv_pos(s1), EFF_ZERO)
        {
            let surface =
                usize::from(self.uv_domains[0].contains_point(prev_tsp.uv_pos(s0), EFF_ZERO));
            return Err(SolidError::intersect(
                OP_NEXT,
                IntersectFailure::PointOutsideDomain { surface },
            ));
        }

        // if needed: clip stepsize to keep nextTSP in both surfaces
        let unclipped_step_size = step_size;
        let mut step_size = step_size;
        if clip {
            step_size =
                self.uv_domains[0].clip_line(prev_tsp.uv_pos(s0), prev_tsp.uv_deriv(s0), step_size);
            step_size =
                self.uv_domains[1].clip_line(prev_tsp.uv_pos(s1), prev_tsp.uv_deriv(s1), step_size);
        }

        // remember clipping when it happens
        res.clipped = step_size < unclipped_step_size - EFF_ZERO * (1.0 + unclipped_step_size);

        // when StepSize is clipped to zero - return a boundary hit with no next point,
        // unless the trace is grazing a domain boundary at a near-zero angle and the
        // predicted step stays within the boundary tolerance
        let mut grazing_boundary = false;
        if is_zero(step_size) {
            if let Some(grazing) = self.tangent_boundary_step(&prev_tsp, unclipped_step_size) {
                step_size = grazing;
                res.clipped =
                    step_size < unclipped_step_size - EFF_ZERO * (1.0 + unclipped_step_size);
                grazing_boundary = true;
            } else {
                res.boundary_hit = true;
                return Ok(res);
            }
        }

        // Set NextStep UVs for Surface0 and Surface1 (this safety clamp should no longer
        // fire since StepSize has already been clipped)
        let guesses = |step: f64| {
            [
                self.uv_domains[0].clamp_point(prev_tsp.uv_pos(s0) + prev_tsp.uv_deriv(s0) * step),
                self.uv_domains[1].clamp_point(prev_tsp.uv_pos(s1) + prev_tsp.uv_deriv(s1) * step),
            ]
        };
        let [mut guess_uv0, mut guess_uv1] = guesses(step_size);

        // The UV tangent line can hit the rim before the arch reaches it. Try the
        // full step first: the analytic point must still lie in both domains.
        let guess = [guess_uv0, guess_uv1];
        let mut arch = self.step_on_tangent_rim_arch(k, &prev_tsp, guess, unclipped_step_size)?;
        if arch.is_none() && res.clipped {
            arch = self.step_on_tangent_rim_arch(k, &prev_tsp, guess, step_size)?;
        }
        if let Some(point) = arch {
            return self.check_next_span(k, prev, next, &prev_tsp, point, res);
        }

        let mut tacnode =
            self.step_on_torus_cylinder_tacnode(k, &prev_tsp, guess, unclipped_step_size)?;
        if tacnode.is_none() && res.clipped {
            tacnode = self.step_on_torus_cylinder_tacnode(k, &prev_tsp, guess, step_size)?;
        }
        match tacnode {
            Some(TacnodeStep::StopAtContact) => {
                res.terminal_contact = true;
                return Ok(res);
            }
            Some(TacnodeStep::Point(point)) => {
                return self.check_next_span(k, prev, next, &prev_tsp, *point, res);
            }
            None => {}
        }

        // the previous point's m_vUVCurvePV, as RefinePoint may read it
        let previous_uv = [
            prev_tsp.uv_pos(s0),
            prev_tsp.uv_deriv(s0),
            prev_tsp.uv_pos(s1),
            prev_tsp.uv_deriv(s1),
        ];

        // Find surf/surf xSectPoint near the guess points (a failure is no answer)
        let refine =
            |guess: [Point2; 2], do_boundary_testing: bool| -> Result<Option<[Point2; 2]>> {
                match self.refine_point(
                    k,
                    guess[0],
                    guess[1],
                    prev_tsp.point_type,
                    Some(prev_tsp.crv_deriv()),
                    Some(&previous_uv),
                    do_boundary_testing,
                ) {
                    Ok(r) => Ok(r),
                    Err(e) if e.is_unported_or_cancelled() => Err(e),
                    Err(_) => Ok(None),
                }
            };
        let Some(mut next_uvs) = refine([guess_uv0, guess_uv1], !grazing_boundary)? else {
            return Ok(res);
        };

        // Not upstream: a step clipped at a boundary the curve does not reach, where the
        // line goes on to a degenerate boundary (a pole), steps to the pole instead
        // (`pole_corner_step`)
        if res.clipped {
            if let Some(pole) =
                self.pole_corner_step(k, &prev_tsp, step_size, unclipped_step_size, next_uvs)?
            {
                let corner = guesses(pole.step);
                // taken only when the curve reaches the pole there
                let refined = refine(corner, true)?;
                let reached = match refined {
                    Some(uvs) => self.pole_reached(k, &pole, uvs)?,
                    None => false,
                };
                if let Some(uvs) = refined.filter(|_| reached) {
                    step_size = pole.step;
                    [guess_uv0, guess_uv1] = corner;
                    next_uvs = uvs;
                }
            }
        }

        // Not upstream (solidcraft#19261): on a seam the curve runs along, only where the
        // intersection is (`root_beside_seam`)
        if let Some(uvs) = self.root_beside_seam(k, next_uvs, &prev_tsp, &previous_uv)? {
            next_uvs = uvs;
        }

        // compute actual step to guess step
        let guess_step = guess_uv0 - prev_tsp.uv_pos(s0);
        let actual_step = next_uvs[0] - prev_tsp.uv_pos(s0);
        let mut guess_step_size = guess_step.length();
        let mut actual_step_size = actual_step.length();
        if guess_step_size > EFF_ZERO * actual_step_size {
            step_size *= actual_step_size / guess_step_size;
        }

        // Step size may go to zero again so test it again.
        if is_zero(step_size) || actual_step_size < guess_step_size / 100.0 {
            // Before bailing out try local intersection again without boundary
            // testing.
            let Some(uvs) = refine([guess_uv0, guess_uv1], false)? else {
                return Ok(res);
            };
            next_uvs = uvs;

            // update StepSize for this refined point
            let guess_step = guess_uv0 - prev_tsp.uv_pos(s0);
            let actual_step = next_uvs[0] - prev_tsp.uv_pos(s0);
            guess_step_size = guess_step.length();
            actual_step_size = actual_step.length();
            if guess_step_size > EFF_ZERO * actual_step_size {
                step_size *= actual_step_size / guess_step_size;
            }

            // if this 2nd refined point also ends up with a zero stepSize - quit
            if is_zero(step_size) {
                res.boundary_hit = true;
                return Ok(res);
            }
        }

        let mut eval_sides = [(Side::Left, Side::Left); 2];
        let smooth_knot = self.crossing_at_smooth_knot(k, &prev_tsp, next_uvs)?;
        let search_uvs = smooth_knot.as_ref().map_or(next_uvs, |(arriving, _)| {
            [
                arriving.uv_pos(SrfIndex::First),
                arriving.uv_pos(SrfIndex::Second),
            ]
        });
        // If the step strictly crossed a C0 knot line of either surface where a first derivative
        // jumps (and earlier than any smooth knot line crossing), stop on the earliest such line
        // (evaluated from the arriving side) and mark the step clipped so the marcher turns a
        // corner there instead of bending through the line within a single smooth span.
        if let Some(KnotCrossing {
            uvs: on_uvs,
            pos: on_pos,
            sides: came_sides,
        }) = self.cross_knot_line(k, &prev_tsp, search_uvs)?
        {
            let dist_3d = on_pos.distance(prev_tsp.crv_pos());
            if dist_3d > 0.0 {
                step_size = dist_3d;
            }
            next_uvs = on_uvs;
            eval_sides = came_sides;
            res.clipped = true;
        } else if let Some((arriving, mut departing)) = smooth_knot {
            self.start_past_line = None;
            res.clipped = true;
            let knot_deviation = arriving.deviation;
            let mut step = self.check_next_span(k, prev, next, &prev_tsp, arriving, res)?;
            if step.found_good_point {
                step.deviation_found =
                    Some(step.deviation_found.unwrap_or_default().max(knot_deviation));
                departing.curve_parameter = self.point(next)?.curve_parameter;
                self.knot_departure = Some((next, departing));
            }
            return Ok(step);
        }

        if let Some(on_line) = self.start_past_line.take() {
            self.start_as_past_the_line(k, prev, &mut prev_tsp, on_line, next_uvs)?;
        }

        // set NextTSP values given its surface UV values (a next point: with the
        // previous point). Reset `point_type` to `Unknown` before evaluating a freshly
        // refined point so a reused `next` slot cannot inherit a stale `Singularity`
        // flag (and frozen tangent) from an earlier trial step.
        let mut next_tsp = self.point(next)?.clone();
        next_tsp.point_type = IntersectionPointType::Unknown;
        let r = self.compute_point_values_on(
            k,
            next_uvs,
            &mut next_tsp,
            Some(&prev_tsp),
            Some(step_size),
            eval_sides,
        );
        if ignored(r)?.is_none() {
            *self.point_mut(next)? = next_tsp;
            res.boundary_hit = true; // causes termination of current tracing
            return Ok(res);
        }

        // end iteration for tangent and coincident points
        if matches!(
            next_tsp.point_type,
            IntersectionPointType::TangentPoint | IntersectionPointType::Coincidence
        ) {
            *self.point_mut(next)? = next_tsp;
            return Ok(res);
        }

        self.check_next_span(k, prev, next, &prev_tsp, next_tsp, res)
    }

    /// Not upstream (tangency-labs/solidcraft#40680): gives the start `prev` of a trace the
    /// derivatives the curve has at `on_line`, just past a `C0` knot line within the tolerance of
    /// it, which the first step to `next_uvs` runs over ([`Self::cross_knot_line`]). The surface's
    /// speed jumps on the line, and with its own from before it the whole first span bends its UV
    /// curve from the one to the other, which the check of the curve refuses as a cusp. The point
    /// itself stays where it is. Only a trace's first point: one after a span ends that span too.
    fn start_as_past_the_line(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        prev_tsp: &mut TsectPnt,
        on_line: [Point2; 2],
        next_uvs: [Point2; 2],
    ) -> Result<()> {
        if self.curve_points.len() > 1 {
            return Ok(());
        }
        let lines = self.trace_knot_lines(k)?;
        // the sides of the line the step goes to
        let sides = Self::arriving_sides(&lines, next_uvs, on_line);
        let mut past = prev_tsp.clone();
        past.point_type = IntersectionPointType::Unknown;
        let placed =
            self.compute_point_values_on(k, on_line, &mut past, Some(prev_tsp), None, sides);
        if ignored(placed)?.is_none() || past.point_type != IntersectionPointType::Crossing {
            return Ok(());
        }
        for s in [SrfIndex::First, SrfIndex::Second] {
            *prev_tsp.uv_deriv_mut(s) = past.uv_deriv(s);
        }
        *prev_tsp.crv_deriv_mut() = past.crv_deriv();
        *self.point_mut(prev)? = prev_tsp.clone();
        Ok(())
    }

    /// Where a crossing step traverses a smooth C0 line, solve on the line itself. The
    /// curve in space is smooth but its UV tangent changes with the surface derivatives.
    /// One Hermite span across the line makes that change over a small, finite distance,
    /// producing a false curvature spike. Each span must use its own side of the line.
    fn crossing_at_smooth_knot(
        &mut self,
        k: &Kernel,
        prev: &TsectPnt,
        next_uvs: [Point2; 2],
    ) -> Result<Option<(TsectPnt, TsectPnt)>> {
        if prev.point_type != IntersectionPointType::Crossing
            || self.doing_self_intersection
            || KNOT_STOPS.with(core::cell::Cell::get) == KnotStops::None
        {
            return Ok(None);
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        for surface in surfaces {
            if at(&self.trace_knot_lines, surface).is_none() {
                let lines = KnotLines::for_crossing(
                    k,
                    self.surface(surface),
                    at(&self.uv_domains, surface),
                )?;
                *at_mut(&mut self.trace_knot_lines, surface) = Some(lines);
            }
        }
        let from = surfaces.map(|s| prev.uv_pos(s));
        let mut first: Option<(f64, TsectPnt, TsectPnt)> = None;
        for surface in surfaces {
            let a = *at(&from, surface);
            let b = *at(&next_uvs, surface);
            let Some(lines) = at(&self.trace_knot_lines, surface) else {
                continue;
            };
            for line in lines.crossed_lines(a, b, true) {
                k.check_cancelled(OP_NEXT)?;
                if let Some((arriving, departing)) =
                    self.smooth_knot_station(k, prev, next_uvs, surface, line, line.fraction(a, b))?
                {
                    let distance = arriving.crv_pos().distance(prev.crv_pos());
                    if first.as_ref().is_none_or(|(best, ..)| distance < *best) {
                        first = Some((distance, arriving, departing));
                    }
                }
            }
        }
        if first.is_some() {
            KNOT_STOPS.with(|c| c.set(KnotStops::Made(true)));
        }
        Ok(first.map(|(_, arriving, departing)| (arriving, departing)))
    }

    fn smooth_knot_station(
        &self,
        k: &Kernel,
        prev: &TsectPnt,
        next_uvs: [Point2; 2],
        surface: SrfIndex,
        line: KnotLine,
        fraction: f64,
    ) -> Result<Option<(TsectPnt, TsectPnt)>> {
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        let from = surfaces.map(|s| prev.uv_pos(s));
        let guesses = [
            from[0] + (next_uvs[0] - from[0]) * fraction,
            from[1] + (next_uvs[1] - from[1]) * fraction,
        ];
        let Some(end) = ignored(
            self.surface(surface)
                .evaluate_point(k, *at(&next_uvs, surface)),
        )?
        else {
            return Ok(None);
        };
        let reach = end.distance(prev.crv_pos());
        if !reach.is_finite() {
            return Ok(None);
        }
        // Use the step's length to size the root residual in the local frame.
        let tolerance = (EFF_ZERO * (1.0 + reach)).min(self.this_approx_tol_3d);
        let Some(mut uvs) = self.solve_on_knot(k, surface, line, guesses, tolerance)? else {
            return Ok(None);
        };
        let mut arriving_sides = [(Side::Left, Side::Left); 2];
        let mut departing_sides = arriving_sides;
        for s in surfaces {
            let uv = at_mut(&mut uvs, s);
            let Some(lines) = at(&self.trace_knot_lines, s) else {
                continue;
            };
            let (on, [smooth_u, smooth_v]) = lines.settle(k, self.surface(s), *uv)?;
            let (a, b) = (*at(&from, s), *at(&next_uvs, s));
            let sides = |a, b, knot, smooth| {
                if smooth && a < knot && knot <= b {
                    (Side::Right, Side::Left)
                } else if smooth && b <= knot && knot < a {
                    (Side::Left, Side::Right)
                } else {
                    (Side::Left, Side::Left)
                }
            };
            let ((u0, u1), (v0, v1)) = (
                sides(a.x, b.x, on.x, smooth_u),
                sides(a.y, b.y, on.y, smooth_v),
            );
            if u0 != u1 {
                uv.x = on.x;
            }
            if v0 != v1 {
                uv.y = on.y;
            }
            *at_mut(&mut arriving_sides, s) = (u0, v0);
            *at_mut(&mut departing_sides, s) = (u1, v1);
        }
        let (a, b) = (
            *at(&arriving_sides, surface),
            *at(&departing_sides, surface),
        );
        let crosses = if line.direction == SurfParamType::U {
            a.0 != b.0
        } else {
            a.1 != b.1
        };
        if !crosses {
            return Ok(None);
        }

        let evaluate = |previous: &TsectPnt, sides| -> Result<Option<TsectPnt>> {
            let mut p = TsectPnt::new();
            if ignored(self.compute_point_values_on(k, uvs, &mut p, Some(previous), None, sides))?
                .is_none()
            {
                return Ok(None);
            }
            let directed =
                |d, a, b| a == b || (a == Side::Right && d > 0.0) || (a == Side::Left && d < 0.0);
            let goes_across = surfaces
                .into_iter()
                .zip(arriving_sides)
                .zip(departing_sides)
                .all(|((s, (u0, v0)), (u1, v1))| {
                    let d = p.uv_deriv(s);
                    directed(d.x, u0, u1) && directed(d.y, v0, v1)
                });
            let kept = surfaces
                .into_iter()
                .zip(uvs)
                .all(|(s, uv)| p.uv_pos(s) == uv);
            Ok(
                (goes_across && kept && p.point_type == IntersectionPointType::Crossing)
                    .then_some(p),
            )
        };
        let Some(mut arriving) = evaluate(prev, arriving_sides)? else {
            return Ok(None);
        };
        let to_knot = arriving.crv_pos() - prev.crv_pos();
        let forward = to_knot.dot(prev.crv_deriv());
        if !(forward.is_finite()
            && forward > 0.0
            && to_knot.length() <= reach + self.this_approx_tol_3d)
        {
            return Ok(None);
        }
        let Some(mut departing) = evaluate(&arriving, departing_sides)? else {
            return Ok(None);
        };
        // A shared station models a change of parametrization with the same tangent
        // plane. Even a shallow geometric crease changes the intersection in space.
        let same_tangent_planes = surfaces.into_iter().all(|s| {
            let a = arriving.srf_eval_matrix(s)[2][2];
            let b = departing.srf_eval_matrix(s)[2][2];
            a.dot(b) > 0.0 && a.cross(b).length() <= EFF_ZERO
        });
        if !same_tangent_planes {
            return Ok(None);
        }
        let gap = |p: &TsectPnt| {
            p.srf_pos(SrfIndex::First)
                .distance(p.srf_pos(SrfIndex::Second))
        };
        let (before_gap, after_gap) = (gap(&arriving), gap(&departing));
        let [first_gap, second_gap] =
            surfaces.map(|s| arriving.crv_pos().distance(departing.srf_pos(s)));
        // Both traces must meet at one point even if both surfaces cross knot lines.
        if !(before_gap <= tolerance
            && after_gap <= tolerance
            && first_gap <= tolerance
            && second_gap <= tolerance)
        {
            return Ok(None);
        }
        arriving.deviation = before_gap.max(after_gap).max(first_gap).max(second_gap);
        departing.deviation = arriving.deviation;
        departing.curve_pv[0] = arriving.crv_pos();
        departing.corner = true;
        Ok(Some((arriving, departing)))
    }

    fn solve_on_knot(
        &self,
        k: &Kernel,
        surface: SrfIndex,
        line: KnotLine,
        mut uv: [Point2; 2],
        tolerance: f64,
    ) -> Result<Option<[Point2; 2]>> {
        let other = match surface {
            SrfIndex::First => SrfIndex::Second,
            SrfIndex::Second => SrfIndex::First,
        };
        let Some(iso) = ignored(self.surface(surface).create_iso_parametric_curve(
            k,
            line.direction,
            line.knot,
            tolerance,
            Some(at(&self.uv_domains, surface)),
            false,
        ))?
        else {
            return Ok(None);
        };
        let constant_u = line.direction == SurfParamType::U;
        let start = at(&uv, surface);
        let guess = if constant_u { start.y } else { start.x };
        let interval = iso.curve.natural_interval();
        let Some(Some(root)) = ignored(self.surface(other).local_curve_intersect(
            k,
            at(&self.uv_domains, other),
            &iso.curve,
            &interval,
            tolerance,
            *at(&uv, other),
            guess,
        ))?
        else {
            return Ok(None);
        };
        *at_mut(&mut uv, surface) = if constant_u {
            Point2::new(line.knot, root.t)
        } else {
            Point2::new(root.t, line.knot)
        };
        *at_mut(&mut uv, other) = root.uv;
        let [a, b] = [SrfIndex::First, SrfIndex::Second];
        let Some((p, q)) = ignored(self.surface(a).evaluate_point(k, uv[0]))?
            .zip(ignored(self.surface(b).evaluate_point(k, uv[1]))?)
        else {
            return Ok(None);
        };
        Ok((p.distance(q) <= tolerance).then_some(uv))
    }

    /// Keep the departing side only when the arriving station survived endpoint snapping.
    pub(super) fn append_knot_departure(&mut self, arrival: TsectId) -> Result<Option<TsectId>> {
        let Some((id, mut departure)) = self.knot_departure.take() else {
            return Ok(None);
        };
        let p = self.point(arrival)?;
        if id != arrival
            || p.curve_parameter != departure.curve_parameter
            || p.crv_pos() != departure.crv_pos()
            || [SrfIndex::First, SrfIndex::Second]
                .into_iter()
                .any(|s| p.uv_pos(s) != departure.uv_pos(s))
        {
            return Ok(None);
        }
        departure.deviation = p.deviation;
        let next = self.alloc_point(departure);
        self.add_point_to_curve(next)?;
        Ok(Some(next))
    }

    fn check_next_span(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        next: TsectId,
        prev_tsp: &TsectPnt,
        mut next_tsp: TsectPnt,
        mut res: NextPoint,
    ) -> Result<NextPoint> {
        let s0 = SrfIndex::First;
        // Also make sure that the point is going in the same direction
        let line_param = line_closest_point(
            Vec3::from(prev_tsp.uv_pos(s0)),
            Vec3::from(prev_tsp.uv_deriv(s0)),
            Vec3::from(next_tsp.uv_pos(s0)),
        );
        // when next point lies behind TsectPnt
        if line_param < 0.0 {
            // mark NextTSP as SM_IP_CROSSING and quit
            if next_tsp.point_type == IntersectionPointType::Singularity {
                next_tsp.point_type = IntersectionPointType::Crossing;
            }
            *self.point_mut(next)? = next_tsp;
            return Ok(res);
        }

        // let NextTSP param = TsectPnt.Param + 3DCurve ArcLength
        let dist_moved = next_tsp.crv_pos().distance(prev_tsp.crv_pos());
        next_tsp.curve_parameter = prev_tsp.curve_parameter + dist_moved;
        *self.point_mut(next)? = next_tsp;

        // the angle and deviation tests of the span
        let acc = self.test_span_accuracy(k, prev, next)?;
        res.found_good_point = acc.found_good_point;
        res.deviation_found = acc.deviation_found;
        res.angle_found_rad = Some(acc.angle_found_rad);
        Ok(res)
    }

    /// Corrects a crossing step on the arch of a torus and a cylinder
    /// with perpendicular axes, axis separation R and the same minor radius r. In the
    /// cylinder frame centred on the rim, x^2 + y^2 = r^2 and the torus equation gives
    /// (sqrt((R + x)^2 + z^2) - R)^2 = x^2. The two factors are z = 0 (the rim) and
    /// x = -z^2 / (4 R) (the arch, which has sqrt((R + x)^2 + z^2) = R - x >= R > 0 for
    /// every R > 0, including horn and spindle tori with R <= r). The normals agree on
    /// the whole rim, so a nearby parallel-normal solve can move an arch point onto the
    /// rim away from the junction.
    /// Use the predicted height near the rim and the torus axial coordinate at the arch's
    /// apex, where height is stationary. Differentiate the factored equation instead of
    /// crossing the normals at the junction. The regular marcher checks the resulting span.
    fn step_on_tangent_rim_arch(
        &self,
        k: &Kernel,
        prev: &TsectPnt,
        guess: [Point2; 2],
        step: f64,
    ) -> Result<Option<TsectPnt>> {
        if prev.point_type != IntersectionPointType::Crossing {
            return Ok(None);
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        let [a, b] = surfaces.map(|s| AnalyticSupport::of(self.surface(s)));
        let (cyl, torus) = if matches!(a, Some(Torus { .. })) {
            (b, a)
        } else {
            (a, b)
        };
        let (
            Some(Cylinder {
                placement: c,
                radius: r,
            }),
            Some(Torus {
                placement: t,
                major_radius: major,
                minor_radius: minor,
            }),
        ) = (cyl, torus)
        else {
            return Ok(None);
        };
        let (axial, around) = (c.z_axis(), t.z_axis());
        let centres = t.origin() - c.origin();
        let from_torus = axial * centres.dot(axial) - centres;
        let separation = from_torus.length();
        let rounding = gamma(64) * (1.0 + major + r + c.origin().length() + t.origin().length());
        if !(major > rounding
            && r > rounding
            && rounding < self.this_approx_tol_3d
            && separation > rounding
            && axes_are_orthonormal(c.x_axis(), c.y_axis())
            && axes_are_orthonormal(t.x_axis(), t.y_axis())
            && axial.dot(around).abs() <= gamma(32)
            && from_torus.dot(around).abs() <= rounding
            && (separation - major).abs() <= rounding
            && (r - minor).abs() <= rounding)
        {
            return Ok(None);
        }
        let origin = t.origin() + from_torus;
        let radial = from_torus / separation;
        let old = prev.crv_pos() - origin;
        let (old_x, old_y, old_z) = (old.dot(radial), old.dot(around), old.dot(axial));
        let d = prev.crv_deriv();
        let (dy, dz) = (d.dot(around), d.dot(axial));
        if old_z.abs() <= rounding
            || (old_x + old_z * old_z / (4.0 * major)).abs() > self.this_approx_tol_3d
        {
            return Ok(None);
        }
        let (x, y, z, tangent) = if dy.abs() > dz.abs() {
            let y = old_y + dy * step;
            let x = -crate::geom::vector3d::sqrt((r - y) * (r + y));
            let z = crate::geom::vector3d::sqrt(-4.0 * major * x).copysign(old_z);
            if !(x < -rounding && z.abs() > rounding) {
                return Ok(None);
            }
            let dx_dy = -y / x;
            let tangent = around + radial * dx_dy - axial * (2.0 * major * dx_dy / z);
            (x, y, z, tangent * dy.signum())
        } else {
            let z = old_z + dz * step;
            let z = if z * old_z <= 0.0 || z.abs() <= rounding {
                0.0
            } else {
                z
            };
            let x = -z * z / (4.0 * major);
            let y = crate::geom::vector3d::sqrt((r - x) * (r + x)).copysign(old_y);
            if !y.is_finite() || y.abs() <= rounding {
                return Ok(None);
            }
            let dx_dz = -z / (2.0 * major);
            let tangent = axial + radial * dx_dz - around * (x * dx_dz / y);
            (x, y, z, tangent * dz.signum())
        };
        if tangent.dot(d) <= 0.0 {
            return Ok(None);
        }
        let root = origin + radial * x + around * y + axial * z;
        let mut uvs = guess;
        let mut boundary = false;
        // Invert on each regular surface separately. The STEP generator inverse loses
        // accuracy near its circle's extrema, even for points exactly on the arch.
        for ((s, domain), uv) in surfaces.into_iter().zip(self.uv_domains).zip(&mut uvs) {
            let solve = self.surface(s).local_point_solve_0::<ObjectHandle>(
                k,
                &domain,
                SolverOperation::Intersect,
                root,
                *uv,
            )?;
            if !solve.found || solve.solution.start.solution_value > rounding {
                return Ok(None);
            }
            *uv = Point2::new(
                solve.solution.start.param(0)?,
                solve.solution.start.param(1)?,
            );
            boundary |= domain
                .is_point_on_boundary(*uv, EFF_ZERO * (1.0 + domain.max_dimension()))
                .0;
        }
        if z == 0.0 && !boundary {
            return Ok(None);
        }
        let mut point = TsectPnt::zeroed();
        point.point_type = IntersectionPointType::Singularity;
        *point.crv_deriv_mut() = tangent;
        self.compute_point_values(k, uvs, &mut point, Some(prev), None)?;
        if z != 0.0 {
            point.point_type = IntersectionPointType::Crossing;
        }
        Ok(Some(point))
    }

    /// Allows a step when `clip_line` returned zero only because `prev_tsp` lies within
    /// `are_same` of a domain side with an outward UV derivative component at most
    /// `EFF_ZERO_SQRT * |v|`, while the predicted endpoint still lies inside that domain
    /// within `clip_line`'s boundary slack (`EFF_ZERO_SQRT / 10000`). Any other domain's
    /// positive clip is still honoured.
    fn tangent_boundary_step(&self, prev_tsp: &TsectPnt, unclipped_step: f64) -> Option<f64> {
        if !unclipped_step.is_finite() || unclipped_step <= 0.0 {
            return None;
        }
        // Only analytic pairs involving a torus need this grazing-boundary step
        // (torus flat-circle tangency against a plane/cylinder boundary, #30927);
        // other pairs must stop at `clip_line == 0` so open-loop and boundary
        // handling stay unchanged.
        let supports = [
            AnalyticSupport::of(self.surface(SrfIndex::First)),
            AnalyticSupport::of(self.surface(SrfIndex::Second)),
        ];
        if !supports.iter().all(Option::is_some)
            || !supports.iter().any(|s| matches!(s, Some(Torus { .. })))
        {
            return None;
        }
        let ps_tol = EFF_ZERO_SQRT / 10000.0;
        let mut step = unclipped_step;
        let mut grazing = [false; 2];
        for ((s, domain), is_grazing) in [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(self.uv_domains)
            .zip(&mut grazing)
        {
            let p = prev_tsp.uv_pos(s);
            let v = prev_tsp.uv_deriv(s);
            let clipped = domain.clip_line(p, v, step);
            if clipped < 0.0 {
                return None;
            }
            if !is_zero(clipped) {
                step = crate::math::min2(step, clipped);
                continue;
            }
            let v_len = v.length();
            if v_len <= EFF_ZERO {
                return None;
            }
            let tan_tol = EFF_ZERO_SQRT * v_len;
            let (min, max) = (domain.min(), domain.max());
            if (crate::geom::tol::are_same(min.x, p.x) && v.x < -tan_tol)
                || (crate::geom::tol::are_same(max.x, p.x) && v.x > tan_tol)
                || (crate::geom::tol::are_same(min.y, p.y) && v.y < -tan_tol)
                || (crate::geom::tol::are_same(max.y, p.y) && v.y > tan_tol)
            {
                return None;
            }
            *is_grazing = true;
        }
        if is_zero(step) {
            return None;
        }
        for ((s, domain), is_grazing) in [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(self.uv_domains)
            .zip(grazing)
        {
            if is_grazing
                && !domain.contains_point(prev_tsp.uv_pos(s) + prev_tsp.uv_deriv(s) * step, ps_tol)
            {
                return None;
            }
        }
        Some(step)
    }

    /// Steps along an exact crossing branch near a single-point tangential contact where a
    /// ring torus's flat top or bottom circle touches an extreme generator line of a
    /// perpendicular-axis cylinder of different radius (`r_c != r_t`).
    ///
    /// At the contact `P*`, both surfaces share the same tangent plane and have zero normal
    /// curvature along the cylinder axis, so two smooth branches meet tangentially in a
    /// tacnode. Near `P*`, the surface gap between the two branches falls far below the
    /// approximation tolerance while the branches remain further apart, causing a generic
    /// local solve to drift across branches or stall short of `P*`.
    ///
    /// In local coordinates centred at `P*` with `e_x` along the cylinder axis, `e_y` toward
    /// the torus axis, and `e_z` into both bodies, substituting `z = s^2` gives
    /// `y(s) = tau * s * sqrt(2 r_c - s^2)`, `rho(s) = R + sigma * s * sqrt(2 r_t - s^2)`,
    /// and `x^2 = (a_t + a_c) * (2 R + a_t - a_c)`, which is strictly increasing in `s` near
    /// `s = 0` and gives each branch and its exact tangent all the way to `x = 0` (`P*`).
    #[allow(clippy::too_many_lines)]
    fn step_on_torus_cylinder_tacnode(
        &self,
        k: &Kernel,
        prev: &TsectPnt,
        guess: [Point2; 2],
        step: f64,
    ) -> Result<Option<TacnodeStep>> {
        if !matches!(
            prev.point_type,
            IntersectionPointType::Crossing
                | IntersectionPointType::TangentCurve
                | IntersectionPointType::Singularity
        ) {
            return Ok(None);
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        let [a, b] = surfaces.map(|s| AnalyticSupport::of(self.surface(s)));
        let (cyl, torus) = if matches!(a, Some(Torus { .. })) {
            (b, a)
        } else {
            (a, b)
        };
        let (
            Some(Cylinder {
                placement: c,
                radius: r_c,
            }),
            Some(Torus {
                placement: t,
                major_radius: major,
                minor_radius: r_t,
            }),
        ) = (cyl, torus)
        else {
            return Ok(None);
        };
        let (axial, around) = (c.z_axis(), t.z_axis());
        let centres = t.origin() - c.origin();
        let c0 = c.origin() + axial * centres.dot(axial);
        let delta = c0 - t.origin();
        let s_a = delta.dot(around);
        let v_rad = delta - around * s_a;
        let sep = v_rad.length();
        let rounding = gamma(64) * (1.0 + major + r_c + c.origin().length() + t.origin().length());
        if !(major > r_t
            && r_t > rounding
            && r_c > rounding
            && (r_c - r_t).abs() > rounding
            && rounding < self.this_approx_tol_3d
            && sep > rounding
            && axes_are_orthonormal(c.x_axis(), c.y_axis())
            && axes_are_orthonormal(t.x_axis(), t.y_axis())
            && axial.dot(around).abs() <= gamma(32)
            && (sep - major).abs() <= rounding)
        {
            return Ok(None);
        }
        let s_t = if ((s_a + r_c) - r_t).abs() <= rounding {
            1.0
        } else if ((s_a - r_c) + r_t).abs() <= rounding {
            -1.0
        } else {
            return Ok(None);
        };
        let p_star = t.origin() + v_rad + around * (s_t * r_t);
        let e_x = axial;
        let e_y = -v_rad / sep;
        let e_z = -around * s_t;

        let old = prev.crv_pos() - p_star;
        let (old_x, old_y, old_z) = (old.dot(e_x), old.dot(e_y), old.dot(e_z));
        if old_x.abs() <= rounding && old_y.abs() <= rounding && old_z.abs() <= rounding {
            return Ok((self.curve_points.len() > 1).then_some(TacnodeStep::StopAtContact));
        }
        let z_max = if r_c > major {
            crate::math::min2(
                crate::math::min2(r_t, r_c),
                r_c - crate::geom::vector3d::sqrt(r_c * r_c - major * major),
            )
        } else {
            crate::math::min2(r_t, r_c)
        };
        let five_deg = 5.0 * (crate::math::PI / 180.0);
        if prev.tangent_plane_angle_rad > five_deg || old_z <= 0.0 || old_z >= z_max {
            return Ok(None);
        }
        let old_rho =
            crate::geom::vector3d::sqrt(old_x * old_x + (major - old_y) * (major - old_y));
        let cyl_err = (crate::geom::vector3d::sqrt(old_y * old_y + (old_z - r_c) * (old_z - r_c))
            - r_c)
            .abs();
        let tor_err = (crate::geom::vector3d::sqrt(
            (old_rho - major) * (old_rho - major) + (old_z - r_t) * (old_z - r_t),
        ) - r_t)
            .abs();
        if cyl_err > self.this_approx_tol_3d || tor_err > self.this_approx_tol_3d {
            return Ok(None);
        }
        let sigma = if old_rho >= major { 1.0 } else { -1.0 };
        let tau = if old_y >= 0.0 { 1.0 } else { -1.0 };
        let slope0 = 2.0
            * major
            * (sigma * crate::geom::vector3d::sqrt(2.0 * r_t)
                + tau * crate::geom::vector3d::sqrt(2.0 * r_c));
        if !slope0.is_finite() || slope0 <= rounding {
            return Ok(None);
        }
        let d = prev.crv_deriv();
        let d_x = d.dot(e_x);
        if d_x.abs() <= 0.5 {
            return Ok(None);
        }
        let x_new = old_x + d_x * step;
        let at_star = x_new * old_x <= 0.0 || x_new.abs() <= rounding;
        let (x, y, z, tangent) = if at_star {
            (0.0, 0.0, 0.0, e_x * d_x.signum())
        } else {
            let x2 = x_new * x_new;
            let s_max = crate::geom::vector3d::sqrt(z_max);
            let eval = |s: f64| -> Option<(f64, f64, f64, f64)> {
                let rad_c = 2.0 * r_c - s * s;
                let rad_t = 2.0 * r_t - s * s;
                if !(rad_c > 0.0 && rad_t > 0.0) {
                    return None;
                }
                let sc = crate::geom::vector3d::sqrt(rad_c);
                let st = crate::geom::vector3d::sqrt(rad_t);
                let a_c = tau * s * sc;
                let a_t = sigma * s * st;
                let f = (a_t + a_c) * (2.0 * major + a_t - a_c) - x2;
                let da_c = tau * (2.0 * r_c - 2.0 * s * s) / sc;
                let da_t = sigma * (2.0 * r_t - 2.0 * s * s) / st;
                let fp = 2.0 * (major + a_t) * da_t + 2.0 * (major - a_c) * da_c;
                Some((f, fp, a_c, da_c))
            };
            let (mut lo, mut hi) = (0.0, s_max);
            let Some((f_hi, _, _, _)) = eval(hi) else {
                return Ok(None);
            };
            if f_hi <= 0.0 {
                return Ok(None);
            }
            let mut s = crate::math::min2(x2 / slope0, 0.5 * s_max);
            let mut solved = None;
            for _ in 0..40 {
                let Some((f, fp, a_c, da_c)) = eval(s) else {
                    return Ok(None);
                };
                if f < 0.0 {
                    lo = s;
                } else {
                    hi = s;
                }
                if f.abs() <= gamma(32) * (x2 + 1e-30) || (hi - lo) <= gamma(16) * (1.0 + s) {
                    solved = Some((s, fp, a_c, da_c));
                    break;
                }
                let cand = if fp > 0.0 {
                    s - f / fp
                } else {
                    0.5 * (lo + hi)
                };
                s = if cand > lo && cand < hi {
                    cand
                } else {
                    0.5 * (lo + hi)
                };
            }
            let Some((s, fp, y, dy_ds)) = solved else {
                return Ok(None);
            };
            if !fp.is_finite() || fp <= 0.0 {
                return Ok(None);
            }
            let z = s * s;
            let dy_dx = (2.0 * x_new / fp) * dy_ds;
            let dz_dx = (2.0 * x_new / fp) * (2.0 * s);
            let tangent = (e_x + e_y * dy_dx + e_z * dz_dx) * d_x.signum();
            (x_new, y, z, tangent)
        };
        if tangent.dot(d) <= 0.0 {
            return Ok(None);
        }
        let root = p_star + e_x * x + e_y * y + e_z * z;
        let mut uvs = guess;
        for ((s, domain), uv) in surfaces.into_iter().zip(self.uv_domains).zip(&mut uvs) {
            let solve = self.surface(s).local_point_solve_0::<ObjectHandle>(
                k,
                &domain,
                SolverOperation::Intersect,
                root,
                *uv,
            )?;
            if !solve.found || solve.solution.start.solution_value > rounding {
                return Ok(None);
            }
            *uv = Point2::new(
                solve.solution.start.param(0)?,
                solve.solution.start.param(1)?,
            );
        }
        let mut point = TsectPnt::zeroed();
        point.point_type = IntersectionPointType::Singularity;
        *point.crv_deriv_mut() = tangent;
        self.compute_point_values(k, uvs, &mut point, Some(prev), None)?;
        if !at_star {
            point.point_type = IntersectionPointType::Crossing;
        }
        Ok(Some(TacnodeStep::Point(Box::new(point))))
    }

    /// Not upstream (#18488): where the trace stalls at its last point `at` (its step no
    /// longer moves the point, or every shorter one is refused)
    /// beside a `C0` knot line of a surface across which a first derivative jumps, `at` is
    /// put on that line and the point the trace goes on from is returned: `at` again,
    /// evaluated from the line's other side and marked [`TsectPnt::corner`].
    ///
    /// Across such a line the surface's derivatives, and with them the curve's direction in
    /// that surface's parameters, jump: a degree-1 profile's corner, or a degree-1 surface's
    /// crease. The trace cannot step across the corner, since every step past the line is
    /// solved from the wrong side's derivatives, and stops a rounding error before the line.
    /// A line counts when `at` is within the parameter zero of it and the trace heads for it
    /// ([`KnotLines::ahead_within_zero`]); within that zero a parameter is the knot, as
    /// the drop takes it (`KnotLines::settle`). `at` keeps its curve parameter, is evaluated
    /// from the side it came from, and must stay a crossing point whose two surface points
    /// are within the approximation tolerance, with the span from the point before it
    /// passing the span test again; the returned point must be a crossing point whose UV
    /// tangents leave each line into its other side. Otherwise `None`, `at` is unchanged
    /// and the trace stops there, as upstream's. A step that crosses a line is not
    /// touched: only a stalled trace turns a corner.
    ///
    /// The point is evaluated and the span tested by this intersector's own methods, not
    /// through `IntersectorVirtuals`: a trace that overrides them (the fillet trace) runs on
    /// offset surfaces, which [`KnotLines::of_trace`] gives no lines, so it never gets here.
    ///
    /// # Errors
    ///
    /// Unported callees and cancellation in the evaluations; an unknown point id is
    /// [`SolidError::InvalidInput`].
    pub(crate) fn corner_at_stall(&mut self, k: &Kernel, at: TsectId) -> Result<Option<TsectPnt>> {
        let last = self.point(at)?.clone();
        if last.point_type != IntersectionPointType::Crossing {
            return Ok(None);
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        let mut uvs = surfaces.map(|s| last.uv_pos(s));
        // each surface's (u side, v side) the trace comes from and goes to: the span
        // ending at the knot (right) below it, the one starting there (left) above it
        let mut came = [(Side::Left, Side::Left); 2];
        let mut goes = came;
        // the sign of the UV tangent's component that leaves each line into its other side
        let mut leaving: [(Option<f64>, Option<f64>); 2] = [(None, None); 2];
        let per_surface = surfaces
            .into_iter()
            .zip(&self.uv_domains)
            .zip(uvs.iter_mut())
            .zip(came.iter_mut().zip(goes.iter_mut()))
            .zip(leaving.iter_mut());
        for ((((s, domain), uv), (came, goes)), leaving) in per_surface {
            let along = last.uv_deriv(s);
            let lines = KnotLines::of_trace(k, self.surface(s), domain)?;
            let Some(line) = lines.ahead_within_zero(*uv, along) else {
                continue;
            };
            if !line.jumps_at(k, self.surface(s), *uv)? {
                continue;
            }
            let (from, to, sign) = if line.offset(*uv) < 0.0 {
                (Side::Right, Side::Left, 1.0)
            } else {
                (Side::Left, Side::Right, -1.0)
            };
            if line.direction == SurfParamType::U {
                (came.0, goes.0, leaving.0) = (from, to, Some(sign));
            } else {
                (came.1, goes.1, leaving.1) = (from, to, Some(sign));
            }
            *uv = line.put_on(*uv);
        }
        if leaving == [(None, None); 2] {
            return Ok(None);
        }

        // `at` on the lines, from `sides`: the same UV points, a crossing point, both
        // surface points within the tolerance
        let tol = self.this_approx_tol_3d;
        let evaluate =
            |previous: &TsectPnt, sides: [(Side, Side); 2]| -> Result<Option<TsectPnt>> {
                let mut p = last.clone();
                match self.compute_point_values_on(k, uvs, &mut p, Some(previous), None, sides) {
                    Ok(()) => {}
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                }
                let kept = surfaces
                    .into_iter()
                    .zip(uvs)
                    .all(|(s, uv)| p.uv_pos(s) == uv);
                let gap = p
                    .srf_pos(SrfIndex::First)
                    .distance(p.srf_pos(SrfIndex::Second));
                p.curve_parameter = last.curve_parameter;
                p.deviation = last.deviation;
                p.corner = false;
                Ok(
                    (kept && gap <= tol && p.point_type == IntersectionPointType::Crossing)
                        .then_some(p),
                )
            };
        let Some(on) = evaluate(&last, came)? else {
            return Ok(None);
        };
        let Some(mut corner) = evaluate(&on, goes)? else {
            return Ok(None);
        };
        let into = |x: f64, sign: Option<f64>| sign.is_none_or(|sign| x * sign > 0.0);
        let leaves = surfaces.into_iter().zip(leaving).all(|(s, (su, sv))| {
            let d = corner.uv_deriv(s);
            into(d.x, su) && into(d.y, sv)
        });
        if !leaves {
            return Ok(None);
        }

        // the span ending at `at` is tested again with `at` on the lines, and `at` takes
        // that span's deviation; `at` stays the second point of a corner it was already
        // (a second line turned at the same point)
        let mut on = on;
        on.corner = last.corner;
        *self.point_mut(at)? = on;
        let before = match self.curve_points.as_slice() {
            [.., before, last_id] if *last_id == at => Some(*before),
            _ => None,
        };
        if let Some(before) = before {
            let acc = match self.test_span_accuracy(k, before, at) {
                Ok(acc) => Some(acc),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            };
            let Some(acc) = acc.filter(|acc| acc.found_good_point) else {
                *self.point_mut(at)? = last;
                return Ok(None);
            };
            if let Some(d) = acc.deviation_found {
                self.point_mut(at)?.deviation = d;
            }
        }
        corner.corner = true;
        Ok(Some(corner))
    }

    /// Interior `C0` knot lines for both surfaces over the current `uv_domains`, cached across
    /// trace steps while `uv_domains` is unchanged.
    fn trace_knot_lines(&mut self, k: &Kernel) -> Result<[KnotLines; 2]> {
        if let Some((doms, lines)) = &self.knot_lines {
            if *doms == self.uv_domains {
                return Ok(lines.clone());
            }
        }
        let lines = [
            KnotLines::of_trace(k, self.surface(SrfIndex::First), &self.uv_domains[0])?,
            KnotLines::of_trace(k, self.surface(SrfIndex::Second), &self.uv_domains[1])?,
        ];
        self.knot_lines = Some((self.uv_domains, lines.clone()));
        Ok(lines)
    }

    /// Arriving-side `(u_side, v_side)` for both surfaces when `prev_uvs` approaches `at_uvs`
    /// onto any `C0` knot line within parameter zero of `at_uvs`.
    fn arriving_sides(
        lines: &[KnotLines; 2],
        prev_uvs: [Point2; 2],
        at_uvs: [Point2; 2],
    ) -> [(Side, Side); 2] {
        let mut sides = [(Side::Left, Side::Left); 2];
        for ((kl, prev_uv), (at_uv, side)) in lines
            .iter()
            .zip(prev_uvs)
            .zip(at_uvs.into_iter().zip(&mut sides))
        {
            let [u_line, v_line] = kl.within_zero(at_uv);
            if let Some(line) = u_line {
                let off = line.offset(prev_uv);
                let zero = kl.zero(line.direction);
                if off < -zero {
                    side.0 = Side::Right;
                } else if off > zero {
                    side.0 = Side::Left;
                }
            }
            if let Some(line) = v_line {
                let off = line.offset(prev_uv);
                let zero = kl.zero(line.direction);
                if off < -zero {
                    side.1 = Side::Right;
                } else if off > zero {
                    side.1 = Side::Left;
                }
            }
        }
        sides
    }

    /// Where the step from `prev_tsp` to `next_uvs` strictly crosses one or more `C0` knot
    /// lines of either surface across which a first derivative jumps, solves for the crossing
    /// point on the earliest such line and returns its UV positions and arriving evaluation
    /// sides.
    ///
    /// Where `prev_tsp` is on a line of one surface, a line of the other met within the tolerance
    /// of it is passed over: two surfaces can have lines a rounding error apart (the offsets of
    /// two walls of one loft, 3e-7 in the parameter), and a stop on the second right after the
    /// first's leaves a span shorter than the tolerance, which no edge can be built on
    /// (tangency-labs/solidcraft#36654). The next span is held to the tolerance as any other. Two
    /// lines of one surface are each stopped on: the curve leaves the first as the strip between
    /// them runs, not as the surface does past the second, and corners too near for a span are
    /// joined afterwards ([`Self::collapse_pole_spans`]). So are two such lines of the other
    /// surface right after `prev_tsp`, and a line near enough for that joining.
    ///
    /// Where `prev_tsp` is on no line of either surface, every line within the tolerance of it is
    /// passed over: it is where a trace starts, a touch just beside a line, and a corner there
    /// would leave the same span too short for an edge. The first such crossing is kept in
    /// `start_past_line`, for the trace to start with the speed it has past the line
    /// ([`Self::start_as_past_the_line`]).
    fn cross_knot_line(
        &mut self,
        k: &Kernel,
        prev_tsp: &TsectPnt,
        next_uvs: [Point2; 2],
    ) -> Result<Option<KnotCrossing>> {
        if KNOT_STOPS.with(core::cell::Cell::get) == KnotStops::None {
            return Ok(None);
        }
        if prev_tsp.point_type != IntersectionPointType::Crossing {
            return Ok(None);
        }
        let lines = self.trace_knot_lines(k)?;
        if lines[0].is_empty() && lines[1].is_empty() {
            return Ok(None);
        }
        let prev_uvs = [
            prev_tsp.uv_pos(SrfIndex::First),
            prev_tsp.uv_pos(SrfIndex::Second),
        ];
        let prev_on_line = [0, 1].map(|i: usize| {
            matches!((lines.get(i), prev_uvs.get(i)), (Some(l), Some(&uv)) if l.within_zero(uv) != [None; 2])
        });
        let prev_on_none = prev_on_line == [false; 2];
        // corners this near are joined after the trace
        let joined_gap = ZONE_TOL_3D / 10.0;
        let mut target_uvs = next_uvs;
        let mut solved_pos = None;
        // At most a few retries if curving onto one knot line reveals an earlier crossing on
        // the other surface or direction.
        for _ in 0..4 {
            let mut candidates: Vec<(f64, SrfIndex, KnotLine)> = Vec::new();
            for (s, kl, prev_uv, next_uv) in [
                (SrfIndex::First, &lines[0], prev_uvs[0], target_uvs[0]),
                (SrfIndex::Second, &lines[1], prev_uvs[1], target_uvs[1]),
            ] {
                for (frac, line) in kl.crossed_sorted(prev_uv, next_uv) {
                    candidates.push((frac, s, line));
                }
            }
            if candidates.is_empty() {
                break;
            }
            candidates.sort_by(|(fa, _, _), (fb, _, _)| fa.total_cmp(fb));
            let mut solved_this_round = None;
            for &(frac, srf, line) in &candidates {
                let (p_uv, t_uv) = match srf {
                    SrfIndex::First => (prev_uvs[0], target_uvs[0]),
                    SrfIndex::Second => (prev_uvs[1], target_uvs[1]),
                };
                let guess_uv = line.put_on(p_uv + (t_uv - p_uv) * frac);
                if !line.jumps_at(k, self.surface(srf), guess_uv)? {
                    continue;
                }
                if let Some((on_uvs, on_pos)) =
                    self.solve_knot_line_crossing(k, prev_tsp, target_uvs, srf, line, frac)?
                {
                    let (on_uv, same_corner) = match srf {
                        SrfIndex::First => (on_uvs[0], prev_on_line[1] && !prev_on_line[0]),
                        SrfIndex::Second => (on_uvs[1], prev_on_line[0] && !prev_on_line[1]),
                    };
                    let gap = on_pos.distance(prev_tsp.crv_pos());
                    let near = gap <= self.this_approx_tol_3d;
                    let mut passed_over =
                        near && (prev_on_none || (same_corner && gap > joined_gap));
                    if passed_over && !prev_on_none {
                        for &(other_frac, other_srf, other) in &candidates {
                            if other_srf != srf || other == line {
                                continue;
                            }
                            let next = self.solve_knot_line_crossing(
                                k, prev_tsp, target_uvs, srf, other, other_frac,
                            )?;
                            if next.is_some_and(|(_, pos)| {
                                pos.distance(prev_tsp.crv_pos()) <= self.this_approx_tol_3d
                            }) {
                                passed_over = false;
                                break;
                            }
                        }
                    }
                    if passed_over && prev_on_none && self.start_past_line.is_none() {
                        self.start_past_line = Some(on_uvs);
                    }
                    if !passed_over
                        && line.jumps_at(k, self.surface(srf), on_uv)?
                        && !self.curve_kinks_at(k, srf, line, on_uvs)?
                    {
                        solved_this_round = Some((on_uvs, on_pos));
                        break;
                    }
                }
            }
            let Some((on_uvs, on_pos)) = solved_this_round else {
                break;
            };
            target_uvs = on_uvs;
            solved_pos = Some(on_pos);
        }
        let Some(pos) = solved_pos else {
            return Ok(None);
        };
        KNOT_STOPS.with(|c| c.set(KnotStops::Made(true)));
        let came_sides = Self::arriving_sides(&lines, prev_uvs, target_uvs);
        Ok(Some(KnotCrossing {
            uvs: target_uvs,
            pos,
            sides: came_sides,
        }))
    }

    /// Whether the intersection curve itself turns where it crosses `line` of `cross_srf` at `uvs`,
    /// by more than the check of a B-spline curve allows at a knot (its test 8): the surface has a
    /// crease there, not only a jump in speed. A corner on such a line is a curve with a kink, which
    /// the check refuses, so the trace crosses it with spans held to the tolerance instead. Where a
    /// side cannot be evaluated, or the surfaces touch, nothing is known to turn.
    ///
    /// # Errors
    ///
    /// Cancellation and unported operations from the surfaces.
    fn curve_kinks_at(
        &self,
        k: &Kernel,
        cross_srf: SrfIndex,
        line: KnotLine,
        uvs: [Point2; 2],
    ) -> Result<bool> {
        use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
        let (other_srf, on, other_uv) = match cross_srf {
            SrfIndex::First => (SrfIndex::Second, uvs[0], uvs[1]),
            SrfIndex::Second => (SrfIndex::First, uvs[1], uvs[0]),
        };
        let normal = |s: SrfIndex, uv: Point2, sides: (Side, Side)| -> Result<Option<Vec3>> {
            let made = ignored(evaluate_1st_derivatives(
                k,
                self.surface(s),
                uv,
                sides.0,
                sides.1,
            ))?;
            Ok(made.and_then(|(_, du, dv)| du.cross(dv).unitize().ok()))
        };
        let before = if line.direction == SurfParamType::U {
            (Side::Right, Side::Left)
        } else {
            (Side::Left, Side::Right)
        };
        let after = (Side::Left, Side::Left);
        let (Some(other), Some(before), Some(after)) = (
            normal(other_srf, other_uv, after)?,
            normal(cross_srf, line.put_on(on), before)?,
            normal(cross_srf, line.put_on(on), after)?,
        ) else {
            return Ok(false);
        };
        Ok(
            match (before.cross(other).unitize(), after.cross(other).unitize()) {
                (Ok(before), Ok(after)) => before.dot(after) <= COSINE_TOL,
                _ => false,
            },
        )
    }

    /// Solves `S_cross(knot, w) = S_other(u', v')` by 3x3 Newton starting from linear
    /// interpolation at `frac` along the UV chord from `prev_tsp` to `next_uvs`, keeping the
    /// crossing surface's coordinate fixed on `line.knot` and evaluating on the arriving side.
    fn solve_knot_line_crossing(
        &self,
        k: &Kernel,
        prev_tsp: &TsectPnt,
        next_uvs: [Point2; 2],
        cross_srf: SrfIndex,
        line: KnotLine,
        frac: f64,
    ) -> Result<Option<([Point2; 2], Point3)>> {
        let other_srf = match cross_srf {
            SrfIndex::First => SrfIndex::Second,
            SrfIndex::Second => SrfIndex::First,
        };
        let prev_c = prev_tsp.uv_pos(cross_srf);
        let prev_o = prev_tsp.uv_pos(other_srf);
        let (next_c, next_o, cross_dom, other_dom) = match cross_srf {
            SrfIndex::First => (
                next_uvs[0],
                next_uvs[1],
                self.uv_domains[0],
                self.uv_domains[1],
            ),
            SrfIndex::Second => (
                next_uvs[1],
                next_uvs[0],
                self.uv_domains[1],
                self.uv_domains[0],
            ),
        };
        let came_side = if line.offset(prev_c) < 0.0 {
            Side::Right
        } else {
            Side::Left
        };
        let (u_side, v_side) = if line.direction == SurfParamType::U {
            (came_side, Side::Left)
        } else {
            (Side::Left, came_side)
        };
        let mut w = if line.direction == SurfParamType::U {
            prev_c.y + (next_c.y - prev_c.y) * frac
        } else {
            prev_c.x + (next_c.x - prev_c.x) * frac
        };
        let mut uo = prev_o.x + (next_o.x - prev_o.x) * frac;
        let mut vo = prev_o.y + (next_o.y - prev_o.y) * frac;

        let w_ivl = if line.direction == SurfParamType::U {
            cross_dom.v_interval()
        } else {
            cross_dom.u_interval()
        };
        let make_c = |w_val: f64| {
            if line.direction == SurfParamType::U {
                Point2::new(line.knot, w_val)
            } else {
                Point2::new(w_val, line.knot)
            }
        };
        let s_cross = self.surface(cross_srf);
        let s_other = self.surface(other_srf);
        let eval_pair = |w_val: f64, uo_val: f64, vo_val: f64| -> Result<Option<KnotEval>> {
            let Some((pc, duc, dvc)) = ignored(evaluate_1st_derivatives(
                k,
                s_cross,
                make_c(w_val),
                u_side,
                v_side,
            ))?
            else {
                return Ok(None);
            };
            let Some((po, duo, dvo)) = ignored(evaluate_1st_derivatives(
                k,
                s_other,
                Point2::new(uo_val, vo_val),
                Side::Left,
                Side::Left,
            ))?
            else {
                return Ok(None);
            };
            let dc_dw = if line.direction == SurfParamType::U {
                dvc
            } else {
                duc
            };
            Ok(Some(KnotEval {
                pc,
                dc_dw,
                po,
                duo,
                dvo,
            }))
        };

        let Some(mut state) = eval_pair(w, uo, vo)? else {
            return Ok(None);
        };
        let w_margin = EFF_ZERO_SQRT * (1.0 + w_ivl.length());
        let uo_margin = EFF_ZERO_SQRT * (1.0 + other_dom.u_interval().length());
        let vo_margin = EFF_ZERO_SQRT * (1.0 + other_dom.v_interval().length());
        let target_for =
            |p: Point3| (1e-12 * (1.0 + p.max_dimension())).max(self.this_approx_tol_3d * 1e-4);

        let mut converged = false;
        for _ in 0..16 {
            k.check_cancelled(OP_NEXT)?;
            let KnotEval {
                pc,
                dc_dw: c0,
                po,
                duo,
                dvo,
            } = state;
            let f = pc - po;
            let err = f.length();
            let target = target_for(pc);
            if err <= target {
                converged = true;
                break;
            }
            let c1 = -duo;
            let c2 = -dvo;
            let cross12 = c1.cross(c2);
            let det = c0.dot(cross12);
            let scale = c0.length() * c1.length() * c2.length();
            if !(det.is_finite() && scale > 0.0 && det.abs() > EFF_ZERO * scale) {
                break;
            }
            let rhs = -f;
            let dw = rhs.dot(cross12) / det;
            let duo_step = c0.dot(rhs.cross(c2)) / det;
            let dvo_step = c0.dot(c1.cross(rhs)) / det;
            if !(dw.is_finite() && duo_step.is_finite() && dvo_step.is_finite()) {
                break;
            }
            let mut accepted = false;
            for lambda in [1.0, 0.5, 0.25, 0.125] {
                let w1 = w + lambda * dw;
                let uo1 = uo + lambda * duo_step;
                let vo1 = vo + lambda * dvo_step;
                if w1 < w_ivl.min() - w_margin
                    || w1 > w_ivl.max() + w_margin
                    || uo1 < other_dom.u_min() - uo_margin
                    || uo1 > other_dom.u_max() + uo_margin
                    || vo1 < other_dom.v_min() - vo_margin
                    || vo1 > other_dom.v_max() + vo_margin
                {
                    continue;
                }
                let Some(next_state) = eval_pair(w1, uo1, vo1)? else {
                    continue;
                };
                let err1 = (next_state.pc - next_state.po).length();
                if err1 < err || err1 <= target {
                    (w, uo, vo) = (w1, uo1, vo1);
                    state = next_state;
                    accepted = true;
                    break;
                }
            }
            if !accepted {
                break;
            }
        }
        if !converged {
            let err = (state.pc - state.po).length();
            if err <= target_for(state.pc) {
                converged = true;
            }
        }
        if !converged {
            return Ok(None);
        }

        if !w_ivl.contains_value(w, EFF_ZERO)
            || !other_dom.contains_point(Point2::new(uo, vo), EFF_ZERO)
        {
            return Ok(None);
        }
        w = w_ivl.clamp_value(w);
        let uv_c = make_c(w);
        let uv_o = other_dom.clamp_point(Point2::new(uo, vo));
        let Some(KnotEval { pc, po, .. }) = eval_pair(w, uv_o.x, uv_o.y)? else {
            return Ok(None);
        };
        if pc.distance(po) > target_for(pc) {
            return Ok(None);
        }
        // Keep the crossing forward from `prev_tsp` and within a modest multiple of the
        // step that crossed the line, so Newton cannot jump to an unrelated branch.
        let prev_pos = prev_tsp.crv_pos();
        let on_pos = (pc + po) * 0.5;
        let forward = line_closest_point(prev_pos, prev_tsp.crv_deriv(), on_pos);
        if !(forward.is_finite() && forward > 0.0) {
            return Ok(None);
        }
        let Some(next_pos) = ignored(s_cross.evaluate_point(k, next_c))? else {
            return Ok(None);
        };
        if on_pos.distance(prev_pos) > next_pos.distance(prev_pos) * 2.0 + self.this_approx_tol_3d {
            return Ok(None);
        }
        let out = match cross_srf {
            SrfIndex::First => [uv_c, uv_o],
            SrfIndex::Second => [uv_o, uv_c],
        };
        Ok(Some((out, on_pos)))
    }

    /// When the latest trace span ending at `at` landed on one or more `C0` knot lines of
    /// either surface across which a first derivative jumps, ensures `at` carries the arriving
    /// side's tangents and returns the partner corner point evaluated from the departing side
    /// (`corner = true`) at the same curve parameter.
    ///
    /// Reads the immediate predecessor of `at` from `self.curve_points`, so any midpoint
    /// inserted by `approach_certified` is used as the arriving span's start. When `at` lies
    /// at the intersection of multiple `C0` knot lines, any line that the trace only touches
    /// without crossing stays on its arriving side instead of cancelling lines that are truly
    /// crossed.
    pub(crate) fn corner_at_crossing(
        &mut self,
        k: &Kernel,
        at: TsectId,
    ) -> Result<Option<TsectPnt>> {
        if KNOT_STOPS.with(core::cell::Cell::get) == KnotStops::None {
            return Ok(None);
        }
        let prev = match self.curve_points.as_slice() {
            [.., before, last_id] if *last_id == at => *before,
            _ => return Ok(None),
        };
        let prev_pt = self.point(prev)?.clone();
        let at_pt = self.point(at)?.clone();
        if at_pt.point_type != IntersectionPointType::Crossing || at_pt.corner {
            return Ok(None);
        }
        let lines = self.trace_knot_lines(k)?;
        if lines[0].is_empty() && lines[1].is_empty() {
            return Ok(None);
        }
        let surfaces = [SrfIndex::First, SrfIndex::Second];
        let mut uvs = surfaces.map(|s| at_pt.uv_pos(s));
        let mut came = [(Side::Left, Side::Left); 2];
        let mut goes = came;
        let mut leaving: [(Option<f64>, Option<f64>); 2] = [(None, None); 2];
        for ((((s, kl), uv), (came, goes)), leaving) in surfaces
            .into_iter()
            .zip(&lines)
            .zip(uvs.iter_mut())
            .zip(came.iter_mut().zip(goes.iter_mut()))
            .zip(leaving.iter_mut())
        {
            let prev_uv = prev_pt.uv_pos(s);
            let [u_line, v_line] = kl.within_zero(*uv);
            if let Some(line) = u_line {
                let off = line.offset(prev_uv);
                if off.abs() > kl.zero(line.direction) && line.jumps_at(k, self.surface(s), *uv)? {
                    let (from, to, sign) = if off < 0.0 {
                        (Side::Right, Side::Left, 1.0)
                    } else {
                        (Side::Left, Side::Right, -1.0)
                    };
                    (came.0, goes.0, leaving.0) = (from, to, Some(sign));
                    *uv = line.put_on(*uv);
                }
            }
            if let Some(line) = v_line {
                let off = line.offset(prev_uv);
                if off.abs() > kl.zero(line.direction) && line.jumps_at(k, self.surface(s), *uv)? {
                    let (from, to, sign) = if off < 0.0 {
                        (Side::Right, Side::Left, 1.0)
                    } else {
                        (Side::Left, Side::Right, -1.0)
                    };
                    (came.1, goes.1, leaving.1) = (from, to, Some(sign));
                    *uv = line.put_on(*uv);
                }
            }
        }
        if leaving == [(None, None); 2] {
            return Ok(None);
        }
        KNOT_STOPS.with(|c| c.set(KnotStops::Made(true)));

        let tol = self.this_approx_tol_3d;
        let evaluate =
            |previous: &TsectPnt, sides: [(Side, Side); 2]| -> Result<Option<TsectPnt>> {
                let mut p = at_pt.clone();
                match self.compute_point_values_on(k, uvs, &mut p, Some(previous), None, sides) {
                    Ok(()) => {}
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                }
                let kept = surfaces
                    .into_iter()
                    .zip(uvs)
                    .all(|(s, uv)| p.uv_pos(s) == uv);
                let gap = p
                    .srf_pos(SrfIndex::First)
                    .distance(p.srf_pos(SrfIndex::Second));
                p.curve_parameter = at_pt.curve_parameter;
                p.deviation = at_pt.deviation;
                p.corner = false;
                Ok(
                    (kept && gap <= tol && p.point_type == IntersectionPointType::Crossing)
                        .then_some(p),
                )
            };
        let Some(mut on) = evaluate(&prev_pt, came)? else {
            return Ok(None);
        };
        // Drop any candidate line that the departing derivative does not cross (e.g. a second
        // knot line only touched tangentially at the same point), keeping it on its arriving
        // side while turning the corner across the lines that are truly crossed.
        let mut corner_opt = None;
        for _ in 0..4 {
            let Some(cand) = evaluate(&on, goes)? else {
                return Ok(None);
            };
            let mut dropped = false;
            for ((s, (came_s, goes_s)), (lu, lv)) in surfaces
                .into_iter()
                .zip(came.iter().zip(goes.iter_mut()))
                .zip(leaving.iter_mut())
            {
                let d = cand.uv_deriv(s);
                if let Some(sign) = *lu {
                    if d.x * sign <= 0.0 {
                        *lu = None;
                        goes_s.0 = came_s.0;
                        dropped = true;
                    }
                }
                if let Some(sign) = *lv {
                    if d.y * sign <= 0.0 {
                        *lv = None;
                        goes_s.1 = came_s.1;
                        dropped = true;
                    }
                }
            }
            if leaving == [(None, None); 2] {
                return Ok(None);
            }
            if !dropped {
                corner_opt = Some(cand);
                break;
            }
        }
        let Some(mut corner) = corner_opt else {
            return Ok(None);
        };
        // where the curve itself turns (a crease of the surface), a corner would be a kink: the
        // trace goes on as it came ([`Self::curve_kinks_at`])
        let turn = on
            .crv_deriv()
            .unitize()
            .and_then(|a| Ok(a.dot(corner.crv_deriv().unitize()?)));
        if turn.is_ok_and(|turn| turn <= crate::nurbs::b_spline_curve::p3::COSINE_TOL) {
            return Ok(None);
        }
        // Only re-test the arriving span when `at` was moved or had non-arriving tangents
        // (e.g. snapped by `trace_test` onto a through point on the knot line).
        let changed = on.uv_pos(SrfIndex::First) != at_pt.uv_pos(SrfIndex::First)
            || on.uv_pos(SrfIndex::Second) != at_pt.uv_pos(SrfIndex::Second)
            || on.uv_deriv(SrfIndex::First) != at_pt.uv_deriv(SrfIndex::First)
            || on.uv_deriv(SrfIndex::Second) != at_pt.uv_deriv(SrfIndex::Second);
        if changed {
            on.corner = at_pt.corner;
            *self.point_mut(at)? = on;
            let acc = match self.test_span_accuracy(k, prev, at) {
                Ok(acc) => Some(acc),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
            };
            let Some(acc) = acc.filter(|acc| acc.found_good_point) else {
                *self.point_mut(at)? = at_pt;
                return Ok(None);
            };
            if let Some(d) = acc.deviation_found {
                self.point_mut(at)?.deviation = d;
            }
        }
        corner.corner = true;
        Ok(Some(corner))
    }

    /// Not upstream (solidcraft#19261): the intersection point beside a seam, for the
    /// corrected UV points `uvs` of a trace step from `prev`, when they lie on the seam of a
    /// closed direction that runs along the curve there
    /// ([`SurfaceIntersector::on_seam_along_curve`]) and the intersection does not.
    ///
    /// [`SurfaceIntersector::refine_point`] solves to `this_approx_tol_3d` and clamps its
    /// answer to the domains, so a guess the step's clipping put on the seam, already within
    /// that tolerance of both surfaces, comes back as it went in: a point of the seam, which
    /// need not be a point of the intersection. Where the curve crosses the seam that is its
    /// end, to the tolerance. Where it runs along the seam inside the domain (a wall that
    /// passes the seam's plane 7e-8 away) the trace took the seam's point, whose tangents,
    /// read off two surface points that are not one point, led out of the domain: the trace
    /// stopped there as at a boundary, and the piece of the curve beyond was never traced.
    ///
    /// The same solve, in the same plane, is run again to the rounding of the points
    /// (`SM_EFF_ZERO` scaled by their size), without the boundary solves. A root inside
    /// both domains and off their seams is the curve's point, and the trace goes on from it.
    /// A root on a seam (the curve does touch or cross it there), one outside a domain, or
    /// no root leaves the points as they are. `None` then, and when the points are on no
    /// such seam or cannot be evaluated.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and a cancellation.
    fn root_beside_seam(
        &self,
        k: &Kernel,
        uvs: [Point2; 2],
        prev: &TsectPnt,
        previous_uv: &[Point2],
    ) -> Result<Option<[Point2; 2]>> {
        let on_seam = |uvs: [Point2; 2]| {
            self.uv_on_seam(SrfIndex::First, uvs[0]) || self.uv_on_seam(SrfIndex::Second, uvs[1])
        };
        if !on_seam(uvs) {
            return Ok(None);
        }
        // the corrected point's own values: its tangent against the seam's
        let mut on = TsectPnt::zeroed();
        on.point_type = IntersectionPointType::Unknown;
        if ignored(self.compute_point_values(k, uvs, &mut on, Some(prev), None))?.is_none()
            || on.point_type != IntersectionPointType::Crossing
            || !self.on_seam_along_curve(&on)
        {
            return Ok(None);
        }
        let rounding = EFF_ZERO * (1.0 + on.crv_pos().max_dimension());
        let solved = super::p1::surface_local_surface_intersect(
            k,
            self.surface(SrfIndex::First),
            &self.uv_domains[0],
            self.surface(SrfIndex::Second),
            &self.uv_domains[1],
            rounding,
            uvs[0],
            uvs[1],
            Some(prev.crv_deriv()),
            Some(previous_uv),
            false,
        );
        let Some((true, [u0, v0, u1, v1])) = ignored(solved)? else {
            return Ok(None);
        };
        let root = [Point2::new(u0, v0), Point2::new(u1, v1)];
        let inside = self.uv_domains[0].contains_point(root[0], 0.0)
            && self.uv_domains[1].contains_point(root[1], 0.0);
        Ok((inside && !on_seam(root)).then_some(root))
    }

    /// Whether the refined UV points `uvs` reach `pole`'s pole: on its degenerate boundary
    /// ([`PoleCorner::on_boundary`]) and at the pole itself, the surface's point there within
    /// `this_approx_tol_3d` of the point at the corner the singularity was tested at. The
    /// singularity test reads one corner, and a boundary can be singular there and regular
    /// elsewhere: a refined point on such a boundary away from the corner is not a pole. On a
    /// boundary that collapses whole, every point of it is the pole, whatever its coordinate
    /// along the boundary. A point the surface does not evaluate at is not reached.
    ///
    /// # Errors
    ///
    /// An unported callee or a cancellation in the evaluation.
    fn pole_reached(&self, k: &Kernel, pole: &PoleCorner, uvs: [Point2; 2]) -> Result<bool> {
        if !pole.on_boundary(uvs) {
            return Ok(false);
        }
        match self.surface(pole.srf).evaluate_point(k, pole.uv(uvs)) {
            Ok(at) => Ok((at - pole.pole).length() <= self.this_approx_tol_3d),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// Not upstream: the step of [`SurfaceIntersector::compute_next_point`] that reaches a
    /// pole, when the step was clipped at a boundary the curve does not reach on the way.
    ///
    /// Where the intersection curve runs into a pole at a corner of a domain, the corner of
    /// the degenerate boundary and a boundary across it (a sphere's pole on its seam
    /// meridian), the UV tangent line reaches both boundaries at nearly the same step. The
    /// UV curve bends, so the line can meet the other boundary first although the curve
    /// meets it only at the pole. The step is then clipped short of the pole, and its
    /// refined point is not on the boundary it was clipped at: the boundary solve of
    /// `RefinePoint` finds no crossing there. The trace took such a step, then a shorter one
    /// to the pole. `StepBackFromSingularity` finds the pole point's singular parameter and
    /// UV tangent 1 % of the last span away from the pole, and on a span that short the
    /// singular parameter's derivative there is below the precision of the coordinates: the
    /// pole point got a UV tangent of the wrong sign or a singular parameter across the
    /// seam, and the trims made from the curve failed the body check.
    ///
    /// For each surface: when its domain clipped the step at a boundary (the guess is on
    /// it), the refined point is not on that boundary, the UV tangent line reaches the
    /// surface's other boundary within `unclipped_step_size`, and the surface is singular
    /// at that exit, collapsing along that boundary ([`Surface::is_singularity`] at
    /// `SM_EFF_ZERO`), the step to that exit, clipped to the other domain, is returned when
    /// it is longer than `step_size`, with that boundary: the caller takes the step only
    /// when its refined point is on it at the pole ([`SurfaceIntersector::pole_reached`]), so a curve that passes
    /// near the pole without reaching it keeps the clipped step. "On a boundary" is within
    /// `SM_EFF_ZERO` scaled by the domain, as `TraceCurve` scales its UV tolerance.
    ///
    /// # Errors
    ///
    /// Those of the singularity test, and an unported callee or a cancellation in the
    /// evaluation of the pole.
    fn pole_corner_step(
        &self,
        k: &Kernel,
        prev: &TsectPnt,
        step_size: f64,
        unclipped_step_size: f64,
        next_uvs: [Point2; 2],
    ) -> Result<Option<PoleCorner>> {
        let srfs = [SrfIndex::First, SrfIndex::Second];
        for ((s, dom), next) in srfs.into_iter().zip(self.uv_domains).zip(next_uvs) {
            let p = prev.uv_pos(s);
            let d = prev.uv_deriv(s);
            // the parameter along the tangent line where it leaves through each boundary
            let exit = |pc: f64, dc: f64, lo: f64, hi: f64| {
                if dc > 0.0 {
                    ((hi - pc) / dc, hi)
                } else if dc < 0.0 {
                    ((lo - pc) / dc, lo)
                } else {
                    (f64::INFINITY, hi)
                }
            };
            let (exit_u, bound_u) = exit(p.x, d.x, dom.min.x, dom.max.x);
            let (exit_v, bound_v) = exit(p.y, d.y, dom.min.y, dom.max.y);
            let uv_tol = EFF_ZERO * (1.0 + dom.max_dimension());
            let guess = dom.clamp_point(p + d * step_size);
            // the boundary this domain clipped the step at, and the exit through the other
            let (clipped, reached, other_exit, collapse, pole_bound) = if exit_u <= exit_v {
                (
                    (guess.x - bound_u).abs() <= uv_tol,
                    (next.x - bound_u).abs() <= uv_tol,
                    exit_v,
                    SurfParamType::U,
                    bound_v,
                )
            } else {
                (
                    (guess.y - bound_v).abs() <= uv_tol,
                    (next.y - bound_v).abs() <= uv_tol,
                    exit_u,
                    SurfParamType::V,
                    bound_u,
                )
            };
            if !clipped || reached || !(other_exit > step_size && other_exit <= unclipped_step_size)
            {
                continue;
            }
            let corner = dom.clamp_point(p + d * other_exit);
            let sing = self.surface(s).is_singularity(k, corner, EFF_ZERO, false)?;
            if !sing.singular
                || !(sing.direction == collapse || sing.direction == SurfParamType::Both)
            {
                continue;
            }
            // the other domain clips that step as it clipped the first
            let mut corner_step = other_exit;
            for (o, other_dom) in srfs.into_iter().zip(self.uv_domains) {
                if o != s {
                    corner_step =
                        other_dom.clip_line(prev.uv_pos(o), prev.uv_deriv(o), corner_step);
                }
            }
            if corner_step > step_size {
                let pole = match self.surface(s).evaluate_point(k, corner) {
                    Ok(at) => at,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => continue,
                };
                return Ok(Some(PoleCorner {
                    step: corner_step,
                    srf: s,
                    on_v_boundary: collapse == SurfParamType::U,
                    bound: pole_bound,
                    uv_tol,
                    pole,
                }));
            }
        }
        Ok(None)
    }

    // ---- end-of-trace tests ----------------------------------------------------------------

    /// Trims the traced span from `prev` to `next` to the point `new`
    /// (`sm_UpdateTsectPoint`): `next` takes `new`'s user values and is evaluated at
    /// `new`'s UV points (as a next point of `prev`); its curve parameter is scaled
    /// with the chord length; `new` takes that parameter when its own is negative.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `next` is `prev` or an id is unknown; those of
    /// [`SurfaceIntersector::compute_point_values`] (`next` keeps what was computed).
    pub fn update_tsect_point(
        &mut self,
        k: &Kernel,
        prev: TsectId,
        next: TsectId,
        new: TsectId,
    ) -> Result<()> {
        update_tsect_point_with(self, k, prev, next, new)
    }

    /// Tests the next traced point `next` against the targets of the trace and the
    /// domain boundaries (`TestPoint`), snapping it
    /// ([`SurfaceIntersector::update_tsect_point`]) to the first target on the span
    /// from the last curve point to `next` ([`is_point_on_tsect_curve`]):
    ///
    /// 1. the first through point: it is removed (the last one sets
    ///    `last_through_parameter` when extension clipping), `clipped_by_through_point`
    ///    is set, and the done flag is left unchanged (`None`);
    /// 2. a start point, newest first (skipped when the last curve point is the start
    ///    of the trace, or is at the start point without crossing a seam): a crossing
    ///    start point with a non-parallel tangent plane is removed; the trace is done
    ///    unless the start point is a crossing on a domain boundary the curve runs
    ///    along;
    /// 3. the start of the trace (a closed curve, at least two spans on);
    /// 4. the end point (unless the span starts the curve at it, a seam).
    ///
    /// Without an end point, extension clipping ends the trace past
    /// `last_through_parameter + extension_distance`. Else the trace is done when
    /// `next` is on a domain boundary with its UV tangent pointing across it; the
    /// start points at `next` are then removed.
    ///
    /// # Errors
    ///
    /// `InvalidInput` when `next` is the last curve point or an id is unknown, or
    /// when the curve list is empty and the last curve point is needed (upstream
    /// dereferences null); those of the snapping; [`SolidError::Unported`] from
    /// unported callees.
    pub fn test_point(&mut self, k: &Kernel, next: TsectId) -> Result<Option<bool>> {
        test_point_with(self, k, next)
    }

    // ---- fillet law spans ------------------------------------------------------------------

    /// Splits the fillet-law span from `curr` to `next` (`SplitSpan`): a new crossing
    /// point at the mean law parameter (`user_doubles[1]`), UV points and curve
    /// parameter, evaluated by [`SurfaceIntersector::compute_law_point_values`]; its
    /// curve parameter becomes `curr`'s plus the chord when the chord exceeds
    /// `SM_ZONE_TOL_3D` times the law parameter step. Returns the new point's id.
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::compute_law_point_values`] (the basic
    /// intersector's `ComputePointValuesDelta` always fails); `InvalidInput` for an
    /// unknown id.
    pub fn split_span(
        &mut self,
        k: &Kernel,
        curr: TsectId,
        next: TsectId,
        delta_step: f64,
        law: &LawPointOptions<'_>,
        law_curve: &mut FilletLaw,
    ) -> Result<TsectId> {
        split_span_with(self, k, curr, next, delta_step, law, law_curve)
    }
}

/// [`SurfaceIntersector::split_span`] on the intersector of `v`, the virtual calls of
/// `ComputeLawPointValues` dispatched to `v`.
///
/// # Errors
///
/// As [`SurfaceIntersector::split_span`], with the errors of `v`'s overrides.
pub fn split_span_with<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    curr: TsectId,
    next: TsectId,
    delta_step: f64,
    law: &LawPointOptions<'_>,
    law_curve: &mut FilletLaw,
) -> Result<TsectId> {
    let curr_tsp = v.intersector().point(curr)?.clone();
    let next_tsp = v.intersector().point(next)?.clone();

    let mut new_tsp = TsectPnt::zeroed();
    new_tsp.point_type = IntersectionPointType::Crossing;

    // the law parameters of the span ends and their mean
    let curr_param = curr_tsp.user_doubles[1];
    let next_param = next_tsp.user_doubles[1];
    let mid_param = (curr_param + next_param) / 2.0;
    new_tsp.user_doubles[1] = mid_param;

    let uv0 = (curr_tsp.uv_pos(SrfIndex::First) + next_tsp.uv_pos(SrfIndex::First)) / 2.0;
    let uv1 = (curr_tsp.uv_pos(SrfIndex::Second) + next_tsp.uv_pos(SrfIndex::Second)) / 2.0;

    new_tsp.curve_parameter = (curr_tsp.curve_parameter + next_tsp.curve_parameter) / 2.0;

    super::p2::compute_law_point_values_with(
        v,
        k,
        mid_param,
        super::p2::LawGuess::Given([uv0, uv1]),
        delta_step,
        law,
        law_curve,
        false,
        &mut new_tsp,
    )?;

    let dist = curr_tsp.crv_pos().distance(new_tsp.crv_pos());
    if dist > ZONE_TOL_3D * (next_param - curr_param) {
        new_tsp.curve_parameter = curr_tsp.curve_parameter + dist;
    }
    Ok(v.intersector_mut().alloc_point(new_tsp))
}

/// [`SurfaceIntersector::update_tsect_point`] on the intersector of `v`, its
/// `ComputePointValues` dispatched to `v` (`sm_UpdateTsectPoint` calls the virtual).
///
/// # Errors
///
/// As [`SurfaceIntersector::update_tsect_point`].
pub fn update_tsect_point_with<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    next: TsectId,
    new: TsectId,
) -> Result<()> {
    let uvs = {
        let new_tsp = v.intersector().point(new)?;
        [
            new_tsp.uv_pos(SrfIndex::First),
            new_tsp.uv_pos(SrfIndex::Second),
        ]
    };
    update_tsect_point_at_with(v, k, prev, next, new, uvs)
}

/// [`update_tsect_point_with`] with `next` put at `uvs` instead of the new point's own.
pub fn update_tsect_point_at_with<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    next: TsectId,
    new: TsectId,
    uvs: [Point2; 2],
) -> Result<()> {
    if prev == next {
        return Err(SolidError::invalid_input(
            OP_UPDATE,
            "the next point is the previous point",
        ));
    }
    let prev_tsp = v.intersector().point(prev)?.clone();
    let new_tsp = v.intersector().point(new)?.clone();
    let mut next_tsp = v.intersector().point(next)?.clone();

    // get pPrev1/rNextTSP 3DCurve arcLength distance
    let dist = prev_tsp.crv_pos().distance(next_tsp.crv_pos());

    // get parameter Step between pPrev1 and rNextTSP
    let step = next_tsp.curve_parameter - prev_tsp.curve_parameter;

    // copy rNextTSP user values from pNewTSP
    next_tsp.user_doubles = new_tsp.user_doubles;
    next_tsp.user_pointer.clone_from(&new_tsp.user_pointer);

    // ComputePointValues with pNewTSP UV values and store results in rNextTSP
    let r = v.compute_point_values(k, uvs, &mut next_tsp, Some(&prev_tsp), None);
    *v.intersector_mut().point_mut(next)? = next_tsp.clone();
    r?;

    // set parameter step size based on current curve parameterization
    let new_dist = prev_tsp.crv_pos().distance(next_tsp.crv_pos());
    let new_step = new_dist / dist * step;
    let next_param = prev_tsp.curve_parameter + new_step;
    v.intersector_mut().point_mut(next)?.curve_parameter = next_param;

    // set pNewTSP parameter value so that it knows if/where it was used
    let p = v.intersector_mut().point_mut(new)?;
    if p.curve_parameter < 0.0 {
        p.curve_parameter = next_param;
    }
    Ok(())
}

/// Snap a trace step to a target, keeping a knot station's arriving evaluation.
/// A target inside the arriving span may shorten it if the new span passes the same tests.
fn snap_trace_point<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    prev: TsectId,
    next: TsectId,
    target: TsectId,
    uvs: Option<[Point2; 2]>,
) -> Result<bool> {
    let si = v.intersector_mut();
    let target_point = si.point(target)?;
    let surfaces = [SrfIndex::First, SrfIndex::Second];
    let uvs = uvs.unwrap_or_else(|| surfaces.map(|s| target_point.uv_pos(s)));
    if si.knot_departure.as_ref().is_none_or(|(id, _)| *id != next) {
        update_tsect_point_at_with(v, k, prev, next, target, uvs)?;
        return Ok(true);
    }

    let mut snapped = si.point(next)?.clone();
    snapped.user_doubles = target_point.user_doubles;
    snapped.user_pointer.clone_from(&target_point.user_pointer);
    let uv_tol = si.trace_uv_tolerances();
    let at_station = surfaces.into_iter().all(|s| {
        snapped.uv_pos(s).distance(*at(&uvs, s)) <= *at(&uv_tol, s)
            && snapped.crv_pos().distance(target_point.srf_pos(s)) <= si.this_approx_tol_3d
    });
    if !at_station {
        let from = si.point(prev)?;
        let (station_pos, station_deriv, station_param) = (
            snapped.crv_pos(),
            snapped.crv_deriv(),
            snapped.curve_parameter,
        );
        // A target on or over a knot line belongs to that station or to the departing span.
        if surfaces.into_iter().any(|s| {
            at(&si.trace_knot_lines, s).as_ref().is_some_and(|lines| {
                let prev_uv = from.uv_pos(s);
                let station_uv = snapped.uv_pos(s);
                let target_uv = *at(&uvs, s);
                lines.crossed_lines(prev_uv, station_uv, true).any(|line| {
                    let a = line.offset(prev_uv);
                    let b = line.offset(target_uv);
                    line.offset(station_uv) == 0.0
                        && !((a < 0.0 && b < 0.0) || (a > 0.0 && b > 0.0))
                })
            })
        }) {
            return Ok(false);
        }
        let side = |a, b| if a < b { Side::Right } else { Side::Left };
        let sides = surfaces.map(|s| {
            let a = from.uv_pos(s);
            let b = at(&uvs, s);
            (side(a.x, b.x), side(a.y, b.y))
        });
        si.compute_point_values_on(k, uvs, &mut snapped, Some(from), None, sides)?;
        // A target after the station belongs to the departing span.
        let delta = snapped.crv_pos() - from.crv_pos();
        snapped.curve_parameter = from.curve_parameter + delta.length();
        let gap = snapped
            .srf_pos(SrfIndex::First)
            .distance(snapped.srf_pos(SrfIndex::Second));
        if !(delta.dot(from.crv_deriv()) > 0.0
            && (snapped.crv_pos() - station_pos).dot(station_deriv) < 0.0
            && from.curve_parameter < snapped.curve_parameter
            && snapped.curve_parameter < station_param)
        {
            return Ok(false);
        }
        if !gap.is_finite() || gap > si.this_approx_tol_3d {
            return Err(SolidError::intersect(
                OP_UPDATE,
                IntersectFailure::ApproachNotCertified { points: 0 },
            ));
        }
        check_snapped_span_domains(si, from, &snapped, uv_tol)?;
        let original = std::mem::replace(si.point_mut(next)?, snapped.clone());
        let accuracy = si.test_span_accuracy(k, prev, next);
        *si.point_mut(next)? = original;
        let accuracy = accuracy?;
        if !accuracy.found_good_point {
            return Err(SolidError::intersect(
                OP_UPDATE,
                IntersectFailure::ApproachNotCertified { points: 0 },
            ));
        }
        snapped.deviation = snapped
            .deviation
            .max(accuracy.deviation_found.unwrap_or_default());
    }
    let parameter = snapped.curve_parameter;
    *si.point_mut(next)? = snapped;
    let target_point = si.point_mut(target)?;
    if target_point.curve_parameter < 0.0 {
        target_point.curve_parameter = parameter;
    }
    Ok(true)
}

/// Check the extrema of each UV Hermite span before the sampled accuracy test can clamp them.
fn check_snapped_span_domains(
    si: &SurfaceIntersector<'_>,
    from: &TsectPnt,
    to: &TsectPnt,
    uv_tol: [f64; 2],
) -> Result<()> {
    let step = to.curve_parameter - from.curve_parameter;
    for (i, s) in [SrfIndex::First, SrfIndex::Second].into_iter().enumerate() {
        let uv_span = HermiteCurve::from_2d(
            from.uv_pos(s),
            from.uv_deriv(s) * step,
            to.uv_pos(s),
            to.uv_deriv(s) * step,
            2,
        );
        let mut bounds = Extent3d::new();
        uv_span.calculate_bounding_box(Some(&mut bounds), None, None)?;
        let lo = Point2::new(bounds.min_at(0), bounds.min_at(1));
        let hi = Point2::new(bounds.max_at(0), bounds.max_at(1));
        let domain = at(&si.uv_domains, s);
        let tolerance = *at(&uv_tol, s);
        if !domain.contains_point(lo, tolerance) || !domain.contains_point(hi, tolerance) {
            return Err(SolidError::intersect(
                OP_UPDATE,
                IntersectFailure::PointOutsideDomain { surface: i },
            ));
        }
    }
    Ok(())
}

/// Not upstream (#17218): the through point's uv on each surface, moved by whole periods
/// (where `si` has one) to the image nearest `prev`'s uv.
///
/// A parameter is moved only where the span `prev` to `next` runs away from the through
/// point's own value: a trace still running towards it (one that began a period over and
/// comes round into the period, #18618) reaches the stored point there, as upstream, while
/// one that has run on past the seam never comes back to it.
fn periodic_uvs_near(
    si: &SurfaceIntersector<'_>,
    through: &TsectPnt,
    prev: &TsectPnt,
    next: &TsectPnt,
) -> [Point2; 2] {
    let mut uvs = [
        through.uv_pos(SrfIndex::First),
        through.uv_pos(SrfIndex::Second),
    ];
    for ((uv, periods), srf) in uvs
        .iter_mut()
        .zip(si.uv_periods.iter())
        .zip([SrfIndex::First, SrfIndex::Second])
    {
        let (near, ahead) = (prev.uv_pos(srf), next.uv_pos(srf));
        let [pu, pv] = *periods;
        if let Some(p) = pu.filter(|_| (uv.x - ahead.x) * (ahead.x - near.x) <= 0.0) {
            uv.x += p * ((near.x - uv.x) / p).round();
        }
        if let Some(p) = pv.filter(|_| (uv.y - ahead.y) * (ahead.y - near.y) <= 0.0) {
            uv.y += p * ((near.y - uv.y) / p).round();
        }
    }
    uvs
}

/// [`SurfaceIntersector::test_point`] on the intersector of `v`, the snapping
/// ([`update_tsect_point_with`]) dispatched to `v`.
///
/// # Errors
///
/// As [`SurfaceIntersector::test_point`].
#[allow(clippy::too_many_lines)]
pub fn test_point_with<'s, V: super::p4::IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    next: TsectId,
) -> Result<Option<bool>> {
    v.intersector().point(next)?;
    let prev1 = v.intersector().curve_points.last().copied();
    if prev1 == Some(next) {
        return Err(SolidError::invalid_input(
            OP_TEST,
            "the next point is the last curve point",
        ));
    }
    let need_prev = || prev1.ok_or_else(|| SolidError::invalid_input(OP_TEST, "no curve point"));
    let tol = v.intersector().this_approx_tol_3d;

    // If we are given through points check the first one: they are in order
    if let Some(&through) = v.intersector().through_points.first() {
        let p1 = need_prev()?;

        // the step landed on the through point itself (not upstream, #21179): the test of
        // the span leaves its ends out of its interior and takes one by its tangent's sign,
        // which a through point does not have
        let on_through = v.landed_on_through_point(next, through)?;

        // if through point is on hermite curve from pPrev1 point to rNextTSP point
        let through_tsp = v.intersector().point(through)?.clone();
        let uvs = periodic_uvs_near(
            v.intersector(),
            &through_tsp,
            v.intersector().point(p1)?,
            v.intersector().point(next)?,
        );
        let mut shifted = through_tsp;
        *shifted.uv_pos_mut(SrfIndex::First) = uvs[0];
        *shifted.uv_pos_mut(SrfIndex::Second) = uvs[1];
        if (on_through
            || is_point_on_tsect_curve(
                k,
                &shifted,
                v.intersector().point(p1)?,
                v.intersector().point(next)?,
                tol,
            )?)
            && snap_trace_point(v, k, p1, next, through, Some(uvs))?
        {
            // remove the through point from the list - we're done with it
            unlink(&mut v.intersector_mut().through_points, through);

            // mark the last throughParameter distance when extension clipping
            if v.intersector().through_points.is_empty() {
                let param = v.intersector().point(through)?.curve_parameter;
                // Not upstream (#2500, SolidCraft #19684): where the traced curve ends,
                // clipping or not, for the closure of its extension past the end
                v.intersector_mut().traced_end_parameter = Some(param);
                if v.intersector().doing_extension_clipping {
                    v.intersector_mut().last_through_parameter = param;
                }
            }

            // remember that a through point was hit
            v.intersector_mut().clipped_by_through_point = true;
            return Ok(None);
        }
    }

    // Check against Start Points, the better ones (at the end) first.
    let starts = v.intersector().start_points.clone();
    for &start in starts.iter().rev() {
        // Skip pPrev1 if it's the same as m_pStartPoint.
        if prev1 == v.intersector().start_point {
            continue;
        }
        let p1 = need_prev()?;

        // Also skip it if it's at the same place as pStartTSP, unless a seam
        {
            let prev_tsp = v.intersector().point(p1)?;
            let start_tsp = v.intersector().point(start)?;
            let dist = prev_tsp.crv_pos().distance(start_tsp.crv_pos());
            if dist < tol {
                let dom1_size = v.intersector().uv_domains[0].size().length();
                let dom2_size = v.intersector().uv_domains[1].size().length();
                let dist1 = prev_tsp
                    .uv_pos(SrfIndex::First)
                    .distance(start_tsp.uv_pos(SrfIndex::First));
                let dist2 = prev_tsp
                    .uv_pos(SrfIndex::Second)
                    .distance(start_tsp.uv_pos(SrfIndex::Second));
                if dist1 < dom1_size / 2.0 && dist2 < dom2_size / 2.0 {
                    continue;
                }
            }
        }

        // if StartTsp is on xsect curve segment
        if is_point_on_tsect_curve(
            k,
            v.intersector().point(start)?,
            v.intersector().point(p1)?,
            v.intersector().point(next)?,
            tol,
        )? && snap_trace_point(v, k, p1, next, start, None)?
        {
            // Remove the start point we just crossed (not singular or tangent ones)
            let next_type = v.intersector().point(next)?.point_type;
            let start_tsp = v.intersector().point(start)?.clone();
            if next_type == IntersectionPointType::Crossing
                && start_tsp.tangent_plane_angle_rad > v.intersector().stepping_parallel_tol_radians
            {
                unlink(&mut v.intersector_mut().start_points, start);
            }

            // a crossing start point on a boundary the curve runs along is a
            // through point
            let done = if start_tsp.point_type == IntersectionPointType::Crossing {
                let along = |on: ExtentPointType, across: ExtentPointType, d: f64| {
                    (on == ExtentPointType::Start || on == ExtentPointType::End)
                        && across == ExtentPointType::Inside
                        && is_zero(d)
                };
                let u0 = along(
                    start_tsp.u_param_type(SrfIndex::First),
                    start_tsp.v_param_type(SrfIndex::First),
                    start_tsp.uv_deriv(SrfIndex::First).x,
                );
                let u1 = along(
                    start_tsp.u_param_type(SrfIndex::Second),
                    start_tsp.v_param_type(SrfIndex::Second),
                    start_tsp.uv_deriv(SrfIndex::Second).x,
                );
                let v0 = along(
                    start_tsp.v_param_type(SrfIndex::First),
                    start_tsp.u_param_type(SrfIndex::First),
                    start_tsp.uv_deriv(SrfIndex::First).y,
                );
                let v1 = along(
                    start_tsp.v_param_type(SrfIndex::Second),
                    start_tsp.u_param_type(SrfIndex::Second),
                    start_tsp.uv_deriv(SrfIndex::Second).y,
                );
                !(u0 || u1 || v0 || v1)
            } else {
                true
            };
            return Ok(Some(done));
        }
    }

    // If we have a start point check for a closed curve situation (not upstream: a boundary
    // start point too)
    let start_point = v.intersector().start_point;
    if let Some(sp) = start_point.or_else(|| v.intersector().boundary_start) {
        // Don't check if we are only starting the curve
        if prev1 != Some(sp) {
            let p1 = need_prev()?;
            // the node before pPrev1 (circular list: itself when alone)
            let n = v.intersector().curve_points.len();
            let prev2 = v
                .intersector()
                .curve_points
                .get(n.saturating_sub(2))
                .copied();
            // Not upstream: a step that lands on the boundary start point is back at it. A
            // curve that touches the boundary there is clipped to the boundary at the touch, so
            // its step lands on the point exactly, and the span test leaves a span's ends out.
            let landed = start_point.is_none() && {
                let i = v.intersector();
                let (a, b) = (i.point(sp)?, i.point(next)?);
                let same_uv = |s: SrfIndex, d: usize| {
                    let domain = i.uv_domains.get(d).map_or(0.0, Extent2d::max_dimension);
                    a.uv_pos(s).distance(b.uv_pos(s)) < EFF_ZERO * (1.0 + domain)
                };
                a.crv_pos().distance(b.crv_pos()) < tol
                    && same_uv(SrfIndex::First, 0)
                    && same_uv(SrfIndex::Second, 1)
            };
            if prev2 != Some(sp)
                && (landed
                    || is_point_on_tsect_curve(
                        k,
                        v.intersector().point(sp)?,
                        v.intersector().point(p1)?,
                        v.intersector().point(next)?,
                        tol,
                    )?)
                && snap_trace_point(v, k, p1, next, sp, None)?
            {
                // Have found loop around
                v.intersector_mut().curve_is_closed = true;
                return Ok(Some(true));
            }
        }
    }

    // If we are given an ending point - check it
    if let Some(ep) = v.intersector().end_point {
        let p1 = need_prev()?;
        if is_point_on_tsect_curve(
            k,
            v.intersector().point(ep)?,
            v.intersector().point(p1)?,
            v.intersector().point(next)?,
            tol,
        )? {
            let mut on_seam = false;
            if v.intersector().curve_points.first() == Some(&p1) {
                // a single span: the end point at its start is a seam
                let dist1 = v
                    .intersector()
                    .point(p1)?
                    .crv_pos()
                    .distance(v.intersector().point(ep)?.crv_pos());
                if dist1 < tol {
                    on_seam = true;
                }
            }
            if !on_seam && snap_trace_point(v, k, p1, next, ep, None)? {
                return Ok(Some(true));
            }
        }
    } else if v.intersector().doing_extension_clipping
        && v.intersector().last_through_parameter != 0.0
        && v.intersector().point(next)?.curve_parameter
            > v.intersector().last_through_parameter + v.intersector().extension_distance
    {
        return Ok(Some(true));
    }

    // Not upstream (#2500): an extension stops where it comes back onto the traced
    // curve, in 3D, once it has left that point
    if let Some(closure) = v.intersector().extension_closes_at {
        let p1 = need_prev()?;
        let on_span = super::p1::is_point_on_tsect_span_3d(
            k,
            closure,
            v.intersector().point(p1)?,
            v.intersector().point(next)?,
            tol,
        )?;
        if v.intersector().extension_left_closure {
            if on_span {
                v.intersector_mut().extension_closed = true;
                return Ok(Some(true));
            }
        } else {
            // left once a span no longer reaches it and the curve is clear of it
            let away = v.intersector().point(next)?.crv_pos().distance(closure) > 10.0 * tol;
            v.intersector_mut().extension_left_closure = away && !on_span;
        }
    }

    // Check whether the point is inside of the domain of the surfaces.
    let next_tsp = v.intersector().point(next)?.clone();
    let mut on_boundary = false;
    for s in [SrfIndex::First, SrfIndex::Second] {
        // let tol scale to surface domain size
        let domain = at(&v.intersector().uv_domains, s);
        let size = domain.max_dimension();
        let tol = EFF_ZERO * (1.0 + size) * 100.0;
        let ang_tol = EFF_ZERO_SQRT * (1.0 + size) * 10.0;

        // check NextTSP to see if its crossing a boundary
        let (on, bi_norm) = domain.is_point_on_boundary(next_tsp.uv_pos(s), tol);
        let d = next_tsp.uv_deriv(s);
        if on
            && ((bi_norm.x != 0.0 && d.x.abs() > ang_tol)
                || (bi_norm.y != 0.0 && d.y.abs() > ang_tol))
        {
            on_boundary = true;
        }

        // done when point is on and heading out of any boundary
        if on_boundary {
            break;
        }
    }

    // mark points not crossing boundaries as not done and return
    if !on_boundary {
        // Not upstream (tangency-labs/solidcore#3718): a trace that runs into a boundary both
        // surfaces share ends on it (`shared_boundary_end`)
        if let Some(p1) = prev1 {
            if let Some(end) = shared_boundary_end(v, k, p1, next, tol)? {
                update_tsect_point_with(v, k, p1, next, end)?;
                // `update_tsect_point_with` works the tangent out again from the surfaces,
                // which at the junction name no branch: keep the trace's
                let tangent = v.intersector().point(end)?.crv_deriv();
                let stored = v.intersector_mut().point_mut(next)?;
                *stored.crv_deriv_mut() = tangent;
                super::p2::drop_crv_deriv(stored)?;
                return Ok(Some(true));
            }
        }
        return Ok(Some(false));
    }

    // else this point is crossing a boundary: remove the start points at it
    for id in v.intersector().start_points.clone() {
        let tsp = v.intersector().point(id)?;
        let mut same = true;
        for s in [SrfIndex::First, SrfIndex::Second] {
            let size = at(&v.intersector().uv_domains, s).max_dimension();
            let tol = EFF_ZERO * (1.0 + size) * 100.0;
            let dist = tsp.uv_pos(s).distance_squared(next_tsp.uv_pos(s));
            if dist > tol {
                same = false;
                break;
            }
        }
        if same {
            unlink(&mut v.intersector_mut().start_points, id);
        }
    }
    Ok(Some(true))
}

// ---- callees ----------------------------------------------------------------------------------

/// Result of [`SurfaceIntersector::step_on_torus_cylinder_tacnode`].
enum TacnodeStep {
    /// The previous point is already at the tacnode contact; stop tracing this half-branch.
    StopAtContact,
    /// The next analytic point along the current branch (at the contact or still on the branch).
    Point(Box<TsectPnt>),
}

/// `surface.IsSingularity(uv, eSingDir)` (default tolerance): the plane override
/// (never singular); other kinds run `SmSurface::IsSingularity`.
fn surface_is_singularity(k: &Kernel, surface: &Surface, uv: Point2) -> Result<bool> {
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(p.is_singularity().0),
        SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::BSpline(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::OffsetSurface(_)
        | SurfaceKind::SrfInVolume(_) => {
            Ok(surface.is_singularity(k, uv, EFF_ZERO, false)?.singular)
        }
    }
}

/// The objects of the solve of [`surface_global_curve_intersect`]: the boundary curve
/// and the surface, carrying the natural interval / domain that the solver's
/// identical-solution test reads through upstream's object pointers
/// (`GetNaturalInterval`, `GetNaturalUVDomain`). The solutions returned name no objects.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SolveObject {
    Curve(Extent1d),
    Surface(Extent2d),
}

impl SolutionObject for SolveObject {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve(_) => ObjectKind::Curve,
            Self::Surface(_) => ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Curve(ivl) => Some(*ivl),
            Self::Surface(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        match self {
            Self::Curve(_) => None,
            Self::Surface(domain) => Some(*domain),
        }
    }
}

/// The owning-face service of a trimmed cache for [`surface_global_curve_intersect`]'s
/// solve, on its [`SolveObject`] handles: the cache (the surface's, renamed) and the
/// caller's classifications of the cache's face. With `lends`, a solve that only reads
/// the cache is handed this one ([`LentSurfaceCache::Shared`]); a solve that changes its
/// cache always gets a copy of its own.
struct TrimmedFaceContext<'q, O> {
    cache: Arc<SurfaceCache<SolveObject>>,
    lends: bool,
    face: O,
    queries: &'q dyn FaceQueries<O>,
}

impl<O> core::fmt::Debug for TrimmedFaceContext<'_, O> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TrimmedFaceContext").finish_non_exhaustive()
    }
}

impl<O: Copy + PartialEq> SurfaceSolveContext<SolveObject> for TrimmedFaceContext<'_, O> {
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        _: &Surface,
        _: Option<SolveObject>,
    ) -> Result<SurfaceCache<SolveObject>> {
        k.work_counters.add_boundary_solve_cache_copy();
        self.cache.map_handles(Ok)
    }

    fn lend_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<SolveObject>,
    ) -> Result<LentSurfaceCache<SolveObject>> {
        if self.lends {
            Ok(LentSurfaceCache::Shared(Arc::clone(&self.cache)))
        } else {
            self.build_surface_cache(k, surface, handle)
                .map(LentSurfaceCache::Owned)
        }
    }

    fn surface_cache_without_get_tree(
        &mut self,
        _: &Kernel,
        _: &Surface,
        _: Option<SolveObject>,
    ) -> Result<SurfaceCacheState<SolveObject>> {
        // the state bits of the copy `build_surface_cache` would make, read in place
        self.cache.mapped_state(|object| object)
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<SolveObject>> {
        Some(self)
    }
}

impl<O: Copy + PartialEq> FaceQueries<SolveObject> for TrimmedFaceContext<'_, O> {
    fn face_zone_tol_3d(&self, _: SolveObject) -> Result<f64> {
        self.queries.face_zone_tol_3d(self.face)
    }

    fn face_has_loopuses(&self, _: SolveObject) -> Result<bool> {
        self.queries.face_has_loopuses(self.face)
    }

    fn face_point_classify(
        &self,
        k: &Kernel,
        _: SolveObject,
        uv: Point2,
        src_tol: f64,
    ) -> Result<(i32, Option<SolveObject>)> {
        // (the classification object does not name a solve object)
        Ok((
            self.queries
                .face_point_classify(k, self.face, uv, src_tol)?
                .0,
            None,
        ))
    }

    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        _: SolveObject,
        uv: Point2,
        src_tol: f64,
    ) -> Result<(i32, Option<SolveObject>)> {
        Ok((
            self.queries
                .face_point_classify_fast_drop(k, self.face, uv, src_tol)?
                .0,
            None,
        ))
    }
}

/// `surface.GlobalCurveIntersect(domain, curve, interval, tol, solutions)`, which
/// upstream runs on the surface's one cache: here on a copy of the cache of `reader` (the
/// intersector's cache of `surface`; its handles, which name only the surface, become
/// the [`SolveObject`] of the surface; a cache naming no surface cannot serve the leaf
/// solves, so the solve then builds its own, in its own modes). The solve on the copy
/// runs in `modes`. The solutions, `[t, u, v]` each (their objects and nodes are not
/// kept).
///
/// `lent` is the copy the solves of one surface's boundary curves share (not upstream,
/// #26359; the caller starts it empty for each surface and does not change `reader`
/// meanwhile). Each solve took two copies of its own, each a pass over the surface's
/// whole decomposition, where it only reads: the tree, line and point solves read the
/// cache, and only the trace of a curve lying on the surface changes one. So when the
/// cache is a face's trimmed one with its tree, reads leave it as it was
/// ([`SurfaceCache::reads_leave_unchanged`]) and the surface reaches its face, the solve
/// gets no cache of its own: it reads the shared copy through its context
/// ([`TrimmedFaceContext`], [`LentSurfaceCache::Shared`]), which holds what a copy of its
/// own would, and its trace, the last thing a solve does with a cache, asks the context
/// for a copy (`build_surface_cache`, as a solve without cache does for a surface with a
/// face). A plane keeps its own copies: its solve of a curve lying in it over some spans
/// (#19912) goes on to the tree solve after the trace, on the cache the trace used.
#[allow(clippy::too_many_arguments)]
fn surface_global_curve_intersect<O: Copy + PartialEq>(
    k: &Kernel,
    surface: &Surface,
    reader: &CacheReader<'_, O>,
    modes: SolveModes,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
    queries: Option<&dyn FaceQueries<O>>,
    lent: &mut Option<Arc<SurfaceCache<SolveObject>>>,
) -> Result<Vec<Solution<()>>> {
    let cache = reader.cache();
    let surface_object = SolveObject::Surface(surface.natural_uv_domain_with_nurb(k)?);
    let curve_object = SolveObject::Curve(curve.natural_interval());
    let copy = || -> Result<SurfaceCache<SolveObject>> {
        k.work_counters.add_boundary_solve_cache_copy();
        reader.map_handles(|_| Ok(surface_object))
    };
    // a trimmed cache of a face's surface: the solve's point solves classify their
    // fast-drop solutions on that face (GlobalPointSolve -> pFace->PointClassify)
    let face = match queries {
        Some(queries) if cache.surface_handle().is_some() && cache.is_trimmed() => {
            cache.face()?.map(|face| (face, queries))
        }
        _ => None,
    };
    let found = if let Some((face, queries)) = face {
        let lends = cache.tree().is_some()
            && !matches!(surface.kind(), SurfaceKind::Plane(_))
            && surface.face()?.is_some()
            && reader.reads_leave_unchanged()?;
        if lends {
            let shared = if let Some(shared) = lent {
                Arc::clone(shared)
            } else {
                let shared = Arc::new(copy()?);
                *lent = Some(Arc::clone(&shared));
                shared
            };
            let mut face_context = TrimmedFaceContext {
                cache: shared,
                lends,
                face,
                queries,
            };
            surface.global_curve_intersect_from::<SolveObject>(
                k,
                [Some(curve_object), Some(surface_object)],
                None,
                Some(&mut face_context),
                Some(modes),
                domain,
                curve,
                interval,
                tol,
            )?
        } else {
            let mut face_context = TrimmedFaceContext {
                cache: Arc::new(copy()?),
                lends,
                face,
                queries,
            };
            let mut solve_cache = copy()?;
            surface.global_curve_intersect_from::<SolveObject>(
                k,
                [Some(curve_object), Some(surface_object)],
                Some(&mut solve_cache),
                Some(&mut face_context),
                Some(modes),
                domain,
                curve,
                interval,
                tol,
            )?
        }
    } else if cache.surface_handle().is_some() {
        let mut solve_cache = copy()?;
        surface.global_curve_intersect_from::<SolveObject>(
            k,
            [Some(curve_object), Some(surface_object)],
            Some(&mut solve_cache),
            None,
            Some(modes),
            domain,
            curve,
            interval,
            tol,
        )?
    } else {
        // a cache that does not name its surface cannot serve the leaf solves
        // (sm_GetOriginalSurface reads the tree's owner): the solve builds its own
        surface.global_curve_intersect::<SolveObject>(
            k,
            [curve_object, surface_object],
            domain,
            curve,
            interval,
            tol,
        )?
    };
    Ok(found
        .as_slice()
        .iter()
        .map(|s| {
            let mut out = Solution::<()>::new();
            out.solution_type = s.solution_type;
            out.num_variables = s.num_variables;
            out.start = s.start;
            out.end = s.end;
            out
        })
        .collect())
}

fn refused_boundary_fit() -> SolidError {
    SolidError::intersect(OP_FBSP, IntersectFailure::BoundaryFixRefused)
}

/// Return the deviation after trimming all three curves to the same range.
/// Snapping can leave different end parameters even when a trim reports
/// success. Keep the 3D parameterization and account for moving either UV.
fn trim_boundary_curves(
    k: &Kernel,
    model: &mut Curve,
    projections: [(&Surface, &mut Curve, f64); 2],
    tol: f64,
) -> Result<Option<f64>> {
    use crate::geom::certified::next_up;
    use crate::surface::surface::exact_pieces::{common_trim_interval, within_trim_snap};
    let [(s1, first, d1), (s2, second, d2)] = projections;
    let deviation = max2(d1, d2);
    let (a, b, c) = (
        model.natural_interval(),
        first.natural_interval(),
        second.natural_interval(),
    );
    if a == b && a == c {
        return Ok(Some(deviation));
    }
    let Ok(overlap) = a.intersect(&b).and_then(|ivl| ivl.intersect(&c)) else {
        return Ok(None);
    };
    if overlap.is_degenerate(0.) {
        return Ok(None);
    }
    // A common range exists. If its alignment cannot be certified, the
    // caller has no substitute start point for this boundary interval.
    let domain = common_trim_interval(k, &[model, first, second], overlap, OP_FBSP)?;
    let speed = model.speed_bound(&a.union(&b).union(&c));
    let mut cut = domain;
    model.trim(k, &mut cut, TrimMode::Notify)?;
    let target = model.natural_interval();
    if !within_trim_snap(target, domain) {
        return Err(refused_boundary_fit());
    }
    let mut bound = deviation;
    for (surface, uv, residual) in [(s1, first, d1), (s2, second, d2)] {
        let mut cut = domain;
        uv.trim(k, &mut cut, TrimMode::Notify)?;
        let actual = uv.natural_interval();
        if actual == target {
            continue;
        }
        if !within_trim_snap(actual, target) {
            return Err(refused_boundary_fit());
        }
        // An affine change of parameter moves farthest at an end. The
        // original model's speed converts that shift to a distance even
        // when the parameter interval is tiny compared with the edge.
        let Some(speed) = speed else {
            return Err(refused_boundary_fit());
        };
        let shift = (actual.min() - target.min())
            .abs()
            .max((actual.max() - target.max()).abs());
        let moved = next_up(speed * next_up(shift));
        let adjusted = next_up(residual + moved);
        if !adjusted.is_finite() || adjusted > tol {
            return Err(refused_boundary_fit());
        }
        bound = bound.max(adjusted);
        uv.edit_parameterization_exactly(k, &target)?;
        if uv.natural_interval() != target {
            return Err(refused_boundary_fit());
        }
        // Include roundoff in the actual lifted ends as well.
        for t in [target.min(), target.max()] {
            let p = uv.evaluate_point(k, t)?;
            let lifted = surface.evaluate_point(k, Point2::new(p.x, p.y))?;
            let gap = lifted.distance(model.evaluate_point(k, t)?);
            if !gap.is_finite() || gap > tol {
                return Err(refused_boundary_fit());
            }
            bound = bound.max(gap);
        }
    }
    Ok(Some(bound))
}

/// The projection on this side of the seam and its deviation. A single
/// projection serves either side. Other counts than one or two are unusable.
///
/// `surface.DropAndTrimCurve(ctx, domain, curve, interval, tol, dist, deviation,
/// uv_curves, TRUE, TRUE)`. Its trace (`smsurf_GetSurfaceCache` inside `DoTrace`)
/// runs on a copy of `cache`, the surface's cache the intersector holds, as
/// [`surface_global_curve_intersect`] does; with no cache, or one that does not name
/// its surface, the trace builds its own.
///
/// The drop and the fit each get the tolerance first, as upstream. Only where the two together
/// pass it is the curve dropped again with one tolerance for both. Where that finds no closer
/// trim, the first one stands with its drop as the deviation, as upstream: the edge of a round
/// that starts at a rounded boss's foot has no other.
fn boundary_projection<O: Copy + PartialEq>(
    k: &Kernel,
    surface: &Surface,
    cache: Option<&CacheReader<'_, O>>,
    domain: &Extent2d,
    curve: &Curve,
    side: usize,
    tol: f64,
) -> Result<Option<(Curve, f64)>> {
    let drop =
        |combined| boundary_projection_in(k, surface, cache, domain, curve, side, tol, combined);
    let refused =
        |e: &SolidError| e.intersect_failure() == Some(&IntersectFailure::BoundaryFixRefused);
    let first = match drop(false) {
        Ok(Some(first)) => Some(first),
        Ok(None) => return Ok(None),
        Err(e) if refused(&e) => None,
        Err(e) => return Err(e),
    };
    if let Some((uv, _, Some(gap))) = first {
        return Ok(Some((uv, gap)));
    }
    match (drop(true), first) {
        (Ok(Some((uv, _, Some(gap)))), _) => Ok(Some((uv, gap))),
        (Err(e), _) if e.is_unported_or_cancelled() => Err(e),
        (_, Some((uv, drop, _))) => Ok(Some((uv, drop))),
        (Ok(None), None) => Ok(None),
        (Ok(Some(_)), None) => Err(refused_boundary_fit()),
        (Err(e), None) => Err(e),
    }
}

/// A trim of a boundary curve, its drop, and the bound of its drop and fit together where that
/// is within the tolerance.
type BoundaryTrim = (Curve, f64, Option<f64>);

#[allow(clippy::too_many_arguments)]
fn boundary_projection_in<O: Copy + PartialEq>(
    k: &Kernel,
    surface: &Surface,
    cache: Option<&CacheReader<'_, O>>,
    domain: &Extent2d,
    curve: &Curve,
    side: usize,
    tol: f64,
    combined_error: bool,
) -> Result<Option<BoundaryTrim>> {
    use crate::intersect::surface_drop_lib::p3::{projection_gap, trace_gap};
    use crate::surface::surface::exact_pieces::certified_boundary_lift;
    let mut trace_cache = match cache {
        Some(c) if c.cache().surface_handle().is_some() => {
            let object = SolveObject::Surface(surface.natural_uv_domain_with_nurb(k)?);
            Some(c.map_handles(|_| Ok(object))?)
        }
        _ => None,
    };
    let mut drop = super::super::surface_drop_curve::SurfaceDropCurve::new(
        k,
        surface,
        domain,
        curve,
        &curve.natural_interval(),
    )?;
    drop.set_curve_is_on_surface(true);
    drop.combined_error = combined_error;
    let r = drop.trim_trace(k, trace_cache.as_mut(), tol, true, None)?;
    if r.max_drop_to_surf > tol {
        return Ok(None);
    }
    let index = match r.uv_curves.len() {
        1 => 0,
        2 => side,
        _ => return Ok(None),
    };
    let Some(uv) = r.uv_curves.into_iter().nth(index) else {
        return Ok(None);
    };
    let gap =
        projection_gap(r.max_drop_to_surf, r.max_approx_dev).ok_or_else(refused_boundary_fit)?;
    // The two maxima can come from different points of the curve, so their
    // norm may pass the limit where the lift never does. A bound over the
    // whole trim admits it then: on the emitted cubics, else, for lines,
    // conics and other trims without a cubic enclosure, on the general lift.
    // A trim measured within the limit needs no proof: not every surface
    // here has one.
    // A bound that cannot be computed is no bound: the caller may still take the trim.
    let bound = |found: Result<Option<f64>>| match found {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        Ok(bound) => Ok(bound.filter(|b| b.is_finite() && *b <= tol)),
    };
    let gap = if gap <= tol {
        Some(gap)
    } else if let Some(gap) = bound(trace_gap(k, surface, curve, domain, &uv, tol))? {
        Some(gap)
    } else {
        bound(certified_boundary_lift(k, surface, &uv, curve, tol).map(Some))?
    };
    Ok(Some((uv, r.max_drop_to_surf, gap)))
}

/// The Euclidean control points of a rational Bézier piece (its homogeneous points);
/// `None` where a weight is not positive or a coordinate not finite.
fn euclidean(piece: &[Hom]) -> Option<Vec<Vec3>> {
    let mut points = Vec::new();
    for h in piece {
        let positive = h[3] > 0.0;
        if !(positive && h.iter().all(|c| c.is_finite())) {
            return None;
        }
        points.push(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
    }
    Some(points)
}

/// The distance from `p` to the segment `[a, b]` (`clamp`) or to the line through `a` and
/// `b`, plus the bound of its rounding: `8 gamma(16)` of the largest coordinate `s` of the
/// three. Whatever the quotient `t` rounds to, the point `a + t (b - a)` is on the line (in
/// the segment once clamped), so the distance to it bounds the distance from above; the
/// differences, products, sums and root are at most 16 rounded operations on numbers of
/// at most `4 sqrt 3 s`. `None` where `a` and `b` coincide or a number is not finite.
fn distance_to_chord(p: Vec3, a: Vec3, b: Vec3, clamp: bool) -> Option<f64> {
    let size = [p, a, b].iter().fold(0.0f64, |m, c| {
        m.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    let (v, w) = (b - a, p - a);
    let vv = v.dot(v);
    let apart = vv > 0.0;
    if !apart {
        return None;
    }
    let t = w.dot(v) / vv;
    let t = if clamp { t.clamp(0.0, 1.0) } else { t };
    let d = (w - v * t).length() + 8.0 * gamma(16) * size;
    d.is_finite().then_some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector3d::Vec3;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;

    fn plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::new(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
            Point2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn two_planes() -> (Surface, Surface) {
        // z = 0 and y = 0.5: they meet along x
        (
            plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        )
    }

    /// The straight segment from `p` to `q`.
    fn line(p: [f64; 3], q: [f64; 3]) -> Curve {
        let segment =
            BSplineCurve::create_line_segment(3, Vec3::from_array(p), Vec3::from_array(q));
        Curve::from(segment.expect("line"))
    }

    fn intersector<'s>(k: &Kernel, a: &'s Surface, b: &'s Surface) -> SurfaceIntersector<'s> {
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        SurfaceIntersector::new(k, a, &d, b, &d, false).expect("intersector")
    }

    /// A refined point on the boundary the singularity was tested on, but away from the
    /// tested corner, is not the pole where that boundary does not collapse: the first
    /// plane's boundary v = 1 is regular, so of the points on it only the corner (0, 1)
    /// itself is the corner's point. (Without the 3D check, `pole_reached` read only the
    /// coordinate across the boundary and took (0.5, 1) as the pole.)
    #[test]
    fn a_point_on_a_regular_boundary_away_from_the_corner_is_not_the_pole() {
        let k = Kernel::default();
        let (a, b) = two_planes();
        let si = intersector(&k, &a, &b);
        let corner = Point2::new(0.0, 1.0);
        let pole = PoleCorner {
            step: 1.0,
            srf: SrfIndex::First,
            on_v_boundary: true,
            bound: 1.0,
            uv_tol: EFF_ZERO * 2.0,
            pole: a.evaluate_point(&k, corner).expect("corner"),
        };
        let other = Point2::new(0.5, 0.5);
        assert!(si
            .pole_reached(&k, &pole, [corner, other])
            .expect("at the corner"));
        let along = [Point2::new(0.5, 1.0), other];
        assert!(pole.on_boundary(along), "on the boundary");
        assert!(
            !si.pole_reached(&k, &pole, along).expect("along"),
            "not the pole"
        );
        let off = [Point2::new(0.0, 0.9), other];
        assert!(
            !si.pole_reached(&k, &pole, off).expect("off"),
            "off the boundary"
        );
    }

    /// The crossing point of the two planes at `x`.
    fn crossing(si: &SurfaceIntersector<'_>, x: f64, param: f64) -> TsectPnt {
        let mut p = TsectPnt::new();
        si.compute_point_values(
            &Kernel::default(),
            [Point2::new(x, 0.5), Point2::new(x, 0.5)],
            &mut p,
            None,
            None,
        )
        .expect("cpv");
        p.curve_parameter = param;
        p
    }

    #[test]
    fn zeroed_point() {
        let p = TsectPnt::zeroed();
        assert_eq!(p.point_type, IntersectionPointType::Undefined);
        assert_eq!(p.uv_param_type, [[ExtentPointType::Start; 2]; 2]);
        assert_eq!(p.crv_pos(), Vec3::ZERO);
    }

    /// The intersection is the straight line x = y, z = 0. Its first surface parameter
    /// changes speed at v = 1/2, where y = 1/4. The arriving Hermite span must end at that
    /// line so it uses the tangent from the arriving side at both ends.
    #[test]
    fn a_crossing_step_lands_on_a_smooth_surface_knot() {
        trace_across_a_smooth_surface_knot(None);
    }

    #[test]
    fn a_through_point_on_a_smooth_knot_preserves_the_incoming_trim() {
        trace_across_a_smooth_surface_knot(Some(0.0));
    }

    #[test]
    fn a_rounded_through_point_on_a_smooth_knot_keeps_the_departure() {
        trace_across_a_smooth_surface_knot(Some(EFF_ZERO / 8.0));
    }

    fn trace_across_a_smooth_surface_knot(snap: Option<f64>) {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_surface::BSplineSurface;

        let k = Kernel::default();
        let net = [0.0, 1.0].map(|x| {
            [0.0, 0.25, 1.0]
                .map(|y| CPoint::new(x, y, 0.0, NOW))
                .to_vec()
        });
        let surface = Surface::from(
            BSplineSurface::from_data(
                1,
                2,
                1,
                1,
                3,
                4,
                &net,
                &[0.0, 0.0, 1.0, 1.0],
                &[0.0, 0.0, 0.5, 1.0, 1.0],
            )
            .expect("surface"),
        );
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        let z = if snap.is_some() { -1.0 } else { 1.0 };
        let cutter = plane(
            [0.0, 0.0, -0.5 * z],
            [diagonal, diagonal, 0.0],
            [0.0, 0.0, z],
        );
        let mut si = intersector(&k, &surface, &cutter);
        si.this_approx_tol_3d = 1e-5;
        let mut direction = TsectPnt::new();
        direction.curve_pv[1] = Vec3::new(1.0, 1.0, 0.0);
        let mut start = TsectPnt::new();
        si.compute_point_values(
            &k,
            [Point2::new(0.2, 0.4), Point2::new(0.2 / diagonal, 0.5)],
            &mut start,
            Some(&direction),
            None,
        )
        .expect("start");
        assert!(start.crv_deriv().x > 0.0);
        let exactly_on_knot = [Point2::new(0.25, 0.5), Point2::new(0.25 / diagonal, 0.5)];
        assert!(si
            .crossing_at_smooth_knot(&k, &start, exactly_on_knot)
            .expect("step ending on the line")
            .is_some());

        let prev = si.alloc_point(start);
        let next = si.alloc_point(TsectPnt::new());
        let step = si.compute_next_point(&k, prev, 0.15, next).expect("step");
        assert!(step.found_good_point, "{step:?}");
        let end = si.point(next).expect("arrival point");
        assert_eq!(end.uv_pos(SrfIndex::First).y, 0.5);
        assert!(end.crv_pos().distance(Vec3::new(0.25, 0.25, 0.0)) < 1e-12);
        let arriving = end.uv_deriv(SrfIndex::First);
        assert!((arriving.y - 2.0 * arriving.x).abs() < 1e-12);

        let through = snap.map(|roundoff| {
            let mut uvs = exactly_on_knot;
            uvs[1].x -= roundoff;
            let mut point = TsectPnt::new();
            si.compute_point_values(&k, uvs, &mut point, None, None)
                .expect("through point");
            assert!(point.crv_deriv().x < 0.0);
            let id = si.alloc_point(point);
            if roundoff > 0.0 {
                let station = si.point(next).unwrap().curve_parameter;
                assert!(snap_trace_point(&mut si, &k, prev, next, id, None).unwrap());
                assert_eq!(
                    si.point(next).unwrap().curve_parameter,
                    station,
                    "rounding in the other chart must leave the solved station in place"
                );
            }
            si.add_through_point(id).expect("register through point");
            id
        });
        si.trace_curve(&k, prev, &[])
            .expect("trace across the line");
        if let Some(id) = through {
            assert!(
                !si.through_points.contains(&id),
                "trace must snap to the through point"
            );
        }
        let mut curves = TsectCurves::default();
        si.flush_curve(&k, &mut curves).expect("flush the trace");
        assert_eq!(curves.curves_3d.len(), 1);
        let uv = &curves.uv_curves[0][0];
        let CurveKind::BSpline(spline) = uv.kind() else {
            panic!("expected a B-spline trim");
        };
        let (knots, _) = spline.knots(None).expect("trim knots");
        let stations: Vec<_> = knots
            .iter()
            .copied()
            .filter(|&t| {
                uv.evaluate_point(&k, t)
                    .expect("trim point")
                    .distance(Vec3::new(0.25, 0.5, 0.0))
                    < 1e-12
            })
            .collect();
        let [station] = stations.as_slice() else {
            panic!("expected one knot station, got {stations:?}");
        };
        let before_knot = knots.iter().rev().copied().find(|t| t < station).unwrap();
        let t = (before_knot + station) / 2.0;
        let spatial = curves.curves_3d[0].evaluate_point(&k, t).unwrap();
        for (support, trims) in [&surface, &cutter].into_iter().zip(&curves.uv_curves) {
            let trim = &trims[0];
            let trim = trim.evaluate_point(&k, t).unwrap();
            let image = support
                .evaluate_point(&k, Point2::new(trim.x, trim.y))
                .unwrap();
            let error = image.distance(spatial);
            assert!(
                error <= si.this_approx_tol_3d,
                "incoming trim error {error}"
            );
        }
        let before = uv.evaluate(&k, *station, 1, false, false).unwrap()[1];
        let after = uv.evaluate(&k, *station, 1, true, false).unwrap()[1];
        assert!(before.x > 0.0 && after.x > 0.0);
        assert!((before.y / before.x - 2.0).abs() < 1e-10);
        assert!((after.y / after.x - 2.0 / 3.0).abs() < 1e-10);
        assert!(
            curves.curves_3d[0]
                .evaluate_point(&k, *station)
                .unwrap()
                .distance(Vec3::new(0.25, 0.25, 0.0))
                < 1e-12
        );
    }

    #[test]
    fn next_point_from_a_tangent_point_type_is_not_refined() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let mut prev = crossing(&si, 0.2, 0.0);
        prev.point_type = IntersectionPointType::Unknown;
        let p = si.alloc_point(prev);
        let n = si.alloc_point(TsectPnt::new());
        // an unknown type is not refined: no good point
        let r = si
            .compute_next_point(&Kernel::default(), p, 0.1, n)
            .expect("next");
        assert!(!r.found_good_point);
        assert!(!r.boundary_hit);
        assert!(si
            .compute_next_point(&Kernel::default(), p, 0.1, p)
            .is_err());
    }

    #[test]
    fn next_point_from_a_tangent_point_back_to_the_corner_is_good() {
        let k = &Kernel::default();
        // z = 0 and y = 0 meet along x; both planes' corner (0, 0) is the origin
        let a = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let mut si = intersector(k, &a, &b);
        let mut prev = TsectPnt::new();
        si.compute_point_values(
            &Kernel::default(),
            [Point2::new(0.5, 0.0), Point2::new(0.5, 0.0)],
            &mut prev,
            None,
            None,
        )
        .expect("cpv");
        prev.point_type = IntersectionPointType::TangentPoint;
        prev.uv_curve_pv[0][1] = Vec2::new(-1.0, 0.0);
        prev.uv_curve_pv[1][1] = Vec2::new(-1.0, 0.0);
        prev.curve_pv[1] = Vec3::new(-1.0, 0.0, 0.0);
        let p = si.alloc_point(prev);
        let n = si.alloc_point(TsectPnt::new());
        // a tangent point is not refined: the next point is the corner
        let r = si
            .compute_next_point(&Kernel::default(), p, 0.1, n)
            .expect("next");
        assert!(r.found_good_point, "{r:?}");
        let next = si.point(n).expect("next");
        assert!(next.crv_pos().length() < 1e-12);
        assert!((next.curve_parameter - 0.5).abs() < 1e-12);
    }

    #[test]
    fn next_point_outside_the_domain_is_sm_err() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let mut prev = crossing(&si, 0.2, 0.0);
        prev.uv_curve_pv[0][0] = Point2::new(2.0, 0.5);
        let p = si.alloc_point(prev);
        let n = si.alloc_point(TsectPnt::new());
        assert!(si
            .compute_next_point(&Kernel::default(), p, 0.1, n)
            .is_err());
    }

    #[test]
    fn next_point_clipped_to_zero_is_a_boundary_hit() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let mut prev = crossing(&si, 1.0, 0.0);
        // heading out of both domains
        prev.uv_curve_pv[0][1] = Vec2::new(1.0, 0.0);
        prev.uv_curve_pv[1][1] = Vec2::new(1.0, 0.0);
        let p = si.alloc_point(prev);
        let n = si.alloc_point(TsectPnt::new());
        let r = si
            .compute_next_point(&Kernel::default(), p, 0.1, n)
            .expect("next");
        assert!(r.boundary_hit);
        assert!(r.clipped);
    }

    #[test]
    fn test_point_snaps_to_end_point() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let p0 = si.alloc_point(crossing(&si, 0.2, 0.0));
        let end = si.alloc_point(crossing(&si, 0.5, -1.0));
        let next = si.alloc_point(crossing(&si, 0.6, 0.4));
        si.add_point_to_curve(p0).expect("curve");
        si.end_point = Some(end);
        let done = si.test_point(&Kernel::default(), next).expect("test");
        assert_eq!(done, Some(true));
        let n = si.point(next).expect("next");
        assert!((n.crv_pos().x - 0.5).abs() < 1e-12);
        // the end point learns its parameter
        assert!(si.point(end).expect("end").curve_parameter >= 0.0);
    }

    #[test]
    fn test_point_through_point_leaves_done_unset() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let p0 = si.alloc_point(crossing(&si, 0.2, 0.0));
        let th = si.alloc_point(crossing(&si, 0.4, -1.0));
        let next = si.alloc_point(crossing(&si, 0.6, 0.4));
        si.add_point_to_curve(p0).expect("curve");
        si.add_through_point(th).expect("through");
        assert_eq!(si.test_point(&Kernel::default(), next).expect("test"), None);
        assert!(si.through_points().is_empty());
        assert!(si.clipped_by_through_point);
    }

    /// A trace is on its extension once it has no given point left to reach (#30537): past
    /// its last through point with no end point, or running back from its start.
    #[test]
    fn a_trace_is_on_its_extension_past_its_last_given_point() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let p0 = si.alloc_point(crossing(&si, 0.2, 0.0));
        let th = si.alloc_point(crossing(&si, 0.4, -1.0));
        let end = si.alloc_point(crossing(&si, 0.9, -1.0));
        let next = si.alloc_point(crossing(&si, 0.6, 0.4));
        si.add_point_to_curve(p0).expect("curve");
        si.add_through_point(th).expect("through");
        assert!(!si.on_extension(), "a through point ahead");
        assert_eq!(si.test_point(&Kernel::default(), next).expect("test"), None);
        assert!(si.on_extension(), "past the last through point");
        si.end_point = Some(end);
        assert!(!si.on_extension(), "an end point ahead");
        si.extending_back = true;
        assert!(si.on_extension(), "back from the start");
    }

    /// A through point at v 0.03 against a span at v 0.98..1.08: (matched, next v, stored v).
    fn through_point_one_period_away(period: Option<f64>) -> (bool, f64, f64) {
        through_point_one_period_away_on(period, [0.98, 1.08])
    }

    /// As [`through_point_one_period_away`], the span running from v `span[0]` to `span[1]`.
    fn through_point_one_period_away_on(period: Option<f64>, span: [f64; 2]) -> (bool, f64, f64) {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        si.uv_periods[1][1] = period;
        let with_v = |mut p: TsectPnt, u: f64, v: f64| {
            *p.uv_pos_mut(SrfIndex::Second) = Point2::new(u, v);
            p
        };
        let p0 = si.alloc_point(with_v(crossing(&si, 0.2, 0.0), 0.2, span[0]));
        let th = si.alloc_point(with_v(crossing(&si, 0.4, -1.0), 0.4, 0.03));
        let next = si.alloc_point(with_v(crossing(&si, 0.6, 0.4), 0.6, span[1]));
        si.add_point_to_curve(p0).expect("curve");
        si.add_through_point(th).expect("through");
        si.test_point(k, next).expect("test");
        let matched = si.through_points().is_empty();
        let next_v = si.point(next).expect("next").uv_pos(SrfIndex::Second).y;
        let through_v = si
            .point(th)
            .expect("through point")
            .uv_pos(SrfIndex::Second)
            .y;
        (matched, next_v, through_v)
    }

    /// #17218: a through point a period away in v matches once shifted; the stored one keeps its v.
    #[test]
    fn a_through_point_a_period_away_in_v_matches_once_shifted() {
        let (matched, next_v, through_v) = through_point_one_period_away(Some(1.0));
        assert!(matched, "the shifted through point lies on the span");
        assert!((next_v - 1.03).abs() < 1e-9, "next v {next_v}");
        assert!(
            (through_v - 0.03).abs() < 1e-12,
            "stored through v {through_v}"
        );
    }

    /// #18618: a span a period over running back towards the through point's own v (a trace
    /// that began past the seam and comes round into the period) does not take the copy a
    /// period over: it reaches the stored point there, as upstream.
    #[test]
    fn a_through_point_is_not_shifted_for_a_span_running_towards_it() {
        let (matched, next_v, through_v) =
            through_point_one_period_away_on(Some(1.0), [1.08, 0.98]);
        assert!(!matched, "the stored through point is ahead of the span");
        assert!((next_v - 0.98).abs() < 1e-12, "next v {next_v}");
        assert!((through_v - 0.03).abs() < 1e-12);
    }

    /// Without a period nothing is shifted, so the same through point is not matched.
    #[test]
    fn a_through_point_is_not_shifted_without_a_period() {
        let (matched, _, through_v) = through_point_one_period_away(None);
        assert!(!matched);
        assert!((through_v - 0.03).abs() < 1e-12);
    }

    #[test]
    fn test_point_needs_a_previous_point() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let next = si.alloc_point(crossing(&si, 0.6, 0.4));
        let end = si.alloc_point(crossing(&si, 0.5, 0.0));
        // nothing to test against: inside the domain, not done
        assert_eq!(
            si.test_point(&Kernel::default(), next).expect("test"),
            Some(false)
        );
        si.end_point = Some(end);
        assert!(si.test_point(&Kernel::default(), next).is_err());
    }

    #[test]
    fn test_point_on_boundary_is_done() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let p0 = si.alloc_point(crossing(&si, 0.8, 0.0));
        let s = si.alloc_point(crossing(&si, 1.0, 0.0));
        si.add_point_to_curve(p0).expect("curve");
        let next = si.alloc_point(crossing(&si, 1.0, 0.2));
        si.add_start_point(k, s).expect("start");
        assert_eq!(
            si.test_point(&Kernel::default(), next).expect("test"),
            Some(true)
        );
        assert!(si.start_points().is_empty());
    }

    /// A step that still lies on a side of the domain and crosses it ends the trace, also where the
    /// trace starts along the side and bends in from it (tangency-labs/solidcraft#36044, open again
    /// with #40985 taken out).
    #[test]
    fn a_step_on_a_side_that_crosses_it_is_done() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        // `u` and its derivative at the first point of the trace and at the step's end
        let done = |from: (f64, f64), to: (f64, f64)| {
            let mut si = intersector(k, &a, &b);
            let point = |si: &_, (u, du): (f64, f64), at: f64| {
                let mut p = crossing(si, u, at);
                p.uv_pos_mut(SrfIndex::First).x = u;
                p.uv_deriv_mut(SrfIndex::First).x = du;
                p.uv_pos_mut(SrfIndex::Second).x = 0.5;
                p
            };
            let first = point(&si, from, 0.25);
            let first = si.alloc_point(first);
            si.add_point_to_curve(first).expect("curve");
            let next = point(&si, to, 0.2501);
            let next = si.alloc_point(next);
            si.test_point(k, next).expect("test")
        };
        // along the side, then in, with the point still on it
        assert_eq!(done((0.0, 0.0), (0.0, 1.0)), Some(true));
        assert_eq!(done((1.0, 0.0), (1.0, -1.0)), Some(true));
        // the tangent pointed in already
        assert_eq!(done((0.0, 1.0), (0.0, 1.0)), Some(true));
        // moved off the side, within the tolerance of it
        assert_eq!(done((0.0, 0.0), (1.0e-10, 1.0)), Some(true));
        // out over the side, from the inside to it, and over a seam
        assert_eq!(done((0.0, 0.0), (0.0, -1.0)), Some(true));
        assert_eq!(done((0.5, 1.0), (1.0, 1.0)), Some(true));
        assert_eq!(done((1.0, 0.0), (0.0, 1.0)), Some(true));
    }

    #[test]
    fn update_rejects_alias() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let p0 = si.alloc_point(crossing(&si, 0.2, 0.0));
        assert!(si
            .update_tsect_point(&Kernel::default(), p0, p0, p0)
            .is_err());
    }

    /// WR-51: a touching point left out for a start point is added at the end only
    /// when its surface points are within the tolerance and no curve found covers it;
    /// a point too far apart, a NaN point and a covered point stay dropped.
    #[test]
    fn deferred_touching_points_are_added_only_as_uncovered_contacts() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let tol = si.this_approx_tol_3d;
        assert!(tol > 0.0 && tol < 0.01, "{tol}");
        let touching = |p: [f64; 3], gap: f64, uv: f64| {
            let mut t = TsectPnt::new();
            *t.srf_pos_mut(SrfIndex::First) = Vec3::from_array(p);
            *t.srf_pos_mut(SrfIndex::Second) = Vec3::from_array(p) + Vec3::new(0.0, 0.0, gap);
            *t.uv_pos_mut(SrfIndex::First) = Point2::new(uv, 0.5);
            *t.uv_pos_mut(SrfIndex::Second) = Point2::new(uv, 0.5);
            let point = (t.srf_pos(SrfIndex::First) + t.srf_pos(SrfIndex::Second)) / 2.0;
            let boundary = line([0.0, 0.5, 0.0], [1.0, 0.5, 0.0]);
            DeferredTouching {
                point,
                tsp: t,
                boundary,
            }
        };
        // a curve already found at q
        let q = Vec3::new(0.7, 0.5, 0.0);
        let mut out = TsectCurves::default();
        push_touching_curve(&mut out, q, &touching([0.7, 0.5, 0.0], 0.0, 0.7).tsp).unwrap();
        si.deferred_touching = vec![
            touching([0.2, 0.5, 0.0], 0.5 * tol, 0.2), // an uncovered contact
            touching([0.4, 0.5, 0.0], 2.0 * tol, 0.4), // not within the tolerance
            touching([f64::NAN, 0.5, 0.0], 0.0, 0.5),  // not a point
            touching([0.7, 0.5, 0.0], 0.0, 0.7),       // on the curve at q
        ];
        si.add_deferred_touching_points(k, &mut out).unwrap();
        assert!(si.deferred_touching.is_empty());
        assert_eq!(out.curves_3d.len(), 2);
        assert_eq!(out.curve_types, [TsectCurveType::Touching; 2]);
        let p = out.curves_3d[1].evaluate_point(k, 0.0).unwrap();
        assert_eq!(p, Vec3::new(0.2, 0.5, 0.25 * tol));
        assert_eq!(out.deviations[1], 0.5 * tol);
        let uv = out.uv_curves[0][1].evaluate_point(k, 0.0).unwrap();
        assert_eq!((uv.x, uv.y), (0.2, 0.5));
    }

    /// #11749: a crossing curve through a deferred contact that runs within the tolerance
    /// along the contact's boundary curve, either way round, is the contact and gives way
    /// to its touching point, a cubic of two pieces that wavers within half the tolerance
    /// too. A curve through it that leaves the boundary stays and covers it: by twice the
    /// tolerance at its far end, by 0.1, by 0.012 in its middle with both ends on the
    /// boundary, by 3 tolerances between the points it is on the boundary at, or along the
    /// boundary's line past its end. A tangent curve along the boundary stays too.
    #[test]
    fn a_crossing_curve_along_the_boundary_of_a_deferred_contact_gives_way_to_it() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        let tol = si.this_approx_tol_3d;
        let at = [0.2, 0.5, 0.0];
        let mut tsp = TsectPnt::new();
        *tsp.srf_pos_mut(SrfIndex::First) = Vec3::from_array(at);
        *tsp.srf_pos_mut(SrfIndex::Second) = Vec3::from_array(at);
        *tsp.uv_pos_mut(SrfIndex::First) = Point2::new(0.2, 0.5);
        *tsp.uv_pos_mut(SrfIndex::Second) = Point2::new(0.2, 0.5);
        let contact = DeferredTouching {
            point: Vec3::from_array(at),
            tsp,
            boundary: line([0.0, 0.5, 0.0], [1.0, 0.5, 0.0]),
        };
        let mut run = |c: Curve, ty: TsectCurveType| {
            let mut out = TsectCurves::default();
            out.curves_3d.push(c);
            for uv in &mut out.uv_curves {
                uv.push(line([0.2, 0.5, 0.0], [0.3, 0.5, 0.0]));
            }
            out.curve_types.push(ty);
            out.deviations.push(0.0);
            si.deferred_touching = vec![contact.clone()];
            si.add_deferred_touching_points(k, &mut out).unwrap();
            assert!(si.deferred_touching.is_empty());
            out
        };
        // at most half the tolerance from the boundary, either way round: the point
        for c in [
            line(at, [0.3, 0.5, 0.5 * tol]),
            line([0.3, 0.5, 0.5 * tol], at),
        ] {
            let out = run(c, TsectCurveType::Crossing);
            assert_eq!(out.curve_types, [TsectCurveType::Touching]);
            assert_eq!(out.uv_curves.map(|uv| uv.len()), [1, 1]);
            let p = out.curves_3d[0].evaluate_point(k, 0.0).unwrap();
            assert_eq!(p, Vec3::from_array(at));
        }
        let out = run(line(at, [0.3, 0.5, 0.5 * tol]), TsectCurveType::NearTangent);
        assert_eq!(out.curve_types, [TsectCurveType::Touching]);
        let cubic = |zs: [f64; 5], knots: Vec<f64>| {
            let pw = [0.0, 0.25, 0.5, 0.75, 1.0]
                .iter()
                .zip(zs)
                .map(|(&s, z)| CPoint::new(0.2 + 0.1 * s, 0.5, z * tol, NOW))
                .collect();
            let c = NurbCurve::new(pw, 3, knots).expect("cubic");
            Curve::from(BSplineCurve::from_nurb(c, 3, false))
        };
        let two = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let waver = cubic([0.0, 0.4, 0.1, 0.45, 0.3], two);
        let out = run(waver, TsectCurveType::Crossing);
        assert_eq!(out.curve_types, [TsectCurveType::Touching]);
        // leaving the boundary: the curve stays and covers the point
        for far in [2.0 * tol, 0.1] {
            let out = run(line(at, [0.3, 0.5, far]), TsectCurveType::Crossing);
            assert_eq!(out.curve_types, [TsectCurveType::Crossing], "{far}");
        }
        // both ends on the boundary, the middle 0.0118 off it
        let bulge = BSplineCurve::create_arc_from_points(
            Vec3::new(0.25, 0.5, -0.1),
            Vec3::from_array(at),
            Vec3::new(0.3, 0.5, 0.0),
            crate::nurbs::b_spline_curve::p1::NurbCircleParam::Quadratic,
        )
        .unwrap();
        let out = run(Curve::from(bulge), TsectCurveType::Crossing);
        assert_eq!(out.curve_types, [TsectCurveType::Crossing]);
        // a cubic on the boundary at its ends and its middle, 3 tol off it at a quarter:
        // z = 64 tol t (t - 1/2) (t - 1), Bernstein coefficients 64 tol (0, 1/6, -1/6, 0)
        let z = 64.0 * tol / 6.0;
        let pw = [(0.0, 0.0), (1.0 / 3.0, z), (2.0 / 3.0, -z), (1.0, 0.0)]
            .iter()
            .map(|&(s, z)| CPoint::new(0.2 + 0.1 * s, 0.5, z, NOW))
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let wave = NurbCurve::new(pw, 3, knots).expect("cubic");
        let wave = Curve::from(BSplineCurve::from_nurb(wave, 3, false));
        let off = wave.evaluate_point(k, 0.25).unwrap().z;
        assert!((off - 3.0 * tol).abs() < 1e-3 * tol, "{off}");
        let out = run(wave, TsectCurveType::Crossing);
        assert_eq!(out.curve_types, [TsectCurveType::Crossing]);
        // along the boundary's line past its end at x = 1
        let out = run(line(at, [1.2, 0.5, 0.0]), TsectCurveType::Crossing);
        assert_eq!(out.curve_types, [TsectCurveType::Crossing]);
        // a tangent curve along the boundary is no crossing
        let out = run(line(at, [0.3, 0.5, 0.5 * tol]), TsectCurveType::Tangent);
        assert_eq!(out.curve_types, [TsectCurveType::Tangent]);
    }

    /// (#34749 review) A boundary start on both surfaces keeps the gap its two points measure as
    /// its deviation, with no allowance added at the points' size: two planes that meet along a
    /// line, at the origin and 1e5 mm from it, give starts whose deviation is within the rounding
    /// the cylinder-start order asks of a seed (`γ(16)` of the points' size) of the measured
    /// distance, so such a start keeps its place in that order. Before, each carried `16
    /// EFF_ZERO` of its points' size more (1.6e-11 at the origin, 1.6e-6 at 1e5), past that
    /// rounding at either place.
    #[test]
    fn a_coincident_boundary_start_keeps_its_measured_gap() {
        let k = Kernel::default();
        let boundary = SolveModes {
            point_test_enabled: false,
            process_boundary_curves: true,
        };
        for shift in [0.0, 1.0e5] {
            let a = plane([shift, shift, shift], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            let b = plane(
                [shift, shift + 0.5, shift - 0.5],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
            );
            let all = Extent3d::from_bounds(
                shift - 10.0,
                shift - 10.0,
                shift - 10.0,
                shift + 10.0,
                shift + 10.0,
                shift + 10.0,
            );
            let mut caches: Vec<_> = [(&a, SrfIndex::First), (&b, SrfIndex::Second)]
                .map(|(s, i)| surface_cache::<SrfIndex>(&k, s, Some(i)).expect("cache"))
                .to_vec();
            let mut si = intersector(&k, &a, &b);
            let mut out = TsectCurves::default();
            read_caches(&mut caches, |caches| {
                si.find_boundary_start_points_under(&k, caches, [boundary; 2], &all, &mut out, None)
            })
            .expect("boundary start points");
            assert!(!si.start_points().is_empty(), "{shift}: no start found");
            for &id in si.start_points() {
                let p = si.point(id).expect("start");
                let (on_a, on_b) = (p.srf_pos(SrfIndex::First), p.srf_pos(SrfIndex::Second));
                let rounding = gamma(16) * on_a.max_dimension().max(on_b.max_dimension());
                assert!(
                    p.deviation <= on_a.distance(on_b) + rounding,
                    "{shift}: deviation {:e} past the measured {:e} by more than {rounding:e}",
                    p.deviation,
                    on_a.distance(on_b)
                );
            }
        }
    }

    #[test]
    fn both_boundary_projections_share_the_model_interval_after_knot_snaps() {
        let k = Kernel::default();
        let plane = |axis| {
            Surface::from(Plane::new(
                Vec3::ZERO,
                Vec3::X,
                axis,
                Point2::new(1., 1.),
                &Extent2d::from_bounds(-250., 0., 1250., 1.),
            ))
        };
        let (xy, xz) = (plane(Vec3::Y), plane(Vec3::Z));
        // The same straight edge. The second projection is clipped inside
        // the first. Each of the other curves has a knot near a different end.
        let line = |dim, params: &[f64], origin: f64, speed: f64| {
            let points = params
                .iter()
                .map(|&x| CPoint::new((x - origin) * speed, 0., 0., NOW))
                .collect();
            let knots = [params[0]]
                .into_iter()
                .chain(params.iter().copied())
                .chain([params[params.len() - 1]])
                .collect();
            Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(points, 1, knots).unwrap(),
                dim,
                false,
            ))
        };
        // Within the knot snap range, outside the full-interval shortcut.
        let delta = 5e-11;
        let exact = 0.;
        // An interior UV offset of 0.9999 nm on the second face.
        // The shifted knot adds 0.05 nm along X at the middle, so the
        // gap exceeds 1 nm there even though both ends pass.
        let lateral = 9.999e-7;
        let mut model = line(3, &[0.125, 0.25 + delta, 0.875], 0.25, 2000.);
        let mut a = line(2, &[0.125, 0.75 - delta, 0.875], 0.25, 2000.);
        let points =
            [(0., 0.), (500., lateral), (1000., 0.)].map(|(x, y)| CPoint::new(x, y, 0., NOW));
        let data = NurbCurve::new(points.to_vec(), 1, vec![0.25, 0.25, 0.5, 0.75, 0.75]).unwrap();
        let mut b = Curve::from(BSplineCurve::from_nurb(data, 2, false));
        let aligned = trim_boundary_curves(
            &k,
            &mut model,
            [(&xy, &mut a, exact), (&xz, &mut b, lateral)],
            1e-6,
        )
        .unwrap_err();
        assert_eq!(
            aligned.intersect_failure(),
            Some(&IntersectFailure::BoundaryFixRefused)
        );
        // Orthogonal planes share the X axis, so either UV point
        // (u,0) lifts to (u,0,0). Use the same knots on a long and
        // a short parameter interval, with the same physical length.
        for (span, length, fits) in [(0.5, 0.5, true), (0.5, 1000., true), (0.001, 1000., false)] {
            for reverse in [false, true] {
                let speed = length / span;
                let (lo, hi) = (0.25, 0.25 + span);
                let (left, right) = (lo - span / 4., hi + span / 4.);
                let mut model = line(3, &[left, lo + delta, right], lo, speed);
                let mut a = line(2, &[left, hi - delta, right], lo, speed);
                let mut b = line(2, &[lo, hi], lo, speed);
                if reverse {
                    core::mem::swap(&mut a, &mut b);
                }
                let result = trim_boundary_curves(
                    &k,
                    &mut model,
                    [(&xy, &mut a, exact), (&xz, &mut b, exact)],
                    1e-6,
                );
                if !fits {
                    assert_eq!(
                        result.unwrap_err().intersect_failure(),
                        Some(&IntersectFailure::BoundaryFixRefused)
                    );
                    continue;
                }
                let bound = result.unwrap().unwrap();
                let common = model.natural_interval();
                assert!((common.min() - lo).abs() <= 2. * delta);
                assert!((common.max() - hi).abs() <= 2. * delta);
                assert_eq!([a.natural_interval(), b.natural_interval()], [common; 2]);
                for t in [common.min(), common.max()] {
                    let x = model.evaluate_point(&k, t).unwrap().x;
                    for uv in [&a, &b] {
                        let u = uv.evaluate_point(&k, t).unwrap().x;
                        assert!((x - u).abs() <= bound, "x={x} u={u} bound={bound}");
                    }
                }
            }
        }
        // A line trim can also leave the original interval intact.
        let mut a = Curve::from(
            crate::curve::line::Line::create_line_segment(2, Vec3::ZERO, Vec3::X, None).unwrap(),
        );
        let end = 1. - 2. * f64::EPSILON;
        let mut model = line(3, &[0., 1.], 0., 1.);
        let mut b = line(2, &[0., end], 0., 1.);
        assert!(trim_boundary_curves(
            &k,
            &mut model,
            [(&xy, &mut a, exact), (&xz, &mut b, exact)],
            1e-6
        )
        .unwrap()
        .is_some());
        assert_eq!(model.natural_interval(), a.natural_interval());
        assert_eq!(model.natural_interval(), b.natural_interval());
        assert_eq!(
            a.evaluate_point(&k, a.natural_interval().max()).unwrap(),
            Vec3::X
        );
    }

    // At zero lift the wall meets the arch z = 2x(1-x) along y = x.
    // The arch has y = v(1+v)/2, so the drop needs a non-linear UV curve.
    fn arch_and_wall([left, middle, right]: [f64; 3], reverse: bool) -> [Surface; 2] {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let knots = &[0., 0., 0., 1., 1., 1.];
        let patch = |net: &[Vec<CPoint>]| {
            Surface::from(BSplineSurface::from_data(2, 2, 2, 2, 5, 5, net, knots, knots).unwrap())
        };
        let row = |x: f64, z: f64| [0., 0.25, 1.].map(|y| CPoint::new(x, y, z, 1.)).to_vec();
        let arch = patch(&[row(0., 0.), row(0.5, 1.), row(1., 0.)]);
        let row = |x: f64, z: f64| {
            [0., 0.25, 0.5]
                .map(|height| CPoint::new(x, x, z + height, 1.))
                .to_vec()
        };
        let mut net = [
            row(0.25, 0.375 + left),
            row(0.5, 0.625 + middle),
            row(0.75, 0.375 + right),
        ];
        if reverse {
            net.reverse();
        }
        let wall = patch(&net);
        [arch, wall]
    }

    #[test]
    fn refining_a_seam_keeps_the_original_side() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = &Kernel::default();
        // Closed triangular tube with height v(1+v)/2. The projection
        // stays on the selected side even when two roots share the edge.
        let mut net = [(1., 0.), (-0.5, 1.), (1., -1.), (1., 0.)]
            .map(|(x, y)| [0., 0.25, 1.].map(|z| CPoint::new(x, y, z, NOW)).to_vec());
        for expected in [3., 0.] {
            let tube = Surface::from(
                BSplineSurface::from_data(
                    3,
                    2,
                    1,
                    2,
                    5,
                    5,
                    &net,
                    &[0., 0., 1., 2., 3., 3.],
                    &[0., 0., 0., 1., 1., 1.],
                )
                .unwrap(),
            );
            let domain = tube.natural_uv_domain_with_nurb(k).unwrap();
            let at = |z| [1. - 0.95e-6, 0., z];
            for (z, w) in [(0.25, 0.75), (0.75, 0.25)] {
                let edge = line(at(z), at(w));
                let (uv, gap) = boundary_projection::<()>(k, &tube, None, &domain, &edge, 0, 1e-6)
                    .unwrap()
                    .unwrap();
                assert!(gap <= 1e-6);
                assert_eq!(uv.natural_interval(), edge.natural_interval());
                for t in [0., 1.] {
                    assert_eq!(uv.evaluate_point(k, t).unwrap().x, expected);
                }
            }
            net.reverse();
        }
    }

    #[test]
    fn a_boundary_projection_needs_a_net_of_the_actual_round() {
        use crate::surface::surface::exact_pieces::{certified_boundary_lift, certified_lift};
        // The construction starts with a unit square as a placeholder
        // for the radius-two round. Its bottom edge lies exactly on
        // that square. The stated bound alone would admit the edge.
        let (k, blend) = crate::surface::extend::test_support::round_blend(1, false);
        let tol = 2. * blend.bound();
        let uv = Curve::from(
            BSplineCurve::create_line_segment(2, Vec3::new(0., 0., 0.), Vec3::new(1., 0., 0.))
                .unwrap(),
        );
        let edge = line([0.; 3], [1., 0., 0.]);
        let net = Surface::from(blend.net().clone_exact());
        let gap = certified_lift(&k, &net, &uv, &edge, uv.natural_interval(), tol).unwrap();
        assert!(gap + blend.bound() < tol);
        let round = Surface::from(blend);
        assert!(certified_boundary_lift(&k, &round, &uv, &edge, tol).is_err());
    }

    /// An edge on a round's net drops within tolerance whether or not the
    /// net carries a certificate, and whichever the kernel answers with.
    #[test]
    fn a_boundary_drop_on_a_round_needs_no_certificate() {
        use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
        use crate::surface::procedural_blend::NetScope;
        let (k, mut blend) = crate::surface::extend::test_support::round_blend(1, true);
        let domain = blend.net().natural_uv_domain();
        let tol = 1e-5;
        let iso = blend
            .net()
            .create_iso_parametric_curve(
                &k,
                SurfParamType::V,
                domain.min().y,
                IsoCurveOptions::default(),
            )
            .unwrap();
        let edge = Curve::from(iso.curve);
        for certified in [true, false] {
            if !certified {
                blend.mark_uncertified();
            }
            let round = Surface::from(blend.clone());
            for use_net in [false, true] {
                let _scope = use_net.then(|| NetScope::within(&k, tol));
                let (uv, gap) = boundary_projection::<()>(&k, &round, None, &domain, &edge, 0, tol)
                    .unwrap()
                    .unwrap();
                assert!(gap <= tol, "{gap}");
                let _exact = NetScope::exact(&k);
                let range = uv.natural_interval();
                for t in [range.min(), 0.5 * (range.min() + range.max()), range.max()] {
                    let p = uv.evaluate_point(&k, t).unwrap();
                    let lift = round.evaluate_point(&k, Point2::new(p.x, p.y)).unwrap();
                    assert!(lift.distance(edge.evaluate_point(&k, t).unwrap()) <= tol);
                }
            }
        }
    }

    #[test]
    fn the_boundary_proof_must_cover_the_outer_knots() {
        use crate::intersect::surface_drop_lib::p3::trace_gap;
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        let sheet = plane([0.; 3], [1., 0., 0.], [0., 1., 0.]);
        let edge = line([0., 0.25, 0.], [1., 0.25, 0.]);
        let knots = vec![0., 0.25, 0.25, 0.25, 0.75, 0.75, 0.75, 1.];
        let poles = [0.25, 5. / 12., 7. / 12., 0.75].map(|x| CPoint::new(x, 0.25, 0., NOW));
        let raw = NurbCurve::new(poles.to_vec(), 3, knots).unwrap();
        let uv = Curve::from(BSplineCurve::from_nurb(raw, 2, true));
        assert_eq!(uv.natural_interval(), edge.natural_interval());
        assert_eq!(uv.evaluate_point(&k, 0.).unwrap().x, 0.25);
        assert!(trace_gap(&k, &sheet, &edge, &domain, &uv, 1e-6)
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_boundary_drop_reports_the_gap_to_the_lifted_curve() {
        use crate::intersect::surface_intersector::p5::do_intersection;
        let k = &Kernel::default();
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        // A binary fraction makes the final lift consume the entire
        // budget exactly at the arch apex, leaving none for the UV fit.
        let exact = 1. / f64::from(1 << 20);
        // With the lift concentrated at the apex, the lateral peak
        // occurs on another span. The direction of the wall used to
        // decide whether the two maxima made the fit fail.
        let apex = [0., 1.9e-6, 0.];
        for (lift, reverse, tol) in [
            ([0.; 3], false, 1e-6),
            ([0.95e-6; 3], false, 1e-6),
            (apex, false, 1e-6),
            (apex, true, 1e-6),
            ([exact; 3], false, exact),
        ] {
            let [arch, wall] = arch_and_wall(lift, reverse);
            for (a, b, side) in [(&arch, &wall, 0), (&wall, &arch, 1)] {
                let found = do_intersection(k, a, &domain, b, &domain, [true; 2], Some(tol), None);
                let found = found.unwrap();
                assert_eq!(found.curves_3d.len(), 1);
                if lift == [tol; 3] {
                    // no trim leaves room for the fit: the first stands, and reports its drop,
                    // the whole lift
                    let reported = found.deviations[0];
                    assert!((reported - tol).abs() < 1e-9 * tol, "{reported:e}");
                    continue;
                }
                assert_eq!(
                    found.curves_3d[0].natural_interval(),
                    Extent1d::from_min_max(0., 1.)
                );
                // With a 0.95 nm lift the first fit missed by 1.085 nm here.
                let t = if reverse { 13. / 16. } else { 3. / 16. };
                let uv = [&found.surface1_uv_curves, &found.surface2_uv_curves][side][0]
                    .as_ref()
                    .unwrap()
                    .evaluate_point(k, t)
                    .unwrap();
                let p = found.curves_3d[0].evaluate_point(k, t).unwrap();
                let gap = arch
                    .evaluate_point(k, Point2::new(uv.x, uv.y))
                    .unwrap()
                    .distance(p);
                assert!(
                    gap > 0. && gap <= found.deviations[0] && found.deviations[0] <= tol,
                    "gap={gap:e} reported={:e}",
                    found.deviations[0]
                );
            }
        }
    }

    #[test]
    fn a_refused_projection_leaves_the_boundary_curve_for_a_retry() {
        use crate::intersect::surface_drop_lib::p2::REFUSE_AFTER_PIECE;
        let k = &Kernel::default();
        let [arch, wall] = arch_and_wall([0.; 3], false);
        let domain = Extent2d::from_bounds(0., 0., 1., 1.);
        let mut cache = surface_cache::<()>(k, &wall, Some(())).unwrap();
        let edges = cache.iso_boundary_curves(k, &domain, 1e-6).unwrap();
        let edge = &edges.curves[1];
        let mut sol = Solution::new();
        sol.start.parameters[0] = edge.natural_interval().min();
        sol.end.parameters[0] = edge.natural_interval().max();
        let all = Extent3d::from_bounds(-2., -2., -2., 2., 2., 2.);
        let sizes = |v: &TsectCurves| {
            [
                v.curves_3d.len(),
                v.uv_curves[0].len(),
                v.uv_curves[1].len(),
                v.deviations.len(),
                v.curve_types.len(),
            ]
        };
        // The wall takes the iso shortcut, so only the projection on
        // the arch reaches the forced refusal, first or second.
        for (a, b) in [(&arch, &wall), (&wall, &arch)] {
            let mut si = intersector(k, a, b);
            let mut caches = [a, b].map(|s| surface_cache::<()>(k, s, Some(())).unwrap());
            let mut out = TsectCurves::default();
            push_touching_curve(&mut out, Vec3::new(0., 0., 0.), &TsectPnt::new()).unwrap();
            let cause = IntersectFailure::NotFinite;
            REFUSE_AFTER_PIECE.set(Some((0, cause)));
            let result = read_caches(&mut caches, |caches| {
                si.add_boundary_curve(
                    k,
                    caches,
                    edge,
                    &sol,
                    0,
                    &mut out,
                    &mut BoundaryWork::default(),
                )
            });
            assert!(REFUSE_AFTER_PIECE.take().is_none());
            assert_eq!(result.unwrap_err().intersect_failure(), Some(&cause));
            assert_eq!(sizes(&out), [1; 5]);
            si.find_boundary_start_points(k, &all, &mut out).unwrap();
            assert_eq!(sizes(&out), [2; 5]);
            assert_eq!(out.curve_types[0], TsectCurveType::Touching);
            assert_eq!(
                out.curves_3d[1].evaluate_point(k, 0.5).unwrap(),
                Vec3::new(0.5, 0.5, 0.5)
            );
        }
    }

    #[test]
    fn find_boundary_start_points_with_a_far_box_finds_nothing() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let mut si = intersector(k, &a, &b);
        si.set_use_surface_edges(false, false);
        let k = Kernel::default();
        let mut out = TsectCurves::default();
        let far = Extent3d::from_bounds(50.0, 50.0, 50.0, 51.0, 51.0, 51.0);
        // (the surface cache tree build is not ported: no fetched cache)
        let mut caches = vec![SurfaceCache::<()>::new(
            a.clone(),
            a.natural_uv_domain_if_built(),
            crate::surface::surface_cache::SurfaceCacheOptions::default(),
        )];
        si.find_boundary_start_points_with_caches(&k, &mut caches, &far, &mut out)
            .expect("fbsp");
        assert!(si
            .find_boundary_start_points_with_caches::<()>(&k, &mut [], &far, &mut out)
            .is_err());
        assert!(out.curves_3d.is_empty());
        assert!(si.start_points().is_empty());
    }

    /// The boundary solves run in the modes the caller gives, not in the caches' flags,
    /// and leave the caches' flags as built: overriding caches with point testing on and
    /// boundary curve processing off finds what caches holding the override do.
    #[test]
    fn boundary_solves_run_in_the_given_modes_and_leave_the_cache_flags() {
        let k = Kernel::default();
        let (a, b) = two_planes();
        let all = Extent3d::from_bounds(-10.0, -10.0, -10.0, 10.0, 10.0, 10.0);
        let caches_with = |modes: SolveModes| {
            [(&a, SrfIndex::First), (&b, SrfIndex::Second)]
                .map(|(s, i)| {
                    let mut c = surface_cache::<SrfIndex>(&k, s, Some(i)).expect("cache");
                    c.point_test_enabled = modes.point_test_enabled;
                    c.process_boundary_curves = modes.process_boundary_curves;
                    c
                })
                .to_vec()
        };
        let found = |si: &SurfaceIntersector<'_>, out: &TsectCurves| {
            let points: Vec<String> = si
                .start_points()
                .iter()
                .map(|&id| format!("{:?}", si.point(id).expect("point")))
                .collect();
            (points, format!("{out:?}"))
        };
        let built = SolveModes {
            point_test_enabled: true,
            process_boundary_curves: false,
        };
        let boundary = SolveModes {
            point_test_enabled: false,
            process_boundary_curves: true,
        };

        // the override, over caches built with other flags
        let mut caches = caches_with(built);
        let mut si = intersector(&k, &a, &b);
        let mut out = TsectCurves::default();
        read_caches(&mut caches, |caches| {
            si.find_boundary_start_points_under(&k, caches, [boundary; 2], &all, &mut out, None)
        })
        .expect("boundary start points");
        assert!(caches.iter().all(|c| c.solve_modes() == built));
        let overridden = found(&si, &out);
        assert!(!overridden.0.is_empty());

        // the same solves on caches that hold the override's flags themselves
        let mut caches = caches_with(boundary);
        let mut si = intersector(&k, &a, &b);
        let mut out = TsectCurves::default();
        si.find_boundary_start_points_with_caches(&k, &mut caches, &all, &mut out)
            .expect("boundary start points");
        assert!(caches.iter().all(|c| c.solve_modes() == boundary));
        assert_eq!(found(&si, &out), overridden);

        // and the public entry turns boundary curve processing on for its solves only
        let mut caches = caches_with(built);
        let mut si = intersector(&k, &a, &b);
        let mut out = TsectCurves::default();
        si.find_boundary_start_points_with_caches(&k, &mut caches, &all, &mut out)
            .expect("boundary start points");
        assert!(caches.iter().all(|c| c.solve_modes() == built));
    }

    /// The boundary search on the caches themselves finds what it finds on exact copies of
    /// them, to the last bit (`{:?}` prints a number so that it reads back the same), and
    /// leaves the caches as they were. A wavy spline sheet meets a plane, and a level one
    /// that carries one of its edges, whose drop onto the sheets reads the kept edge curves.
    #[test]
    fn boundary_solves_read_the_caches_as_they_read_copies_of_them() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let sheet = |lift: fn(f64, f64) -> f64| {
            let net = (0..6_i32)
                .map(|i| {
                    (0..6_i32)
                        .map(|j| {
                            let (x, y) = (f64::from(i) / 5.0, f64::from(j) / 5.0);
                            CPoint::new(x, y, lift(x, y), NOW)
                        })
                        .collect()
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0];
            let nurb = NurbSurface::new(net, 3, 3, knots.clone(), knots).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        let wavy = sheet(|x, y| 0.3 * (x - 0.5) + 0.4 * y * (y - 0.45) * (1.0 - y));
        let level = sheet(|x, y| 0.2 * (x - 0.3) * y);
        let flat = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let all = Extent3d::from_bounds(-10.0, -10.0, -10.0, 10.0, 10.0, 10.0);
        let modes = SolveModes {
            point_test_enabled: false,
            process_boundary_curves: true,
        };
        for (a, b) in [
            (&wavy, &flat),
            (&flat, &wavy),
            (&level, &flat),
            (&wavy, &level),
        ] {
            let caches: Vec<_> = [(a, SrfIndex::First), (b, SrfIndex::Second)]
                .map(|(s, i)| surface_cache::<SrfIndex>(&k, s, Some(i)).expect("cache"))
                .into();
            let before = format!("{caches:?}");
            let found = |readers: &mut [CacheReader<'_, SrfIndex>]| {
                let mut si = intersector(&k, a, b);
                let mut out = TsectCurves::default();
                si.find_boundary_start_points_under(&k, readers, [modes; 2], &all, &mut out, None)
                    .expect("boundary start points");
                let points: Vec<String> = si
                    .start_points()
                    .iter()
                    .map(|&id| format!("{:?}", si.point(id).expect("point")))
                    .collect();
                assert!(!points.is_empty() || !out.curves_3d.is_empty());
                format!("{points:?} {out:?}")
            };
            let mut in_place: Vec<_> = caches
                .iter()
                .map(|c| {
                    CacheReader::in_place_of_a_copy(c)
                        .unwrap()
                        .expect("no copy")
                })
                .collect();
            let read = found(&mut in_place);
            let copies: Vec<_> = caches
                .iter()
                .map(|c| c.clone_for_evaluation().unwrap())
                .collect();
            let mut on_copies: Vec<_> = copies.iter().map(CacheReader::of).collect();
            assert_eq!(read, found(&mut on_copies));
            assert_eq!(before, format!("{caches:?}"));
        }
    }

    /// A boundary curve whose trim to the domain ends at a knot just inside it is
    /// intersected over its own interval (#17450). The first surface is the unit square
    /// of the plane z = 0 as a rational B-spline with a double knot at u = 0.5, and its
    /// domain starts a hundredth of the zone tolerance before that knot: the trim of its
    /// v = 1 boundary curve keeps no span that short and starts at the knot. That curve
    /// lies in the plane y = 1, a coincident range up to that plane's edge. Solved over
    /// the domain's interval, the range started before the curve, and trimming the
    /// curve to it failed.
    #[test]
    fn a_boundary_curve_ending_at_a_knot_inside_the_domain_is_intersected_over_its_interval() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let net = [0.0, 0.25, 0.5, 0.75, 1.0]
            .iter()
            .map(|&x| vec![CPoint::new(x, 0.0, 0.0, 1.0), CPoint::new(x, 1.0, 0.0, 1.0)])
            .collect();
        let square = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(
                net,
                2,
                1,
                vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .expect("net"),
            false,
        ));
        // the plane y = 1 over x in [-2, 0.75] and z in [-2, 2]: the range ends inside
        // the curve, so the curve is trimmed to it
        let wall = Surface::from(Plane::new(
            Vec3::new(-2.0, 1.0, -2.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Point2::new(2.75, 4.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let short = ZONE_TOL_3D / 100.0;
        let domain = Extent2d::from_bounds(0.5 - short, 0.0, 1.0, 1.0);
        let whole = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(&k, &square, &domain, &wall, &whole, false)
            .expect("intersector");
        let mut out = TsectCurves::default();
        let all = Extent3d::from_bounds(-10.0, -10.0, -10.0, 10.0, 10.0, 10.0);
        si.find_boundary_start_points(&k, &all, &mut out)
            .expect("boundary start points");
        // the boundary curve from the knot to the wall's edge
        let found: Vec<Extent1d> = out.curves_3d.iter().map(Curve::natural_interval).collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found.iter().all(|ivl| ivl.min() == 0.5 && ivl.max() < 1.0),
            "{found:?}"
        );
    }

    /// A plane whose top boundary is tangent to a torus's flat top circle meets the torus
    /// along a curve that approaches that boundary quartically (`z = 25 - (y - 15)^4 / 2000`).
    /// The trace must step cleanly through the tangency without stalling short and leaving an
    /// open gap (#30927).
    /// #34749: a plane meets a 1 mm offset of a wall right on the offset's u boundary, as a
    /// shell's mitre meets an offset loft face of the #25995 dome. The offset's boundary iso
    /// curve is an approximation whose parameter is not the surface's own, so the start point
    /// found on it lay 2.8 µm off the section and the trace stalled into two point curves (no
    /// curve for the mitre). The start is now moved onto the surface along that boundary, and
    /// the section comes out as the one straight curve worked out by hand from the wall's
    /// straight extension span (rows 0 to 3 of the net below, taken from the dome).
    #[test]
    fn a_plane_meeting_an_offset_wall_on_its_boundary_traces_one_curve() {
        use crate::geom::extent2d::SS_NONE;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        use crate::surface::offset_surface::OffsetSurface;

        let k = Kernel::default();
        // The dome's mitre plane, x = 0, as its face carries it.
        let (lo, hi) = (-2.2410014084630787, 52.27944537364399);
        let corner = |y: f64, z: f64| CPoint::new(0.0, y, z, NOW);
        let plane_net = vec![
            vec![
                corner(-27.26022339105355, -34.757282625766386),
                corner(-27.26022339105355, 19.76316415634068),
            ],
            vec![
                corner(27.260223391053515, -34.757282625766386),
                corner(27.260223391053515, 19.76316415634068),
            ],
        ];
        let plane = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(plane_net, 1, 1, vec![lo, lo, hi, hi], vec![lo, lo, hi, hi])
                .expect("plane"),
            false,
        ));
        let plane_domain = Extent2d::from_bounds(lo, lo, hi, hi);
        // The loft wall near its start: the profile's first eight control points (a straight
        // extension span, then the curve), straight up in z.
        let profile = [
            [-1.8058008582268825, -17.67290898083131],
            [-1.2038672388179217, -18.11527265388754],
            [-0.6019336194089608, -18.55763632694377],
            [0.0, -19.0],
            [8.493925919625877, -25.242223639481388],
            [21.496786238770262, -28.318872137854356],
            [38.85785753922731, -37.175124649719336],
            [51.75791777556748, -42.32186796156097],
        ];
        let heights = [
            -14.758998591537456,
            -15.505999061024971,
            -16.252999530512486,
            -17.0,
        ];
        let net = profile
            .iter()
            .map(|&[x, y]| heights.iter().map(|&z| CPoint::new(x, y, z, 1.0)).collect())
            .collect();
        let u0 = -0.01053391053658101;
        let u_knots = vec![
            u0,
            u0,
            u0,
            u0,
            0.0,
            0.0,
            0.0,
            0.1486447223691217,
            0.2218024632301313,
            0.2938863946321207,
            0.3647822323979031,
            0.4347005761928173,
        ];
        let v0 = 2.2529995305124855;
        let v_knots = vec![v0, v0, v0, v0, 3.0, 3.0, 3.0, 4.0];
        let base = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net, 3, 3, u_knots, v_knots).expect("wall"),
            false,
        ));
        let offset =
            Surface::from(OffsetSurface::new(&k, 1.0, base, true, SS_NONE).expect("offset"));
        let offset_domain = Extent2d::from_bounds(u0, v0, 0.2, 3.0);

        let found = plane
            .global_surface_intersect(
                &k,
                &plane_domain,
                &offset,
                &offset_domain,
                [true, true],
                Some(2.5e-6),
                Some(20.0_f64.to_radians()),
            )
            .expect("ssi");
        // By hand: the extension span is the line from row 0 to row 3; its 1 mm offset (to the
        // side the surface's normal faces) crosses x = 0 at one height y, for every z from -17
        // to the wall's top, -14.759.
        let [a, b] = [profile[0], profile[3]];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        let normal = offset
            .evaluate_point(&k, Point2::new(0.0, v0))
            .expect("point")
            - Vec3::new(b[0], b[1], heights[0]);
        let (nx, ny) = (normal.x, normal.y);
        assert!(
            (nx * nx + ny * ny - 1.0).abs() < 1e-9,
            "the offset is 1 mm off the wall: {normal:?}"
        );
        let t = -(b[0] + nx) / (dx / len);
        let y = b[1] + ny + t * dy / len;
        assert_eq!(
            found.curves_3d.len(),
            1,
            "one section curve, not point curves: {:?}",
            found.curves_3d.len()
        );
        let curve = found.curves_3d.first().expect("curve");
        let iv = curve.natural_interval();
        let ends = [
            curve.evaluate_point(&k, iv.min()).expect("start"),
            curve.evaluate_point(&k, iv.max()).expect("end"),
        ];
        let mut z = [ends[0].z, ends[1].z];
        z.sort_by(f64::total_cmp);
        assert!(
            (z[0] + 17.0).abs() < 1e-6 && (z[1] - heights[0]).abs() < 1e-6,
            "from z = -17 to the top: {ends:?}"
        );
        for p in ends {
            assert!(
                p.x.abs() < 1e-6 && (p.y - y).abs() < 1e-6,
                "on the plane and the offset line (y = {y}): {p:?}"
            );
        }
    }

    #[test]
    fn grazing_plane_torus_intersection_traces_across_tangent_boundary() {
        use crate::surface::torus::{Torus, TorusOptions};

        let k = &Kernel::default();
        let torus = Surface::from(
            Torus::new(
                k,
                Point3::new(10.0, 15.0, 22.5),
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
                10.0,
                2.5,
                TorusOptions::default(),
            )
            .expect("torus"),
        );
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 15.0),
            Vec3::Y,
            Vec3::Z,
            Point2::new(20.0, 10.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let tdom = torus.natural_uv_domain_with_nurb(k).expect("tdom");
        let pdom = plane.natural_uv_domain_with_nurb(k).expect("pdom");
        let sols = torus
            .global_surface_intersect(k, &tdom, &plane, &pdom, [true, true], Some(1e-5), None)
            .expect("ssi");
        let crossing: Vec<_> = sols
            .curves_3d
            .iter()
            .zip(&sols.curve_types)
            .filter(|(_, &ty)| ty == TsectCurveType::Crossing)
            .map(|(c, _)| c)
            .collect();
        assert!(!crossing.is_empty(), "expected crossing curves");
        // Every interior crossing endpoint (away from the plane exit boundary y = 20) must
        // pair up cleanly, leaving zero gap near the quartic tangency (0, 15, 25).
        let mut interior_endpoints = Vec::new();
        for c in &crossing {
            let ivl = c.natural_interval();
            for t in [ivl.min(), ivl.max()] {
                let p = c.evaluate_point(k, t).expect("endpoint");
                if (p.y - 20.0).abs() > 1e-5 {
                    interior_endpoints.push(p);
                }
            }
        }
        let mut used = vec![false; interior_endpoints.len()];
        for i in 0..interior_endpoints.len() {
            if used[i] {
                continue;
            }
            let mate = (i + 1..interior_endpoints.len()).find(|&j| {
                !used[j] && interior_endpoints[i].distance(interior_endpoints[j]) <= 1e-5
            });
            assert!(
                mate.is_some(),
                "unpaired interior crossing endpoint {:?}; all interior endpoints: {interior_endpoints:?}",
                interior_endpoints[i]
            );
            used[i] = true;
            used[mate.expect("checked")] = true;
        }
        // The traced intersection must pass right through the quartic tangency (0, 15, 25).
        let contact = Point3::new(0.0, 15.0, 25.0);
        let min_dist = crossing
            .iter()
            .map(|c| {
                let ivl = c.natural_interval();
                let n: u32 = 200;
                let best_i = (0..=n)
                    .min_by(|&a, &b| {
                        let ta =
                            ivl.min() + (ivl.max() - ivl.min()) * (f64::from(a) / f64::from(n));
                        let tb =
                            ivl.min() + (ivl.max() - ivl.min()) * (f64::from(b) / f64::from(n));
                        let da = c.evaluate_point(k, ta).expect("eval").distance(contact);
                        let db = c.evaluate_point(k, tb).expect("eval").distance(contact);
                        da.total_cmp(&db)
                    })
                    .expect("non-empty");
                let mut lo = ivl.min()
                    + (ivl.max() - ivl.min())
                        * (f64::from(best_i.saturating_sub(1)) / f64::from(n));
                let mut hi = ivl.min()
                    + (ivl.max() - ivl.min()) * (f64::from((best_i + 1).min(n)) / f64::from(n));
                for _ in 0..40 {
                    let m1 = lo + (hi - lo) / 3.0;
                    let m2 = hi - (hi - lo) / 3.0;
                    let d1 = c.evaluate_point(k, m1).expect("eval").distance(contact);
                    let d2 = c.evaluate_point(k, m2).expect("eval").distance(contact);
                    if d1 < d2 {
                        hi = m2;
                    } else {
                        lo = m1;
                    }
                }
                c.evaluate_point(k, 0.5 * (lo + hi))
                    .expect("eval")
                    .distance(contact)
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            min_dist <= 1e-5,
            "expected crossing curve to pass through tangency {contact:?}, min distance {min_dist}"
        );
    }

    /// A perpendicular-axis cylinder whose extreme generator is internally tangent to a
    /// torus's flat top or bottom circle (`r_c != r_t`) forms a tacnode where two smooth
    /// crossing branches meet tangentially at `P*`. Both bottom-circle (`r_c > r_t`) and
    /// top-circle (`r_c < r_t`) configurations must trace every branch cleanly into `P*`
    /// without stalling short (#30927).
    #[test]
    fn torus_cylinder_tacnode_branches_meet_at_exact_contact() {
        use crate::surface::cone::Cone;
        use crate::surface::torus::{Torus, TorusOptions};

        let k = &Kernel::default();
        let cases = [
            // Bottom-circle tangency with r_c > r_t (contact at (30, 0, 12.5))
            (
                "bottom r_c > r_t",
                Point3::new(30.0, 12.5, 15.0),
                12.5,
                2.5,
                Point3::new(17.5, 0.0, 20.0),
                7.5,
                22.5,
                Point3::new(30.0, 0.0, 12.5),
            ),
            // Top-circle tangency with r_c < r_t (contact at (0, -10, 3))
            (
                "top r_c < r_t",
                Point3::new(0.0, 0.0, 0.0),
                10.0,
                3.0,
                Point3::new(-12.0, -10.0, 2.0),
                1.0,
                24.0,
                Point3::new(0.0, -10.0, 3.0),
            ),
        ];
        for (label, t_center, major, r_t, c_origin, r_c, c_height, contact) in cases {
            let torus = Surface::from(
                Torus::new(
                    k,
                    t_center,
                    Vec3::X,
                    Vec3::Y,
                    Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
                    major,
                    r_t,
                    TorusOptions::default(),
                )
                .expect("torus"),
            );
            let mut cyl = Cone::new_cylinder_bounded(
                c_origin,
                Vec3::Y,
                Vec3::Z,
                r_c,
                0.0,
                360.0,
                c_height,
                false,
                false,
                false,
            );
            cyl.make_nurb(k).expect("cyl nurb");
            let cyl = Surface::from(cyl);
            let tdom = torus.natural_uv_domain_with_nurb(k).expect("tdom");
            let cdom = cyl.natural_uv_domain_with_nurb(k).expect("cdom");
            let sols = torus
                .global_surface_intersect(k, &tdom, &cyl, &cdom, [true, true], Some(1e-5), None)
                .expect("ssi");
            let mut endpoints = Vec::new();
            let mut contact_branches = std::collections::BTreeSet::new();
            for (c, &ty) in sols.curves_3d.iter().zip(&sols.curve_types) {
                if ty != TsectCurveType::Crossing {
                    continue;
                }
                let ivl = c.natural_interval();
                let p_start = c.evaluate_point(k, ivl.min()).expect("start");
                let p_end = c.evaluate_point(k, ivl.max()).expect("end");
                endpoints.push(p_start);
                endpoints.push(p_end);
                // Classify which of the four distinct half-branches meets `contact` using an
                // interior sample near the contact end (axial sign + radial/lateral sign).
                let sample_t = if p_start.distance(contact) <= 1e-5 {
                    Some(ivl.min() + 0.1 * (ivl.max() - ivl.min()))
                } else if p_end.distance(contact) <= 1e-5 {
                    Some(ivl.max() - 0.1 * (ivl.max() - ivl.min()))
                } else {
                    None
                };
                if let Some(t) = sample_t {
                    let pt = c.evaluate_point(k, t).expect("branch sample");
                    let ax_sign = pt.x >= contact.x;
                    // For r_c > r_t, the two crossing branches differ in rho vs major;
                    // for r_c < r_t, they differ in y vs contact.y.
                    let branch_sign = if r_c > r_t {
                        let dx = pt.x - t_center.x;
                        let dy = pt.y - t_center.y;
                        (dx * dx + dy * dy) >= major * major
                    } else {
                        pt.y >= contact.y
                    };
                    contact_branches.insert((ax_sign, branch_sign));
                }
            }
            let at_contact = endpoints
                .iter()
                .filter(|p| p.distance(contact) <= 1e-5)
                .count();
            assert_eq!(
                at_contact, 4,
                "{label}: expected 4 branch ends meeting at tacnode {contact:?}, got {at_contact}; endpoints: {endpoints:?}"
            );
            assert_eq!(
                contact_branches.len(),
                4,
                "{label}: expected all 4 distinct half-branches meeting at {contact:?}, got {contact_branches:?}"
            );
            // Every remaining interior endpoint (away from the cylinder's axial end caps)
            // must pair up (seam splits) with zero dangling truncated branch ends.
            let x_min = c_origin.x;
            let x_max = c_origin.x + c_height;
            let rest: Vec<Point3> = endpoints
                .into_iter()
                .filter(|p| {
                    p.distance(contact) > 1e-5
                        && (p.x - x_min).abs() > 1e-5
                        && (p.x - x_max).abs() > 1e-5
                })
                .collect();
            let mut used = vec![false; rest.len()];
            for i in 0..rest.len() {
                if used[i] {
                    continue;
                }
                let mate =
                    (i + 1..rest.len()).find(|&j| !used[j] && rest[i].distance(rest[j]) <= 1e-5);
                assert!(
                    mate.is_some(),
                    "{label}: dangling crossing endpoint {:?}; rest: {rest:?}",
                    rest[i]
                );
                used[i] = true;
                used[mate.expect("checked")] = true;
            }
        }
    }

    /// #32914: crossing an interior `C0` knot line of a B-spline surface where `S_v` jumps
    /// (smooth normal, 5x speed jump at `v = 1`) must end a span on `v = 1` and turn the UV
    /// corner there instead of bending smoothly across it, while a `C1` knot line with
    /// matching derivatives inserts no corner.
    #[test]
    fn crossing_a_c0_knot_line_turns_a_corner_without_notching_the_uv_trim() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let make_sheet = |y_mid: f64| -> Surface {
            // Degree (2, 2) B-spline on u in [0, 10], v in [0, 2] with an interior double
            // knot at v = 1 (multiplicity 2 = degree). z = 0.05 * (u - 5)^2 is quadratic in u;
            // y is piecewise linear in v: [0, y_mid] on v in [0, 1], [y_mid, 12] on v in [1, 2].
            let u_vals = [0.0, 5.0, 10.0];
            let z_vals = [1.25, -1.25, 1.25];
            let y_vals = [0.0, 0.5 * y_mid, y_mid, 0.5 * (y_mid + 12.0), 12.0];
            let rows: Vec<Vec<CPoint>> = u_vals
                .iter()
                .zip(z_vals)
                .map(|(&u, z)| y_vals.iter().map(|&y| CPoint::new(u, y, z, 1.0)).collect())
                .collect();
            let net = NlSurface::new(
                rows,
                2,
                2,
                vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            )
            .expect("sheet net");
            Surface::from(BSplineSurface::from_nurb(net, false))
        };

        // Oblique plane x = y, normal (1, -1, 0) / sqrt(2), spanning x = y in [-1, 13], z in [-5, 5].
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0).unitize().expect("u"),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-2.0, -5.0, 20.0, 5.0),
        ));

        // Case 1: 5x speed jump across v = 1 (y in [0, 2] then [2, 12]).
        let c0_sheet = make_sheet(2.0);
        let d0 = c0_sheet.natural_uv_domain_with_nurb(&k).expect("d0");
        let d1 = plane.natural_uv_domain_with_nurb(&k).expect("d1");
        let sols = c0_sheet
            .global_surface_intersect(&k, &d0, &plane, &d1, [true, true], Some(1e-5), None)
            .expect("intersect");
        assert_eq!(sols.curves_3d.len(), 1, "expected one intersection curve");
        let uv_curve = sols.surface1_uv_curves[0].as_ref().expect("uv1");
        let CurveKind::BSpline(uv_trim) = uv_curve.kind() else {
            panic!("expected B-spline UV trim");
        };
        let (knots, _) = uv_trim.knots(None).expect("knots");
        let mut found_corner_at_v1 = false;
        for &knot in &knots {
            if knot > knots[0] && knot < *knots.last().expect("last") {
                let pt = uv_trim.evaluate_point(knot).expect("eval knot");
                if (pt.y - 1.0).abs() < 1e-9 && (pt.x - 2.0).abs() < 1e-6 {
                    let left = uv_trim.evaluate(knot, 1, false, false).expect("left")[1]
                        .unitize()
                        .expect("u_left");
                    let right = uv_trim.evaluate(knot, 1, true, false).expect("right")[1]
                        .unitize()
                        .expect("u_right");
                    // Exact slopes du/dv = 2 and du/dv = 10 have cosine (2*10 + 1) / sqrt(5 * 101) ~ 0.934.
                    assert!(
                        left.dot(right) < 0.95,
                        "expected sharp UV tangent turn at (u=2, v=1), got dot={}",
                        left.dot(right)
                    );
                    found_corner_at_v1 = true;
                }
            }
        }
        assert!(
            found_corner_at_v1,
            "expected knot with sharp UV corner at (u=2, v=1); knots={knots:?}"
        );
        // Verify the UV trim tracks the exact piecewise-linear locus u = 2v (v<=1) and
        // u = 2 + 10(v-1) (v>=1) with zero smoothing notch across v = 1.
        let ivl = uv_trim.natural_interval();
        for i in 0..=200 {
            let t = ivl.min() + (f64::from(i) / 200.0) * ivl.length();
            let uv = uv_trim.evaluate_point(t).expect("sample");
            let expected_u = if uv.y <= 1.0 {
                2.0 * uv.y
            } else {
                2.0 + 10.0 * (uv.y - 1.0)
            };
            assert!(
                (uv.x - expected_u).abs() < 1e-5,
                "at t={t} uv=({},{}) expected u={expected_u}",
                uv.x,
                uv.y
            );
        }

        // Without the stops the same curve is found with no corner there, and only a run that
        // stopped says so (#37198).
        let run = || {
            c0_sheet
                .global_surface_intersect(&k, &d0, &plane, &d1, [true, true], Some(1e-5), None)
                .expect("intersect")
        };
        assert!(noting_knot_stops(run).1);
        let (over, stopped) = noting_knot_stops(|| without_knot_stops(run));
        assert!(!stopped);
        assert_eq!(over.curves_3d.len(), 1);
        assert!(noting_knot_stops(run).1, "the stops are back");

        // Case 2: C1 double knot at v = 1 (y_mid = 6 -> constant speed 6 on both sides).
        let c1_sheet = make_sheet(6.0);
        let d0_c1 = c1_sheet.natural_uv_domain_with_nurb(&k).expect("d0_c1");
        let sols_c1 = c1_sheet
            .global_surface_intersect(&k, &d0_c1, &plane, &d1, [true, true], Some(1e-5), None)
            .expect("intersect c1");
        assert_eq!(sols_c1.curves_3d.len(), 1);
        let uv_c1_curve = sols_c1.surface1_uv_curves[0].as_ref().expect("uv1 c1");
        let CurveKind::BSpline(uv_c1) = uv_c1_curve.kind() else {
            panic!("expected B-spline UV trim");
        };
        let (knots_c1, _) = uv_c1.knots(None).expect("knots c1");
        for &knot in &knots_c1 {
            if knot > knots_c1[0] && knot < *knots_c1.last().expect("last") {
                let left = uv_c1.evaluate(knot, 1, false, false).expect("left c1")[1]
                    .unitize()
                    .expect("u_left c1");
                let right = uv_c1.evaluate(knot, 1, true, false).expect("right c1")[1]
                    .unitize()
                    .expect("u_right c1");
                assert!(
                    left.dot(right) > 1.0 - 1e-9,
                    "C1 double knot should keep smooth UV tangents at knot {knot}, got dot={}",
                    left.dot(right)
                );
            }
        }
    }

    /// #36862: a spline side runs flush with a plane, rises off it by about 1.6e-4 and dips
    /// through it, all in one span. The solve of its edges with the plane reached the contact at
    /// x = 0 and lost the crossing beside it, so the two surfaces did not cross at all where the
    /// plane reaches past the side at both ends (nothing else gave the curve a start). The
    /// crossings' places are the ones the plane's own edge gives where it lies on the side.
    #[test]
    fn a_flush_side_that_dips_through_a_plane_crosses_it() {
        for (y3, x) in [
            (0.04, 1.057_762_087_264_62),
            (0.05, 1.219_570_725_610_172),
            (0.06, 1.358_879_251_921_654),
        ] {
            for (z, top) in [([-1.0, 3.0], 2.0), ([-1.0, 1.5], 1.5)] {
                for swapped in [false, true] {
                    let crossings = flush_side_that_dips(y3, z, swapped);
                    let what = format!("y {y3}, z {z:?}, swapped {swapped}: {crossings:?}");
                    let [ends] = crossings.as_slice() else {
                        panic!("one crossing: {what}");
                    };
                    let (low, high) = (ends[0].z.min(ends[1].z), ends[0].z.max(ends[1].z));
                    assert!(low.abs() < 1e-6 && (high - top).abs() < 1e-6, "{what}");
                    for end in ends {
                        assert!((end.x - x).abs() < 1e-6 && end.y.abs() < 1e-9, "{what}");
                    }
                }
            }
        }
    }

    /// The spline side of #36862 (control points (i, y), degree 5, simple knots, heights 0 but
    /// the fourth, `y3`, and the fifth, -1) swept 2 up, and the plane y = 0 over -1 <= x <= 16 and `z`: the
    /// ends of the curves they cross in.
    fn flush_side_that_dips(y3: f64, z: [f64; 2], swapped: bool) -> Vec<[Point3; 2]> {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let net: Vec<Vec<CPoint>> = (0..16)
            .map(|i| {
                let y = match i {
                    3 => y3,
                    4 => -1.0,
                    _ => 0.0,
                };
                [0.0, 2.0]
                    .iter()
                    .map(|&z| CPoint::new(f64::from(i), y, z, 1.0))
                    .collect()
            })
            .collect();
        let mut knots = vec![0.0; 6];
        knots.extend((1..11).map(f64::from));
        knots.extend([11.0; 6]);
        let net = NlSurface::new(net, 5, 1, knots, vec![0.0, 0.0, 2.0, 2.0]).expect("net");
        let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, z[0], 16.0, z[1]),
        ));
        let (d0, d1) = (
            sheet.natural_uv_domain_with_nurb(&k).expect("d0"),
            plane.natural_uv_domain_with_nurb(&k).expect("d1"),
        );
        let (a, da, b, db) = if swapped {
            (&plane, &d1, &sheet, &d0)
        } else {
            (&sheet, &d0, &plane, &d1)
        };
        let r = a
            .global_surface_intersect(&k, da, b, db, [true, true], Some(1e-5), Some(0.35))
            .expect("intersect");
        r.curves_3d
            .iter()
            .zip(&r.curve_types)
            .filter(|(_, &kind)| {
                matches!(kind, TsectCurveType::Crossing | TsectCurveType::NearTangent)
            })
            .map(|(c, _)| {
                let i = c.natural_interval();
                [i.min(), i.max()].map(|t| c.evaluate_point(&k, t).expect("end"))
            })
            .collect()
    }

    /// #37162: two `C0` knot lines so close together that the curve between them would be a point.
    /// Where the strip between them is as fast as the sheet after it, the curve turns one corner
    /// there, not two with a span of coincident control points between them. Where it is not, the
    /// one corner would be a kink of the trim's image on the sheet, and the two stay. The trim
    /// follows the locus on both sides either way. The sheet is flat, `x = u`, with
    /// `y = 2 v` before the first line and `y = y_2 + 10 (v - v_2)` after the second, so the plane
    /// `x = y` meets it in `u = y(v)`.
    #[test]
    fn two_c0_knot_lines_a_hair_apart_turn_one_corner_unless_it_kinks() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0).unitize().expect("u"),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-2.0, -5.0, 20.0, 5.0),
        ));
        // the lines are farther apart than the parameter zero (2.4e-8 here), as an import leaves
        // them. `y` rises by `rise / gap` per `v` between them: 10 as after them, 2 as before them
        // (the sheet does not turn at the first line, so there is only the second's corner), and
        // speeds that are neither
        for (gap, rise, one) in [
            (3e-8, 3e-7, true),
            (6e-8, 6e-7, true),
            (2e-7, 4e-7, true),
            (6e-8, 6e-8, false),
            (1e-7, 2e-8, false),
            (2e-7, 2e-7, false),
        ] {
            let (v2, y2) = (1.0 + gap, 2.0 + rise);
            let y_vals = [0.0, 1.0, 2.0, 2.0 + 0.5 * rise, y2, 0.5 * (y2 + 12.0), 12.0];
            let rows: Vec<Vec<CPoint>> = [0.0, 5.0, 10.0]
                .iter()
                .map(|&x| {
                    y_vals
                        .iter()
                        .map(|&y| CPoint::new(x, y, 0.0, 1.0))
                        .collect()
                })
                .collect();
            let net = NlSurface::new(
                rows,
                2,
                2,
                vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, v2, v2, 2.0, 2.0, 2.0],
            )
            .expect("sheet net");
            let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
            let d0 = sheet.natural_uv_domain_with_nurb(&k).expect("d0");
            let d1 = plane.natural_uv_domain_with_nurb(&k).expect("d1");
            assert_eq!(
                KnotLines::of_trace(&k, &sheet, &d0)
                    .expect("lines")
                    .crossed_sorted(Point2::new(1.0, 0.5), Point2::new(3.0, 1.5))
                    .len(),
                2
            );
            for swapped in [false, true] {
                let sols = if swapped {
                    plane.global_surface_intersect(
                        &k,
                        &d1,
                        &sheet,
                        &d0,
                        [true, true],
                        Some(1e-5),
                        None,
                    )
                } else {
                    sheet.global_surface_intersect(
                        &k,
                        &d0,
                        &plane,
                        &d1,
                        [true, true],
                        Some(1e-5),
                        None,
                    )
                }
                .expect("intersect");
                assert_eq!(sols.curves_3d.len(), 1, "gap {gap}");
                let CurveKind::BSpline(curve) = sols.curves_3d[0].kind() else {
                    panic!("expected a B-spline curve");
                };
                assert_eq!(
                    curve
                        .has_internal_pole(&k, ZONE_TOL_3D / 10.0)
                        .expect("pole"),
                    !one,
                    "gap {gap}, rise {rise}: control points coincide between the two lines"
                );
                let trims = if swapped {
                    &sols.surface2_uv_curves
                } else {
                    &sols.surface1_uv_curves
                };
                let CurveKind::BSpline(trim) = trims[0].as_ref().expect("trim").kind() else {
                    panic!("expected a B-spline trim");
                };
                let ivl = trim.natural_interval();
                for i in 0..=400 {
                    let t = ivl.min() + f64::from(i) / 400.0 * ivl.length();
                    let uv = trim.evaluate_point(t).expect("trim point");
                    let at = curve.evaluate_point(t).expect("curve point");
                    let y = if uv.y <= 1.0 {
                        2.0 * uv.y
                    } else {
                        y2 + 10.0 * (uv.y - v2)
                    };
                    assert!((uv.x - y).abs() < 1e-5, "gap {gap}, t {t}: {uv:?}");
                    assert!((at.x - uv.x).abs() < 1e-5 && (at.y - y).abs() < 1e-5);
                }
            }
        }
    }

    /// A crease is not a corner: where the sheet itself turns by 3 degrees at its `C0` knot line
    /// `v = 1`, the plane across it gives one curve with no kink the curve's check refuses, held to
    /// the tolerance of the exact broken line. A jump in speed alone still turns the trim's corner
    /// (`crossing_a_c0_knot_line_turns_a_corner_without_notching_the_uv_trim`). The sheet is
    /// `x = u`, `y = 6 v`, flat before the line and rising by `6 tan 3 degrees` over it.
    #[test]
    fn a_crease_of_the_surface_leaves_no_kink_in_the_curve() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_curve::p3::COSINE_TOL;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let slope = 0.0524; // tan 3 degrees
        let rows: Vec<Vec<CPoint>> = [0.0, 5.0, 10.0]
            .iter()
            .map(|&u| {
                [0.0f64, 3.0, 6.0, 9.0, 12.0]
                    .iter()
                    .map(|&y| CPoint::new(u, y, (y - 6.0).max(0.0) * slope, 1.0))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            2,
            vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        )
        .expect("sheet net");
        let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
        // the plane y = 2 x + 1, upright
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 1.0, 0.0),
            Vec3::new(1.0, 2.0, 0.0).unitize().expect("u"),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-2.0, -5.0, 20.0, 5.0),
        ));
        let d0 = sheet.natural_uv_domain_with_nurb(&k).expect("d0");
        let d1 = plane.natural_uv_domain_with_nurb(&k).expect("d1");
        for swapped in [false, true] {
            let ((a, da), (b, db)) = if swapped {
                ((&plane, &d1), (&sheet, &d0))
            } else {
                ((&sheet, &d0), (&plane, &d1))
            };
            let sols = a
                .global_surface_intersect(&k, da, b, db, [true, true], Some(1e-5), None)
                .expect("intersect");
            assert_eq!(sols.curves_3d.len(), 1, "swapped {swapped}");
            let CurveKind::BSpline(curve) = sols.curves_3d[0].kind() else {
                panic!("expected a B-spline curve");
            };
            let (knots, _) = curve.knots(None).expect("knots");
            let ivl = curve.natural_interval();
            for &knot in knots.iter().filter(|&&t| t > ivl.min() && t < ivl.max()) {
                let left = curve.evaluate(knot, 1, false, false).expect("left")[1]
                    .unitize()
                    .expect("left tangent");
                let right = curve.evaluate(knot, 1, true, false).expect("right")[1]
                    .unitize()
                    .expect("right tangent");
                assert!(
                    left.dot(right) > COSINE_TOL,
                    "a kink at {knot}, swapped {swapped}"
                );
            }
            for i in 0..=2000 {
                let t = ivl.min() + f64::from(i) / 2000.0 * ivl.length();
                let p = curve.evaluate_point(t).expect("sample");
                let off = (p.y - 2.0 * p.x - 1.0)
                    .abs()
                    .max((p.z - (p.y - 6.0).max(0.0) * slope).abs());
                assert!(off < 2e-5, "{off:e} from the broken line at {t}");
            }
        }
    }

    /// Regression for #32914 follow-ups:
    /// 1. A step starting within parameter zero of a `C0` knot line is leaving that line, not
    ///    crossing it, so `crossed_sorted` must not clip it back onto the knot.
    /// 2. At the intersection of two `C0` knot lines (`u = 1` and `v = 1`), touching `v = 1`
    ///    tangentially while crossing `u = 1` must still turn the corner across `u = 1`.
    #[test]
    fn touched_knot_line_does_not_cancel_crossed_corner_and_starting_on_knot_leaves() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;

        let k = Kernel::default();
        // Flat B-spline sheet on u, v in [0, 2] with C0 double knots at u = 1 and v = 1:
        // x(u) = 2u on [0, 1], 2 + 4(u - 1) on [1, 2]; y(v) = 2v on [0, 1], 2 + 4(v - 1) on [1, 2].
        let xs = [0.0, 1.0, 2.0, 4.0, 6.0];
        let ys = [0.0, 1.0, 2.0, 4.0, 6.0];
        let rows: Vec<Vec<CPoint>> = xs
            .iter()
            .map(|&x| ys.iter().map(|&y| CPoint::new(x, y, 0.0, 1.0)).collect())
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        )
        .expect("sheet net");
        let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
        let d0 = sheet.natural_uv_domain_with_nurb(&k).expect("d0");

        // 1. Starting within parameter zero of v = 1 must not report a crossing of v = 1.
        let kl = KnotLines::of_trace(&k, &sheet, &d0).expect("kl");
        assert!(
            kl.crossed_sorted(Point2::new(0.5, 1.0 + 1e-13), Point2::new(0.5, 0.2))
                .is_empty(),
            "departing from within zero of a knot line must not clip back onto it"
        );
        assert_eq!(
            kl.crossed_sorted(Point2::new(0.5, 0.2), Point2::new(0.5, 1.5))
                .len(),
            1
        );

        // 2. Parabolic cylinder y = 2 - 0.25 * (x - 2)^2 extruded in z in [-1, 1].
        // Exact quadratic Bezier for x in [0, 4]: (0, 1), (2, 3), (4, 1) -> midpoint (2, 2).
        let p_rows: Vec<Vec<CPoint>> = [(0.0, 1.0), (2.0, 3.0), (4.0, 1.0)]
            .iter()
            .map(|&(x, y)| {
                [-1.0, 1.0]
                    .iter()
                    .map(|&z| CPoint::new(x, y, z, 1.0))
                    .collect()
            })
            .collect();
        let p_net = NlSurface::new(
            p_rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .expect("parabola net");
        let para = Surface::from(BSplineSurface::from_nurb(p_net, false));
        let d1 = para.natural_uv_domain_with_nurb(&k).expect("d1");

        let sols = sheet
            .global_surface_intersect(&k, &d0, &para, &d1, [true, true], Some(1e-5), None)
            .expect("intersect");
        assert_eq!(sols.curves_3d.len(), 1, "expected one intersection curve");
        let uv_curve = sols.surface1_uv_curves[0].as_ref().expect("uv1");
        let CurveKind::BSpline(uv_trim) = uv_curve.kind() else {
            panic!("expected B-spline UV trim");
        };
        let (knots, _) = uv_trim.knots(None).expect("knots");
        let mut found_speed_jump = false;
        for &knot in &knots {
            if knot > knots[0] && knot < *knots.last().expect("last") {
                let pt = uv_trim.evaluate_point(knot).expect("eval knot");
                if (pt.x - 1.0).abs() < 1e-8 && (pt.y - 1.0).abs() < 1e-6 {
                    let dl = uv_trim.evaluate(knot, 1, false, false).expect("left")[1].length();
                    let dr = uv_trim.evaluate(knot, 1, true, false).expect("right")[1].length();
                    let ratio = dl.max(dr) / dl.min(dr).max(1e-30);
                    if ratio > 1.8 && ratio < 2.2 {
                        found_speed_jump = true;
                    }
                }
            }
        }
        assert!(
            found_speed_jump,
            "crossing u = 1 while touching v = 1 must keep the 2x UV speed jump corner at (1, 1); knots={knots:?}"
        );
    }

    /// #38296: two lines nearer each other than the parameter zero (3.6e-8 here) are two lines.
    /// The trace stops on the second of a pair with that line's own two sides, and does not take
    /// the end of the long span between the pairs from beyond the first, where the sheet is three
    /// times slower: that trim was `4/27 (6/2 - 1) 6 = 1.8` off its curve.
    ///
    /// Flat sheet `x = u`, `y = y(v)`, with `C0` knot lines at `v = 1`, `1 + gap`, `2`, `2 + gap`.
    /// The plane meets it in a straight line from `(0, 2 - ds)` to `(10, 8 + rise + ds)`.
    #[test]
    fn trim_between_two_pairs_of_near_knot_lines_follows_its_curve() {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let mut bad = Vec::new();
        for gap in [1e-8, 2e-8, 2.5e-8, 3e-8, 4e-8, 6e-8, 1e-7, 1e-6] {
            for speed in [1.0, 6.0, 10.0, 30.0] {
                for ds in [3e-8, 1e-7, 5e-7, 2e-6, 5e-6] {
                    let rise = gap * speed;
                    let (v2, y2, v4, y4) = (1.0 + gap, 2.0 + rise, 2.0 + gap, 8.0 + rise);
                    let ys = [
                        0.0,
                        1.0,
                        2.0,
                        2.0 + 0.5 * rise,
                        y2,
                        0.5 * (y2 + 8.0),
                        8.0,
                        8.0 + 0.5 * rise,
                        y4,
                        y4 + 1.0,
                        y4 + 2.0,
                    ];
                    let rows: Vec<Vec<CPoint>> = [0.0, 5.0, 10.0]
                        .iter()
                        .map(|&x| ys.iter().map(|&y| CPoint::new(x, y, 0.0, 1.0)).collect())
                        .collect();
                    let us = vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0];
                    let vs = vec![
                        0.0, 0.0, 0.0, 1.0, 1.0, v2, v2, 2.0, 2.0, v4, v4, 3.0, 3.0, 3.0,
                    ];
                    let net = NlSurface::new(rows, 2, 2, us, vs).expect("net");
                    let sheet = Surface::from(BSplineSurface::from_nurb(net, false));
                    let (y0, slope) = (2.0 - ds, (y4 + ds - (2.0 - ds)) / 10.0);
                    let plane = Surface::from(Plane::new(
                        Point3::new(0.0, y0, 0.0),
                        Vec3::new(1.0, slope, 0.0).unitize().expect("u"),
                        Vec3::new(0.0, 0.0, 1.0),
                        Vec2::new(1.0, 1.0),
                        &Extent2d::from_bounds(-2.0, -5.0, 20.0, 5.0),
                    ));
                    let d0 = sheet.natural_uv_domain_with_nurb(&k).expect("d0");
                    let d1 = plane.natural_uv_domain_with_nurb(&k).expect("d1");
                    let sols = sheet
                        .global_surface_intersect(
                            &k,
                            &d0,
                            &plane,
                            &d1,
                            [true, true],
                            Some(1e-5),
                            None,
                        )
                        .expect("intersect");
                    assert_eq!(sols.curves_3d.len(), 1);
                    let CurveKind::BSpline(curve) = sols.curves_3d[0].kind() else {
                        panic!("expected a B-spline curve");
                    };
                    let CurveKind::BSpline(trim) =
                        sols.surface1_uv_curves[0].as_ref().expect("trim").kind()
                    else {
                        panic!("expected a B-spline trim");
                    };
                    let ivl = trim.natural_interval();
                    // how far the trim's image is from the curve, and the curve from the plane
                    let (mut trim_off, mut worst_x, mut curve_off) = (0.0_f64, 0.0, 0.0_f64);
                    for i in 0..=4000 {
                        let t = ivl.min() + f64::from(i) / 4000.0 * ivl.length();
                        let uv = trim.evaluate_point(t).expect("uv");
                        let at = curve.evaluate_point(t).expect("at");
                        let on = sheet
                            .evaluate_point(&k, Point2::new(uv.x, uv.y))
                            .expect("on");
                        let (apart, residual) = (on.distance(at), at.y - (y0 + slope * at.x));
                        // `max` and `>` would pass over a NaN
                        assert!(
                            apart.is_finite() && residual.is_finite(),
                            "gap {gap:e} speed {speed} ds {ds:e}: not finite at {t}"
                        );
                        if apart > trim_off {
                            (trim_off, worst_x) = (apart, at.x);
                        }
                        curve_off = curve_off.max(residual.abs());
                    }
                    // the plane crosses the whole width, so the trace ends at x = 0 and x = 10
                    let [a, b] = [ivl.min(), ivl.max()].map(|t| {
                        let uv = trim.evaluate_point(t).expect("uv");
                        sheet
                            .evaluate_point(&k, Point2::new(uv.x, uv.y))
                            .expect("on")
                            .x
                    });
                    let at_ends = |a: f64, b: f64| a.abs() <= 1e-5 && (b - 10.0).abs() <= 1e-5;
                    let whole = at_ends(a, b) || at_ends(b, a);
                    if !whole || trim_off.max(curve_off) > 2e-5 {
                        bad.push(format!(
                            "gap {gap:e} speed {speed} ds {ds:e}: trim {trim_off:.1e} at x {worst_x:.2}, curve {curve_off:.1e}, ends at x {a} and {b}"
                        ));
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} of 160 wrong:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }
}
