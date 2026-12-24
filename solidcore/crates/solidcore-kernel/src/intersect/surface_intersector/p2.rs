//! `SmSurfaceIntersector`, part 2: the evaluation of an intersection point
//! ([`SurfaceIntersector::compute_point_values`]) and of a fillet-law point, the
//! classification of boundary start points, the boundary bounding-plane disjointness
//! and grazing test, and the flushing of a traced curve into B-spline curves.
//!
//! Upstream: `source/SMLib/src/SmSurfaceIntersector.cpp`.
//!
//! | Rust                                                           | Upstream                                              |
//! |----------------------------------------------------------------|-------------------------------------------------------|
//! | [`SurfaceIntersector::do_boundary_plane_test`], [`BoundaryPlaneTestResult`] | `DoBoundaryPlaneTest`, `SmBoundaryPlaneTestResult` |
//! | [`SurfaceIntersector::compute_point_values`]                   | `ComputePointValues`                                  |
//! | [`SurfaceIntersector::flush_curve`], [`TsectCurves`]           | `FlushCurve` and its output arrays                    |
//! | [`SurfaceIntersector::compute_law_point_values`], [`compute_law_point_values_with`], [`LawPointOptions`] | `ComputeLawPointValues`                        |
//! | [`SurfaceIntersector::classify_boundary_start_point_intersection`] | `ClassifyBoundaryStartPointIntersection`          |
//! | [`is_point_unique`]                                            | `sm_IsPointUnique` (static)                           |
//!
//! Deviations:
//! - **Outputs.** Out-params become return values; the output arrays of `FlushCurve`
//!   and `DoBoundaryPlaneTest` (`r3DCurves`, the two UV curve arrays, `rCurveTypes`,
//!   `rDeviations`) are the fields of one [`TsectCurves`] (`DoBoundaryPlaneTest` has
//!   no UV curves and leaves them alone). `SmBoundaryPlaneTestResult` (declared in
//!   `SmSurfaceCache.h`, no functions) is defined here.
//! - **Points.** `ComputePointValues` and `ClassifyBoundaryStartPointIntersection`
//!   take the point (and the optional previous point) by reference, as upstream,
//!   instead of an arena [`TsectId`](super::p1::TsectId). The previous point is only read
//!   (`StepBackFromSingularity` steps off the current point).
//! - **Virtuals.** `ComputePointValues`, `FlushCurve`, `ComputeSingularityPoint` and
//!   `ComputePointValuesDelta` are virtual upstream; the `SmSurfaceIntersector` bodies
//!   are ported (the derived intersectors are other units), except that
//!   `ComputePointValues` calls the `SmAdvSurfaceIntersector` override of
//!   `ComputeSingularityPoint` on an intersector made by
//!   `AdvSurfaceIntersector::new` (its `advanced` flag). The recursive call of
//!   `ComputePointValues` passes no previous point, so it recurses at most once.
//! - **Loop bound.** The gap-function walk of
//!   `ClassifyBoundaryStartPointIntersection` grows its step by 5 per sample and
//!   upstream ends it only when a sample leaves a domain. With a zero UV tangent on
//!   both surfaces no sample ever does: the samples stay at the point until `delta`
//!   overflows to `inf` (about 440 samples), after which `0 * inf` is NaN and
//!   `ContainsPoint2d` treats a NaN point as inside, so upstream never ends. It stops
//!   with `SM_ERR` after [`MAX_GAP_SAMPLES`] samples (upstream classifies a side in a
//!   handful).
//! - **Fillet laws.** The law is passed separately from [`LawPointOptions`] as
//!   `&mut FilletLaw` (its evaluation caches a B-spline law's extension, through a
//!   `const` cast upstream). `ComputeLawPointValues` is the driver
//!   [`compute_law_point_values_with`]: its `EvaluateLawPoint` and
//!   `ComputePointValuesDelta` calls are virtual (`IntersectorVirtuals`, part 4). The
//!   curve parameter the basic `EvaluateLawPoint` never sets (an uninitialised
//!   `double` upstream) is stored as `SM_UNDEF_DOUBLE`. A failing
//!   `ComputePointValuesDelta` retries, except `Unported`, which propagates.
//! - **Unported callees.** `SmSurface::IsSingularity` of a surface that is not a
//!   plane and `SmSurface::LocalPointSolve` (`surface.surface_p5`) return
//!   [`SolidError::Unported`], which always propagates (also where upstream ignores
//!   the status).
//! - **Short last span (solidcore-native).** (WR-697 addendum, end-rib flush merge)
//!   `FlushCurve` merges a last span shorter
//!   than a tenth of the one before only when the merged span passes the trace's span
//!   test (`SurfaceIntersector::span_keeps_accuracy`); the fork (18e96f1) merges it
//!   untested, as pinned SMLib does.
//! - **A point at a pole is the pole (not upstream).** A trace point that
//!   `ComputePointValues` finds singular on a surface and that lies on that surface's
//!   degenerate boundary (within the UV tolerance `TestPoint` reads "on a boundary" with)
//!   is given the boundary's parameter across it, the pole as its point on that surface,
//!   and the pole's foot on the other surface
//!   ([`SurfaceIntersector::place_at_pole`]): the curves that end at one pole end at one
//!   point, and their trims end on the degenerate boundary, before
//!   `StepBackFromSingularity` places the singular parameter along the curve's tangent
//!   (part 1).
//! - **An end of a grazing curve that cannot be classified (not upstream,
//!   solidcraft#27907).** `DoBoundaryPlaneTest` types a shared boundary curve from the
//!   types of its two ends and ignores the status of their `ComputePointValues`. Here an
//!   end the singularity handling refuses as a tangent contact it cannot trace through
//!   counts as a point of a tangent curve (`SurfaceIntersector::grazing_end_type`): the
//!   curve is already found, so the refusal no longer fails the whole intersection. Any
//!   other error is passed on.
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks (graphics, dumps) and the
//!   `SM_ASSERT`s (no-ops in release builds).

use core::cmp::Ordering;

use crate::blend::fillet_law::FilletLaw;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::curve::hermite_curve::HermiteCurve;
use crate::error::intersect::IntersectFailure;
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::matrix::Matrix;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::geom::tol::are_same;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::surface::p2::{drop_vectors, TsectCurveType, B_SPLINE_SURFACE_TYPE};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::PatchBoundaryBoundingPlanes;

use super::p1::{
    flush_crv, span_speed, IntersectionPointType, SrfIndex, SurfaceIntersector, TsectPnt,
};
use super::p4::IntersectorVirtuals;
use super::sphere_span;

const OP_CPV: &str = "intersect::surface_intersector::p2::SurfaceIntersector::compute_point_values";
const OP_SING: &str =
    "intersect::surface_intersector::p2::SurfaceIntersector::compute_singularity_point";
const OP_BPT: &str =
    "intersect::surface_intersector::p2::SurfaceIntersector::do_boundary_plane_test";
const OP_LAW: &str =
    "intersect::surface_intersector::p2::SurfaceIntersector::compute_law_point_values";
const OP_FLUSH: &str = "intersect::surface_intersector::p2::SurfaceIntersector::flush_curve";
const OP_CLASSIFY: &str = "intersect::surface_intersector::p2::SurfaceIntersector::classify_boundary_start_point_intersection";

/// `SM_PB_SAMPLECOUNT`: sample points per boundary bounding plane.
const PB_SAMPLE_COUNT: usize = crate::surface::surface_cache::p1::PB_SAMPLE_COUNT;

/// Most gap-function samples per side in
/// [`SurfaceIntersector::classify_boundary_start_point_intersection`] before it gives
/// up with `SM_ERR` (upstream has no bound; it needs a handful).
pub const MAX_GAP_SAMPLES: usize = 2000;

/// `SM_DEG2RAD(deg)`.
fn deg2rad(deg: f64) -> f64 {
    deg * (PI / 180.0)
}

/// A status upstream ignores (`Unported` propagates).
fn ignored<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The result of [`SurfaceIntersector::do_boundary_plane_test`]
/// (`SmBoundaryPlaneTestResult`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryPlaneTestResult {
    /// `SM_BR_GRAZE`: a pair of boundary bounding planes coincides and the surfaces
    /// are on opposite sides of it.
    Graze = 0,
    /// `SM_BR_DISJOINT`: a pair of boundary bounding planes is parallel and the
    /// surfaces are off the region between them.
    Disjoint = 1,
    /// `SM_BR_UNKNOWN`: an intersection is possible.
    Unknown = 2,
}

/// Intersection curves as upstream accumulates them in its output arrays: the 3D
/// curves, the UV curves on each surface, and each curve's type and deviation.
#[derive(Debug, Clone, Default)]
pub struct TsectCurves {
    /// `r3DCurves`.
    pub curves_3d: Vec<Curve>,
    /// `rSurface1UVCurves`, `rSurface2UVCurves`.
    pub uv_curves: [Vec<Curve>; 2],
    /// `rCurveTypes`.
    pub curve_types: Vec<TsectCurveType>,
    /// `rDeviations`.
    pub deviations: Vec<f64>,
}

/// The guess UV points `crUV0`, `crUV1` of [`compute_law_point_values_with`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LawGuess {
    /// Points of their own (`SplitSpan`, a caller's values).
    Given([Point2; 2]),
    /// `rTsectPnt.UVPos(0)`, `rTsectPnt.UVPos(1)` of the point being computed, as
    /// `DoLawIntersection` passes them: references upstream, so a try whose
    /// `ComputePointValuesDelta` fails after writing the point's UV points (the
    /// fillet intersector's does) changes the guesses of the next try.
    PointUvs,
}

/// The fillet-law inputs of [`SurfaceIntersector::compute_law_point_values`] (the
/// law itself, `crLawCurve`, is passed separately as `&mut FilletLaw`).
#[derive(Debug, Clone, Copy)]
pub struct LawPointOptions<'a> {
    /// `bLawOrient`: the parameters run from the interval end to its start.
    pub law_orient: bool,
    /// `crPointCurve`: the fillet edge curve (arc length parameterised).
    pub point_curve: &'a Curve,
    /// `crPointCurveInterval`: the range of the fillet edge.
    pub point_curve_interval: Extent1d,
    /// `caNormals`: the plane normals at the interval ends, used when
    /// `average_normals`.
    pub normals: [Vec3; 2],
    /// `bAverageNormals`: interpolate `normals` instead of using the curve tangent.
    pub average_normals: bool,
    /// `dSurfaceOrientations`: the offset direction (`-1` or `1`) of each surface.
    pub surface_orientations: [f64; 2],
}

/// The test of `ComputePointValues` step 3.a: the starter direction leaves a
/// surface at a natural boundary.
fn leaves_domain(p: &TsectPnt) -> bool {
    use crate::geom::extent1d::ExtentPointType::{End, Start};
    let bad = |s: SrfIndex| {
        let d = p.uv_deriv(s);
        (p.u_param_type(s) == Start && not_ge(d.x, -EFF_ZERO))
            || (p.u_param_type(s) == End && not_le(d.x, EFF_ZERO))
            || (p.v_param_type(s) == Start && not_ge(d.y, -EFF_ZERO))
            || (p.v_param_type(s) == End && not_le(d.y, EFF_ZERO))
    };
    bad(SrfIndex::First) || bad(SrfIndex::Second)
}

/// `!(a >= b)` (true for NaN).
fn not_ge(a: f64, b: f64) -> bool {
    !matches!(a.partial_cmp(&b), Some(Ordering::Greater | Ordering::Equal))
}

/// `!(a <= b)` (true for NaN).
fn not_le(a: f64, b: f64) -> bool {
    !matches!(a.partial_cmp(&b), Some(Ordering::Less | Ordering::Equal))
}

/// `smsurf_DropVectors(du, dv, 1, &CrvDeriv, &UVDeriv(srf))` for both surfaces.
pub(super) fn drop_crv_deriv(p: &mut TsectPnt) -> Result<()> {
    for s in [SrfIndex::First, SrfIndex::Second] {
        let v = drop_vectors(p.srf_du(s), p.srf_dv(s), &[p.crv_deriv()])?;
        *p.uv_deriv_mut(s) = v.first().copied().unwrap_or(Vec2::new(0.0, 0.0));
    }
    Ok(())
}

/// `AngleBetween` of the surface normals, folded into `[0, PI/2]`.
fn normal_angle(p: &mut TsectPnt) -> Result<()> {
    p.tangent_plane_angle_rad = p
        .srf_norm(SrfIndex::First)
        .angle_between(p.srf_norm(SrfIndex::Second))?;
    if p.tangent_plane_angle_rad > PI / 2.0 {
        p.tangent_plane_angle_rad = PI - p.tangent_plane_angle_rad;
    }
    Ok(())
}

const fn other(s: SrfIndex) -> SrfIndex {
    match s {
        SrfIndex::First => SrfIndex::Second,
        SrfIndex::Second => SrfIndex::First,
    }
}

impl SurfaceIntersector<'_> {
    /// Disjointness and grazing test from the boundary bounding planes of both
    /// surfaces (`DoBoundaryPlaneTest`). Only B-spline surfaces (and planes, a
    /// B-spline kind upstream) have control polygons; for other kinds the answer is
    /// [`BoundaryPlaneTestResult::Unknown`].
    ///
    /// For every pair of planar boundaries whose plane normals are opposite within
    /// `1e-4` (as a dot product): when every sample point of each boundary is beyond
    /// the other boundary's plane (by the planes' tolerances, at least
    /// `min(1e-2, tol_3d / |bbox|) / 1e5`, scaled by the base points' size) the
    /// surfaces are [`BoundaryPlaneTestResult::Disjoint`]; a pair that overlaps by more
    /// than `min(1e-2, tol_3d / |bbox|) / 100` is skipped; otherwise the surfaces
    /// [`BoundaryPlaneTestResult::Graze`]: the two boundary curves are intersected and
    /// each point solution becomes a degenerate curve (type touching), each range a
    /// copy of the first boundary curve trimmed to it (type coincident, tangent or
    /// crossing from the point types of its end points), appended to `out` with its
    /// deviation.
    ///
    /// # Errors
    ///
    /// Those of the bounding planes, the boundary curves, the curve intersection and
    /// the degenerate curve upstream checks; [`SolidError::Unported`] from unported
    /// callees.
    #[allow(clippy::too_many_lines)]
    pub fn do_boundary_plane_test(
        &self,
        k: &Kernel,
        planes1: &mut PatchBoundaryBoundingPlanes,
        planes2: &mut PatchBoundaryBoundingPlanes,
        tol_3d: f64,
        bbox: &Extent3d,
        out: &mut TsectCurves,
    ) -> Result<BoundaryPlaneTestResult> {
        // hard coded tolerances
        let size = bbox.size().length();
        let angle_tol = 1e-4; // -hof- ??
        let distance_tol = min_f(1e-2, tol_3d / size) / 100.0; // used for plane coincidence -hof- ??

        // locals
        let surf1 = self.surface(SrfIndex::First);
        let surf2 = self.surface(SrfIndex::Second);

        // Control polygons are not available for general surfaces: bail out if not
        // a BSplineSurface (SM_CAST_PTR(SmBSplineSurface, ..): every kind derived from
        // it, planes, cones, spheres, tori and surfaces of revolution and extrusion;
        // curve-bounded, STEP, offset and volume surfaces derive from SmSurface only)
        let is_bss = |s: &Surface| s.is_kind_of(B_SPLINE_SURFACE_TYPE);
        if !is_bss(surf1)? || !is_bss(surf2)? {
            return Ok(BoundaryPlaneTestResult::Unknown);
        }

        // for all combinations of boundaries between both surfaces
        for ii in 0..4 {
            // get surf1 ith boundary planarity (and plane values when it is)
            let bp1 = planes1.nth_bounding_plane(k, surf1, ii)?;
            for jj in 0..4 {
                // get surf2 jth boundary planarity (and plane values when it is)
                let bp2 = planes2.nth_bounding_plane(k, surf2, jj)?;

                // skip cases that are not planar/planar
                let (Some(p1), Some(p2)) = (bp1.plane.as_ref(), bp2.plane.as_ref()) else {
                    continue;
                };
                if !bp1.plane_exists || !bp2.plane_exists {
                    continue;
                }

                // The plane normals point 'off the material': they must be opposite
                // and parallel to within tolerance
                let dot_discr = p1.normal.dot(p2.normal);
                if dot_discr > -1.0 + angle_tol {
                    continue;
                }

                // check for disjoint or overlap cases
                let mut disjoint = true;
                let mut overlap = false;
                let max1 = p1.base_point.max_dimension();
                let max2v = p2.base_point.max_dimension();
                let tol_sum = max2(distance_tol / 1000.0, p1.tolerance + p2.tolerance)
                    * (1.0 + max2(max1, max2v));
                for smp in 0..PB_SAMPLE_COUNT {
                    let s1 = p1.sample_points.get(smp).copied().unwrap_or(Vec3::UNDEF);
                    let s2 = p2.sample_points.get(smp).copied().unwrap_or(Vec3::UNDEF);
                    let signed_plane_dist2 = p2.normal.dot(s1 - p2.base_point);
                    let signed_plane_dist1 = p1.normal.dot(s2 - p1.base_point);

                    // check for non Disjoint boundary surfaces (overlapping or coincident)
                    if signed_plane_dist2 <= tol_sum || signed_plane_dist1 <= tol_sum {
                        disjoint = false;
                    }

                    // check for Overlapping surfaces
                    if signed_plane_dist1 < -distance_tol || signed_plane_dist2 < -distance_tol {
                        overlap = true;
                        break;
                    }
                }

                // disjoint Surface Bounding planes - no intersection possible
                if disjoint {
                    return Ok(BoundaryPlaneTestResult::Disjoint);
                }

                // overlapping Surface Bounding planes - go onto next boundary plane pair
                if overlap {
                    continue;
                }

                // grazing or 'coincident boundary planes': load the output with the
                // natural boundary curve/curve intersections and return.
                let bsc1 = planes1.create_boundary_curve_for_index(k, surf1, ii)?;
                let bsc2 = planes2.create_boundary_curve_for_index(k, surf2, jj)?;
                let (min1, max1p) = planes1.boundary_uv_end_points(ii);
                let (min2, max2p) = planes2.boundary_uv_end_points(jj);

                // Intersect Curves
                let ivl1 = bsc1.natural_interval();
                let ivl2 = bsc2.natural_interval();
                let crv1 = bsc1.clone();
                let crv2 = bsc2;
                let opts = CurveIntersectOptions {
                    skip_global_coincidence_check: false,
                    handles: [
                        Some(BoundaryCurve(0, Some(ivl1))),
                        Some(BoundaryCurve(1, Some(ivl2))),
                    ],
                    analytic_handles: [Some(BoundaryCurve(2, None)), Some(BoundaryCurve(3, None))],
                };
                let solutions =
                    crv1.global_curve_intersect(k, &ivl1, &crv2, &ivl2, distance_tol, &opts)?;

                // all done for no intersections
                if solutions.as_slice().is_empty() {
                    return Ok(BoundaryPlaneTestResult::Graze);
                }

                // for every solution
                for sol in solutions.as_slice() {
                    let start0 = sol.start.parameters.first().copied().unwrap_or(0.0);
                    if sol.solution_type == SolutionType::SingleValue {
                        // single point intersection - output a degenerate curve
                        let solution_point = bsc1.evaluate_point(k, start0)?;
                        let degenerate = BSplineCurve::create_degenerate_curve(3, solution_point)?;
                        out.curves_3d.push(Curve::from(degenerate));
                        out.curve_types.push(TsectCurveType::Touching);
                        out.deviations.push(sol.start.solution_value);
                    } else {
                        // interval intersection - a boundary curve trimmed to it
                        let start_param1 = start0;
                        let mut start_param2 = sol.start.parameters.get(1).copied().unwrap_or(0.0);
                        let end_param1 = sol.end.parameters.first().copied().unwrap_or(0.0);
                        let mut end_param2 = sol.end.parameters.get(1).copied().unwrap_or(0.0);
                        if start_param2 > end_param2 {
                            core::mem::swap(&mut start_param2, &mut end_param2);
                        }
                        let mut trim_ivl1 = Extent1d::from_min_max(start_param1, end_param1);
                        let trim_ivl2 = Extent1d::from_min_max(start_param2, end_param2);

                        // for nonZero intersection intervals
                        if trim_ivl1.length() > EFF_ZERO {
                            // copy and trim the Surf1->NaturalBoundaryCurve (status
                            // ignored; may snap the interval to knots)
                            // (`new SmBSplineCurve(*pBSC1)`: a plain B-spline copy)
                            let mut bsc =
                                crate::surface::surface_cache::p1::copy_as_bspline(&bsc1)?;
                            // (passed on, fork bcc6f01)
                            bsc.trim(k, &mut trim_ivl1, TrimMode::Notify)?;

                            // get SurfacePoints for each interval endPoint
                            let (s0, e0) = if are_same(min1.x, max1p.x) {
                                (
                                    Point2::new(min1.x, trim_ivl1.min()),
                                    Point2::new(max1p.x, trim_ivl1.max()),
                                )
                            } else {
                                (
                                    Point2::new(trim_ivl1.min(), min1.y),
                                    Point2::new(trim_ivl1.max(), max1p.y),
                                )
                            };
                            let (s1, e1) = if are_same(min2.x, max2p.x) {
                                (
                                    Point2::new(min2.x, trim_ivl2.min()),
                                    Point2::new(max2p.x, trim_ivl2.max()),
                                )
                            } else {
                                (
                                    Point2::new(trim_ivl2.min(), min2.y),
                                    Point2::new(trim_ivl2.max(), max2p.y),
                                )
                            };

                            // get endPoint SurfaceValues (upstream ignores the statuses;
                            // see `grazing_end_type`)
                            let start_type = self.grazing_end_type(k, [s0, s1])?;
                            let end_type = self.grazing_end_type(k, [e0, e1])?;

                            // classify IntersectionCurve from its endPoint classifications
                            let ty = if start_type == IntersectionPointType::Coincidence
                                && end_type == IntersectionPointType::Coincidence
                            {
                                TsectCurveType::Coincident
                            } else if start_type >= IntersectionPointType::TangentCurve
                                && end_type >= IntersectionPointType::TangentCurve
                            {
                                TsectCurveType::Tangent
                            } else {
                                TsectCurveType::Crossing
                            };

                            // output the curve
                            out.curves_3d.push(bsc);
                            out.curve_types.push(ty);
                            out.deviations
                                .push(max2(sol.start.solution_value, sol.end.solution_value));
                        }
                    }
                }

                // all done - the case is grazing and all intersections have been output
                return Ok(BoundaryPlaneTestResult::Graze);
            }
        }

        // no pair of surface natural boundaries were found to be grazing
        let _ = OP_BPT;
        Ok(BoundaryPlaneTestResult::Unknown)
    }

    /// The type of the point at `uv_values`, an end of a boundary curve that
    /// [`SurfaceIntersector::do_boundary_plane_test`] found lying on both surfaces
    /// ([`SurfaceIntersector::compute_point_values`] with no previous point). Not upstream
    /// (solidcraft#27907): an end where the normals are parallel and the singularity
    /// handling finds no direction to pursue ([`IntersectFailure::Tangent`]) is a point of
    /// a tangent curve. That refusal says a curve cannot be traced through the contact,
    /// and none is traced here: the curve through the point is the boundary the two
    /// surfaces share, and they are tangent at this point of it. An advanced
    /// intersector reports every failure of its singularity handling as that refusal
    /// and keeps the failure as its cause, so only a refusal with no other cause
    /// counts ([`is_tangent_refusal`]).
    ///
    /// # Errors
    ///
    /// Those of [`SurfaceIntersector::compute_point_values`] but that refusal.
    fn grazing_end_type(
        &self,
        k: &Kernel,
        uv_values: [Point2; 2],
    ) -> Result<IntersectionPointType> {
        let mut point = TsectPnt::new();
        match self.compute_point_values(k, uv_values, &mut point, None, None) {
            Ok(()) => Ok(point.point_type),
            Err(e) if is_tangent_refusal(&e) => Ok(IntersectionPointType::TangentCurve),
            Err(e) => Err(e),
        }
    }

    /// Evaluates the intersection point at the UV points `uv_values` into `point`
    /// (`ComputePointValues`; upstream defaults `previous = NULL`, `step_size =
    /// NULL`): both surfaces' evaluation matrices (to second order) and unit normals,
    /// the UV classification against the domains, the curve point (the mean of the
    /// surface points) and deviation; unless the point is already singular, its type
    /// (crossing, else from the singularity handling) and the unit curve tangent
    /// `N0 x N1` (times the trace direction) — turned into both domains at a
    /// natural boundary for a start point (`previous` = `None`), or made consistent
    /// with `previous`. Near a surface singularity with `previous` and `step_size`
    /// the point steps back from it. Then the UV tangents and the normal angle; for a
    /// crossing point with normals within 3 degrees of a previous point a nearby
    /// tangency is sought.
    ///
    /// A curve tangent shorter than `start_parallel_tol_radians` makes a tangent
    /// point. `point` keeps what was computed before an error.
    ///
    /// # Errors
    ///
    /// Those of the surface evaluations and the vector drops; `SM_ERR` for a surface
    /// without a normal and from the (unimplemented) singularity point; the errors of
    /// `AngleBetween`; [`SolidError::Unported`] from unported callees.
    pub fn compute_point_values(
        &self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        step_size: Option<f64>,
    ) -> Result<()> {
        let left = (Side::Left, Side::Left);
        self.compute_point_values_on(k, uv_values, point, previous, step_size, [left; 2])
    }

    /// [`SurfaceIntersector::compute_point_values`] with each surface evaluated from the
    /// sides `sides` (its u side, its v side) of the knots at its UV point (not upstream,
    /// #18488: the two sides of a `C0` knot line the trace turns a corner on;
    /// upstream evaluates from the left, the span starting at the knot).
    #[allow(clippy::too_many_lines)]
    pub(crate) fn compute_point_values_on(
        &self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
        step_size: Option<f64>,
        sides: [(Side, Side); 2],
    ) -> Result<()> {
        // 1. For each surface, store UVPoint values and compute and save surface
        //    values (pos, 1st & 2nd derivs, and unitized normal).
        for ((s, uv), (u_side, v_side)) in [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(uv_values)
            .zip(sides)
        {
            *point.uv_pos_mut(s) = uv;
            let flags = EvaluateFlags {
                u_side,
                v_side,
                ..LEFT_UPPER
            };
            let exact = EvaluateFlags {
                u_side,
                v_side,
                ..LEFT_UPPER_EXACT
            };

            // load Surface eval matrix into the point
            let mut fast = [[Vec3::ZERO; 3]; 3];
            if let Ok(true) = self
                .surface(s)
                .second_partials_fast_into(k, uv, u_side, v_side, true, &mut fast)
            {
                let dst = point.srf_eval_matrix_mut(s);
                for (i, (drow, frow)) in dst.iter_mut().zip(&fast).enumerate() {
                    for (j, (d, f)) in drow.iter_mut().zip(frow).enumerate() {
                        if i + j <= 2 {
                            *d = *f;
                        }
                    }
                }
            } else {
                let m = match self.surface(s).evaluate(k, uv, 2, 2, flags) {
                    Ok(m) => m,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(e) => {
                        // upstream evaluates into the point's matrix before the zero
                        // tangent replacement fails: those exact derivatives stay
                        if let Ok(raw) = self.surface(s).evaluate(k, uv, 2, 2, exact) {
                            copy_upper_half(point.srf_eval_matrix_mut(s), &raw, 2);
                        }
                        return Err(e);
                    }
                };
                copy_upper_half(point.srf_eval_matrix_mut(s), &m, 2);
            }

            // store a unitized surface normal
            let mut norm = point.srf_du(s).cross(point.srf_dv(s));
            if norm.length_squared() < EFF_ZERO_SQ {
                // try to evaluate a normal for pole and singularity points
                // (`crSurface.EvaluateNormal(uv, TRUE, TRUE, ..)`, from the sides asked for)
                norm = self.surface(s).evaluate_normal(k, uv, u_side, v_side)?;

                // error case - surface point has no normal
                if norm.length_squared() < EFF_ZERO_SQ {
                    return Err(SolidError::intersect(
                        OP_CPV,
                        IntersectFailure::NoSurfaceNormal,
                    ));
                }
            }

            // save the unitized normal (status ignored)
            point.srf_eval_matrix_mut(s)[2][2] = norm.unitize_or_z();
        }

        // Classify the UVPoint Params
        let surfaces = [
            Some(self.surface(SrfIndex::First)),
            Some(self.surface(SrfIndex::Second)),
        ];
        point.classify_point_params(
            uv_values,
            surfaces,
            &self.uv_domains,
            self.this_approx_tol_3d,
        );

        // 2. CurvePoint = average of SurfacePoints
        point.curve_pv[0] =
            (point.srf_pos(SrfIndex::First) + point.srf_pos(SrfIndex::Second)) / 2.0;

        // init deviation with max distance between CrvPos and SurfacePoints
        point.deviation = point.crv_pos().distance(point.srf_pos(SrfIndex::First));

        // 3. for Points which are NOT already marked SM_IP_SINGULARITY
        if point.point_type != IntersectionPointType::Singularity {
            // assume crossing and compute the curve tangent direction
            point.point_type = IntersectionPointType::Crossing;
            point.curve_pv[1] = point
                .srf_norm(SrfIndex::First)
                .cross(point.srf_norm(SrfIndex::Second))
                * self.curve_trace_direction;

            // angle between normal vectors to test the crossing assumption
            normal_angle(point)?;

            match previous {
                None => {
                    // 3.a ensure the starter direction points into the surfaces
                    drop_crv_deriv(point)?;
                    if leaves_domain(point) {
                        // negate the xsect starter direction
                        point.uv_curve_pv[0][1] = -point.uv_curve_pv[0][1];
                        point.uv_curve_pv[1][1] = -point.uv_curve_pv[1][1];
                        point.curve_pv[1] = -point.curve_pv[1];
                    }
                }
                Some(prev) => {
                    // 3.b ensure trace direction is the same as the last
                    let same_dir = if prev.point_type == IntersectionPointType::Crossing {
                        let last_same_dir = 0.0
                            < prev.crv_deriv().dot(
                                prev.srf_norm(SrfIndex::First)
                                    .cross(prev.srf_norm(SrfIndex::Second)),
                            );
                        let this_same_dir = 0.0
                            < point.crv_deriv().dot(
                                point
                                    .srf_norm(SrfIndex::First)
                                    .cross(point.srf_norm(SrfIndex::Second)),
                            );
                        last_same_dir == this_same_dir
                    } else {
                        0.0 < prev.crv_deriv().dot(point.crv_deriv())
                    };
                    if !same_dir {
                        point.curve_pv[1] = -point.curve_pv[1];
                    }
                }
            }

            // 4. a very small tangent plane angle or curve tangent: a surface pole, or
            //    running into or along a tangent intersection
            if point.tangent_plane_angle_rad < self.start_parallel_tol_radians
                || point.crv_deriv().length() < self.start_parallel_tol_radians
                || previous.is_some_and(|p| p.point_type == IntersectionPointType::TangentCurve)
            {
                let at_singularity = match previous {
                    Some(_) => {
                        is_singularity(k, self.surface(SrfIndex::First), uv_values[0])?.0
                            || is_singularity(k, self.surface(SrfIndex::Second), uv_values[1])?.0
                    }
                    None => false,
                };
                if let (true, Some(prev)) = (at_singularity, previous) {
                    let last_vec = prev.crv_deriv();
                    let n0 = point.srf_norm(SrfIndex::First);
                    point.curve_pv[1] = n0.cross(last_vec).cross(n0);
                    point.point_type = IntersectionPointType::TangentCurve;
                } else {
                    // probably on an intersection singularity: its type and curve
                    // direction (tangent and coincident points are not traced)
                    // (virtual: the SmAdvSurfaceIntersector override on an advanced
                    // intersector; any failure is SM_ERR)
                    if self.advanced {
                        match self.adv_compute_singularity_point(
                            uv_values,
                            point,
                            previous.map(TsectPnt::crv_deriv),
                        ) {
                            Ok(()) => {}
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            Err(e) => {
                                return Err(Failure::new(OP_SING, IntersectFailure::Tangent)
                                    .caused_by(e)
                                    .into_error())
                            }
                        }
                    } else {
                        compute_singularity_point_base(uv_values, point, previous)?;
                    }
                    if point.point_type == IntersectionPointType::TangentPoint
                        || point.point_type == IntersectionPointType::Coincidence
                    {
                        return Ok(());
                    }
                }
            }
        }

        // if xSectTangent length is still bad, we have a TangentPoint intersection
        let tangent_length = point.crv_deriv().length();
        if tangent_length < self.start_parallel_tol_radians {
            point.point_type = IntersectionPointType::TangentPoint;
            return Ok(());
        }

        // the xSectCurve Tangent is not zero, so normalize it.
        point.curve_pv[1] /= tangent_length;

        // near-zero first derivatives: check for singularities (needs a previous
        // point and a step size)
        if let (Some(prev), Some(step)) = (previous, step_size) {
            for s in [SrfIndex::First, SrfIndex::Second] {
                let du_len_sq = point.srf_du(s).length_squared();
                let dv_len_sq = point.srf_dv(s).length_squared();
                if du_len_sq < EFF_ZERO_SQRT || dv_len_sq < EFF_ZERO_SQRT {
                    let uv = if s == SrfIndex::First {
                        uv_values[0]
                    } else {
                        uv_values[1]
                    };
                    let (sing, sing_dir) = is_singularity(k, self.surface(s), uv)?;
                    if sing {
                        // Not upstream: a point on the degenerate boundary is the pole
                        if self.place_at_pole(k, s, sing_dir, point)? {
                            return Ok(());
                        }
                        // step back along the 3D curve and recompute the tangents
                        let mut p = prev.clone();
                        self.step_back_from_singularity_points(
                            k, sing_dir, s, true, &mut p, point, step,
                        )?;
                    }
                }
            }
        }

        // 5. set IntersectCurve UV Tangents
        drop_crv_deriv(point)?;

        // 6. Compute/Store angle between normal vectors
        normal_angle(point)?;

        // 7. normals within 3 degrees: seek a nearby singular point
        if let Some(prev) = previous {
            if point.point_type == IntersectionPointType::Crossing
                && point.tangent_plane_angle_rad < deg2rad(3.0)
            {
                let mut found: Option<[f64; 4]> = None;

                // skip Previous Points of unknown or singular type
                if prev.point_type != IntersectionPointType::Unknown
                    && prev.point_type != IntersectionPointType::Singularity
                {
                    // domains centred on this point, large enough to include the
                    // previous point
                    let mut uv_domain1 = Extent2d::from_point(prev.uv_pos(SrfIndex::First));
                    let bigger1 = point.uv_pos(SrfIndex::First) - prev.uv_pos(SrfIndex::First);
                    let new_pnt1 = point.uv_pos(SrfIndex::First) + bigger1;
                    uv_domain1.add_point(self.uv_domains[0].clamp_point(new_pnt1));

                    let mut uv_domain2 = Extent2d::from_point(prev.uv_pos(SrfIndex::Second));
                    let bigger2 = point.uv_pos(SrfIndex::Second) - prev.uv_pos(SrfIndex::Second);
                    let new_pnt2 = point.uv_pos(SrfIndex::Second) + bigger2;
                    uv_domain2.add_point(self.uv_domains[1].clamp_point(new_pnt2));

                    // seek a point where the surfaces are parallel
                    found = surface_local_surface_solve_normalize(
                        k,
                        self.surface(SrfIndex::First),
                        &uv_domain1,
                        self.surface(SrfIndex::Second),
                        &uv_domain2,
                        EFF_ZERO_SQRT,
                        uv_domain1.evaluate(0.5, 0.5),
                        uv_domain2.evaluate(0.5, 0.5),
                    )?;
                }

                if let Some([a, b, c, d]) = found {
                    // the values of the parallel point (no previous point: no
                    // further recursion)
                    let uvs_found = [Point2::new(a, b), Point2::new(c, d)];
                    point.point_type = IntersectionPointType::Unknown;
                    self.compute_point_values(k, uvs_found, point, None, None)?;

                    // opposite tangents: invert and recompute the UV tangents
                    if prev.crv_deriv().dot(point.crv_deriv()) < 0.0 {
                        point.curve_pv[1] = -point.curve_pv[1];
                        drop_crv_deriv(point)?;
                    }
                } else if point.point_type == IntersectionPointType::Crossing
                    && point.tangent_plane_angle_rad < self.start_parallel_tol_radians
                {
                    // the surfaces are tangent: take the previous curve tangent
                    // (unitized, status ignored) and recompute the UV tangents
                    point.curve_pv[1] = prev.crv_deriv().unitize_or_z();
                    drop_crv_deriv(point)?;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Not upstream: places `point`, singular on surface `s` (collapsing along
    /// `sing_dir`), at the pole when it lies on that surface's degenerate boundary.
    ///
    /// A trace that runs into a pole, or passes it within the tolerance it refines with,
    /// ends a curve at a point `RefinePoint` put on the degenerate boundary only to within
    /// its convergence: its parameter across the boundary, its point on the other surface
    /// and so its curve point differ from those of another curve ending at the same pole
    /// by the solves' noise (1e-11 in UV, 1e-9 in 3D). The edges meeting at the pole are
    /// then trimmed short of their curves' ends by that much, and the trims end off the
    /// degenerate boundary, where nothing closes the face's loop along the pole: the body's
    /// volume enclosure, which bounds a closing segment on the pole only on the side
    /// itself, could not decide the volume's sign. The pole is one point. When the point's
    /// parameter across the boundary is within the UV tolerance `TestPoint` reads "on a
    /// boundary" with (`100 SM_EFF_ZERO` scaled by the domain), the point is the pole: that
    /// parameter is the boundary's, its point on `s` is the pole, its point on the other
    /// surface is the pole's foot there (`LocalPointSolve` from the refined point), and its
    /// curve point, deviation and tangent (`n0 x n1`, the sense kept) follow from those. A
    /// point off the boundary, a surface collapsing in both directions or neither, a pole
    /// whose foot is itself singular, and a point where an evaluation or the foot's solve
    /// fails or the foot has no normal are left as upstream leaves them. Where the
    /// surfaces are tangent at the pole the point is a tangent point, as
    /// `ComputePointValues` makes any point with a vanishing tangent, and `true` is
    /// returned (the caller returns at once).
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and [`SolidError::Cancelled`] from the evaluations and the
    /// solve.
    pub(super) fn place_at_pole(
        &self,
        k: &Kernel,
        s: SrfIndex,
        sing_dir: SurfParamType,
        point: &mut TsectPnt,
    ) -> Result<bool> {
        // a failed evaluation or solve leaves the point as upstream has it
        fn kept<T>(r: Result<T>) -> Result<Option<T>> {
            match r {
                Ok(x) => Ok(Some(x)),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(None),
            }
        }
        let (si, oi) = if s == SrfIndex::First {
            (0, SrfIndex::Second)
        } else {
            (1, SrfIndex::First)
        };
        let (Some(dom), Some(odom)) = (
            self.uv_domains.get(si).copied(),
            self.uv_domains.get(1 - si).copied(),
        ) else {
            return Ok(false);
        };
        let on_tol = EFF_ZERO * (1.0 + dom.max_dimension()) * 100.0;
        let mut uv = point.uv_pos(s);
        let (across, lo, hi) = match sing_dir {
            SurfParamType::U => (&mut uv.y, dom.min().y, dom.max().y),
            SurfParamType::V => (&mut uv.x, dom.min().x, dom.max().x),
            _ => return Ok(false),
        };
        if (*across - lo).abs() <= on_tol {
            *across = lo;
        } else if (*across - hi).abs() <= on_tol {
            *across = hi;
        } else {
            return Ok(false);
        }
        // a pole on the other surface's pole is left as upstream has it
        match kept(is_singularity(k, self.surface(oi), point.uv_pos(oi)))? {
            Some((false, _)) => {}
            _ => return Ok(false),
        }
        let Some(pole) = kept(self.surface(s).evaluate_point(k, uv))? else {
            return Ok(false);
        };
        let Some(Some([fu, fv])) = kept(surface_local_point_solve_normalize(
            k,
            self.surface(oi),
            &odom,
            pole,
            point.uv_pos(oi),
        ))?
        else {
            return Ok(false);
        };
        let foot = Point2::new(fu, fv);
        let Some(m) = kept(self.surface(oi).evaluate(k, foot, 2, 2, LEFT_UPPER))? else {
            return Ok(false);
        };
        let mut eval = *point.srf_eval_matrix(oi);
        copy_upper_half(&mut eval, &m, 2);
        let norm = eval[1][0].cross(eval[0][1]);
        if norm.length_squared() < EFF_ZERO_SQ {
            return Ok(false);
        }
        eval[2][2] = norm.unitize_or_z();
        *point.uv_pos_mut(s) = uv;
        point.srf_eval_matrix_mut(s)[0][0] = pole;
        *point.uv_pos_mut(oi) = foot;
        *point.srf_eval_matrix_mut(oi) = eval;
        point.curve_pv[0] =
            (point.srf_pos(SrfIndex::First) + point.srf_pos(SrfIndex::Second)) / 2.0;
        point.deviation = point.crv_pos().distance(point.srf_pos(SrfIndex::First));
        let mut tangent = point
            .srf_norm(SrfIndex::First)
            .cross(point.srf_norm(SrfIndex::Second));
        if tangent.dot(point.crv_deriv()) < 0.0 {
            tangent = -tangent;
        }
        // the surfaces tangent at the pole: a tangent point, as for any point
        let length = tangent.length();
        if length < self.start_parallel_tol_radians {
            point.curve_pv[1] = tangent;
            point.point_type = IntersectionPointType::TangentPoint;
            return Ok(true);
        }
        point.curve_pv[1] = tangent / length;
        Ok(false)
    }

    /// Flushes the traced curve (the curve points, which are unlinked) into `out`
    /// (`FlushCurve`): a 3D curve and the two UV curves, degree 3 piecewise C0
    /// B-splines sharing the knots (the curve parameters), with the curve's type and
    /// largest point deviation.
    ///
    /// A single point becomes degenerate curves (type touching) when it is a tangent
    /// point or unique ([`is_point_unique`] against the start points and the 3D
    /// curves' ends), and never when it is
    /// [`SurfaceIntersector::lone_start_on_found_curve`] (fix WR-76: a point of a curve
    /// already found, where upstream's uniqueness test, which reads only the found
    /// curves' ends, can call it a touching point). A curve whose consecutive points are all within
    /// `this_approx_tol_3d` is dropped. A last span shorter than a tenth of the one
    /// before is merged into it (only when the merged
    /// span passes `SurfaceIntersector::span_keeps_accuracy`). A crossing curve with
    /// more than one span whose normals stay within 5 degrees is near tangent.
    ///
    /// # Errors
    ///
    /// Those of the degenerate curves and of [`flush_crv`]; [`SolidError::Unported`]
    /// from the curve evaluations of [`is_point_unique`]; cancellation, and
    /// `IntersectFailed` for a UV trim on a sphere the monotone-sweep fit refuses
    /// ([`sphere_span::fit_monotone_sweep`]).
    pub fn flush_curve(&mut self, k: &Kernel, out: &mut TsectCurves) -> Result<()> {
        // take (and clear) the curve points
        let ids = core::mem::take(&mut self.curve_points);
        let pnts = ids
            .iter()
            .map(|&id| self.point(id).cloned())
            .collect::<Result<Vec<_>>>()?;

        let lone_start_on_found_curve = self.lone_start_on_found_curve.take();

        // check no points to flush.
        let Some(first) = pnts.first() else {
            return Ok(());
        };

        // fix (WR-76): a trace that stopped at its start point because its first span lies
        // on a found curve leaves a point of that curve, not a touching point
        if let [only] = ids.as_slice() {
            if lone_start_on_found_curve == Some(*only) {
                return Ok(());
            }
        }

        // When intersection is single point, output a degenerate curve
        if pnts.len() == 1 {
            let unique = first.point_type == IntersectionPointType::TangentPoint || {
                let starts = self
                    .start_points
                    .iter()
                    .map(|&id| self.point(id))
                    .collect::<Result<Vec<_>>>()?;
                is_point_unique(
                    k,
                    first.crv_pos(),
                    &starts,
                    &out.curves_3d,
                    self.this_approx_tol_3d,
                )?
            };
            if unique {
                let c3 = BSplineCurve::create_degenerate_curve(3, first.crv_pos())?;
                out.curves_3d.push(Curve::from(c3));
                let c0 = BSplineCurve::create_degenerate_curve(
                    2,
                    Vec3::from(first.uv_pos(SrfIndex::First)),
                )?;
                out.uv_curves[0].push(Curve::from(c0));
                let c1 = BSplineCurve::create_degenerate_curve(
                    2,
                    Vec3::from(first.uv_pos(SrfIndex::Second)),
                )?;
                out.uv_curves[1].push(Curve::from(c1));

                // set curve dist and type parameters
                let dist = first
                    .srf_pos(SrfIndex::First)
                    .distance(first.srf_pos(SrfIndex::Second));
                out.deviations.push(dist);
                out.curve_types.push(TsectCurveType::Touching);
                return Ok(());
            }
        }

        // Eliminate curves whose points are all within tolerance of each other
        let too_short = pnts
            .windows(2)
            .all(|w| matches!(w, [a, b] if a.crv_pos().closer_than(self.this_approx_tol_3d, b.crv_pos())));
        if too_short {
            return Ok(());
        }

        // A run of singular points at a singular end of the trace that all lie within the
        // tolerance of that end makes spans too short to be curves of their own (their control
        // points coincide, and their tangents are not the surfaces' crossing direction): the
        // run becomes one span when that span passes the trace's accuracy test.
        let (pnts, run_deviation, run_angle, dropped) = self.collapse_end_runs(k, pnts)?;
        // Not upstream (#30534): any remaining Hermite span whose four Bezier control points
        // all lie within `SmBSplineCurve::Test #15`'s internal-pole tolerance (`ZONE_TOL_3D / 10`)
        // would fail `Bad Repeated CPts` on the resulting B-spline. Merge each such sub-pole span
        // into its neighbour when the merged span still passes `span_keeps_accuracy`.
        let (pnts, pole_deviation, pole_angle, pole_dropped) = self.collapse_pole_spans(k, pnts)?;
        // Not upstream (solidcraft#34578): near a saddle where two surfaces meet at a
        // near-tangency, the marcher can step-halve into a hyperbolic knee whose radius of
        // curvature falls below `SmBSplineCurve::Test #13/#14` even though a single smooth span
        // across the knee stays within `this_approx_tol_3d` of both surfaces.
        let (pnts, sharp_deviation, sharp_angle, sharp_dropped) =
            if k.contact_readings().separates_crossings() {
                self.collapse_sharp_spans(k, pnts)?
            } else {
                (pnts, 0.0, 0.0, 0)
            };
        if sharp_dropped > 0 {
            k.contact_readings().note_separated();
        }
        let dropped = dropped + pole_dropped + sharp_dropped;
        let Some(first) = pnts.first() else {
            return Ok(());
        };

        // knot and control point arrays
        let mut knots = vec![first.curve_parameter];
        let mut ctrl_3d = vec![first.crv_pos()];
        let mut ctrl_uv = [
            vec![Vec3::from(first.uv_pos(SrfIndex::First))],
            vec![Vec3::from(first.uv_pos(SrfIndex::Second))],
        ];

        // init curve statistics
        let mut max_deviation = first
            .deviation
            .max(run_deviation)
            .max(pole_deviation)
            .max(sharp_deviation);
        let mut max_angle = first
            .tangent_plane_angle_rad
            .max(run_angle)
            .max(pole_angle)
            .max(sharp_angle);
        let mut curve_type = if first.point_type == IntersectionPointType::TangentCurve {
            TsectCurveType::Tangent
        } else {
            TsectCurveType::Crossing
        };

        // for every point to flush: each point after the first ends a segment that
        // starts at the point before it
        let mut prev = first;
        let mut rest = pnts.iter();
        rest.next();
        while let Some(mut curr) = rest.next() {
            // merge a very short end segment into its neighbour (at the next to last
            // point, when exactly one point follows)
            if let [fin] = rest.as_slice() {
                let t_delta = curr.curve_parameter - prev.curve_parameter;
                let t_delta_final = fin.curve_parameter - curr.curve_parameter;
                // Not upstream (WR-697 addendum, solidcore-native): only when the merged
                // span keeps the trace's accuracy. The trace tested the two spans it made,
                // not the one the merge makes, which can leave the 3D curve and a UV curve
                // further apart than the tolerance
                // (not the second point of a corner, #18488, which ends no span)
                if !fin.corner
                    && t_delta_final / t_delta < 0.1
                    && self.span_keeps_accuracy(k, prev, fin)?
                {
                    // skip next to last xsect point
                    curr = fin;
                    rest.next();
                }
            }

            // Not upstream (#18488): the two points of a corner on a C0 knot line share
            // their curve parameter; the span after it starts at the second, with the
            // tangents of the line's other side
            if curr.corner {
                prev = curr;
                continue;
            }

            // Collect maximum tangent plane angle and deviation
            if curr.tangent_plane_angle_rad > max_angle {
                max_angle = curr.tangent_plane_angle_rad;
            }
            if curr.deviation > max_deviation {
                max_deviation = curr.deviation;
            }

            // 1. add the curve's next knot
            knots.push(curr.curve_parameter);

            // 2. the segment's Hermite end points and tangents (scaled by the span)
            let p1 = prev.crv_pos();
            let p4 = curr.crv_pos();
            let scale = span_speed(prev, curr);
            let d1 = prev.crv_deriv() * scale;
            let d2 = curr.crv_deriv() * scale;

            // 3. cubic Hermite to cubic Bezier
            let p2 = p1 + d1 / 3.0;
            let p3 = p4 - d2 / 3.0;

            // 4. add the points (don't duplicate segment end points)
            ctrl_3d.extend([p2, p3, p4]);

            // the uv curves
            for (s, ctrl) in [SrfIndex::First, SrfIndex::Second]
                .into_iter()
                .zip(&mut ctrl_uv)
            {
                let pt1 = prev.uv_pos(s);
                let pt4 = curr.uv_pos(s);
                let drv1 = prev.uv_deriv(s) * scale;
                let drv2 = curr.uv_deriv(s) * scale;
                let pt2 = pt1 + drv1 / 3.0;
                let pt3 = pt4 - drv2 / 3.0;
                ctrl.extend([Vec3::from(pt2), Vec3::from(pt3), Vec3::from(pt4)]);
            }
            prev = curr;
        }

        // Not upstream (#17110): each span of a UV trim on a sphere is made monotone in
        // its sweep coordinate wherever its 3D span is monotone in longitude, certified, or
        // the whole intersection is refused (IntersectFailed); the trace's points stay.
        // Cancellation is polled inside the fit
        for (srf, ctrl) in [SrfIndex::First, SrfIndex::Second]
            .into_iter()
            .zip(&mut ctrl_uv)
        {
            let fitted = sphere_span::fit_monotone_sweep(
                k,
                self.surface(srf),
                ctrl,
                &ctrl_3d,
                self.this_approx_tol_3d,
            )?;
            match fitted {
                // the refitted trim's certified distance from the 3D curve joins the
                // published deviation
                Ok(fit) => max_deviation = max_deviation.max(fit.bound),
                Err(why) => {
                    return Err(SolidError::intersect(
                        OP_FLUSH,
                        IntersectFailure::SphereTrimNotCertified { why },
                    ));
                }
            }
        }

        // build the B-spline curves
        flush_crv(3, &ctrl_3d, &knots, &mut out.curves_3d)?;
        let [uv0, uv1] = &ctrl_uv;
        flush_crv(2, uv0, &knots, &mut out.uv_curves[0])?;
        flush_crv(2, uv1, &knots, &mut out.uv_curves[1])?;

        // store the maxDeviation
        out.deviations.push(max_deviation);

        // near tangent crossing curves
        // (each collapsed point was a span of its own, three control points: the label is the
        // trace's, not the collapse's)
        if max_angle < deg2rad(5.0)
            && curve_type == TsectCurveType::Crossing
            && ctrl_3d.len() + 3 * dropped > 4
        {
            curve_type = TsectCurveType::NearTangent;
        }
        out.curve_types.push(curve_type);
        Ok(())
    }

    /// Not upstream: the points of `pnts` with each run of two or more points that lie within
    /// `this_approx_tol_3d` of the start (or of the end) of the trace dropped, when the span that
    /// replaces the run passes [`SurfaceIntersector::span_keeps_accuracy`] (otherwise the run
    /// stays). A dropped point lies within the tolerance of the retained end, which is an end of
    /// the span, so it lies within the tolerance of the span. The second and third results are the
    /// largest deviation and tangent plane angle of the dropped points, and the distance of each
    /// from the retained end joins the deviation. The fourth result is the number of points
    /// dropped.
    ///
    /// Only singular points (`SM_IP_SINGULARITY`, a nexus of intersection curves) make a run,
    /// and only at a singular end: `compute_point_values` does not give a singular point the
    /// surfaces' crossing direction, so the trace's tangents there need not follow its chords,
    /// and spans far shorter than the tolerance between them fold (a hole touching the floor of
    /// a swept groove: the B-spline check refused their coincident control points and tiny radius
    /// of curvature). A crossing or tangent point's tangent is the surfaces' own, and the short
    /// spans it ends are the trace's: they stay, exactly as traced.
    ///
    /// A run whose span's accuracy can't be evaluated (a zero tangent at a trace end, at a
    /// tangency: the tangent turn is undefined) stays, as it does on the uncollapsed path.
    ///
    /// # Errors
    ///
    /// Cancellation and unported operations from [`SurfaceIntersector::span_keeps_accuracy`].
    fn collapse_end_runs(
        &self,
        k: &Kernel,
        pnts: Vec<TsectPnt>,
    ) -> Result<(Vec<TsectPnt>, f64, f64, usize)> {
        let tol = self.this_approx_tol_3d;
        let (mut deviation, mut angle) = (0.0_f64, 0.0_f64);
        let n = pnts.len();
        if n < 4 {
            return Ok((pnts, deviation, angle, 0));
        }
        let singular = |p: &TsectPnt| p.point_type == IntersectionPointType::Singularity;
        // `b` joins the run of the end `a`: both singular, `b` within the tolerance of `a`
        let near = |a: &TsectPnt, b: &TsectPnt| {
            singular(a) && singular(b) && a.crv_pos().closer_than(tol, b.crv_pos())
        };
        // The start: pnts[1..=j] within the tolerance of pnts[0], replaced by pnts[0] -> pnts[j+1].
        let mut start = 0;
        if let Some(first) = pnts.first() {
            while pnts.get(start + 1).is_some_and(|p| near(first, p)) {
                start += 1;
            }
        }
        // The end: pnts[m+1..=n-2] within the tolerance of pnts[n-1], replaced by pnts[m] -> pnts[n-1].
        let mut end = n - 1;
        if let Some(last) = pnts.last() {
            while end > 0 && pnts.get(end - 1).is_some_and(|p| near(last, p)) {
                end -= 1;
            }
        }
        // `start` and `end` are the first and last points the runs leave out. The ends stay.
        let mut keep_from = 0;
        let mut keep_to = n - 1;
        if start >= 2 && start + 1 < n {
            if let (Some(a), Some(b)) = (pnts.first(), pnts.get(start + 1)) {
                if self.run_span_keeps_accuracy(k, a, b)? {
                    keep_from = start;
                }
            }
        }
        if n - 1 - end >= 2 && end > keep_from + 1 {
            if let (Some(a), Some(b)) = (pnts.get(end - 1), pnts.last()) {
                if self.run_span_keeps_accuracy(k, a, b)? {
                    keep_to = end;
                }
            }
        }
        let first = pnts.first().cloned();
        let last = pnts.last().cloned();
        let mut kept = Vec::with_capacity(n);
        for (i, p) in pnts.into_iter().enumerate() {
            let dropped_start = keep_from > 0 && i >= 1 && i <= keep_from;
            let dropped_end = keep_to < n - 1 && i >= keep_to && i < n - 1;
            if dropped_start || dropped_end {
                let anchor = if dropped_start {
                    first.as_ref()
                } else {
                    last.as_ref()
                };
                if let Some(anchor) = anchor {
                    deviation = deviation
                        .max(p.deviation)
                        .max(p.crv_pos().distance(anchor.crv_pos()));
                    angle = angle.max(p.tangent_plane_angle_rad);
                }
            } else {
                kept.push(p);
            }
        }
        let dropped = n - kept.len();
        Ok((kept, deviation, angle, dropped))
    }

    /// Not upstream (#30534): drops interior trace points bounding any cubic Hermite span whose
    /// four Bezier control points all lie within `SmBSplineCurve::Test #15`'s internal-pole
    /// tolerance (`ZONE_TOL_3D / 10`), whenever merging the sub-pole span into an adjacent span
    /// passes [`Self::run_span_keeps_accuracy`]. Endpoints are never dropped, and traces with no
    /// sub-pole span are returned unchanged.
    ///
    /// A C0 corner mark (`#18488`) is dropped only with the whole sub-pole span between two
    /// corners (#37162: an imported wall with two triple knots 2e-9 apart, where the curve turned
    /// a corner on each knot line, 8e-8 mm apart): the two corners become one, which comes in as
    /// the first does and goes out as the second does. The spans on either side stay as they were
    /// traced; the second one now starts at the first corner, no farther than the pole tolerance
    /// from where it did, and that distance joins the deviation. Two corners whose one would be a
    /// kink stay two ([`Self::corners_merge`]).
    ///
    /// # Errors
    ///
    /// Cancellation and unported operations from [`SurfaceIntersector::span_keeps_accuracy`].
    fn collapse_pole_spans(
        &self,
        k: &Kernel,
        mut pnts: Vec<TsectPnt>,
    ) -> Result<(Vec<TsectPnt>, f64, f64, usize)> {
        let pole_tol = crate::geom::tol::ZONE_TOL_3D / 10.0;
        let (mut deviation, mut angle, mut dropped) = (0.0_f64, 0.0_f64, 0usize);

        while pnts.len() >= 3 {
            k.check_cancelled(OP_FLUSH)?;
            let mut drop_idx: Option<usize> = None;
            let mut merged_corner: Option<usize> = None;
            let last_idx = pnts.len() - 1;
            for i in 0..last_idx {
                let (Some(a), Some(b)) = (pnts.get(i), pnts.get(i + 1)) else {
                    break;
                };
                if b.corner || !span_is_internal_pole(a, b, pole_tol) {
                    continue;
                }
                if i > 0 && a.corner && pnts.get(i + 2).is_some_and(|next| next.corner) {
                    if self.corners_merge(k, &pnts, i)? {
                        merged_corner = Some(i);
                        break;
                    }
                    continue;
                }
                // Prefer dropping the interior end of this sub-pole span that merges cleanly
                // into its neighbour without dropping either trace endpoint or either side of a
                // C0 corner mark (`#18488`).
                if i > 0 && !a.corner {
                    if let Some(prev) = pnts.get(i - 1) {
                        if self.run_span_keeps_accuracy(k, prev, b)? {
                            drop_idx = Some(i);
                            break;
                        }
                    }
                }
                if i + 1 < last_idx {
                    if let Some(next) = pnts.get(i + 2) {
                        if !next.corner && self.run_span_keeps_accuracy(k, a, next)? {
                            drop_idx = Some(i + 1);
                            break;
                        }
                    }
                }
            }
            let removed = match (merged_corner, drop_idx) {
                (Some(i), _) => i..=i + 1,
                (None, Some(i)) => i..=i,
                (None, None) => break,
            };
            for p in pnts.get(removed.clone()).unwrap_or_default() {
                deviation = deviation.max(p.deviation);
                angle = angle.max(p.tangent_plane_angle_rad);
            }
            if let Some(i) = merged_corner {
                // the two points of a corner share their curve parameter
                let first = pnts.get(i - 1).map(|p| (p.curve_parameter, p.crv_pos()));
                if let (Some((parameter, at)), Some(second)) = (first, pnts.get_mut(i + 2)) {
                    deviation = deviation.max(at.distance(second.crv_pos()));
                    second.curve_parameter = parameter;
                }
            }
            let mut next_pnts = Vec::new();
            for (i, p) in pnts.into_iter().enumerate() {
                if !removed.contains(&i) {
                    next_pnts.push(p);
                }
            }
            pnts = next_pnts;
            dropped += 1;
        }
        Ok((pnts, deviation, angle, dropped))
    }

    /// Whether the corners on either side of the sub-pole span from `pnts[i]` to `pnts[i + 1]` can
    /// be one ([`Self::collapse_pole_spans`]): neither the curve nor its trims, each on its
    /// surface, have a kink there, as the check of a B-spline curve reads it (tests 7 and 8). A
    /// trim that meets the two knot lines aslant can: it arrives as before the first line and
    /// leaves as after the second, and at the one point they now share the surface's other side is
    /// the strip between the lines, whose speed may be neither's.
    ///
    /// # Errors
    ///
    /// Cancellation and unported operations from the surfaces.
    fn corners_merge(&self, k: &Kernel, pnts: &[TsectPnt], i: usize) -> Result<bool> {
        use crate::nurbs::b_spline_curve::p3::{turn_on_surface, COSINE_TOL};
        let (Some(first), Some(second), Some(next)) = (
            i.checked_sub(1).and_then(|at| pnts.get(at)),
            pnts.get(i + 2),
            pnts.get(i + 3),
        ) else {
            return Ok(false);
        };
        // the span after the corner as it is flushed: from the first corner's point to the control
        // point its second end's tangent gives
        let mut start = second.clone();
        start.curve_parameter = first.curve_parameter;
        let third = span_speed(&start, next) / 3.0;
        let leaving = second.crv_pos() + second.crv_deriv() * third - first.crv_pos();
        let straight = |a: Vec3, b: Vec3| match (a.unitize(), b.unitize()) {
            (Ok(a), Ok(b)) => a.dot(b) > COSINE_TOL,
            _ => false,
        };
        if !straight(first.crv_deriv(), leaving) {
            return Ok(false);
        }
        for s in [SrfIndex::First, SrfIndex::Second] {
            let at = first.uv_pos(s);
            let arriving = first.uv_deriv(s);
            let leaving = second.uv_pos(s) + second.uv_deriv(s) * third - at;
            if straight(Vec3::from(arriving), Vec3::from(leaving)) {
                continue;
            }
            let turn = turn_on_surface(k, self.surface(s), at, [arriving, leaving])?;
            if !turn.is_some_and(|turn| turn > COSINE_TOL) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// [`SurfaceIntersector::span_keeps_accuracy`] for a run: an error other than cancellation or
    /// an unported operation (the test can't be evaluated) is "does not pass", so the run stays.
    fn run_span_keeps_accuracy(&self, k: &Kernel, a: &TsectPnt, b: &TsectPnt) -> Result<bool> {
        match self.span_keeps_accuracy(k, a, b) {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
            Ok(pass) => Ok(pass),
        }
    }

    /// [`SurfaceIntersector::span_within_tolerance`] for a collapse: any non-cancellation,
    /// non-unported evaluation error reads as not within tolerance.
    fn run_span_within_tolerance(
        &self,
        k: &Kernel,
        a: &TsectPnt,
        b: &TsectPnt,
    ) -> Result<Option<f64>> {
        match self.span_within_tolerance(k, a, b) {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
            Ok(dev) => Ok(dev),
        }
    }

    /// Not upstream (solidcraft#34578): collapses short micro-stepped runs around any Hermite
    /// span whose minimum radius of curvature falls below `SmBSplineCurve::Test #13/#14`'s
    /// bounded threshold (`(size_xyz / size_t.max(1.0)) / 1e4`), whenever a single smooth Hermite
    /// span bridging the run stays strictly inside both surface domains and within
    /// `this_approx_tol_3d` of both surfaces ([`SurfaceIntersector::span_within_tolerance`]).
    ///
    /// Transverse intersections with genuinely small radii fail `span_within_tolerance` and are
    /// left untouched; only near-tangent knees lying inside the tolerance band of both surfaces
    /// collapse. Endpoints and C0 corner marks (`#18488`) are preserved.
    fn collapse_sharp_spans(
        &self,
        k: &Kernel,
        mut pnts: Vec<TsectPnt>,
    ) -> Result<(Vec<TsectPnt>, f64, f64, usize)> {
        if pnts.len() < 3 {
            return Ok((pnts, 0.0, 0.0, 0));
        }
        let (Some(first), Some(last)) = (pnts.first(), pnts.last()) else {
            return Ok((pnts, 0.0, 0.0, 0));
        };
        let size_t = last.curve_parameter - first.curve_parameter;
        let mut bbox = Extent3d::new();
        for p in &pnts {
            bbox.add_point(p.crv_pos());
        }
        let size_xyz = bbox.size().length();
        if !size_xyz.is_finite() || size_xyz <= 0.0 || !size_t.is_finite() || size_t <= 0.0 {
            return Ok((pnts, 0.0, 0.0, 0));
        }
        let radius_tol = (size_xyz / size_t.max(1.0)) / 10_000.0;
        let trigger_radius = 1.5 * radius_tol;
        let clear_radius = 1.2 * radius_tol;
        let target_radius = 2.0 * radius_tol;
        let (mut deviation, mut angle, mut dropped) = (0.0_f64, 0.0_f64, 0usize);

        let near_tangent_limit = deg2rad(5.0);
        let mut search_from = 0usize;
        while pnts.len() >= 3 && search_from + 1 < pnts.len() {
            k.check_cancelled(OP_FLUSH)?;
            let last_idx = pnts.len() - 1;
            let mut sharp_idx = None;
            for i in search_from..last_idx {
                let (Some(a), Some(b)) = (pnts.get(i), pnts.get(i + 1)) else {
                    break;
                };
                if b.corner
                    || !is_regular_crossing(a)
                    || !is_regular_crossing(b)
                    || (a.tangent_plane_angle_rad >= near_tangent_limit
                        && b.tangent_plane_angle_rad >= near_tangent_limit)
                {
                    continue;
                }
                if span_min_radius(a, b) < trigger_radius {
                    sharp_idx = Some(i);
                    break;
                }
            }
            let Some(idx) = sharp_idx else {
                break;
            };
            if let Some(bridge) =
                self.find_smooth_bridge(k, &pnts, idx, clear_radius, target_radius)?
            {
                let SmoothBridge {
                    l,
                    r,
                    inserted,
                    deviation: span_dev,
                } = bridge;
                let has_inserted = inserted.is_some();
                deviation = deviation.max(span_dev);
                let mut next_pnts = Vec::new();
                for (i, p) in pnts.into_iter().enumerate() {
                    if i == l {
                        next_pnts.push(p);
                        if let Some(mid) = inserted.clone() {
                            next_pnts.push(mid);
                        }
                    } else if i > l && i < r {
                        deviation = deviation.max(p.deviation);
                        angle = angle.max(p.tangent_plane_angle_rad);
                        dropped += 1;
                    } else {
                        next_pnts.push(p);
                    }
                }
                pnts = next_pnts;
                search_from = if has_inserted {
                    l.saturating_add(2)
                } else {
                    l.saturating_add(1)
                };
            } else {
                search_from = idx.saturating_add(1);
            }
        }
        Ok((pnts, deviation, angle, dropped))
    }

    /// Finds the smallest window `[l, r]` containing span `[idx, idx + 1]` (without crossing any
    /// C0 corner mark or non-crossing / singular point) whose single cubic Hermite span clears
    /// `clear_radius` (preferring `target_radius`), preserves non-reversing tangents and positive
    /// speed, and stays within `this_approx_tol_3d` of both surfaces.
    ///
    /// When the next marcher step jumps too far to stay within `this_approx_tol_3d` before any
    /// discrete window clears `clear_radius`, bisects along the blocking span to place one exact
    /// intersection point inside it so the knee bridges smoothly without losing tolerance.
    fn find_smooth_bridge(
        &self,
        k: &Kernel,
        pnts: &[TsectPnt],
        idx: usize,
        clear_radius: f64,
        target_radius: f64,
    ) -> Result<Option<SmoothBridge>> {
        let last_idx = pnts.len().saturating_sub(1);
        let mut l = idx;
        let mut r = idx + 1;
        let mut can_left = l > 0
            && pnts.get(l).is_some_and(|p| !p.corner)
            && pnts.get(l - 1).is_some_and(is_regular_crossing);
        let mut can_right = r < last_idx
            && pnts
                .get(r + 1)
                .is_some_and(|p| !p.corner && is_regular_crossing(p));
        let mut blocked_left = false;
        let mut blocked_right = false;
        let mut best: Option<SmoothBridge> = None;

        while can_left || can_right {
            k.check_cancelled(OP_FLUSH)?;
            // Expand the side that stays anchored at a curve end first, or the shorter side in
            // the interior so the bridge stays minimal around the knee.
            let step_left = match (can_left, can_right) {
                (true, false) => true,
                (false, true) => false,
                (true, true) => {
                    let (Some(pl), Some(pl_prev), Some(pr), Some(pr_next)) =
                        (pnts.get(l), pnts.get(l - 1), pnts.get(r), pnts.get(r + 1))
                    else {
                        break;
                    };
                    let dl = pl.curve_parameter - pl_prev.curve_parameter;
                    let dr = pr_next.curve_parameter - pr.curve_parameter;
                    dl <= dr
                }
                (false, false) => break,
            };
            let (cand_l, cand_r) = if step_left { (l - 1, r) } else { (l, r + 1) };
            let (Some(a), Some(b)) = (pnts.get(cand_l), pnts.get(cand_r)) else {
                break;
            };
            let within = if bridge_geometry_ok(a, b) {
                self.run_span_within_tolerance(k, a, b)?
            } else {
                None
            };
            let Some(span_dev) = within else {
                if step_left {
                    can_left = false;
                    blocked_left = true;
                } else {
                    can_right = false;
                    blocked_right = true;
                }
                continue;
            };
            l = cand_l;
            r = cand_r;
            can_left = can_left
                && l > 0
                && pnts.get(l).is_some_and(|p| !p.corner)
                && pnts.get(l - 1).is_some_and(is_regular_crossing);
            can_right = can_right
                && r < last_idx
                && pnts
                    .get(r + 1)
                    .is_some_and(|p| !p.corner && is_regular_crossing(p));

            let (min_radius, min_speed_ratio) = span_radius_and_speed(a, b);
            if min_speed_ratio >= 0.25 && min_radius >= clear_radius {
                best = Some(SmoothBridge {
                    l,
                    r,
                    inserted: None,
                    deviation: span_dev,
                });
                if min_radius >= target_radius {
                    return Ok(best);
                }
            }
        }
        if best.is_some() {
            return Ok(best);
        }
        if blocked_right && r < last_idx {
            if let Some(found) =
                self.subdivide_bridge_span(k, pnts, l, r, true, clear_radius, target_radius)?
            {
                return Ok(Some(found));
            }
        }
        if blocked_left && l > 0 {
            if let Some(found) =
                self.subdivide_bridge_span(k, pnts, l, r, false, clear_radius, target_radius)?
            {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Subdivides the blocking span immediately past `[l, r]` (`(r, r + 1)` when `extend_right`,
    /// else `(l - 1, l)`) to place one exact intersection point inside it whose bridge across
    /// the sharp knee clears `clear_radius` while both the bridge and the remaining tail stay
    /// within `this_approx_tol_3d` of both surfaces.
    #[allow(clippy::too_many_arguments)]
    fn subdivide_bridge_span(
        &self,
        k: &Kernel,
        pnts: &[TsectPnt],
        l: usize,
        r: usize,
        extend_right: bool,
        clear_radius: f64,
        target_radius: f64,
    ) -> Result<Option<SmoothBridge>> {
        let (anchor, seg_a, seg_b, out_l, out_r) = if extend_right {
            let (Some(anchor), Some(seg_a), Some(seg_b)) =
                (pnts.get(l), pnts.get(r), pnts.get(r + 1))
            else {
                return Ok(None);
            };
            (anchor, seg_a, seg_b, l, r + 1)
        } else {
            let (Some(seg_a), Some(seg_b), Some(anchor)) =
                (pnts.get(l - 1), pnts.get(l), pnts.get(r))
            else {
                return Ok(None);
            };
            (anchor, seg_a, seg_b, l - 1, r)
        };

        let mut best: Option<SmoothBridge> = None;
        let eval = |u: f64| -> Result<(bool, Option<(SmoothBridge, f64)>)> {
            let frac = if extend_right { u } else { 1.0 - u };
            let Some(mid) = self.sample_point_in_span(k, seg_a, seg_b, frac)? else {
                return Ok((false, None));
            };
            let (bridge_a, bridge_b, tail_a, tail_b) = if extend_right {
                (anchor, &mid, &mid, seg_b)
            } else {
                (&mid, anchor, seg_a, &mid)
            };
            if !bridge_geometry_ok(bridge_a, bridge_b) {
                return Ok((false, None));
            }
            let Some(bridge_dev) = self.run_span_within_tolerance(k, bridge_a, bridge_b)? else {
                return Ok((false, None));
            };
            let tail_dev = if bridge_geometry_ok(tail_a, tail_b) {
                self.run_span_within_tolerance(k, tail_a, tail_b)?
            } else {
                None
            };
            let Some(tail_dev) = tail_dev else {
                return Ok((true, None));
            };
            let (bridge_r, bridge_s) = span_radius_and_speed(bridge_a, bridge_b);
            let (tail_r, tail_s) = span_radius_and_speed(tail_a, tail_b);
            if bridge_s >= 0.25
                && bridge_r >= clear_radius
                && tail_s >= 0.25
                && tail_r >= clear_radius
            {
                let cand = SmoothBridge {
                    l: out_l,
                    r: out_r,
                    inserted: Some(mid),
                    deviation: bridge_dev.max(tail_dev),
                };
                return Ok((true, Some((cand, bridge_r))));
            }
            Ok((true, None))
        };

        // Phase 1: halve inward from the blocking end until the bridge fits within tolerance.
        let mut u_hi = 1.0_f64;
        let mut u = 0.5_f64;
        let mut u_lo: Option<f64> = None;
        for _ in 0..20usize {
            k.check_cancelled(OP_FLUSH)?;
            let (fits, cand) = eval(u)?;
            if let Some((bridge, mr)) = cand {
                best = Some(bridge);
                if mr >= target_radius {
                    return Ok(best);
                }
            }
            if fits {
                u_lo = Some(u);
                break;
            }
            u_hi = u;
            u *= 0.5;
        }
        let Some(mut lo) = u_lo else {
            return Ok(best);
        };

        // Phase 2: bisect outward between `lo` (fits) and `u_hi` (fails) to clear `target_radius`.
        for _ in 0..10usize {
            k.check_cancelled(OP_FLUSH)?;
            let mid_u = 0.5 * (lo + u_hi);
            if !(mid_u > lo && mid_u < u_hi) {
                break;
            }
            let (fits, cand) = eval(mid_u)?;
            if let Some((bridge, mr)) = cand {
                best = Some(bridge);
                if mr >= target_radius {
                    return Ok(best);
                }
            }
            if fits {
                lo = mid_u;
            } else {
                u_hi = mid_u;
            }
        }
        Ok(best)
    }

    /// Evaluates and refines one exact intersection point at fraction `frac` inside `(seg_a, seg_b)`.
    fn sample_point_in_span(
        &self,
        k: &Kernel,
        seg_a: &TsectPnt,
        seg_b: &TsectPnt,
        frac: f64,
    ) -> Result<Option<TsectPnt>> {
        let step = seg_b.curve_parameter - seg_a.curve_parameter;
        if !step.is_finite() || step <= 0.0 || !(frac > 0.0 && frac < 1.0) {
            return Ok(None);
        }
        let uv_crv0 = HermiteCurve::from_2d(
            seg_a.uv_pos(SrfIndex::First),
            seg_a.uv_deriv(SrfIndex::First) * step,
            seg_b.uv_pos(SrfIndex::First),
            seg_b.uv_deriv(SrfIndex::First) * step,
            2,
        );
        let uv_crv1 = HermiteCurve::from_2d(
            seg_a.uv_pos(SrfIndex::Second),
            seg_a.uv_deriv(SrfIndex::Second) * step,
            seg_b.uv_pos(SrfIndex::Second),
            seg_b.uv_deriv(SrfIndex::Second) * step,
            2,
        );
        let crv_3d = HermiteCurve::new(
            seg_a.crv_pos(),
            seg_a.crv_deriv() * step,
            seg_b.crv_pos(),
            seg_b.crv_deriv() * step,
            3,
        );
        let uv0_3d = uv_crv0.evaluate_point(frac);
        let uv1_3d = uv_crv1.evaluate_point(frac);
        let uv0 = self.uv_domains[0].clamp_point(Point2::new(uv0_3d.x, uv0_3d.y));
        let uv1 = self.uv_domains[1].clamp_point(Point2::new(uv1_3d.x, uv1_3d.y));
        let plane_normal = match crv_3d.evaluate(frac, 1, false) {
            Ok(eval) => eval.get(1).and_then(|d| d.unitize().ok()),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        let Some(normal) = plane_normal else {
            return Ok(None);
        };
        let refined = match self.refine_point(
            k,
            uv0,
            uv1,
            IntersectionPointType::Crossing,
            Some(normal),
            None,
            false,
        ) {
            Ok(Some(uvs)) => uvs,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        let mut mid = TsectPnt::zeroed();
        match self.compute_point_values(k, refined, &mut mid, Some(seg_a), None) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        }
        if !is_regular_crossing(&mid)
            || mid.crv_deriv().dot(seg_a.crv_deriv()) <= 0.0
            || mid.crv_deriv().dot(seg_b.crv_deriv()) <= 0.0
        {
            return Ok(None);
        }
        let d0 = seg_a.crv_pos().distance(mid.crv_pos());
        let d1 = mid.crv_pos().distance(seg_b.crv_pos());
        let sum = d0 + d1;
        if !(d0 > EFF_ZERO && d1 > EFF_ZERO && sum.is_finite() && sum > 0.0) {
            return Ok(None);
        }
        let param = seg_a.curve_parameter + step * (d0 / sum);
        if !(param > seg_a.curve_parameter && param < seg_b.curve_parameter) {
            return Ok(None);
        }
        mid.curve_parameter = param;
        Ok(Some(mid))
    }
}

struct SmoothBridge {
    l: usize,
    r: usize,
    inserted: Option<TsectPnt>,
    deviation: f64,
}

fn bridge_geometry_ok(a: &TsectPnt, b: &TsectPnt) -> bool {
    let dt = b.curve_parameter - a.curve_parameter;
    let chord = a.crv_pos().distance(b.crv_pos());
    dt.is_finite() && dt > 0.0 && chord >= 0.5 * dt && a.crv_deriv().dot(b.crv_deriv()) > 0.0
}

/// Whether `p` is an ordinary crossing point away from surface singularities/poles on both
/// surfaces (so collapsing across it cannot pull a UV trim sharply into a degenerate pole).
fn is_regular_crossing(p: &TsectPnt) -> bool {
    p.point_type == IntersectionPointType::Crossing
        && [SrfIndex::First, SrfIndex::Second].into_iter().all(|s| {
            p.srf_du(s).length_squared() > EFF_ZERO_SQ && p.srf_dv(s).length_squared() > EFF_ZERO_SQ
        })
}

/// Minimum curvature radius (in model units) across the 3D cubic Hermite span and both
/// surface-metric-mapped 2D UV spans from `a` to `b`, together with the minimum 3D speed
/// divided by `dt`.
fn span_radius_and_speed(a: &TsectPnt, b: &TsectPnt) -> (f64, f64) {
    let dt = b.curve_parameter - a.curve_parameter;
    if !dt.is_finite() || dt <= 0.0 {
        return (0.0, 0.0);
    }
    let (mut min_r, min_s) = hermite_min_radius_and_speed(
        a.crv_pos(),
        a.crv_deriv() * dt,
        b.crv_pos(),
        b.crv_deriv() * dt,
    );
    let min_speed_ratio = min_s / dt;
    for srf in [SrfIndex::First, SrfIndex::Second] {
        let su = (a.srf_du(srf) + b.srf_du(srf)) * 0.5;
        let sv = (a.srf_dv(srf) + b.srf_dv(srf)) * 0.5;
        let duv = b.uv_pos(srf) - a.uv_pos(srf);
        let d0 = a.uv_deriv(srf) * dt;
        let d1 = b.uv_deriv(srf) * dt;
        let map = |v: Vec2| su * v.x + sv * v.y;
        let (r_uv, _) = hermite_min_radius_and_speed(Vec3::ZERO, map(d0), map(duv), map(d1));
        if r_uv < min_r {
            min_r = r_uv;
        }
    }
    (min_r, min_speed_ratio)
}

fn span_min_radius(a: &TsectPnt, b: &TsectPnt) -> f64 {
    span_radius_and_speed(a, b).0
}

fn hermite_min_radius_and_speed(p0: Point3, v0: Vec3, p1: Point3, v1: Vec3) -> (f64, f64) {
    let dp = p1 - p0;
    let mut min_r = f64::INFINITY;
    let mut min_s = f64::INFINITY;
    for step in 0..=8usize {
        let u = step as f64 / 8.0;
        let c1 = dp * (6.0 * u * (1.0 - u))
            + v0 * (3.0 * u * u - 4.0 * u + 1.0)
            + v1 * (3.0 * u * u - 2.0 * u);
        let c2 = dp * (6.0 - 12.0 * u) + v0 * (6.0 * u - 4.0) + v1 * (6.0 * u - 2.0);
        let speed = c1.length();
        let cross = c1.cross(c2).length();
        if !speed.is_finite() || !cross.is_finite() {
            return (0.0, 0.0);
        }
        if speed < min_s {
            min_s = speed;
        }
        if cross > 0.0 {
            let r = (speed * speed * speed) / cross;
            if r < min_r {
                min_r = r;
            }
        }
    }
    (min_r, min_s)
}

/// Whether the cubic Hermite span from `a` to `b` produces four Bezier control points that
/// all lie within `pole_tol` of `p1` (the exact condition checked by
/// `BSplineCurve::has_internal_pole` / `SmBSplineCurve::Test #15 Bad Repeated CPts`).
fn span_is_internal_pole(a: &TsectPnt, b: &TsectPnt, pole_tol: f64) -> bool {
    let scale = span_speed(a, b);
    if !scale.is_finite() {
        return false;
    }
    let p1 = a.crv_pos();
    let p4 = b.crv_pos();
    let p2 = p1 + a.crv_deriv() * (scale / 3.0);
    let p3 = p4 - b.crv_deriv() * (scale / 3.0);
    p1.closer_than(pole_tol, p2) && p1.closer_than(pole_tol, p3) && p1.closer_than(pole_tol, p4)
}

impl SurfaceIntersector<'_> {
    /// The point values at the offset surface / offset surface / plane intersection
    /// for the fillet edge parameter `parameter` (`ComputeLawPointValues`): the plane
    /// through the edge curve point with the curve tangent (or the interpolated
    /// `normals`) as normal, at `parameter` and `parameter + delta_step`, is
    /// intersected with the offset surfaces ([`SurfaceIntersector::evaluate_law_point`],
    /// guesses `uv0`, `uv1`; with `skip_computing_uvs` the first intersection is
    /// `point`'s UV points and `user_doubles[0]`), and both points are evaluated with
    /// `ComputePointValuesDelta`. Up to six tries, the delta step growing tenfold.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a zero plane normal; those of
    /// [`SurfaceIntersector::evaluate_law_point`]; `SM_ERR` when no try succeeds;
    /// [`SolidError::Unported`] from unported callees.
    #[allow(clippy::too_many_arguments)]
    pub fn compute_law_point_values(
        &mut self,
        k: &Kernel,
        parameter: f64,
        uv0: Point2,
        uv1: Point2,
        delta_step: f64,
        law: &LawPointOptions<'_>,
        law_curve: &mut FilletLaw,
        skip_computing_uvs: bool,
        point: &mut TsectPnt,
    ) -> Result<()> {
        compute_law_point_values_with(
            self,
            k,
            parameter,
            LawGuess::Given([uv0, uv1]),
            delta_step,
            law,
            law_curve,
            skip_computing_uvs,
            point,
        )
    }

    /// Whether the boundary start point `point` is degenerate: not part of an
    /// intersection curve because of tangency or boundary effects
    /// (`ClassifyBoundaryStartPointIntersection`).
    ///
    /// Tangent points are degenerate; a point whose small steps (`SM_EFF_ZERO_SQRT`
    /// along the UV tangents) both leave a domain is degenerate; tangent-curve,
    /// singular and coincident points are not. A crossing point is degenerate only
    /// when it lies on a natural boundary tangent to the other surface (normal
    /// perpendicular to the boundary within `SM_DEG2RAD(2)`, taken as degrees by
    /// `IsPerpendicularTo`; on a closed direction's seam, the boundary along the
    /// intersection curve, [`SurfaceIntersector::boundary_tangency`]) and, on both sides,
    /// the boundary/surface gap function diverges monotonically from the point (or the
    /// side is too short to sample).
    ///
    /// # Errors
    ///
    /// `SM_ERR` after [`MAX_GAP_SAMPLES`] samples of one side;
    /// [`SolidError::Unported`] from `SmSurface::LocalPointSolve`.
    pub fn classify_boundary_start_point_intersection(
        &self,
        k: &Kernel,
        point: &TsectPnt,
    ) -> Result<bool> {
        Ok(self.classify_boundary_point(k, point)?.degenerate)
    }

    /// [`SurfaceIntersector::classify_boundary_start_point_intersection`] with what the gap
    /// walk also finds of a point on a seam ([`BoundaryPointClass::beside_seam`]).
    ///
    /// # Errors
    ///
    /// As [`SurfaceIntersector::classify_boundary_start_point_intersection`].
    pub(crate) fn classify_boundary_point(
        &self,
        k: &Kernel,
        point: &TsectPnt,
    ) -> Result<BoundaryPointClass> {
        let class = |degenerate: bool| BoundaryPointClass {
            degenerate,
            beside_seam: false,
        };
        // TangentPoints are always degenerate
        if point.point_type == IntersectionPointType::TangentPoint {
            return Ok(class(true));
        }

        // Classify small Pos and Neg steps from the point in the curve direction
        let [dom0, dom1] = &self.uv_domains;
        let p_delta = [
            point.uv_pos(SrfIndex::First) + point.uv_deriv(SrfIndex::First) * EFF_ZERO_SQRT,
            point.uv_pos(SrfIndex::Second) + point.uv_deriv(SrfIndex::Second) * EFF_ZERO_SQRT,
        ];
        let p_inside = dom0.contains_point(p_delta[0], 10.0 * EFF_ZERO)
            && dom1.contains_point(p_delta[1], 10.0 * EFF_ZERO);
        let n_delta = [
            point.uv_pos(SrfIndex::First) - point.uv_deriv(SrfIndex::First) * EFF_ZERO_SQRT,
            point.uv_pos(SrfIndex::Second) - point.uv_deriv(SrfIndex::Second) * EFF_ZERO_SQRT,
        ];
        let n_inside = dom0.contains_point(n_delta[0], 10.0 * EFF_ZERO)
            && dom1.contains_point(n_delta[1], 10.0 * EFF_ZERO);

        // both small steps leave a domain: no intersection curve is possible
        if !p_inside && !n_inside {
            return Ok(class(true));
        }

        // tangent curve, singular and coincident points have intersection curves
        if matches!(
            point.point_type,
            IntersectionPointType::TangentCurve
                | IntersectionPointType::Singularity
                | IntersectionPointType::Coincidence
        ) {
            return Ok(class(false));
        }

        // additional checks on crossing points: find tangent boundary curve / surface
        // intersections of both surface points
        let bounds = [
            self.boundary_tangency(point, SrfIndex::First),
            self.boundary_tangency(point, SrfIndex::Second),
        ];

        // not on a tangent natural boundary: the curve is not degenerate
        if !bounds.iter().any(|b| b.tangent_u() || b.tangent_v()) {
            return Ok(class(false));
        }

        // test the gap function shape on both sides of the point
        let mut walk = GapWalk {
            curve_point: [Vec3::UNDEF; 3],
            o_surf_point: [Vec3::UNDEF; 3],
            gap: [Vec3::UNDEF; 3],
            gap_length: [UNDEF_DOUBLE; 3],
            inside: [false; 3],
            sample_dist: 0.0,
            xsect_gap: point.srf_pos(SrfIndex::Second) - point.srf_pos(SrfIndex::First),
            scaled_zero: EFF_ZERO * (1.0 + point.crv_pos().max_dimension()),
        };

        let mut beside_seam = false;
        for (s, b) in [SrfIndex::First, SrfIndex::Second].into_iter().zip(&bounds) {
            if !b.tangent_u() && !b.tangent_v() {
                continue;
            }

            // sample the natural boundary / other surface gap function along the
            // curve tangent direction
            let bi_norm_of = |side: Option<(bool, Vec3)>| side.map_or(Vec3::UNDEF, |(_, n)| n);
            let (bi_norm, tangent) = if b.tangent_u() {
                (bi_norm_of(b.u), point.srf_dv(s))
            } else {
                (bi_norm_of(b.v), point.srf_du(s))
            };
            // the tangent boundary is the seam of a closed direction
            let seam = match (s, b.tangent_u()) {
                (SrfIndex::First, true) => self.closed_u[0],
                (SrfIndex::First, false) => self.closed_v[0],
                (SrfIndex::Second, true) => self.closed_u[1],
                (SrfIndex::Second, false) => self.closed_v[1],
            };
            let mut stride = self.this_approx_tol_3d / tangent.length() / 2.0;
            stride *= 100.0;

            // test the gap function on both sides of the point
            let mut o_surf_pv = [[Vec3::UNDEF; 2]; 2];
            let mut sides = [GapSide {
                degenerate: false,
                passes: false,
            }; 2];
            for (side, (class, inside_dir)) in
                sides.iter_mut().zip([p_inside, n_inside]).enumerate()
            {
                // skip directions which take us out of the surface domains
                if !inside_dir {
                    class.degenerate = true;
                    continue;
                }
                let delta = if side == 0 { stride } else { -stride };
                *class = self.walk_gap_side(
                    k,
                    point,
                    s,
                    bi_norm,
                    tangent,
                    delta,
                    seam,
                    &mut o_surf_pv,
                    &mut walk,
                )?;
            }

            // Not upstream: the seam passes the other surface on both sides
            beside_seam = beside_seam || sides.iter().all(|side| side.passes);

            // degenerate if both sides are degenerate
            if sides.iter().all(|side| side.degenerate) {
                return Ok(BoundaryPointClass {
                    degenerate: true,
                    beside_seam,
                });
            }
        }

        // a crossing point on an actual intersection curve
        Ok(BoundaryPointClass {
            degenerate: false,
            beside_seam,
        })
    }

    /// The natural boundaries of surface `s` the point is on and whether they are
    /// tangent to the other surface (the first part of
    /// `ClassifyBoundaryStartPointIntersection`).
    ///
    /// Not upstream (solidcraft#19692): on the seam of a closed direction the boundary is
    /// tangent only where it runs along the intersection curve, its tangent parallel to
    /// the crossing point's curve direction (`n1 x n2`); an end of the domain keeps
    /// upstream's test, the boundary's tangent perpendicular to the other surface's normal.
    /// The tangent lies in this surface's tangent plane, so its dot with the other normal
    /// is the sine of the angle between the normals times the sine of the tangent's angle
    /// to the curve: wherever the two surfaces cross at less than the tolerance (a
    /// cylinder 1e-4 inside a sphere crosses it at 4.3e-4 rad) every boundary passes
    /// upstream's test, one the curve crosses square on too. At an end of the domain that
    /// is what keeps two surfaces hugging each other within the tolerance from starting a
    /// curve there (tube ends meeting a hair off coincident, `wr579`, `wr580`: the
    /// crossing's own direction is off the end circle by 0.3 to 1.5 rad there, the normals
    /// 2.4e-5 apart). Across a seam the surface goes on and so does the curve, so a crossing
    /// of the seam is no end of it: taken for a touching point, the sphere's seam crossing
    /// was traced to from the curve's pieces on the seam's two sides, which stopped short
    /// of it at different points (their place across the curve is resolved only to the
    /// tolerance over the angle), and the faces they cut did not close. A tangent parallel
    /// to the curve is perpendicular to both normals, so the seams this takes as tangent
    /// are among upstream's.
    fn boundary_tangency(&self, point: &TsectPnt, s: SrfIndex) -> BoundaryTangency {
        // upstream's SM_DEG2RAD(2), which IsPerpendicularTo takes as degrees (kept as is)
        let angle_tol = deg2rad(2.0);
        let uv = point.uv_pos(s);
        let domain = self.domain(s);
        let other_norm = point.srf_norm(other(s));
        let curve = point.crv_deriv();
        let (closed_u, closed_v) = match s {
            SrfIndex::First => (self.closed_u[0], self.closed_v[0]),
            SrfIndex::Second => (self.closed_u[1], self.closed_v[1]),
        };
        // a seam runs along the curve; an end lies along the other surface
        let tangent = |boundary: Vec3, seam: bool| {
            if seam {
                boundary.is_parallel_to(curve, angle_tol)
            } else {
                other_norm.is_perpendicular_to(boundary, angle_tol)
            }
        };
        let tan_u = point.srf_du(s);
        let tan_v = point.srf_dv(s);
        let u = if are_same(domain.min().x, uv.x) {
            Some((tangent(tan_v, closed_u), tan_u))
        } else if are_same(domain.max().x, uv.x) {
            Some((tangent(tan_v, closed_u), -tan_u))
        } else {
            None
        };
        let v = if are_same(domain.min().y, uv.y) {
            Some((tangent(tan_u, closed_v), tan_v))
        } else if are_same(domain.max().y, uv.y) {
            Some((tangent(tan_u, closed_v), -tan_v))
        } else {
            None
        };
        BoundaryTangency { u, v }
    }

    /// Not upstream: whether `uv` lies on the seam of a closed direction of surface `s`: at
    /// an end of that direction's interval, as [`SurfaceIntersector::boundary_tangency`]
    /// reads a point on a boundary.
    pub(super) fn uv_on_seam(&self, s: SrfIndex, uv: Point2) -> bool {
        let domain = self.domain(s);
        let (closed_u, closed_v) = match s {
            SrfIndex::First => (self.closed_u[0], self.closed_v[0]),
            SrfIndex::Second => (self.closed_u[1], self.closed_v[1]),
        };
        (closed_u && (are_same(domain.min().x, uv.x) || are_same(domain.max().x, uv.x)))
            || (closed_v && (are_same(domain.min().y, uv.y) || are_same(domain.max().y, uv.y)))
    }

    /// Not upstream: whether `point` lies on the seam of a closed direction of one of the
    /// surfaces where that seam runs along the intersection curve
    /// ([`SurfaceIntersector::boundary_tangency`]'s test of a seam).
    pub(super) fn on_seam_along_curve(&self, point: &TsectPnt) -> bool {
        [SrfIndex::First, SrfIndex::Second].into_iter().any(|s| {
            let bounds = self.boundary_tangency(point, s);
            let (closed_u, closed_v) = match s {
                SrfIndex::First => (self.closed_u[0], self.closed_v[0]),
                SrfIndex::Second => (self.closed_u[1], self.closed_v[1]),
            };
            (closed_u && bounds.tangent_u()) || (closed_v && bounds.tangent_v())
        })
    }

    /// `m_vUVDomain[srf]`.
    const fn domain(&self, s: SrfIndex) -> &Extent2d {
        match s {
            SrfIndex::First => &self.uv_domains[0],
            SrfIndex::Second => &self.uv_domains[1],
        }
    }

    /// Walks the gap function of surface `s`'s tangent boundary from the point in
    /// steps `delta, 5 delta, 25 delta, ..` until one side of the point is
    /// classified (the sampling loop of `ClassifyBoundaryStartPointIntersection`):
    /// whether that side is degenerate, and (not upstream, for a `seam`) whether the seam
    /// passes the other surface on it ([`GapSide::passes`]).
    #[allow(clippy::too_many_arguments)]
    fn walk_gap_side(
        &self,
        k: &Kernel,
        point: &TsectPnt,
        s: SrfIndex,
        bi_norm: Vec3,
        tangent: Vec3,
        delta: f64,
        seam: bool,
        o_surf_pv: &mut [[Vec3; 2]; 2],
        w: &mut GapWalk,
    ) -> Result<GapSide> {
        let side = |degenerate: bool| GapSide {
            degenerate,
            passes: false,
        };
        let o = other(s);
        // the point's own gap, from this surface's point to the other's
        let own_gap = if s == SrfIndex::First {
            w.xsect_gap
        } else {
            -w.xsect_gap
        };
        let mut zero = true;
        let mut mono = true;
        let mut div = true;

        // init the sample arrays with the point
        w.curve_point[0] = point.srf_pos(s);
        w.o_surf_point[0] = point.srf_pos(o);
        w.gap[0] = Vec3::new(0.0, 0.0, 0.0);
        w.gap_length[0] = 0.0;
        w.inside[0] = true;

        let mut delta = delta;
        let mut ii = 1usize;
        loop {
            if ii > MAX_GAP_SAMPLES {
                return Err(SolidError::intersect(
                    OP_CLASSIFY,
                    IntersectFailure::NotClassifiedWithinSamples {
                        limit: MAX_GAP_SAMPLES,
                    },
                ));
            }
            // the sample array index: 1, then 2 (the last sample moves to 1)
            let tgt = if ii > 1 { 2 } else { 1 };
            set3(&mut w.inside, tgt, false);

            // the sample point UV values
            let uv0 = point.uv_pos(s) + point.uv_deriv(s) * delta;
            let uv1 = point.uv_pos(o) + point.uv_deriv(o) * delta;
            let mut uv_drop = Vec2::UNDEF;

            // the sample point is in both domains
            if self.domain(s).contains_point(uv0, 10.0 * EFF_ZERO)
                && self.domain(o).contains_point(uv1, 10.0 * EFF_ZERO)
            {
                // this surface's natural boundary point (status ignored upstream, passed
                // on as the fork does, bcc6f01)
                let p = self.surface(s).evaluate_point(k, uv0)?;
                set3(&mut w.curve_point, tgt, p);
                let cp = get3(&w.curve_point, tgt);

                // origin / current point distance
                w.sample_dist = (point.srf_pos(SrfIndex::Second) - cp).length();

                // the in-domain other surface point nearest to it
                let found = surface_local_point_solve_normalize(
                    k,
                    self.surface(o),
                    self.domain(o),
                    cp,
                    uv1,
                )?;
                if let Some([du, dv]) = found {
                    uv_drop = Point2::new(du, dv);
                    // status ignored upstream (the old values stay); passed on (fork
                    // bcc6f01)
                    let m = self.surface(o).evaluate(k, uv_drop, 1, 1, LEFT_UPPER)?;
                    copy_upper_half(o_surf_pv, &m, 1);

                    // the gap vector, minus the point's own gap (keeps tolerance
                    // noise from creating opposite gap vectors)
                    set3(&mut w.o_surf_point, tgt, o_surf_pv[0][0]);
                    let own = if s == SrfIndex::First {
                        -w.xsect_gap
                    } else {
                        w.xsect_gap
                    };
                    let g = (o_surf_pv[0][0] - cp) + own;
                    set3(&mut w.gap, tgt, g);
                    set3(&mut w.gap_length, tgt, g.length());
                    set3(&mut w.inside, tgt, true);
                }
            }

            let tgt1 = ((tgt + 3) - 1) % 3;
            let tgt2 = ((tgt + 3) - 2) % 3;
            if !get3(&w.inside, tgt) {
                // stepped off the domain: too short to sample, or continuously
                // diverging while shorter than 10 * approxTol, is degenerate
                return Ok(side(
                    ii < 3
                        || (mono
                            && div
                            && bi_norm.dot(get3(&w.gap, tgt1)) > 0.0
                            && w.sample_dist < self.this_approx_tol_3d * 10.0),
                ));
            }
            if ii >= 2 {
                let cp = get3(&w.curve_point, tgt);
                let g = get3(&w.gap, tgt);
                let gl = get3(&w.gap_length, tgt);

                // 1st: is the gap zero (coincident curves)
                if gl > w.scaled_zero {
                    zero = false;
                }

                // 2nd: is the gap function open: the first order intersection of the
                // planes (C, biNorm, tangent) and (S, Su, Sv) must be off a surface
                let open = self.is_gap_open(o, bi_norm, tangent, cp, uv_drop, o_surf_pv)?;

                // monotonic and diverging are only tested for a nonzero gap
                if !zero {
                    // 3rd: is the gap function monotonic
                    if g.dot(get3(&w.gap, tgt1)) <= 0.0 {
                        mono = false;
                    }
                    // 4th: is the gap diverging (growing faster than linear)
                    let gl1 = get3(&w.gap_length, tgt1);
                    let gl2 = get3(&w.gap_length, tgt2);
                    if gl == 0.0 || gl < gl1 + 1.0001 * (gl1 - gl2) {
                        div = false;
                    }
                }

                // Not upstream: the point's two surface points are apart, and from them the
                // gap grows: the seam passes the other surface here without meeting it
                let passes = seam && own_gap.length() > w.scaled_zero && own_gap.dot(g) > 0.0;

                // classify this side
                if !zero && mono && div && (open || passes) {
                    return Ok(GapSide {
                        degenerate: open,
                        passes,
                    });
                } else if zero && mono && div {
                    // try another point: move the current sample to the last
                    w.curve_point[1] = w.curve_point[2];
                    w.o_surf_point[1] = w.o_surf_point[2];
                    w.gap[1] = w.gap[2];
                    w.gap_length[1] = w.gap_length[2];
                    w.inside[1] = w.inside[2];
                } else {
                    // no longer diverging monotonically: this side can intersect
                    return Ok(side(false));
                }
            }
            ii += 1;
            delta *= 5.0;
        }
    }

    /// The `bOpen` test of `ClassifyBoundaryStartPointIntersection`: the point
    /// `P = S + du Su + dv Sv` nearest to `C` on the plane `(C, biNorm, tangent)` is
    /// outside the other surface's domain or behind the boundary; a singular system
    /// (parallel planes) is open.
    fn is_gap_open(
        &self,
        o: SrfIndex,
        bi_norm: Vec3,
        tangent: Vec3,
        cp: Point3,
        uv_drop: Point2,
        o_surf_pv: &[[Vec3; 2]; 2],
    ) -> Result<bool> {
        //  Solve: [ 2*Su*Su  2*Su*Sv  -(BXT)*Su][  du  ]   [ -2(S-C)*Su ]
        //         [ 2*Su*Sv  2*Sv*Sv  -(BXT)*Sv][  dv  ] = [ -2(S-C)*Sv ]
        //         [ (BXT)*Su (BXT)*Sv  0       ][lambda] = [-(BXT)*(S-C)]
        let bxt = bi_norm.cross(tangent);
        let sc = o_surf_pv[0][0] - cp;
        let su = o_surf_pv[1][0];
        let sv = o_surf_pv[0][1];
        let a = Matrix::from_row_major(
            3,
            3,
            vec![
                2.0 * su.dot(su),
                2.0 * su.dot(sv),
                -bxt.dot(su),
                2.0 * sv.dot(su),
                2.0 * sv.dot(sv),
                -bxt.dot(sv),
                bxt.dot(su),
                bxt.dot(sv),
                0.0,
            ],
        )?;
        let b = [-2.0 * sc.dot(su), -2.0 * sc.dot(sv), -bxt.dot(sc)];

        // solve: the solver fails when the two planes are parallel (a near-zero pivot
        // is a warning status upstream, not SM_SUCCESS)
        match a.solve_linear_system(&b) {
            Ok(sol) if !sol.near_singular => {
                let x0 = sol.x.first().copied().unwrap_or(0.0);
                let x1 = sol.x.get(1).copied().unwrap_or(0.0);
                let p_uv = Point2::new(uv_drop.x + x0, uv_drop.y + x1);
                let pc = o_surf_pv[0][0] + su * x0 + sv * x1 - cp;
                let pc_dot_bi_norm = pc.dot(bi_norm);
                Ok(!self.domain(o).contains_point(p_uv, EFF_ZERO) || pc_dot_bi_norm < -EFF_ZERO)
            }
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            _ => Ok(true), // open for nonzero gaps
        }
    }
}

/// What [`SurfaceIntersector::classify_boundary_point`] finds of a boundary start point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BoundaryPointClass {
    /// `ClassifyBoundaryStartPointIntersection`'s answer: the point is degenerate, not part
    /// of an intersection curve because of tangency or boundary effects.
    pub(crate) degenerate: bool,
    /// Not upstream (solidcraft#19261): the point is where the seam of a closed direction
    /// comes closest to the other surface without meeting it. Its two surface points are
    /// apart by more than their rounding, and walking along the seam to either side the
    /// gap grows from there, monotonically and faster than linearly, in the direction it
    /// already has: a strict minimum of the seam's distance from the other surface that is
    /// not zero. An intersection curve near it runs beside the seam and has no point on it.
    /// The point is the solve's answer, within the approximation tolerance, to where this
    /// boundary curve meets the other surface; across a seam, where the surface goes on,
    /// only a crossing of the curve answers that. At an end of the domain the point stays
    /// what upstream makes of it.
    pub(crate) beside_seam: bool,
}

/// One side of the gap walk ([`SurfaceIntersector::walk_gap_side`]).
#[derive(Debug, Clone, Copy)]
struct GapSide {
    /// Upstream's answer for the side: the gap diverges and is open, or the side is too
    /// short to sample.
    degenerate: bool,
    /// Not upstream: the boundary is a seam, the point's own gap is not zero and the gap
    /// diverges on this side in the own gap's direction.
    passes: bool,
}

/// The boundary classification of one surface point in
/// `ClassifyBoundaryStartPointIntersection` (`bBoundaryU/V`, `bTangentU/V`,
/// `sBiNormU/V`).
/// `None` when the point is not on that boundary, else `(tangent, bi_norm)`.
#[derive(Debug, Clone, Copy)]
struct BoundaryTangency {
    u: Option<(bool, Vec3)>,
    v: Option<(bool, Vec3)>,
}

impl BoundaryTangency {
    /// `bTangentU` (false off the boundary).
    fn tangent_u(&self) -> bool {
        self.u.is_some_and(|(t, _)| t)
    }

    /// `bTangentV` (false off the boundary).
    fn tangent_v(&self) -> bool {
        self.v.is_some_and(|(t, _)| t)
    }
}

/// The gap-function samples of `ClassifyBoundaryStartPointIntersection` (function
/// scope upstream: they carry over between sides and surfaces).
#[derive(Debug, Clone)]
struct GapWalk {
    curve_point: [Point3; 3],
    o_surf_point: [Point3; 3],
    gap: [Vec3; 3],
    gap_length: [f64; 3],
    inside: [bool; 3],
    sample_dist: f64,
    xsect_gap: Vec3,
    scaled_zero: f64,
}

/// Copies the entries `D[i][j]`, `i + j <= highest`, of an `Evaluate(.., bOnlyUpperHalf
/// = TRUE, ..)` result into `dst`: upstream writes only those, the others keep their
/// values.
fn copy_upper_half<const N: usize>(dst: &mut [[Vec3; N]; N], m: &[Vec<Vec3>], highest: usize) {
    for (i, (drow, mrow)) in dst.iter_mut().zip(m).enumerate() {
        for (j, (d, v)) in drow.iter_mut().zip(mrow).enumerate() {
            if i + j <= highest {
                *d = *v;
            }
        }
    }
}

/// `a[i]` for an index below 3.
const fn get3<T: Copy>(a: &[T; 3], i: usize) -> T {
    match i {
        0 => a[0],
        1 => a[1],
        _ => a[2],
    }
}

/// `a[i] = v` for an index below 3.
fn set3<T>(a: &mut [T; 3], i: usize, v: T) {
    match i {
        0 => a[0] = v,
        1 => a[1] = v,
        _ => a[2] = v,
    }
}

/// Whether `e` is the refusal of a tangent contact that cannot be traced through
/// ([`IntersectFailure::Tangent`]) and nothing else: it keeps no cause, or its cause is
/// such a refusal too. An advanced intersector's `compute_point_values` reports any
/// failure of its singularity handling as that refusal with the failure as its cause; an
/// evaluation that failed there is not a tangent contact.
fn is_tangent_refusal(e: &SolidError) -> bool {
    e.intersect_failure() == Some(&IntersectFailure::Tangent)
        && e.cause().is_none_or(is_tangent_refusal)
}

/// `ComputeSingularityPoint` (virtual) on points outside the arena: the basic
/// intersector does not handle singular or tangent points (`SM_ERR`).
fn compute_singularity_point_base(
    _uv_values: [Point2; 2],
    _point: &mut TsectPnt,
    _previous: Option<&TsectPnt>,
) -> Result<()> {
    Err(SolidError::intersect(OP_SING, IntersectFailure::Tangent))
}

/// True when `point` is farther than `tol_3d` from every start point's curve point
/// and from both ends of every curve in `curves_3d` (`sm_IsPointUnique`; an end that
/// fails to evaluate keeps the previous end's value, initially undefined).
///
/// # Errors
///
/// [`SolidError::Unported`] from the curve evaluations.
pub fn is_point_unique(
    k: &Kernel,
    point: Point3,
    start_points: &[&TsectPnt],
    curves_3d: &[Curve],
    tol_3d: f64,
) -> Result<bool> {
    // check the start points for duplicates
    for sp in start_points {
        if point.distance(sp.crv_pos()) < tol_3d {
            return Ok(false);
        }
    }

    // check the curve start/end points for duplicates
    for curve in curves_3d {
        let ivl = curve.natural_interval();
        let mut p = Vec3::UNDEF;
        if let Some(v) = ignored(curve.evaluate_point(k, ivl.min()))? {
            p = v;
        }
        if point.distance(p) < tol_3d {
            return Ok(false);
        }
        if let Some(v) = ignored(curve.evaluate_point(k, ivl.max()))? {
            p = v;
        }
        if point.distance(p) < tol_3d {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---- helpers --------------------------------------------------------------------------------

/// `smos_Min`.
fn min_f(a: f64, b: f64) -> f64 {
    crate::math::min2(a, b)
}

/// `Evaluate(uv, h, h, TRUE, TRUE, TRUE, .., TRUE)`.
const LEFT_UPPER: EvaluateFlags = EvaluateFlags {
    u_side: Side::Left,
    v_side: Side::Left,
    only_upper_half: true,
    non_zero_tangents: true,
};

/// [`LEFT_UPPER`] with exact tangents (what upstream has written when the zero
/// tangent replacement fails).
const LEFT_UPPER_EXACT: EvaluateFlags = EvaluateFlags {
    non_zero_tangents: false,
    ..LEFT_UPPER
};

/// A boundary curve of [`SurfaceIntersector::do_boundary_plane_test`] in its curve
/// intersection solutions (`0`: the first curve, `1`: the second, `2` / `3`: their
/// analytic replacements) with its natural interval (`None` for the analytic
/// replacements, which the handle cannot reach).
#[derive(Debug, Clone, Copy, PartialEq)]
struct BoundaryCurve(u8, Option<Extent1d>);

impl SolutionObject for BoundaryCurve {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        self.1
    }
}

// ---- unported callees --------------------------------------------------------------------------

/// `crSurface.IsSingularity(uv, eSingDir)`: the plane override (none); other kinds
/// run `SmSurface::IsSingularity`.
fn is_singularity(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(bool, SurfParamType)> {
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(p.is_singularity()),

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
            let r = surface.is_singularity(k, uv, EFF_ZERO, false)?;
            Ok((r.singular, r.direction))
        }
    }
}

/// `crSurface.LocalPointSolve(domain, SM_SO_NORMALIZE, point, guess, found, sol)`:
/// the solution's start parameters when found.
fn surface_local_point_solve_normalize(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    guess: Point2,
) -> Result<Option<[f64; 2]>> {
    let r = surface.local_point_solve::<crate::surface::surface::p4::NoObject>(
        k,
        domain,
        SolverOperation::Normalize,
        point,
        guess,
    )?;
    if r.found {
        Ok(Some([
            r.solution.start.param(0)?,
            r.solution.start.param(1)?,
        ]))
    } else {
        Ok(None)
    }
}

/// `surface.LocalSurfaceSolve(domain, other, other_domain, SM_SO_NORMALIZE, tol, NULL,
/// NULL, guess, other_guess, found, sol)`: the solution's start parameters `[u0, v0,
/// u1, v1]` when found.
fn surface_local_surface_solve_normalize(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    other: &Surface,
    other_domain: &Extent2d,
    _tol: f64,
    guess: Point2,
    other_guess: Point2,
) -> Result<Option<[f64; 4]>> {
    Ok(surface
        .local_surface_solve(
            k,
            domain,
            other,
            other_domain,
            SolverOperation::Normalize,
            &[],
            guess,
            other_guess,
        )?
        .map(|s| [s.uv.x, s.uv.y, s.other_uv.x, s.other_uv.y]))
}

/// [`SurfaceIntersector::compute_law_point_values`] on the intersector of `v`, its
/// virtual calls (`EvaluateLawPoint`, `ComputePointValuesDelta`) dispatched to `v`,
/// with the guess UV points `guess`.
///
/// # Errors
///
/// As [`SurfaceIntersector::compute_law_point_values`], with the errors of `v`'s
/// overrides.
#[allow(clippy::too_many_arguments)]
pub fn compute_law_point_values_with<'s, V: IntersectorVirtuals<'s> + ?Sized>(
    v: &mut V,
    k: &Kernel,
    parameter: f64,
    guess: LawGuess,
    delta_step: f64,
    law: &LawPointOptions<'_>,
    law_curve: &mut FilletLaw,
    skip_computing_uvs: bool,
    point: &mut TsectPnt,
) -> Result<()> {
    let mut delta_step = delta_step;
    // the last try's failure, kept as the cause when no try passes
    let mut last_failure = None;
    let ivl = &law.point_curve_interval;

    // for 6 iterations
    for _ in 0..LAW_DELTA_TRIES {
        // the guesses (read through the references on every try)
        let [uv0, uv1] = match guess {
            LawGuess::Given(uvs) => uvs,
            LawGuess::PointUvs => [
                point.uv_pos(SrfIndex::First),
                point.uv_pos(SrfIndex::Second),
            ],
        };

        // the plane and delta plane to intersect (statuses ignored upstream; passed on
        // as the fork does, bcc6f01)
        let delta_param = parameter + delta_step;
        let mut pv = [Vec3::UNDEF; 2];
        let mut pv_delta = [Vec3::UNDEF; 2];
        let r = law.point_curve.evaluate(k, parameter, 1, true, true)?;
        for (d, s) in pv.iter_mut().zip(r) {
            *d = s;
        }
        let r = law.point_curve.evaluate(k, delta_param, 1, true, true)?;
        for (d, s) in pv_delta.iter_mut().zip(r) {
            *d = s;
        }

        if law.average_normals {
            let [n0, n1] = law.normals;
            let inv = ivl.inversion(parameter);
            // `SER( Inversion(dParameter, ..) )`: SM_ERR outside the interval or for a
            // zero-length one
            if !inv.is_success() {
                return Err(SolidError::intersect(
                    OP_LAW,
                    IntersectFailure::LawParameterNotInverted { parameter },
                ));
            }
            let t = inv.parameter.unwrap_or(UNDEF_DOUBLE);
            pv[1] = n0 * (1.0 - t) + n1 * t;
            let inv = ivl.inversion(delta_param);
            // the step may end just past the interval, where the unclamped parameter
            // is set and extrapolates as wanted: only an undefined one is passed on
            if inv.parameter.is_none() {
                return Err(SolidError::intersect(
                    OP_LAW,
                    IntersectFailure::LawParameterNotInverted {
                        parameter: delta_param,
                    },
                ));
            }
            let t = inv.parameter.unwrap_or(UNDEF_DOUBLE);
            pv_delta[1] = n0 * (1.0 - t) + n1 * t;
        }

        // unitize the plane normals
        pv[1] = pv[1].unitize()?;
        pv_delta[1] = pv_delta[1].unitize()?;

        // the surface/surface/plane intersections
        let uvs = if skip_computing_uvs {
            [
                point.uv_pos(SrfIndex::First),
                point.uv_pos(SrfIndex::Second),
            ]
        } else {
            let (curve_param, uvs) = v.evaluate_law_point(
                k,
                parameter,
                uv0,
                uv1,
                law_curve,
                law.law_orient,
                ivl,
                law.surface_orientations,
                pv[0],
                pv[1],
            )?;
            // (an override that leaves the curve parameter unset: undefined)
            if let Some(u) = point.user_doubles.get_mut(0) {
                *u = curve_param.unwrap_or(UNDEF_DOUBLE);
            }
            uvs
        };
        let (curve_delta_param, uv_deltas) = v.evaluate_law_point(
            k,
            delta_param,
            uv0,
            uv1,
            law_curve,
            law.law_orient,
            ivl,
            law.surface_orientations,
            pv_delta[0],
            pv_delta[1],
        )?;

        // build the delta point
        let mut delta_pnt = TsectPnt::new();
        delta_pnt.curve_parameter = point.curve_parameter + delta_step;
        delta_pnt.user_doubles[0] = curve_delta_param.unwrap_or(UNDEF_DOUBLE);
        delta_pnt.user_doubles[1] = delta_param;

        // surface and curve values for both parameters (any failure retries;
        // `Unported` propagates)
        match v.compute_point_values_delta(k, uvs, uv_deltas, point, &mut delta_pnt) {
            Ok(()) => return Ok(()),
            Err(
                e @ (SolidError::Unported { .. }
                | SolidError::Cancelled { .. }
                | SolidError::OutOfFuel { .. }),
            ) => return Err(e),
            Err(e) => last_failure = Some(e),
        }

        // next iteration with a bigger delta step
        delta_step *= 10.0;
    }
    let failure = Failure::new(
        OP_LAW,
        IntersectFailure::NoDeltaStep {
            tries: LAW_DELTA_TRIES,
        },
    );
    Err(match last_failure {
        Some(cause) => failure.caused_by(cause),
        None => failure,
    }
    .into_error())
}

/// The delta steps [`compute_law_point_values_with`] tries, each ten times the last.
const LAW_DELTA_TRIES: usize = 6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;

    fn plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::new(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn two_planes() -> (Surface, Surface) {
        (
            plane([0.0, -0.5, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([0.0, 0.0, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        )
    }

    #[test]
    fn a_law_point_with_no_delta_step_keeps_the_last_tries_failure() {
        use crate::blend::fillet_law::FilletLawKind;
        use crate::curve::line::Line;
        use crate::surface::offset_surface::OffsetSurface;
        let k = &Kernel::default();
        let (a, b) = two_planes();
        // a law intersection meets the offsets of its surfaces
        let a = Surface::from(OffsetSurface::new(k, 0.0, a, true, 0).unwrap());
        let b = Surface::from(OffsetSurface::new(k, 0.0, b, true, 0).unwrap());
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        // the planes' common line, y = 0, z = 0
        let line = Curve::from(Line::from_points(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0), 3));
        let law = LawPointOptions {
            law_orient: false,
            point_curve: &line,
            point_curve_interval: Extent1d::from_min_max(0.0, 1.0),
            normals: [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, -1.0, 0.0)],
            average_normals: false,
            surface_orientations: [1.0, 1.0],
        };
        let mut p = TsectPnt::new();
        // the basic intersector has no delta-step values: every try fails
        let e = si
            .compute_law_point_values(
                k,
                0.5,
                Point2::new(0.5, 0.5),
                Point2::new(0.5, 0.5),
                1e-6,
                &law,
                &mut FilletLaw::new(FilletLawKind::Linear {
                    start_radius: 0.1,
                    end_radius: 0.1,
                }),
                false,
                &mut p,
            )
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::NoDeltaStep {
                tries: LAW_DELTA_TRIES
            }),
            "{e}"
        );
        let cause = e.cause().expect("the last try's failure is kept");
        assert_eq!(
            cause.intersect_failure(),
            Some(&IntersectFailure::DeltaStepUnsupported),
            "{cause}"
        );
        assert!(e.is_refusal() == cause.is_refusal() && e.is_defect() == cause.is_defect());
    }

    #[test]
    fn crossing_point_of_two_planes() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let mut p = TsectPnt::new();
        si.compute_point_values(
            &Kernel::default(),
            [Point2::new(0.3, 0.5), Point2::new(0.3, 0.5)],
            &mut p,
            None,
            None,
        )
        .unwrap();
        assert_eq!(p.point_type, IntersectionPointType::Crossing);
        assert_eq!(p.crv_pos(), Vec3::new(0.3, 0.0, 0.0));
        assert!((p.crv_deriv().length() - 1.0).abs() < 1e-15);
        assert!((p.crv_deriv().x.abs() - 1.0).abs() < 1e-15);
        assert!((p.tangent_plane_angle_rad - PI / 2.0).abs() < 1e-15);
        assert!(!si
            .classify_boundary_start_point_intersection(&Kernel::default(), &p)
            .unwrap());
    }

    #[test]
    fn parallel_planes_make_a_tangent_point() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let mut p = TsectPnt::new();
        // no previous point: the singularity handling is SM_ERR
        assert!(si
            .compute_point_values(
                &Kernel::default(),
                [Point2::new(0.3, 0.5), Point2::new(0.3, 0.5)],
                &mut p,
                None,
                None
            )
            .is_err());
        p.point_type = IntersectionPointType::TangentPoint;
        assert!(si
            .classify_boundary_start_point_intersection(&Kernel::default(), &p)
            .unwrap());
    }

    #[test]
    fn flush_single_and_traced_points() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert!(out.curves_3d.is_empty());

        let mut ids = Vec::new();
        for i in 0..4 {
            let t = 0.25 * f64::from(i);
            let mut p = TsectPnt::new();
            si.compute_point_values(
                &Kernel::default(),
                [Point2::new(t, 0.5), Point2::new(t, 0.5)],
                &mut p,
                None,
                None,
            )
            .unwrap();
            p.curve_parameter = t;
            ids.push(si.alloc_point(p));
        }
        let first = ids[0];
        si.add_point_to_curve(first).unwrap();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        assert_eq!(out.curve_types, vec![TsectCurveType::Touching]);
        assert!(si.curve_points().is_empty());

        for &id in &ids {
            si.add_point_to_curve(id).unwrap();
        }
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 2);
        assert_eq!(out.uv_curves[0].len(), 2);
        assert_eq!(out.curve_types[1], TsectCurveType::Crossing);

        // the single point is no longer unique
        si.add_point_to_curve(first).unwrap();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 2);
    }

    /// The points of a trace along `x` at `ts`, each on both planes at (t, 0.5), the tangent
    /// along +x, `curve_parameter = t`; `zero_tangent_first` makes the first a tangent end
    /// point (a zero curve tangent, as `compute_point_values` stores at a tangency).
    fn trace_along_x(
        k: &Kernel,
        si: &mut SurfaceIntersector,
        ts: &[f64],
        zero_tangent_first: bool,
    ) {
        for (i, &t) in ts.iter().enumerate() {
            let mut p = TsectPnt::new();
            si.compute_point_values(
                k,
                [Point2::new(t, 0.5), Point2::new(t, 0.5)],
                &mut p,
                None,
                None,
            )
            .unwrap();
            if p.crv_deriv().x < 0.0 {
                p.curve_pv[1] = -p.curve_pv[1];
                for s in 0..2 {
                    p.uv_curve_pv[s][1] = -p.uv_curve_pv[s][1];
                }
            }
            p.curve_parameter = t;
            if zero_tangent_first && i == 0 {
                p.curve_pv[1] = Vec3::ZERO;
            }
            let id = si.alloc_point(p);
            si.add_point_to_curve(id).unwrap();
        }
    }

    /// Two points `chord` apart, both with the unit tangent -z and the UV tangent -v, the
    /// step between them as long as the chord (as the trace counts it).
    fn flushed_span(chord: Vec3) -> TsectCurves {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        for (at, t) in [(Vec3::ZERO, 0.0), (chord, chord.length())] {
            let mut p = TsectPnt::new();
            p.curve_pv = [at, Vec3::new(0.0, 0.0, -1.0)];
            for uv in &mut p.uv_curve_pv {
                *uv = [Vec2::new(at.x, at.z), Vec2::new(0.0, -1.0)];
            }
            p.point_type = IntersectionPointType::Crossing;
            p.curve_parameter = t;
            let id = si.alloc_point(p);
            si.add_point_to_curve(id).unwrap();
        }
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        out
    }

    /// A step that lands 4e-3 to the side of its tangents and only 5e-4 along them (the start
    /// of the G2 round of radius 9 at a boss foot, whose wall it nearly touches there) runs
    /// down all the way, in 3D and in UV. With derivatives as long as the step, z is
    /// `-A (3t² - 2t³) - L (t - 3t² + 2t³)` for the advance A and the step L: -4.7e-4 at a
    /// quarter of the way and back at -3e-5 at three quarters.
    #[test]
    fn a_span_that_lands_beside_its_tangents_does_not_double_back() {
        let k = &Kernel::default();
        let (across, down) = (4.149e-3, 5e-4);
        let out = flushed_span(Vec3::new(across, 0.0, -down));
        let length = Vec3::new(across, 0.0, -down).length();
        let (mut z, mut v) = (0.0, 0.0);
        for i in 1..=64 {
            let t = length * f64::from(i) / 64.0;
            let p = out.curves_3d[0].evaluate_point(k, t).unwrap();
            assert!(p.z < z, "z {} after {z} at {t}", p.z);
            z = p.z;
            for uv in &out.uv_curves {
                let q = uv[0].evaluate_point(k, t).unwrap();
                assert!(
                    (q.x - p.x).abs() < 1e-15 && (q.y - p.z).abs() < 1e-15,
                    "{q:?} {p:?}"
                );
            }
            v = p.x;
        }
        assert!((z + down).abs() < 1e-15 && (v - across).abs() < 1e-15);
    }

    /// A span whose tangents run along its chord, or up to three times off it, keeps the
    /// derivatives of its step's length, bit for bit.
    #[test]
    fn a_span_that_follows_its_tangents_keeps_its_derivatives() {
        for chord in [Vec3::new(0.0, 0.0, -1.0), Vec3::new(2.0, 0.0, -1.0)] {
            let out = flushed_span(chord);
            let crate::curve::curve::CurveKind::BSpline(c) = out.curves_3d[0].kind() else {
                panic!("not a B-spline");
            };
            let second = c.nurb_ref().unwrap().cpts()[1];
            assert_eq!((second.x, second.y), (0.0, 0.0));
            assert_eq!(second.z.to_bits(), (0.0 + -chord.length() / 3.0).to_bits());
        }
    }

    /// Marks the trace's points at `idx` singular (`SM_IP_SINGULARITY`), as the trace marks
    /// the points it places at a nexus of intersection curves.
    fn mark_singular(si: &mut SurfaceIntersector, idx: &[usize]) {
        let ids: Vec<_> = si.curve_points().to_vec();
        for &i in idx {
            si.point_mut(ids[i]).unwrap().point_type = IntersectionPointType::Singularity;
        }
    }

    /// A zero tangent at a trace end (a tangency) makes the collapse's accuracy test
    /// unevaluable: the run stays, as on the base, and the curve flushes. The six points keep
    /// five spans: 6 knots, multiplicities 4, 3, 3, 3, 3, 4 (cubic, C0 at each interior knot).
    #[test]
    fn zero_tangent_at_an_end_run_still_flushes() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let tol = si.this_approx_tol_3d();
        trace_along_x(
            k,
            &mut si,
            &[0.0, 0.3 * tol, 0.6 * tol, 0.9 * tol, 0.5, 1.0],
            true,
        );
        mark_singular(&mut si, &[0, 1, 2, 3]);
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        let (knots, mults) = out.curves_3d[0].knots(k, None).unwrap();
        assert_eq!(knots.len(), 6);
        assert_eq!(mults, vec![4, 3, 3, 3, 3, 4]);
    }

    /// Two planes 2 degrees apart meeting along the x axis cross at under 5 degrees: the curve
    /// is near tangent whether or not an end run of points was collapsed to one span.
    #[test]
    fn a_collapsed_near_tangent_crossing_stays_near_tangent() {
        let k = &Kernel::default();
        let a = plane([0.0, -0.5, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        // cos and sin of 2 degrees
        let (cos, sin) = (0.999_390_827_019_095_8, 0.034_899_496_702_500_97);
        let b = plane(
            [0.0, -0.5 * cos, -0.5 * sin],
            [1.0, 0.0, 0.0],
            [0.0, cos, sin],
        );
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        trace_along_x(k, &mut si, &[0.0, 1e-4, 2e-4, 1.0], false);
        mark_singular(&mut si, &[0, 1, 2]);
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curve_types, vec![TsectCurveType::NearTangent]);
        // the run did collapse: one span, two knots
        let (knots, _) = out.curves_3d[0].knots(k, None).unwrap();
        assert_eq!(knots.len(), 2);
    }

    /// A NaN curve parameter at the trace end is still refused (the base built a curve holding NaN):
    /// "keep the run" is for an unevaluable tangent only.
    #[test]
    fn a_nan_parameter_in_an_end_run_is_still_refused() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let tol = si.this_approx_tol_3d();
        trace_along_x(
            k,
            &mut si,
            &[0.0, 0.3 * tol, 0.6 * tol, 0.9 * tol, 0.5, 1.0],
            false,
        );
        mark_singular(&mut si, &[0, 1, 2, 3]);
        let ids: Vec<_> = si.curve_points().to_vec();
        si.point_mut(ids[5]).unwrap().curve_parameter = f64::NAN;
        let mut out = TsectCurves::default();
        assert!(si.flush_curve(k, &mut out).is_err());
        assert!(out.curves_3d.is_empty());
    }

    /// The points of a trace along `x` whose last four lie within the tolerance of its end:
    /// `0, 0.5, 1 - 0.9 tol, 1 - 0.6 tol, 1 - 0.3 tol, 1`.
    fn end_run_trace(k: &Kernel, si: &mut SurfaceIntersector) {
        let tol = si.this_approx_tol_3d();
        trace_along_x(
            k,
            si,
            &[
                0.0,
                0.5,
                1.0 - 0.9 * tol,
                1.0 - 0.6 * tol,
                1.0 - 0.3 * tol,
                1.0,
            ],
            false,
        );
    }

    /// A run of crossing points within the tolerance of a trace end keeps its spans: the
    /// trace computed each tangent from the surfaces, and the short spans are the trace's
    /// (the kernel rig's intersection curves keep theirs). Six points, five spans: 6 knots,
    /// multiplicities 4, 3, 3, 3, 3, 4.
    #[test]
    fn a_crossing_end_run_keeps_its_spans() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        end_run_trace(k, &mut si);
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        let (knots, mults) = out.curves_3d[0].knots(k, None).unwrap();
        assert_eq!(knots.len(), 6);
        assert_eq!(mults, vec![4, 3, 3, 3, 3, 4]);
    }

    /// The same run of points at a singular end (a nexus of intersection curves, where the
    /// trace's tangents are not the surfaces' crossing direction) becomes one span: the
    /// knots 0, 0.5 and 1, multiplicities 4, 3, 4.
    #[test]
    fn a_singular_end_run_becomes_one_span() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        end_run_trace(k, &mut si);
        mark_singular(&mut si, &[2, 3, 4, 5]);
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        let (knots, mults) = out.curves_3d[0].knots(k, None).unwrap();
        assert_eq!(knots, vec![0.0, 0.5, 1.0]);
        assert_eq!(mults, vec![4, 3, 4]);
    }

    /// #30534: a crossing trace whose final spans shrink below `SmBSplineCurve::Test #15`'s
    /// internal-pole tolerance (`ZONE_TOL_3D / 10 = 1e-6`) collapses those sub-pole spans so
    /// the flushed B-spline has no `Bad Repeated CPts`, while keeping normal crossing spans.
    #[test]
    fn a_crossing_sub_pole_span_is_collapsed_to_avoid_repeated_cpts() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        trace_along_x(
            k,
            &mut si,
            &[
                0.0,
                0.5,
                1.0 - 5.0e-6,
                1.0 - 1.5e-6,
                1.0 - 3.0e-7,
                1.0 - 7.0e-8,
                1.0,
            ],
            false,
        );
        let mut out = TsectCurves::default();
        si.flush_curve(k, &mut out).unwrap();
        assert_eq!(out.curves_3d.len(), 1);
        let crate::curve::curve::CurveKind::BSpline(bs) = out.curves_3d[0].kind() else {
            panic!("expected BSplineCurve");
        };
        let pole_tol = crate::geom::tol::ZONE_TOL_3D / 10.0;
        assert!(
            !bs.has_internal_pole(k, pole_tol).unwrap(),
            "flushed curve must not retain sub-pole spans"
        );
        let (knots, _) = out.curves_3d[0].knots(k, None).unwrap();
        assert_eq!(knots, vec![0.0, 0.5, 1.0 - 5.0e-6, 1.0 - 1.5e-6, 1.0]);
    }

    #[test]
    fn unique_points() {
        let k = &Kernel::default();
        let p = TsectPnt::new();
        assert!(is_point_unique(k, Vec3::new(0.0, 0.0, 0.0), &[], &[], 1e-3).unwrap());
        let mut q = p.clone();
        q.curve_pv[0] = Vec3::new(0.0, 0.0, 1e-4);
        assert!(!is_point_unique(k, Vec3::new(0.0, 0.0, 0.0), &[&q], &[], 1e-3).unwrap());
    }

    /// Only the refusal of a tangent contact counts as one: bare, or reported for a
    /// refusal of the singularity handling. The same refusal reported for another
    /// failure (an evaluation that failed) does not.
    #[test]
    fn a_tangent_refusal_with_another_cause_is_not_one() {
        let refusal = || SolidError::intersect(OP_SING, IntersectFailure::Tangent);
        let wrap = |cause| {
            Failure::new(OP_SING, IntersectFailure::Tangent)
                .caused_by(cause)
                .into_error()
        };
        assert!(is_tangent_refusal(&refusal()));
        assert!(is_tangent_refusal(&wrap(refusal())));
        let other = SolidError::intersect(OP_SING, IntersectFailure::Failed("evaluation"));
        assert!(!is_tangent_refusal(&other));
        assert!(!is_tangent_refusal(&wrap(other)));
    }

    /// Two unit squares in the plane z = 0 that share the edge y = 1, 0 <= x <= 1: the
    /// boundary test answers with that edge, a tangent curve from (0, 1, 0) to (1, 1, 0).
    /// The normals are parallel at both ends, where the basic intersector refuses the
    /// point; that refusal used to fail the test.
    #[test]
    fn two_coplanar_squares_sharing_an_edge_graze_in_that_edge() {
        let k = &Kernel::default();
        let a = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let mut p1 = PatchBoundaryBoundingPlanes::new(d);
        let mut p2 = PatchBoundaryBoundingPlanes::new(d);
        let mut out = TsectCurves::default();
        let bbox = Extent3d::from_bounds(0.0, 0.0, 0.0, 1.0, 2.0, 0.0);
        let r = si.do_boundary_plane_test(k, &mut p1, &mut p2, 1e-3, &bbox, &mut out);
        assert_eq!(r.unwrap(), BoundaryPlaneTestResult::Graze);
        assert_eq!(out.curve_types, vec![TsectCurveType::Tangent]);
        let edge = &out.curves_3d[0];
        let (knots, _) = edge.knots(k, None).unwrap();
        let mut ends =
            [knots[0], knots[knots.len() - 1]].map(|t| edge.evaluate_point(k, t).unwrap());
        ends.sort_by(|p, q| p.x.total_cmp(&q.x));
        for (end, x) in ends.iter().zip([0.0, 1.0]) {
            assert!((*end - Vec3::new(x, 1.0, 0.0)).length() < 1e-12, "{end:?}");
        }
        let mid = edge.evaluate_point(k, 0.5 * (knots[0] + knots[knots.len() - 1]));
        assert!((mid.unwrap() - Vec3::new(0.5, 1.0, 0.0)).length() < 1e-12);
    }

    #[test]
    fn plane_boundary_test_of_perpendicular_planes_is_unknown() {
        let k = &Kernel::default();
        let (a, b) = two_planes();
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let k = Kernel::default();
        let mut p1 = PatchBoundaryBoundingPlanes::new(d);
        let mut p2 = PatchBoundaryBoundingPlanes::new(d);
        let mut out = TsectCurves::default();
        let bbox = Extent3d::from_bounds(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
        let r = si.do_boundary_plane_test(&k, &mut p1, &mut p2, 1e-3, &bbox, &mut out);
        // (the bounding planes of a plane go through `SmPlane::CreateIsoParametricCurve`,
        // surface.plane_p1, ported): no pair of boundary planes has opposite normals
        assert_eq!(r.unwrap(), BoundaryPlaneTestResult::Unknown);
    }
}
