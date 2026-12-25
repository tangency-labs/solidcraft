//! `SmSurfaceIntersector`, part 5: the top level surface/surface intersection
//! ([`do_intersection`]) and its grazing-box shortcut
//! ([`SurfaceIntersector::grazing_box_process`]).
//!
//! Upstream: `source/SMLib/src/SmSurfaceIntersector.cpp`.
//!
//! | Rust                                                  | Upstream                      |
//! |-------------------------------------------------------|-------------------------------|
//! | [`do_intersection`], [`AdvSurfaceIntersector::do_intersection_with_caches`] | `DoIntersection` |
//! | [`intersection_surface_caches`], [`IntersectionSurface`] | the `smsurf_GetSurfaceCache` / `GetTree` calls at the top of `DoIntersection` |
//! | [`SurfaceIntersector::grazing_box_process`], [`GrazingBox`] | `GrazingBoxProcess`     |
//!
//! Deviations:
//! - **Dispatch.** `DoIntersection` is a base class method, but every upstream caller
//!   (`SmSurface::GlobalSurfaceIntersect`, `SmSurface::ParallelProjectCurve`) runs it
//!   on an `SmAdvSurfaceIntersector`, whose `SolveBranch` / `LocalSolve` overrides
//!   answer the `SM_SO_INTERSECTION_TEST` solve and whose `FindInteriorCurves`
//!   override finds the interior loops. It is therefore ported on
//!   [`AdvSurfaceIntersector`] (on a plain `SmSurfaceIntersector` the base
//!   `LocalSolve` stores node-only solutions whose box and domain values are never
//!   set, a case no caller reaches). `ComputePointValues` (part 2, called by
//!   `FindBoundaryStartPoints` and part 4's `TraceCurve`) reaches the advanced
//!   `ComputeSingularityPoint` override through the base's `advanced` flag, which
//!   [`AdvSurfaceIntersector::new`] sets.
//! - **Surface caches.** Rust surfaces keep no cache, so the caller hands the caches
//!   in ([`intersection_surface_caches`] builds them as `smsurf_GetSurfaceCache` /
//!   `GetTree` would; [`do_intersection`] does both). One
//!   cache per surface, one for a self intersection (upstream gets the same cache
//!   twice). The temporary flags (`m_bPointTestEnabled = FALSE`,
//!   `m_bProcessBoundaryCurves = TRUE`) are set before the first solve rather than
//!   after it (that `SM_SO_INTERSECTION_TEST` solve and `GrazingBoxProcess` read
//!   neither) and stay set on the caller's caches (upstream restores them on return; here
//!   the caches stay borrowed by the solver for `'t`, so they cannot be written
//!   back on exit; [`do_intersection`]'s caches are local, so it is unaffected).
//!   The boundary bounding planes are computed on copies of the caches' (each lazily
//!   computed plane is the same), and `FindBoundaryStartPoints` runs on copies of the
//!   caches, flags included.
//! - **Closure is no self intersection** (not upstream, #18117). A self intersection
//!   drops the curves that are the surface's own closure: UV curves that are the iso-lines
//!   at the two ends of a closing direction, at the same parameter across, proved for the
//!   whole curve from their control points ([`is_closure_curve`]); upstream reports a
//!   closed surface's seam as a self intersection, so a closed offset surface failed its
//!   own validity test. Every other curve, a crossing on or next to the seam too, is kept.
//! - **Outputs.** The out-params become one returned [`SurfaceIntersection`] (a
//!   `NULL` UV curve is `None`); on an error nothing is returned. `GrazingBoxProcess`
//!   returns its curve instead of appending it to the out-params.
//! - **Statuses.** `TraceCurve`'s status, ignored upstream (no curve is flushed), is
//!   ignored except [`SolidError::Unported`], which always propagates; so is
//!   `EvaluatePoint`'s in the degenerate curve sweep (an unset point is
//!   [`Vec3::UNDEF`]). `IsDegenerate()` (default tolerance `SM_EFF_ZERO`) and
//!   `IsPointOnCurve` return `SmBoolean` upstream and cannot fail; their Rust ports
//!   return `Result`, and an error from them (unreachable today) propagates instead
//!   of reading as `FALSE`. Mismatched curve arrays in the degenerate
//!   curve sweep (an `SM_ASSERT`, then a read past the array upstream) are
//!   [`SolidError::InvalidInput`].
//! - **Bounded loops.** The start point loop pops one start point per pass; no pass
//!   adds start points (`TraceCurve` adds none), so it ends after at most as many
//!   passes as `FindBoundaryStartPoints` made points.
//! - **Grazing cylinder boundaries.** For a cylinder pair, trace crossings that graze
//!   multiple domain sides first ([`prioritize_grazing_cylinder_starts`]).
//!   Starting at the other end can leave the curve short of the grazing boundaries.
//! - **Touching points left for a start point** (not upstream). After the interior
//!   curves and the removal of degenerate curves that lie on other curves, a touching
//!   point `FindBoundaryStartPoints` dropped because a start point lies on it is
//!   added when its surface points are within the tolerance and it is on none of the
//!   curves left ([`SurfaceIntersector::add_deferred_touching_points`]); such points
//!   come after the traced curves, where upstream's boundary pass would have put them
//!   first.
//! - **Fix (WR-76, #392).** A traced curve removes, before it is flushed, the start
//!   points left in a tangent cluster with either of its ends
//!   (`SurfaceIntersector::remove_end_tangent_clusters`); the SolidCraft fork's
//!   tangency-labs/smlib@0ce09f2. Upstream traces each of them again.
//! - **Fix (WR-77, #393, #2110).** The curves are split at the singular points they
//!   pass through after the tangent nodes are added (`super::singular_splits`); the
//!   SolidCraft fork's tangency-labs/smlib@3c9d1d3. Always on (once the opt-in
//!   `ssi_split_curves_at_singular_points`).
//! - **Ends at singular points (not upstream, #25935).** Before the split, a crossing curve
//!   that stopped inside both domains short of a singular point is made to end on it
//!   (`super::singular_splits::end_curves_at_singular_points`): a marcher cannot step onto
//!   the point, and the boolean found no vertex where the curve and the branch through it
//!   meet.
//! - **Tangential curves (WR-75, #395).** After the interior curves, the SolidCraft fork's
//!   tangential curve pass traces the curves along which the surfaces touch and the crossing
//!   branches through their contact points (`super::tangent_curves`); always on (once the
//!   opt-in `ssi_tangent_curve_tracer`). Not in a self intersection whose two domains overlap
//!   or touch (#18930, `AdvSurfaceIntersector::trivial_solution_in_both_domains`), where the
//!   surface touches itself everywhere at equal parameters; a self tangency at two different
//!   parameters there is left to the marcher. A self intersection also
//!   skips the boundary start point search, the tangential contact point search (WR-74) and
//!   the singular point splits (WR-77).
//! - **Empty trace (WR-80).** A curve is traced back the other way
//!   ([`SurfaceIntersector::trace_back`], part 4) only when `TraceCurve` produced
//!   points. Upstream also reverses the empty curve of a trace
//!   whose start already lies on a found curve, and `ReverseCurveDirection` fails the
//!   whole intersection with `SM_ERR_NULL_POINTER` (the fork's
//!   tangency-labs/smlib@0dbe681).
//! - **Not ported here.** The `SM_DEBUG_CODE` blocks (graphics, dumps, the start
//!   point reordering experiment), `SmCacheCheckOutIn` (the caches are owned by the
//!   caller), the unused context argument and the `SM_ASSERT`s.

use core::cmp::Ordering;

use crate::curve::curve::{Curve, CurveKind};
use crate::error::intersect::IntersectFailure;
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::ExtentPointType;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{GlobalSolve, SolutionRequested, SolveRequest, SolverOperation};
use crate::geom::solution_array::{SolutionArray, SolutionObject};
use crate::geom::tol::is_zero_to_tol;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::adv_surface_intersector::{AdvSurfaceIntersector, InteriorCurves};
use crate::kernel::Kernel;
use crate::math::{BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::p1::SurfaceSolveContext;
use crate::surface::surface::p2::{surface_cache, SurfaceIntersection, TsectCurveType};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::surface::surface_cache::p1::{
    CacheReader, PatchBoundaryBoundingPlanes, SolveModes, SurfaceCache,
};

use super::p1::{IntersectionPointType, SrfIndex, SurfaceIntersector, TsectPnt};
use super::p2::{BoundaryPlaneTestResult, TsectCurves};

const OP_DI: &str = "intersect::surface_intersector::p5::AdvSurfaceIntersector::do_intersection";
const OP_CACHES: &str = "intersect::surface_intersector::p5::intersection_surface_caches";

/// A cylinder crossing can reach one domain side while grazing others, even
/// when those sides belong to different surfaces. A corner that grazes two sides
/// needs a correction in two grazing coordinates when approached from the far
/// end. Trace the starts with multiple grazing sides first.
fn prioritize_grazing_cylinder_starts(
    k: &Kernel,
    intersector: &mut SurfaceIntersector<'_>,
) -> Result<()> {
    let first = intersector.surface(SrfIndex::First);
    let second = intersector.surface(SrfIndex::Second);
    if !matches!((first.kind(), second.kind()), (SurfaceKind::Cone(a), SurfaceKind::Cone(b))
        if a.is_cylinder() && b.is_cylinder())
    {
        return Ok(());
    }

    // The march pops from the end. Preserve discovery order within each group.
    let memory = |_| SolidError::invalid_input(OP_DI, "cannot allocate the cylinder start order");
    let mut starts = Vec::new();
    starts
        .try_reserve_exact(intersector.start_points.len())
        .map_err(memory)?;
    let mut grazing = Vec::new();
    for &id in &intersector.start_points {
        k.check_cancelled(OP_DI)?;
        if grazes_multiple_sides(intersector.point(id)?) {
            grazing.try_reserve(1).map_err(memory)?;
            grazing.push(id);
        } else {
            starts.push(id);
        }
    }
    if !grazing.is_empty() {
        starts.append(&mut grazing);
        intersector.start_points = starts;
    }
    Ok(())
}

fn grazes_multiple_sides(point: &TsectPnt) -> bool {
    if point.point_type != IntersectionPointType::Crossing {
        return false;
    }
    let a = point.srf_pos(SrfIndex::First);
    let b = point.srf_pos(SrfIndex::Second);
    // Starting a trace clears its seed's deviation. Only promote a seed
    // whose residual is within rounding of the position comparison.
    let rounding = gamma(16) * a.max_dimension().max(b.max_dimension());
    if !(rounding.is_finite() && point.deviation <= rounding && a.distance(b) <= rounding) {
        return false;
    }
    let Ok(tangent) = point.crv_deriv().unitize() else {
        return false;
    };
    let mut grazes = 0;
    let mut crosses = false;
    for side in [SrfIndex::First, SrfIndex::Second] {
        for (kind, direction) in [
            (point.u_param_type(side), point.srf_dv(side)),
            (point.v_param_type(side), point.srf_du(side)),
        ] {
            if matches!(kind, ExtentPointType::Start | ExtentPointType::End) {
                let Ok(direction) = direction.unitize() else {
                    return false;
                };
                let sine = tangent.cross(direction).length();
                if !sine.is_finite() {
                    return false;
                }
                // Compare unit directions in model space. The two normalizations,
                // cross product and norm can round a zero sine by at most gamma(32).
                let along = sine <= gamma(32);
                grazes += usize::from(along);
                crosses |= !along;
            }
        }
    }
    grazes >= 2 && crosses
}

/// The point intersection [`SurfaceIntersector::grazing_box_process`] found: a
/// degenerate 3D curve, a degenerate UV curve on each surface (all degree 1, both
/// control points at the point), type touching and the distance between the two
/// surface points as deviation.
#[derive(Debug, Clone)]
pub struct GrazingBox {
    /// `p3DCurves` entry.
    pub curve_3d: Curve,
    /// `pSurface1UVCurves`, `pSurface2UVCurves` entries.
    pub uv_curves: [Curve; 2],
    /// `pCurveTypes` entry (always [`TsectCurveType::Touching`]).
    pub curve_type: TsectCurveType,
    /// `pDeviations` entry.
    pub deviation: f64,
}

/// `smsurf_GetSurfaceCache(m_cpSurface[i])` and its `GetTree()`, as `DoIntersection`
/// fetches them: the cache of the first surface and, unless the intersector
/// intersects a surface with itself, of the second, each with its decomposition tree
/// built. `handles` name the two surfaces in their caches (upstream's caches and
/// trees name their surface; the leaf solves of `GlobalCurveIntersect`, which runs on
/// these caches, read it).
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a surface without cache or tree (`NER`);
/// [`SolidError::Unported`] from the cache and tree builds.
pub fn intersection_surface_caches<O: Copy + PartialEq>(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    handles: [O; 2],
) -> Result<Vec<SurfaceCache<O>>> {
    intersection_surface_caches_in(k, si, handles.map(Some), None)
}

/// [`intersection_surface_caches`] through the caller's face-aware cache context:
/// the context builds each cache with the surface handle that names it, so a surface
/// owned by a face reaches that face (upstream's `GetFace()`).
///
/// # Errors
///
/// Those of [`intersection_surface_caches`] and of the context's cache preparation.
pub fn intersection_surface_caches_with_context<O: Copy + PartialEq>(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    handles: [Option<O>; 2],
    context: &mut dyn SurfaceSolveContext<O>,
) -> Result<Vec<SurfaceCache<O>>> {
    intersection_surface_caches_in(k, si, handles, Some(context))
}

fn intersection_surface_caches_in<O: Copy + PartialEq>(
    k: &Kernel,
    si: &SurfaceIntersector<'_>,
    handles: [Option<O>; 2],
    mut context: Option<&mut dyn SurfaceSolveContext<O>>,
) -> Result<Vec<SurfaceCache<O>>> {
    let ner = |e: SolidError| {
        if e.is_unported_or_cancelled() {
            e
        } else {
            Failure::new(OP_CACHES, IntersectFailure::SurfaceCacheNotBuilt)
                .caused_by(e)
                .into_error()
        }
    };
    let [h1, h2] = handles;
    let mut get = |s, h| -> Result<SurfaceCache<O>> {
        let (built, from_context) = match context.as_mut() {
            Some(ctx) => (ctx.build_surface_cache(k, s, h), true),
            None => (surface_cache::<O>(k, s, h), false),
        };
        let mut c = built.map_err(ner)?;
        // A context builds the cache with its tree ready (`GetTree` through the face
        // that owns the surface, `SurfaceSolveContext::build_surface_cache`): calling
        // `GetTree` again here, in the same state, would rebuild the same tree.
        if !(from_context && c.tree().is_some()) {
            c.get_tree(k).map_err(ner)?;
        }
        Ok(c)
    };
    let mut caches = vec![get(si.surface(SrfIndex::First), h1)?];
    if !si.doing_self_intersection {
        caches.push(get(si.surface(SrfIndex::Second), h2)?);
    }
    Ok(caches)
}

/// The surface handles of the caches [`do_intersection`] builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntersectionSurface {
    /// The first surface.
    First,
    /// The second surface.
    Second,
}

impl SolutionObject for IntersectionSurface {
    fn kind(&self) -> crate::geom::solution_array::ObjectKind {
        crate::geom::solution_array::ObjectKind::Surface
    }
}

impl SurfaceIntersector<'_> {
    /// The intersection of surfaces whose common box is thin (`GrazingBoxProcess`):
    /// for each corner of the first target domain inside `uv_domain1` and each
    /// corner of the second inside `uv_domain2` (u then v, minimum first), whose
    /// surface points are closer than `this_approx_tol_3d` and whose corner tangents
    /// (pointing into the domains) are not degenerate: when both tangents of the
    /// second surface, projected onto the first surface's tangent plane, are tiny,
    /// or one of them points into the first surface's corner sector, more work is
    /// needed; otherwise the corner is a touching point and no more work is needed.
    /// The first such corner pair decides; without one, more work is needed.
    ///
    /// Returns whether more work is needed and the touching point, if any.
    ///
    /// # Errors
    ///
    /// Those of the evaluations, unit vectors and degenerate curves.
    pub fn grazing_box_process(
        &self,
        k: &Kernel,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
    ) -> Result<(bool, Option<GrazingBox>)> {
        // locals
        let approx_tol_3d = self.this_approx_tol_3d;

        // for all 4 Surface1->UVcorners of the crUVDomain1
        for iu1 in 0..2_u32 {
            for iv1 in 0..2_u32 {
                // skip UVcorner[iu1,uv1] not contained by crUVDomain1
                let uv1 = self.uv_domains[0].evaluate(f64::from(iu1), f64::from(iv1));
                if !uv_domain1.contains_point(uv1, 0.0) {
                    continue;
                }

                // for all 4 Surface2->UVCorners of the crUVDomain2
                for iu2 in 0..2_u32 {
                    for iv2 in 0..2_u32 {
                        // skip UVcorner[iu2,iv2] not contained by crUVDomain2
                        let uv2 = self.uv_domains[1].evaluate(f64::from(iu2), f64::from(iv2));
                        if !uv_domain2.contains_point(uv2, 0.0) {
                            continue;
                        }

                        // a corner inside both intersection domains: compare the
                        // 3D points
                        let (pnt1, mut du1, mut dv1) =
                            evaluate_1st_derivatives(k, self.surface(SrfIndex::First), uv1)?;
                        let (pnt2, mut du2, mut dv2) =
                            evaluate_1st_derivatives(k, self.surface(SrfIndex::Second), uv2)?;
                        if iu1 == 1 {
                            du1 = -du1;
                        }
                        if iv1 == 1 {
                            dv1 = -dv1;
                        }
                        if iu2 == 1 {
                            du2 = -du2;
                        }
                        if iv2 == 1 {
                            dv2 = -dv2;
                        }

                        // when 3D Points are within tolerance
                        if pnt1.distance(pnt2) < approx_tol_3d {
                            // skip singular surfaces
                            if du1.length_squared() < EFF_ZERO
                                || dv1.length_squared() < EFF_ZERO
                                || du2.length_squared() < EFF_ZERO
                                || dv2.length_squared() < EFF_ZERO
                            {
                                continue;
                            }

                            // normalize the tangents
                            let du1 = du1.unitize()?;
                            let dv1 = dv1.unitize()?;
                            let du2 = du2.unitize()?;
                            let dv2 = dv2.unitize()?;

                            // get Surface1 Normal
                            let norm1 = du1.cross(dv1);
                            if norm1.length_squared() < EFF_ZERO {
                                continue;
                            }

                            // sBin: orthogonalized sDV1, in the sDU1/sDV1 plane
                            let bin = norm1.cross(du1);

                            // project both sDU2 and sDV2 onto Surface1 plane
                            let proj_du2 = norm1.cross(du2).cross(norm1);
                            let proj_dv2 = norm1.cross(dv2).cross(norm1);
                            let mut u_inside = false;
                            let mut v_inside = false;

                            // both derivative vectors of the second surface are
                            // perpendicular to the first tangent plane: no good read
                            if proj_du2.length_squared() < EFF_ZERO_SQ
                                && proj_dv2.length_squared() < EFF_ZERO_SQ
                            {
                                return Ok((true, None));
                            }

                            // does the Surface2 domain corner extend into the
                            // Surface1 domain corner sector
                            if proj_du2.length_squared() > EFF_ZERO_SQ {
                                u_inside = proj_du2.is_inside_sector(du1, bin, dv1);
                            }
                            if proj_dv2.length_squared() > EFF_ZERO_SQ {
                                v_inside = proj_dv2.is_inside_sector(du1, bin, dv1);
                            }

                            if !u_inside && !v_inside {
                                // a point intersection - mark it with degenerate curves
                                let curve_3d =
                                    Curve::from(BSplineCurve::create_degenerate_curve(3, pnt1)?);
                                let uv_curve1 = Curve::from(BSplineCurve::create_degenerate_curve(
                                    2,
                                    Vec3::from(uv1),
                                )?);
                                let uv_curve2 = Curve::from(BSplineCurve::create_degenerate_curve(
                                    2,
                                    Vec3::from(uv2),
                                )?);
                                let dist = pnt1.distance(pnt2);
                                return Ok((
                                    false,
                                    Some(GrazingBox {
                                        curve_3d,
                                        uv_curves: [uv_curve1, uv_curve2],
                                        curve_type: TsectCurveType::Touching,
                                        deviation: dist,
                                    }),
                                ));
                            }

                            // further work is needed
                            return Ok((true, None));
                        }
                    }
                }
            }
        }
        Ok((true, None))
    }
}

/// `DoIntersection` as `SmSurface::GlobalSurfaceIntersect` runs it: an
/// [`AdvSurfaceIntersector`] of `surface1` over `uv_domain1` and `surface2` over
/// `uv_domain2` (not from a fillet intersector) using the boundaries of the surfaces
/// flagged in `use_surface_edges`, run on the surface caches
/// ([`intersection_surface_caches`], built for the call) with the optional
/// tolerances ([`AdvSurfaceIntersector::do_intersection_with_caches`]).
///
/// # Errors
///
/// Those of [`AdvSurfaceIntersector::new`], [`intersection_surface_caches`] and
/// [`AdvSurfaceIntersector::do_intersection_with_caches`].
pub fn do_intersection(
    k: &Kernel,
    surface1: &Surface,
    uv_domain1: &Extent2d,
    surface2: &Surface,
    uv_domain2: &Extent2d,
    use_surface_edges: [bool; 2],
    opt_approx_tol_3d: Option<f64>,
    opt_ang_tol_rad: Option<f64>,
) -> Result<SurfaceIntersection> {
    crate::profile::profile_scope!(k, "intersect::ssi::do_intersection");
    let surfaces = [surface1, surface2];
    let run = || -> Result<SurfaceIntersection> {
        with_offset_knot_lines_fallback(k, surfaces, |offset_knot_lines| {
            let mut caches: Vec<SurfaceCache<IntersectionSurface>>;
            let mut ssi: AdvSurfaceIntersector<'_, '_, IntersectionSurface> =
                AdvSurfaceIntersector::new(k, surface1, uv_domain1, surface2, uv_domain2, false)?;
            ssi.base.offset_knot_lines = offset_knot_lines;
            ssi.base
                .set_use_surface_edges(use_surface_edges[0], use_surface_edges[1]);
            caches = intersection_surface_caches(
                k,
                &ssi.base,
                [IntersectionSurface::First, IntersectionSurface::Second],
            )?;
            ssi.do_intersection_with_caches(k, &mut caches, opt_approx_tol_3d, opt_ang_tol_rad)
        })
    };
    if !surfaces.into_iter().any(is_procedural_blend) || NetScope::is_active(k) {
        return run();
    }
    let tol = intersection_tolerance(k, surfaces, [uv_domain1, uv_domain2], opt_approx_tol_3d)?;
    on_nets_within_tolerance(k, surfaces, tol, run)
}

/// [`do_intersection`] through the caller's face-aware cache context. `handles` name
/// the two surfaces in their caches; the context builds each cache (and so reaches
/// the face that owns the surface) instead of the handle-less default.
///
/// # Errors
///
/// Those of [`do_intersection`] and of the context's cache preparation.
pub fn do_intersection_with_context<O: SolutionObject + Copy + PartialEq>(
    k: &Kernel,
    surface1: &Surface,
    uv_domain1: &Extent2d,
    surface2: &Surface,
    uv_domain2: &Extent2d,
    use_surface_edges: [bool; 2],
    opt_approx_tol_3d: Option<f64>,
    opt_ang_tol_rad: Option<f64>,
    context: &mut dyn SurfaceSolveContext<O>,
    handles: [Option<O>; 2],
) -> Result<SurfaceIntersection> {
    let surfaces = [surface1, surface2];
    let mut run = || -> Result<SurfaceIntersection> {
        with_offset_knot_lines_fallback(k, surfaces, |offset_knot_lines| {
            let mut caches: Vec<SurfaceCache<O>>;
            let mut ssi: AdvSurfaceIntersector<'_, '_, O> =
                AdvSurfaceIntersector::new(k, surface1, uv_domain1, surface2, uv_domain2, false)?;
            ssi.base.offset_knot_lines = offset_knot_lines;
            ssi.base
                .set_use_surface_edges(use_surface_edges[0], use_surface_edges[1]);
            caches = intersection_surface_caches_with_context(k, &ssi.base, handles, context)?;
            ssi.do_intersection_in(
                k,
                &mut caches,
                opt_approx_tol_3d,
                opt_ang_tol_rad,
                context.face_queries(),
                true,
            )
        })
    };
    if !surfaces.into_iter().any(is_procedural_blend) || NetScope::is_active(k) {
        return run();
    }
    let tol = intersection_tolerance(k, surfaces, [uv_domain1, uv_domain2], opt_approx_tol_3d)?;
    on_nets_within_tolerance(k, surfaces, tol, &mut run)
}

/// The 3D tolerance an intersection of `surfaces` over `domains` runs to: `opt_approx_tol_3d`,
/// else the one [`AdvSurfaceIntersector::new`] sets.
///
/// # Errors
///
/// Those of [`AdvSurfaceIntersector::new`].
fn intersection_tolerance(
    k: &Kernel,
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    opt_approx_tol_3d: Option<f64>,
) -> Result<f64> {
    if let Some(t) = opt_approx_tol_3d {
        return Ok(t);
    }
    let [s1, s2] = surfaces;
    let [d1, d2] = domains;
    let ssi: AdvSurfaceIntersector<'_, '_, IntersectionSurface> =
        AdvSurfaceIntersector::new(k, s1, d1, s2, d2, false)?;
    Ok(ssi.base.this_approx_tol_3d)
}

/// Whether `surface` is an offset surface (through a curve bounded surface's basis).
fn is_offset_surface(surface: &Surface) -> bool {
    let mut s = surface;
    while let SurfaceKind::CurveBounded(c) = s.kind() {
        s = c.basis();
    }
    matches!(s.kind(), SurfaceKind::OffsetSurface(_))
}

/// Number of non-point intersection curves in `found` whose 3D or UV B-spline curve fails
/// `assert_valid_on` (the same check [`super::node_ends::passes`] runs).
fn invalid_curve_count(
    k: &Kernel,
    surfaces: [&Surface; 2],
    found: &SurfaceIntersection,
) -> Result<usize> {
    let mut bad = 0_usize;
    for (i, c3) in found.curves_3d.iter().enumerate() {
        if matches!(found.curve_types.get(i), Some(TsectCurveType::Touching)) {
            continue;
        }
        let ok3 = super::node_ends::passes(k, c3, None)?;
        let ok1 = found
            .surface1_uv_curves
            .get(i)
            .and_then(Option::as_ref)
            .map_or(Ok(true), |u| {
                super::node_ends::passes(k, u, Some(surfaces[0]))
            })?;
        let ok2 = found
            .surface2_uv_curves
            .get(i)
            .and_then(Option::as_ref)
            .map_or(Ok(true), |u| {
                super::node_ends::passes(k, u, Some(surfaces[1]))
            })?;
        if !(ok3 && ok1 && ok2) {
            bad += 1;
        }
    }
    Ok(bad)
}

/// Keep `main`'s trace (`offset_knot_lines = false`) whenever all curves already pass
/// `assert_valid_on`; retry with `offset_knot_lines = true` only when an offset surface is
/// involved and the default run fails or leaves a curve failing the check (#36079 review).
fn with_offset_knot_lines_fallback(
    k: &Kernel,
    surfaces: [&Surface; 2],
    mut run: impl FnMut(bool) -> Result<SurfaceIntersection>,
) -> Result<SurfaceIntersection> {
    let first = run(false);
    if !surfaces.into_iter().any(is_offset_surface) {
        return first;
    }
    match first {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(found) => {
            let bad_first = invalid_curve_count(k, surfaces, &found)?;
            if bad_first == 0 {
                return Ok(found);
            }
            match run(true) {
                Err(e) if e.is_cancelled() => Err(e),
                Ok(retry)
                    if !retry.curves_3d.is_empty()
                        && invalid_curve_count(k, surfaces, &retry)? < bad_first =>
                {
                    Ok(retry)
                }
                _ => Ok(found),
            }
        }
        Err(first_err) => match run(true) {
            Err(e) if e.is_cancelled() => Err(e),
            Ok(retry) if invalid_curve_count(k, surfaces, &retry)? == 0 => Ok(retry),
            _ => Err(first_err),
        },
    }
}

/// Whether `surface` is a procedural blend (through a curve bounded surface's basis): the
/// surfaces a net scope changes.
fn is_procedural_blend(surface: &Surface) -> bool {
    blend_bound(surface).is_some()
}

/// The certified bound of `surface`'s net from its definition, for a procedural blend
/// (through a curve bounded surface's basis); `None` for any other surface.
fn blend_bound(surface: &Surface) -> Option<f64> {
    let mut s = surface;
    while let SurfaceKind::CurveBounded(c) = s.kind() {
        s = c.basis();
    }
    match s.kind() {
        SurfaceKind::ProceduralBlend(p) => Some(p.definition().bound),
        _ => None,
    }
}

/// Not upstream (join speed): `run`, the intersection of `surfaces` to the 3D tolerance `tol`,
/// with every procedural blend whose certified net lies within `tol` of its definition
/// answered by that net ([`NetScope::within`]): a B-spline evaluation where the definition's
/// is a station solve, so a join along a round (the tangential contact traced along its rail,
/// the contact points searched beside it) evaluates splines. Where no blend's bound is within
/// `tol`, `run` as it is.
///
/// The definition stays the answer. The net's result is kept only when it holds curves, each
/// with a deviation within `tol` and lying within `tol` of both surfaces' exact points along
/// it ([`curves_on_surfaces`]); otherwise (or where the run failed) the intersection is run
/// again with the definitions, as without the net. So the net never keeps a curve the
/// definition would not hold, nor a refusal the definition would not give, and an empty
/// result, where the net might miss a contact the definition holds, is always the
/// definition's. Cancellation passes through. Inside a caller's own scope (any net) the
/// caller's scope stands (the callers test it).
///
/// # Errors
///
/// Those of `run`; [`SolidError::Unported`] and cancellation from the check.
fn on_nets_within_tolerance(
    k: &Kernel,
    surfaces: [&Surface; 2],
    tol: f64,
    mut run: impl FnMut() -> Result<SurfaceIntersection>,
) -> Result<SurfaceIntersection> {
    let answers = |s: &Surface| {
        blend_bound(s)
            .is_some_and(|b| matches!(b.partial_cmp(&tol), Some(Ordering::Less | Ordering::Equal)))
    };
    if !surfaces.into_iter().any(answers) || !tol.is_finite() {
        return run();
    }
    let on_nets = {
        let _nets = NetScope::within(k, tol);
        run()
    };
    match on_nets {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(found)
            if !found.curves_3d.is_empty()
                && found.deviations.iter().all(|d| {
                    matches!(d.partial_cmp(&tol), Some(Ordering::Less | Ordering::Equal))
                })
                && curves_on_surfaces(k, surfaces, &found, tol)? =>
        {
            Ok(found)
        }
        _ => run(),
    }
}

/// The points [`curves_on_surfaces`] takes in each span of a UV curve, past the span's ends.
const SPAN_SAMPLES: u32 = 4;

/// The most points [`curves_on_surfaces`] takes along one curve; a curve of more spans is
/// not shown to lie on the surfaces.
const MOST_SAMPLES: usize = 1 << 14;

/// Whether every curve of `found` lies within `tol` of both surfaces' exact points: at every
/// knot of each of its UV curves and [`SPAN_SAMPLES`] points inside every span between, the
/// 3D curve's point against the surface evaluated (as its definition, outside any net scope)
/// at the UV curve's point of the same parameter (the intersection builds a curve's 3D and UV
/// pieces on the same knots). A curve without a UV curve on either surface, or with more than
/// [`MOST_SAMPLES`] points to take, is not shown to lie on them.
///
/// # Errors
///
/// [`SolidError::Unported`] and cancellation from the evaluations; a point that cannot be
/// evaluated reads as not lying on the surface.
fn curves_on_surfaces(
    k: &Kernel,
    surfaces: [&Surface; 2],
    found: &SurfaceIntersection,
    tol: f64,
) -> Result<bool> {
    let at = |r: Result<Point3>| -> Result<Option<Point3>> {
        match r {
            Ok(p) => Ok(Some(p)),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let uv_curves = [&found.surface1_uv_curves, &found.surface2_uv_curves];
    for (i, c3) in found.curves_3d.iter().enumerate() {
        for (surface, uvs) in surfaces.iter().zip(uv_curves) {
            let Some(Some(uv)) = uvs.get(i) else {
                return Ok(false);
            };
            let knots = match uv.knots(k, None) {
                Ok((knots, _)) => knots,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(false),
            };
            let per_span = SPAN_SAMPLES as usize + 1;
            if knots.len() < 2 || knots.len().saturating_mul(per_span) > MOST_SAMPLES {
                return Ok(false);
            }
            let mut params = Vec::new();
            for pair in knots.windows(2) {
                let [a, b] = pair else { continue };
                for j in 0..per_span {
                    params.push(a + (b - a) * (j as f64 / per_span as f64));
                }
            }
            params.extend(knots.last());
            for t in params {
                let (Some(p), Some(w)) =
                    (at(c3.evaluate_point(k, t))?, at(uv.evaluate_point(k, t))?)
                else {
                    return Ok(false);
                };
                let Some(q) = at(surface.evaluate_point(k, Point2::new(w.x, w.y)))? else {
                    return Ok(false);
                };
                if !matches!(
                    p.distance(q).partial_cmp(&tol),
                    Some(Ordering::Less | Ordering::Equal)
                ) {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

impl<'t, O: SolutionObject + Copy + PartialEq + 't> AdvSurfaceIntersector<'_, 't, O> {
    /// The surface/surface intersection (`DoIntersection`), on `caches`: the surface
    /// cache of the first surface and (unless it is the only one, for a self
    /// intersection) of the second; their trees are built when missing and become
    /// the solver trees.
    ///
    /// `opt_approx_tol_3d` / `opt_ang_tol_rad` replace `this_approx_tol_3d` /
    /// `this_ang_tol_rad` when given. Then:
    ///
    /// 1. Root boxes apart by more than the tolerance: no intersection. Else the
    ///    `SM_SO_INTERSECTION_TEST` solve collects the leaf pairs whose patches may
    ///    meet; none: no intersection. Their box (union of the leaf box overlaps)
    ///    and domains are the intersection region.
    /// 2. One leaf pair whose box is thinner than twice the tolerance in some
    ///    dimension: [`SurfaceIntersector::grazing_box_process`]; a touching corner
    ///    ends the intersection with that point.
    /// 3. The boundary bounding plane test
    ///    ([`SurfaceIntersector::do_boundary_plane_test`]): disjoint surfaces have no
    ///    intersection; grazing surfaces intersect in the boundary curve
    ///    intersections it found (without UV curves).
    /// 4. Unless intersecting a surface with itself, the boundary start points
    ///    ([`SurfaceIntersector::find_boundary_start_points`], which may add
    ///    boundary curves). From the last start point on, each is traced
    ///    ([`SurfaceIntersector::trace_curve`]; for a start point whose UV tangents
    ///    run along every boundary it is on, also backwards when the curve is not
    ///    closed) and flushed into a curve; a start point that gives no curve becomes
    ///    a through point.
    /// 5. The interior curves ([`AdvSurfaceIntersector::find_interior_curves`]).
    /// 6. Degenerate curves (`IsDegenerate()`, tolerance `SM_EFF_ZERO`) whose point
    ///    is on another curve are removed with their UV curves, type and deviation.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without a cache or tree; those of the solves, the
    /// boundary tests, the flushes, the reversals, the backward traces and the curve
    /// predicates; [`SolidError::InvalidInput`] for curve arrays of different
    /// lengths; [`SolidError::Unported`] from unported callees.
    #[allow(clippy::too_many_lines)] // one upstream function
    pub fn do_intersection_with_caches(
        &mut self,
        k: &Kernel,
        caches: &'t mut [SurfaceCache<O>],
        opt_approx_tol_3d: Option<f64>,
        opt_ang_tol_rad: Option<f64>,
    ) -> Result<SurfaceIntersection> {
        self.do_intersection_with_caches_and_queries(
            k,
            caches,
            opt_approx_tol_3d,
            opt_ang_tol_rad,
            None,
        )
    }

    /// [`AdvSurfaceIntersector::do_intersection_with_caches`] with the face
    /// classifications of the context that made the caches: the boundary start
    /// points' solves on a face's trimmed cache classify on that face
    /// ([`SurfaceIntersector::find_boundary_start_points_with_queries`]).
    ///
    /// # Errors
    ///
    /// As [`AdvSurfaceIntersector::do_intersection_with_caches`].
    pub fn do_intersection_with_caches_and_queries(
        &mut self,
        k: &Kernel,
        caches: &'t mut [SurfaceCache<O>],
        opt_approx_tol_3d: Option<f64>,
        opt_ang_tol_rad: Option<f64>,
        queries: Option<&dyn FaceQueries<O>>,
    ) -> Result<SurfaceIntersection> {
        self.do_intersection_in(
            k,
            caches,
            opt_approx_tol_3d,
            opt_ang_tol_rad,
            queries,
            false,
        )
    }

    /// [`AdvSurfaceIntersector::do_intersection_with_caches_and_queries`]; with
    /// `trees_ready` the caches came from a face-aware context with their trees ready
    /// (`GetTree` just ran through their faces), so a cache with a tree is not asked
    /// for it again: in the same state that `GetTree` would rebuild the same tree, and
    /// the two flags its rebuild sets are overwritten below.
    #[allow(clippy::too_many_lines)] // one upstream function
    fn do_intersection_in(
        &mut self,
        k: &Kernel,
        caches: &'t mut [SurfaceCache<O>],
        opt_approx_tol_3d: Option<f64>,
        opt_ang_tol_rad: Option<f64>,
        queries: Option<&dyn FaceQueries<O>>,
        trees_ready: bool,
    ) -> Result<SurfaceIntersection> {
        let mut result = SurfaceIntersection::default();
        // filled by FindBoundaryStartPoints, read at the end (not upstream)
        self.base.deferred_touching.clear();
        // filled by FindInteriorCurves, read by the tangential curve pass (WR-75)
        self.tangent_curve_seeds.clear();

        if let Some(t) = opt_approx_tol_3d {
            self.base.this_approx_tol_3d = t;
        }
        if let Some(a) = opt_ang_tol_rad {
            self.base.this_ang_tol_rad = a;
        }
        let tol = self.base.this_approx_tol_3d;

        // get surface caches and their decomposition trees (NER)
        let Some((first, rest)) = caches.split_first_mut() else {
            return Err(SolidError::intersect(
                OP_DI,
                IntersectFailure::NoSurfaceCaches,
            ));
        };
        for c in core::iter::once(&mut *first).chain(rest.iter_mut()).take(2) {
            if !(trees_ready && c.tree().is_some()) {
                c.get_tree(k).map_err(|e| {
                    if e.is_unported_or_cancelled() {
                        e
                    } else {
                        Failure::new(OP_DI, IntersectFailure::SurfaceCacheNotBuilt)
                            .caused_by(e)
                            .into_error()
                    }
                })?;
            }
        }

        // the boundary bounding planes of both caches (copies: lazily computed)
        let mut planes1: PatchBoundaryBoundingPlanes =
            first.patch_boundary_bounding_planes().clone();
        let mut planes2 = match rest.first_mut() {
            Some(c) => c.patch_boundary_bounding_planes().clone(),
            None => planes1.clone(),
        };

        let first: &'t SurfaceCache<O> = first;
        let rest: &'t [SurfaceCache<O>] = rest;
        let cache1 = first;
        let cache2 = rest.first().unwrap_or(cache1);
        self.bind_caches(cache1, cache2)?;

        // no work - root treeNode bounding boxes are disjoint
        let root_box = |c: &SurfaceCache<O>| -> Result<Extent3d> {
            let tree = c.tree().ok_or_else(|| {
                Failure::new(
                    OP_DI,
                    IntersectFailure::Defect {
                        why: "both caches' trees were built (or found ready) above, so a \
                              cache without one lost the tree it was given",
                    },
                )
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
            })?;
            let top = tree
                .top_node()
                .ok_or(SolidError::invalid_input(OP_DI, "tree without top node"))?;
            Ok(tree.node(top)?.bbox)
        };
        let root1 = root_box(cache1)?;
        let root2 = root_box(cache2)?;
        let mut bbox = root1;
        bbox.expand_absolute(tol);
        if bbox.are_disjoint(&root2, 0.0) {
            return Ok(result);
        }

        // get bounding box intersection - the region containing a possible
        // intersection (status ignored upstream; passed on as the fork does, bcc6f01)
        bbox = bbox.intersect(&root2)?;
        bbox.expand_absolute(tol);

        // Find node pairs in the tree where intersections might exist
        let mut solutions = SolutionArray::with_capacity(10);
        let request = SolveRequest {
            operation: SolverOperation::IntersectionTest,
            solution_requested: SolutionRequested::All,
            tolerance_3d: tol,
            best_answer_so_far_sq: BIG_DOUBLE,
            opt_vectors: &[],
        };
        self.solve_it(&request, &mut solutions)?;

        // no work - no intersecting leafNode bounding boxes
        let Some(sol) = solutions.get(0) else {
            return Ok(result);
        };
        let s = sol.start.parameters;
        let e = sol.end.parameters;

        // refine the intersection box from the leaf box intersections (status ignored
        // upstream, passed on as the fork does)
        bbox.set_min_max(Vec3::new(s[0], s[1], s[2]), Vec3::new(s[3], s[4], s[5]))?;

        // a single leafNode box intersection - may be a point
        if s[6] < 2.0 {
            let size = bbox.size();

            // count the number of small dimensions: 3 = a point intersection
            let small_count = usize::from(size.x < 2.0 * tol)
                + usize::from(size.y < 2.0 * tol)
                + usize::from(size.z < 2.0 * tol);

            // when any dimension is smaller than 2*tolerance
            if small_count > 0 {
                let uv_domain1 =
                    Extent2d::from_points(Point2::new(e[0], e[1]), Point2::new(e[2], e[3]));
                let uv_domain2 =
                    Extent2d::from_points(Point2::new(e[4], e[5]), Point2::new(e[6], e[7]));

                // resolve the intersection
                let (more_work_required, touching) =
                    self.base.grazing_box_process(k, &uv_domain1, &uv_domain2)?;
                if !more_work_required {
                    if let Some(g) = touching {
                        let [uv1, uv2] = g.uv_curves;
                        result.curves_3d.push(g.curve_3d);
                        result.surface1_uv_curves.push(Some(uv1));
                        result.surface2_uv_curves.push(Some(uv2));
                        result.curve_types.push(g.curve_type);
                        result.deviations.push(g.deviation);
                    }
                    return Ok(result);
                }
            }
        }

        // arrive here when we need to do full intersections
        let mut out = TsectCurves::default();

        // check boundary curve bounding planes for possible disjointness or grazing
        let boundary_test_result = self.base.do_boundary_plane_test(
            k,
            &mut planes1,
            &mut planes2,
            tol,
            &bbox,
            &mut out,
        )?;

        // set output with any graze intersections
        if boundary_test_result == BoundaryPlaneTestResult::Graze && !out.curves_3d.is_empty() {
            let n = out.curves_3d.len();
            result.curves_3d = core::mem::take(&mut out.curves_3d);
            result.curve_types = core::mem::take(&mut out.curve_types);
            result.deviations = core::mem::take(&mut out.deviations);
            result.surface1_uv_curves = vec![None; n];
            result.surface2_uv_curves = vec![None; n];
        }

        // Return if the boundary plane test detected disjointness or grazing
        if matches!(
            boundary_test_result,
            BoundaryPlaneTestResult::Graze | BoundaryPlaneTestResult::Disjoint
        ) {
            return Ok(result);
        }

        // get StartPoints = Surf1->NaturalBoundaryCurve/Surf2 Intersections and
        // Surf1/Surf2->NaturalBoundaryCurve Intersections (what exact copies of the
        // caches give, since upstream searches its own caches)
        if !self.base.doing_self_intersection {
            // (the caches themselves where a read leaves them as they are: a dense
            // surface's copy is hundreds of megabytes)
            let caches = || core::iter::once(first).chain(rest);
            let copies;
            let readers = caches().map(CacheReader::in_place_of_a_copy);
            let mut boundary_caches: Vec<_> =
                if let Some(readers) = readers.collect::<Result<Option<Vec<_>>>>()? {
                    readers
                } else {
                    copies = caches()
                        .map(SurfaceCache::clone_for_evaluation)
                        .collect::<Result<Vec<_>>>()?;
                    copies.iter().map(CacheReader::of).collect()
                };
            // Point testing off so GlobalPointSolve() keeps all point solutions;
            // boundary curve processing on so LocalSolve looks for drop points on
            // boundary curves (upstream sets both on its caches before the first
            // solve; here the boundary solves run in them, the caches keep theirs).
            let modes = SolveModes {
                point_test_enabled: false,
                process_boundary_curves: true,
            };
            self.base.find_boundary_start_points_under(
                k,
                &mut boundary_caches,
                [modes; 2],
                &bbox,
                &mut out,
                queries,
            )?;
        }

        // while there are boundaryCurve/Surface xsect startPoints, use them to trace
        // out intersection curves (each pass pops one; none adds any)
        // (not upstream: one bound on the trace steps of all the start points, HANG-52)
        self.base.put_starts_on_knot_lines(k)?;
        prioritize_grazing_cylinder_starts(k, &mut self.base)?;
        self.base.set_trace_budget(true);
        while let Some(&start) = self.base.start_points.last() {
            k.check_cancelled(OP_DI)?;
            // keep a copy of the start point (operator= into a fresh element)
            let mut tmp = TsectPnt::zeroed();
            tmp.assign(self.base.point(start)?);
            let tmp_id = self.base.alloc_point(tmp);
            self.base.curve_trace_direction = 1.0;
            let num_curves = out.curves_3d.len();

            // Remove Last StartPoint from m_vStartPoint array
            self.base.start_points.pop();

            // Trace an intersection curve onto m_vCurvePoints.
            let input_trace_direction = self.base.curve_trace_direction;
            self.base.boundary_start = Some(start);
            let traced = self.base.trace_curve(k, start, &out.curves_3d);
            self.base.boundary_start = None;
            let traced_ok = ignored(traced)?;
            // (the bound is no status upstream ignores)
            self.base.check_trace_budget()?;
            if traced_ok.is_none() {
                // Not upstream: a failed trace flushes no curve, so its points are dropped
                // here. Left in the curve, the next trace went on from its last point, and
                // the curve it flushed began with all of them.
                self.base.curve_points.clear();
                self.base.lone_start_on_found_curve = None;
            }
            if traced_ok.is_some() {
                // StartPoint's UVTangent is tangent to the Surface domain boundary:
                // trace the curve in both directions
                let sp = self.base.point(start)?;
                let along = |srf: SrfIndex| {
                    (sp.u_param_type(srf) == ExtentPointType::Inside
                        || is_zero_to_tol(sp.uv_deriv(srf).x, EFF_ZERO))
                        && (sp.v_param_type(srf) == ExtentPointType::Inside
                            || is_zero_to_tol(sp.uv_deriv(srf).y, EFF_ZERO))
                };
                // trace the curve in the opposite direction (not an empty trace, WR-80)
                if !self.base.curve_is_closed
                    && input_trace_direction == self.base.curve_trace_direction
                    && along(SrfIndex::First)
                    && along(SrfIndex::Second)
                {
                    self.base.trace_back(k, start, &out.curves_3d)?;
                }

                // fix (WR-76, #392): a traced curve that ends on a boundary inside
                // a tangential contact consumes the start points of that contact's
                // boundary cluster
                self.base.remove_end_tangent_clusters(k)?;

                // create the curves from the points in m_vCurvePoints
                self.base.flush_curve(k, &mut out)?;
                self.base.drop_found_knot_line_starts(k, &out.curves_3d)?;
            }

            // when an intersection curve was not generated from this startPoint
            if num_curves == out.curves_3d.len() {
                self.base.through_points.push(tmp_id);
            }
        }

        self.base.set_trace_budget(false);

        // Now that we have found all boundary intersections - look for non boundary
        // intersections (the SmAdvSurfaceIntersector override)
        let mut interior = InteriorCurves {
            curves_3d: core::mem::take(&mut out.curves_3d),
            surface1_uv_curves: core::mem::take(&mut out.uv_curves[0]),
            surface2_uv_curves: core::mem::take(&mut out.uv_curves[1]),
            curve_types: core::mem::take(&mut out.curve_types),
            deviations: core::mem::take(&mut out.deviations),
        };
        self.find_interior_curves(k, &mut interior)?;

        // not upstream (WR-75; the fork's FindTangentCurves): trace the
        // tangential curves the marcher above cannot follow. Not in a self intersection
        // whose two domains overlap or touch (#18930): there every point of the surface solves
        // the tracer's equations with itself at equal parameters (S(x) - S(x) = 0, n = n),
        // and its solves seeded beside a fold land on that trivial solution, so it traced
        // the surface against itself.
        let mut tangent_nodes = Vec::new();
        let seeds = core::mem::take(&mut self.tangent_curve_seeds);
        if !self.trivial_solution_in_both_domains() {
            let size = crate::math::min2(root1.size().length(), root2.size().length());
            let mut curves = TsectCurves {
                curves_3d: core::mem::take(&mut interior.curves_3d),
                uv_curves: [
                    core::mem::take(&mut interior.surface1_uv_curves),
                    core::mem::take(&mut interior.surface2_uv_curves),
                ],
                curve_types: core::mem::take(&mut interior.curve_types),
                deviations: core::mem::take(&mut interior.deviations),
            };
            let traced = super::tangent_curves::find_tangent_curves(
                k,
                &mut self.base,
                size,
                &seeds,
                &mut curves,
            );
            let TsectCurves {
                curves_3d,
                uv_curves: [surface1_uv_curves, surface2_uv_curves],
                curve_types,
                deviations,
            } = curves;
            interior = InteriorCurves {
                curves_3d,
                surface1_uv_curves,
                surface2_uv_curves,
                curve_types,
                deviations,
            };
            tangent_nodes = traced?;
        }
        let InteriorCurves {
            mut curves_3d,
            mut surface1_uv_curves,
            mut surface2_uv_curves,
            mut curve_types,
            mut deviations,
        } = interior;

        // remove degenerate Curves whose points lie on nonDegenerate intersections, then
        // (not upstream) add the touching points left for a start point that no curve
        // left covers
        let mut found = TsectCurves {
            curves_3d: core::mem::take(&mut curves_3d),
            uv_curves: [
                core::mem::take(&mut surface1_uv_curves),
                core::mem::take(&mut surface2_uv_curves),
            ],
            curve_types: core::mem::take(&mut curve_types),
            deviations: core::mem::take(&mut deviations),
        };
        remove_covered_degenerate_curves_then_add_touching(&mut self.base, k, &mut found)?;
        let TsectCurves {
            curves_3d: found_3d,
            uv_curves: [found_uv1, found_uv2],
            curve_types: found_types,
            deviations: found_deviations,
        } = found;
        curves_3d = found_3d;
        surface1_uv_curves = found_uv1;
        surface2_uv_curves = found_uv2;
        curve_types = found_types;
        deviations = found_deviations;

        // not upstream (WR-75; the fork's AddTangentNodes): report the singular points
        // where crossing branches meet
        super::tangent_curves::add_tangent_nodes(
            k,
            &self.base,
            &tangent_nodes,
            &mut curves_3d,
            &mut surface1_uv_curves,
            &mut surface2_uv_curves,
            &mut curve_types,
            &mut deviations,
        )?;

        // not upstream (#25935): end crossing curves that stopped short of a singular point
        // on it, then (WR-77; the fork's sm_SplitCurvesAtSingularPoints) split crossing
        // curves at singular points (parallel normals) they pass through
        if !self.base.doing_self_intersection {
            super::singular_splits::end_curves_at_singular_points(
                k,
                self.base.surface(SrfIndex::First),
                self.base.surface(SrfIndex::Second),
                self.base.this_approx_tol_3d,
                self.base.uv_domains,
                crate::math::min2(root1.size().length(), root2.size().length()),
                &mut curves_3d,
                &mut surface1_uv_curves,
                &mut surface2_uv_curves,
                &curve_types,
                &mut deviations,
            )?;
            super::singular_splits::split_curves_at_singular_points(
                k,
                self.base.surface(SrfIndex::First),
                self.base.surface(SrfIndex::Second),
                self.base.this_approx_tol_3d,
                self.base.uv_domains,
                crate::math::min2(root1.size().length(), root2.size().length()),
                &mut curves_3d,
                &mut surface1_uv_curves,
                &mut surface2_uv_curves,
                &mut curve_types,
                &mut deviations,
            )?;
        }

        // not upstream (solidcore#3774): a crossing curve ending where crossing curves meet
        // ends on one span from its last station clear of that node, not the marcher's crawl
        if !self.base.doing_self_intersection {
            super::node_ends::end_at_nodes(
                k,
                self.base.surface(SrfIndex::First),
                self.base.surface(SrfIndex::Second),
                self.base.this_approx_tol_3d,
                self.base.uv_domains,
                &mut curves_3d,
                &mut surface1_uv_curves,
                &mut surface2_uv_curves,
                &curve_types,
                &mut deviations,
            )?;
        }

        // not upstream (#18117): a self intersection drops the curves that are the
        // surface's own closure, its seam's two sides meeting, and keeps every other
        if self.base.doing_self_intersection {
            let mut kept = TsectCurves {
                curves_3d: Vec::new(),
                uv_curves: [Vec::new(), Vec::new()],
                curve_types: Vec::new(),
                deviations: Vec::new(),
            };
            if curves_3d.len() != surface1_uv_curves.len()
                || curves_3d.len() != surface2_uv_curves.len()
                || curves_3d.len() != curve_types.len()
                || curves_3d.len() != deviations.len()
            {
                return Err(SolidError::invalid_input(
                    OP_DI,
                    "intersection curve arrays of different lengths",
                ));
            }
            for ((((c, uv1), uv2), t), d) in curves_3d
                .into_iter()
                .zip(surface1_uv_curves)
                .zip(surface2_uv_curves)
                .zip(curve_types)
                .zip(deviations)
            {
                if is_closure_curve(&self.base, &uv1, &uv2)? {
                    continue;
                }
                kept.curves_3d.push(c);
                kept.uv_curves[0].push(uv1);
                kept.uv_curves[1].push(uv2);
                kept.curve_types.push(t);
                kept.deviations.push(d);
            }
            let TsectCurves {
                curves_3d: c,
                uv_curves: [u1, u2],
                curve_types: t,
                deviations: d,
            } = kept;
            curves_3d = c;
            surface1_uv_curves = u1;
            surface2_uv_curves = u2;
            curve_types = t;
            deviations = d;
        }

        // set outputs
        result.curves_3d.extend(curves_3d);
        result
            .surface1_uv_curves
            .extend(surface1_uv_curves.into_iter().map(Some));
        result
            .surface2_uv_curves
            .extend(surface2_uv_curves.into_iter().map(Some));
        result.deviations.extend(deviations);
        result.curve_types.extend(curve_types);
        Ok(result)
    }
}

/// Not upstream (#18117): whether the curve of a self intersection with the UV curves
/// `uv1` and `uv2` is the surface's own closure, proved for the whole curve from its UV
/// curves alone. In a direction the surface closes in over the intersected domain
/// (`m_bClosedU`, `m_bClosedV`), one UV curve is the iso-line at that direction's one end
/// and the other the iso-line at its other end, and at every curve parameter the two have
/// the same parameter across: the two sides of the seam at one point of it. The closure is
/// where a closed surface meets itself by being closed, no self intersection; upstream
/// reports a closed surface's seam as one, so a closed offset surface failed its own
/// validity test.
///
/// The proof is the B-splines' convex hull: the two UV curves are B-splines with the same
/// degree, knots and weights (the trace builds both on the curve's knots), so every point
/// of each is a convex combination, with the same coefficients, of its control points. When
/// every control point of the one lies on its end, every control point of the other on the
/// other end and each pair has the same parameter across, so does every point of the
/// curves. Each comparison allows only the rounding of the traced UV points
/// ([`uv_rounding`]). 3D positions decide nothing: a crossing whose points lie on the seam
/// in space, its branches elsewhere in the domain, is kept, and so is a curve that touches
/// the seam only at some points, or one whose UV curves are not such B-splines.
///
/// # Errors
///
/// Those of the control polygons.
fn is_closure_curve(si: &SurfaceIntersector<'_>, uv1: &Curve, uv2: &Curve) -> Result<bool> {
    let (CurveKind::BSpline(c1), CurveKind::BSpline(c2)) = (uv1.kind(), uv2.kind()) else {
        return Ok(false);
    };
    if c1.degree()? != c2.degree()? || c1.knots(None)? != c2.knots(None)? {
        return Ok(false);
    }
    let ((p1, w1), (p2, w2)) = (c1.control_polygon()?, c2.control_polygon()?);
    if p1.len() != p2.len() || p1.is_empty() || w1 != w2 || w1.iter().any(|&w| w <= 0.0) {
        return Ok(false);
    }
    let dom = si.uv_domains[0];
    let tol = uv_rounding(&dom);
    let same = |a: f64, b: f64| (a - b).abs() <= tol;
    for (closed, along_u, lo, hi) in [
        (si.closed_u[0], true, dom.u_min(), dom.u_max()),
        (si.closed_v[0], false, dom.v_min(), dom.v_max()),
    ] {
        if !closed {
            continue;
        }
        // (the parameter in the closing direction, the parameter across)
        let split = |p: &Point3| if along_u { (p.x, p.y) } else { (p.y, p.x) };
        for (end1, end2) in [(lo, hi), (hi, lo)] {
            let closure = p1.iter().zip(&p2).all(|(a, b)| {
                let ((at_a, across_a), (at_b, across_b)) = (split(a), split(b));
                same(at_a, end1) && same(at_b, end2) && same(across_a, across_b)
            });
            if closure {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The rounding of the traced UV points in the domain `dom`: `8 gamma(16)` of its largest
/// coordinate (at least 1), the bound the boundary search takes for its chord distances. A traced
/// UV curve's control points are its points plus a third of their scaled tangents, a few
/// rounded operations on numbers of the domain's size, so a curve that is an iso-line in
/// exact arithmetic is one up to this; nothing geometric is decided by it.
fn uv_rounding(dom: &Extent2d) -> f64 {
    let size = [dom.u_min(), dom.u_max(), dom.v_min(), dom.v_max()]
        .iter()
        .fold(1.0f64, |m, c| m.max(c.abs()));
    8.0 * gamma(16) * size
}

/// `SmSurface::Evaluate1stDerivatives(uv, TRUE, TRUE, ..)`.
fn evaluate_1st_derivatives(
    k: &Kernel,
    surface: &Surface,
    uv: Point2,
) -> Result<(Point3, Vec3, Vec3)> {
    crate::surface::surface::p1::evaluate_1st_derivatives(k, surface, uv, Side::Left, Side::Left)
}

/// The end of `DoIntersection`'s curve list: removes each degenerate curve of `found`
/// that lies on another of its curves (upstream), then adds the touching points that
/// `FindBoundaryStartPoints` left for a start point and that no remaining curve covers
/// (not upstream, [`SurfaceIntersector::add_deferred_touching_points`]). The removal
/// comes first so that a degenerate curve it drops covers no touching point.
///
/// # Errors
///
/// Those of [`SurfaceIntersector::is_point_on_curve`] and of the curves; curve arrays
/// of different lengths are invalid input.
fn remove_covered_degenerate_curves_then_add_touching(
    base: &mut SurfaceIntersector<'_>,
    k: &Kernel,
    found: &mut TsectCurves,
) -> Result<()> {
    let TsectCurves {
        curves_3d,
        uv_curves: [surface1_uv_curves, surface2_uv_curves],
        curve_types,
        deviations,
    } = found;
    let mut ii = 0;
    while let Some(curve) = curves_3d.get(ii) {
        if curve.is_degenerate(k, EFF_ZERO, None)? {
            // status ignored upstream, an unset point (passed on as the fork does,
            // bcc6f01)
            let point = curve.evaluate_point(k, 0.0)?;
            if base.is_point_on_curve(k, point, curves_3d, Some(ii))? {
                if ii >= surface1_uv_curves.len()
                    || ii >= surface2_uv_curves.len()
                    || ii >= deviations.len()
                    || ii >= curve_types.len()
                {
                    return Err(SolidError::invalid_input(
                        OP_DI,
                        "curve arrays of different lengths (upstream reads past them)",
                    ));
                }
                curves_3d.remove(ii);
                surface1_uv_curves.remove(ii);
                surface2_uv_curves.remove(ii);
                deviations.remove(ii);
                curve_types.remove(ii);
                continue;
            }
        }
        ii += 1;
    }
    base.add_deferred_touching_points(k, found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SM_ERR_NULL_POINTER;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::intersect::adv_surface_intersector::NoSurfaceHandle;
    use crate::intersect::surface_intersector::p4::MAX_START_LOOP_TRACE_STEPS;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::plane::Plane;
    use crate::surface::sphere::Sphere;

    fn plane(o: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::from(Plane::new(
            Vec3::from_array(o),
            Vec3::from_array(x),
            Vec3::from_array(y),
            Point2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn unit() -> Extent2d {
        Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0)
    }

    #[test]
    fn ordering_cylinder_starts_stops_on_cancellation() {
        use crate::kernel::CancelToken;
        use crate::surface::cone::Cone;

        let mut k = Kernel::default();
        let cylinder = Surface::from(
            Cone::create_canonical_cylinder(&k, &Axis2Placement::IDENTITY, 2.0).unwrap(),
        );
        let mut intersector =
            SurfaceIntersector::new(&k, &cylinder, &unit(), &cylinder, &unit(), false).unwrap();
        let first = intersector.alloc_point(TsectPnt::new());
        let second = intersector.alloc_point(TsectPnt::new());
        intersector.start_points.extend([first, second]);
        k.set_cancel_token(CancelToken::after_polls(2));

        let error = prioritize_grazing_cylinder_starts(&k, &mut intersector).unwrap_err();

        assert!(error.is_cancelled());
        assert_eq!(intersector.start_points(), &[first, second]);
    }

    fn corner(u: f64, v: f64) -> Extent2d {
        Extent2d::from_bounds(u - 0.1, v - 0.1, u + 0.1, v + 0.1)
    }

    /// The cut of fuzz seed 141 (SolidCraft's boolean regression): a R10 sphere about
    /// (22.5, -10, -12.5) against a R22.5 cylinder about z whose seam is at +x. They meet in a
    /// closed curve that touches the seam at (22.5, 0, -12.5) and stays inside the domain. Its
    /// trace starts there, at a boundary point, and the step that comes back round lands on it
    /// exactly. The trace never tested for that and went round until it stopped at 5,000
    /// points, which then began the curve the interior trace flushed. Now it closes there: one
    /// curve, once round (about 60.2 long), on a trace of about 150 points.
    #[test]
    fn a_closed_curve_touching_the_seam_is_traced_once_round() {
        let k = &Kernel::default();
        let mut c = crate::surface::cone::Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, -27.5),
            Vec3::X,
            Vec3::Y,
            22.5,
            0.0,
            360.0,
            27.5,
            false,
            false,
            false,
        );
        c.make_nurb(k).unwrap();
        let cylinder = Surface::from(c);
        let sphere = Surface::from(
            Sphere::new(
                k,
                Vec3::new(22.5, -10.0, -12.5),
                Vec3::X,
                Vec3::Y,
                Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
                10.0,
                crate::surface::sphere::SphereOptions::default(),
            )
            .unwrap(),
        );
        let d1 = cylinder.natural_uv_domain_with_nurb(k).unwrap();
        let d2 = sphere.natural_uv_domain_with_nurb(k).unwrap();
        let out =
            do_intersection(k, &cylinder, &d1, &sphere, &d2, [true, true], None, None).unwrap();
        let lengths: Vec<(f64, usize)> = out
            .curves_3d
            .iter()
            .map(|c| {
                let i = c.natural_interval();
                let n = 20_000;
                let at = |j: usize| {
                    c.evaluate_point(k, i.min() + (i.max() - i.min()) * j as f64 / n as f64)
                        .unwrap()
                };
                ((0..n).map(|j| at(j).distance(at(j + 1))).sum(), n)
            })
            .collect();
        let long: Vec<f64> = lengths
            .iter()
            .map(|&(l, _)| l)
            .filter(|&l| l > 1.0)
            .collect();
        assert_eq!(long.len(), 1, "one closed curve: {lengths:?}");
        assert!(
            (long[0] - 60.2).abs() < 0.1,
            "once round, about 60.2 long: {lengths:?}"
        );
    }

    /// solidcraft#38841: a ring in a ball that touches it from outside all along the ring's outer
    /// equator, but for the ball's centre, `off` from the ring's axis. On the far side the ring
    /// comes out of the ball by that much, and the two surfaces cross in a loop round
    /// that sliver, which the ring's seam, its outer equator, cuts into an arc above and one
    /// below. With R = major + minor both end on the seam at x = (off^2 + up^2) / (2 off), and at
    /// y = 0 they are where major + sqrt(minor^2 - z^2) + off = sqrt(R^2 - (z - up)^2). `up` is how
    /// far the ball's centre lies along the axis: the loop then bulges past its ends on the seam.
    #[test]
    fn a_ring_a_hair_out_of_a_ball_crosses_it_in_two_arcs_along_its_seam() {
        use crate::surface::torus::{Torus, TorusOptions};
        let k = &Kernel::default();
        let mut failed = Vec::new();
        for (major, minor, off, up) in [
            (1690.161, 184.863, 1e-1, 0.0),
            (1690.161, 184.863, 1e-2, 0.0),
            (150.0, 50.0, 3e-2, 0.0),
            (150.0, 50.0, 1e-2, 0.0),
            (150.0, 50.0, 1e-3, 0.0),
            (20.0, 5.0, 1e-2, 0.0),
            (20.0, 5.0, 1e-3, 0.0),
            (273.0, 39.0, 3e-3, 4.53e-4),
            (150.0, 50.0, 1e-2, -1e-3),
        ] {
            let r: f64 = major + minor;
            let ring = Surface::from(
                Torus::create_canonical(
                    k,
                    &Axis2Placement::IDENTITY,
                    major,
                    minor,
                    TorusOptions::default(),
                    None,
                )
                .unwrap(),
            );
            let mut at = Axis2Placement::IDENTITY;
            at.set_origin(Vec3::new(off, 0.0, up));
            let ball = Surface::from(Sphere::create_canonical(k, &at, r).unwrap());
            // the heights the loop reaches above and below the seam, at y = 0
            let reach = |side: f64| {
                let (mut low, mut high) = (0.0, minor);
                for _ in 0..80 {
                    let z: f64 = 0.5 * (low + high);
                    let over = side * z - up;
                    if major + (minor * minor - z * z).sqrt() + off > (r * r - over * over).sqrt() {
                        low = z;
                    } else {
                        high = z;
                    }
                }
                low
            };
            let reaches = [reach(1.0), reach(-1.0)];
            for ring_first in [true, false] {
                let (a, b) = if ring_first {
                    (&ring, &ball)
                } else {
                    (&ball, &ring)
                };
                let (da, db) = (
                    a.natural_uv_domain_with_nurb(k).unwrap(),
                    b.natural_uv_domain_with_nurb(k).unwrap(),
                );
                let out =
                    do_intersection(k, a, &da, b, &db, [true, true], Some(1e-5), None).unwrap();
                let mut tops = Vec::new();
                for (c, t) in out.curves_3d.iter().zip(&out.curve_types) {
                    let i = c.natural_interval();
                    let pts: Vec<Point3> = (0..=400)
                        .map(|j| {
                            c.evaluate_point(
                                k,
                                i.min() + (i.max() - i.min()) * f64::from(j) / 400.0,
                            )
                            .unwrap()
                        })
                        .collect();
                    let top = pts
                        .iter()
                        .fold(0.0_f64, |m, p| if p.z.abs() > m.abs() { p.z } else { m });
                    tops.push((top, *t, pts[0], pts[400]));
                }
                let tip = (off * off + up * up) / (2.0 * off);
                // the seam point both arcs end at, to what rounding leaves of the height there
                let at_the_tips =
                    |p: &Point3| (p.x - tip).abs() < 1e-12 * r * r / off && p.z.abs() < 1e-9;
                let right = tops.len() == 2
                    && tops.iter().all(|t| {
                        let low = reaches[usize::from(t.0 < 0.0)];
                        (t.0.abs() - low).abs() < 1e-3 * low
                    })
                    && tops.iter().all(|t| {
                        t.1 == TsectCurveType::NearTangent && at_the_tips(&t.2) && at_the_tips(&t.3)
                    })
                    && tops[0].0 * tops[1].0 < 0.0;
                if !right {
                    failed.push((major, off, up, ring_first, reaches, tops));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn grazing_corner_leaving_the_other_surface_is_a_touching_point() {
        let k = &Kernel::default();
        // B starts at A's corner (1, 1, 0) and leaves A (along (1, 1, 0) and z)
        let s = 0.5_f64.sqrt();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([1.0, 1.0, 0.0], [s, s, 0.0], [0.0, 0.0, 1.0]);
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let (more, touching) = si
            .grazing_box_process(k, &corner(1.0, 1.0), &corner(0.0, 0.0))
            .unwrap();
        assert!(!more);
        let g = touching.unwrap();
        assert_eq!(g.curve_type, TsectCurveType::Touching);
        assert_eq!(g.deviation, 0.0);
        let p = g.curve_3d.evaluate_point(k, 0.5).unwrap();
        assert!(p.distance(Vec3::new(1.0, 1.0, 0.0)) < 1e-15);
        let uv2 = g.uv_curves[1].evaluate_point(k, 0.0).unwrap();
        assert!(uv2.distance(Vec3::ZERO) < 1e-15);
    }

    #[test]
    fn grazing_corner_entering_the_other_surface_needs_more_work() {
        let k = &Kernel::default();
        // B's u axis runs back over A from its corner
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([1.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        let (more, touching) = si
            .grazing_box_process(k, &corner(1.0, 1.0), &corner(0.0, 0.0))
            .unwrap();
        assert!(more);
        assert!(touching.is_none());
    }

    #[test]
    fn grazing_without_coincident_corners_needs_more_work() {
        let k = &Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let si = SurfaceIntersector::new(k, &a, &unit(), &b, &unit(), false).unwrap();
        // corners in both domains, 1 apart
        let (more, touching) = si.grazing_box_process(k, &unit(), &unit()).unwrap();
        assert!(more);
        assert!(touching.is_none());
        // no corner inside the intersection domains
        let inner = Extent2d::from_bounds(0.4, 0.4, 0.6, 0.6);
        let (more, _) = si.grazing_box_process(k, &inner, &inner).unwrap();
        assert!(more);
    }

    /// Two plane patches whose corners pass 9.9 apart (they do not cross: the line
    /// where their planes meet leaves A at t = -23158.91 and enters B only up to
    /// t = -23169.29), intersected with a tolerance of 2785 (goldens
    /// `intersect.surface_intersector_p5` gen0236). The boundary search finds a
    /// touching point at A's corner and a start point within the tolerance of it,
    /// which traces no curve. The touching point used to be dropped for that start
    /// point, leaving no answer; it is now added at the end, since no curve found
    /// covers it (WR-51 made the start point test a real distance of the tolerance,
    /// which reaches this start point).
    /// A touching point left for a start point is checked against the curves that
    /// remain once the degenerate curves lying on other curves are removed. Here the
    /// touching point P is covered only by a degenerate curve D (within 4 tol of it).
    /// D lies on the line C (0.9 tol past its end) and is removed. P, on the planes'
    /// meet 3 tol past C's end, is on no curve left (its surface gaps are all zero, so
    /// the mid-gap test does not join it to C) and is the contact's only report.
    /// Checked against the curves before the removal, P was dropped together with D.
    #[test]
    fn a_touching_point_covered_only_by_a_removed_degenerate_curve_is_kept() {
        use super::super::p3::{push_touching_curve, DeferredTouching};
        let k = &Kernel::default();
        // z = 0 and y = 0.5: they meet along x
        let a = plane([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut si = SurfaceIntersector::new(k, &a, &d, &b, &d, false).unwrap();
        let tol = si.this_approx_tol_3d();
        assert!(tol > 0.0 && tol < 0.01, "{tol}");
        let touching = |p: Point3, uv: [f64; 2]| {
            let mut t = TsectPnt::new();
            *t.srf_pos_mut(SrfIndex::First) = p;
            *t.srf_pos_mut(SrfIndex::Second) = p;
            *t.uv_pos_mut(SrfIndex::First) = Point2::new(uv[0], uv[1]);
            *t.uv_pos_mut(SrfIndex::Second) = Point2::new(uv[0], uv[1]);
            t
        };
        let c_end = Vec3::new(0.5, 0.5, 0.0);
        let dp = c_end + Vec3::new(0.9 * tol, 0.0, 0.0);
        let pp = c_end + Vec3::new(3.0 * tol, 0.0, 0.0);
        let mut found = TsectCurves::default();
        let line = |dim, p: Point3, q: Point3| {
            Curve::from(BSplineCurve::create_line_segment(dim, p, q).unwrap())
        };
        found
            .curves_3d
            .push(line(3, Vec3::new(0.1, 0.5, 0.0), c_end));
        found.uv_curves[0].push(line(2, Vec3::new(0.1, 0.5, 0.0), Vec3::new(0.5, 0.5, 0.0)));
        found.uv_curves[1].push(line(2, Vec3::new(0.1, 0.5, 0.0), Vec3::new(0.5, 0.5, 0.0)));
        found.curve_types.push(TsectCurveType::Crossing);
        found.deviations.push(0.0);
        push_touching_curve(&mut found, dp, &touching(dp, [dp.x, dp.y])).unwrap();
        // P's boundary curve: A's iso line u = P.x across C, which C does not run
        // along, so only the removal of D decides P (not the #11749 crossing rule)
        let boundary = line(3, Vec3::new(pp.x, 0.0, 0.0), Vec3::new(pp.x, 1.0, 0.0));
        si.deferred_touching = vec![DeferredTouching::new(
            pp,
            touching(pp, [pp.x, pp.y]),
            boundary,
        )];
        // the premises: D is on C, P is on D and not on C
        assert!(si
            .is_point_on_curve(k, dp, &found.curves_3d[..1], None)
            .unwrap());
        assert!(pp.distance(dp) < 4.0 * tol);
        assert!(!si
            .is_point_on_curve(k, pp, &found.curves_3d[..1], None)
            .unwrap());
        assert!(si.is_point_on_curve(k, pp, &found.curves_3d, None).unwrap());

        remove_covered_degenerate_curves_then_add_touching(&mut si, k, &mut found).unwrap();
        assert!(si.deferred_touching.is_empty());
        assert_eq!(found.curves_3d.len(), 2);
        assert_eq!(
            found.curve_types,
            [TsectCurveType::Crossing, TsectCurveType::Touching]
        );
        assert_eq!(found.curves_3d[1].evaluate_point(k, 0.0).unwrap(), pp);
        assert_eq!(found.uv_curves[0].len(), 2);
        assert_eq!(found.uv_curves[1].len(), 2);
        assert_eq!(found.deviations, [0.0, 0.0]);
    }

    #[test]
    fn a_touching_point_no_curve_covers_is_kept() {
        let k = &Kernel::default();
        let la = 17_328.120_691_213_055;
        let lb = 11_527.965_487_154_615;
        let oa = [
            -534.257_546_242_803_1,
            3_609.235_629_132_970_6,
            14_227.419_314_424_104,
        ];
        let xa = [
            -0.996_769_538_633_399_7,
            -0.073_244_498_176_162_2,
            -0.032_950_422_447_696_89,
        ];
        let ya = [
            -0.073_610_447_371_212_76,
            0.669_038_560_874_377_2,
            0.739_573_462_274_676_4,
        ];
        let ob = [
            -27_685.723_579_420_985,
            102.485_228_779_159_39,
            26_996.495_008_515_747,
        ];
        let xb = [
            0.967_335_014_604_463_7,
            0.228_281_315_927_273_74,
            -0.110_229_806_852_292_79,
        ];
        let yb = [
            -0.222_193_158_638_955_42,
            0.972_844_457_931_221_4,
            0.064_837_187_836_549_17,
        ];
        let patch = |o, x, y, l: f64| {
            Surface::from(Plane::new(
                Vec3::from_array(o),
                Vec3::from_array(x),
                Vec3::from_array(y),
                Point2::new(1.0, 1.0),
                &Extent2d::from_bounds(0.0, 0.0, l, l),
            ))
        };
        let (a, b) = (patch(oa, xa, ya, la), patch(ob, xb, yb, lb));
        let (da, db) = (
            Extent2d::from_bounds(0.0, 0.0, la, la),
            Extent2d::from_bounds(0.0, 0.0, lb, lb),
        );
        let tol = 2_785.330_913_332_592_4;
        let r = do_intersection(k, &a, &da, &b, &db, [false, true], Some(tol), None).unwrap();

        assert_eq!(r.curves_3d.len(), 1, "{r:?}");
        assert_eq!(r.curve_types, vec![TsectCurveType::Touching]);
        let c3 = r.curves_3d.first().unwrap();
        assert!(c3.is_degenerate(k, EFF_ZERO, None).unwrap());
        let p = c3.evaluate_point(k, 0.0).unwrap();
        let uv1 = r.surface1_uv_curves[0]
            .as_ref()
            .unwrap()
            .evaluate_point(k, 0.0)
            .unwrap();
        let uv2 = r.surface2_uv_curves[0]
            .as_ref()
            .unwrap()
            .evaluate_point(k, 0.0)
            .unwrap();
        // A's corner (la, la), on B's edge u = lb, inside B's v range
        assert_eq!((uv1.x, uv1.y), (la, la));
        assert_eq!(uv2.x, lb);
        assert!(uv2.y > 0.0 && uv2.y < lb);
        // The point is midway between its two surface points, which are its UV
        // points on A and B; its deviation is their distance, and it lies within
        // the tolerance of both patches.
        let on = |o: [f64; 3], x: [f64; 3], y: [f64; 3], uv: Vec3| {
            Vec3::from_array(o) + Vec3::from_array(x) * uv.x + Vec3::from_array(y) * uv.y
        };
        let (pa, pb) = (on(oa, xa, ya, uv1), on(ob, xb, yb, uv2));
        let dev = *r.deviations.first().unwrap();
        assert!((dev - pa.distance(pb)).abs() <= 1e-9 * dev);
        // never closer than the patches' 9.9 separation, and far inside the tolerance
        assert!(dev > 9.9 && dev < 11.0, "{dev}");
        assert!(p.distance(pa) <= 0.5 * dev * (1.0 + 1e-9));
        assert!(p.distance(pb) <= 0.5 * dev * (1.0 + 1e-9));
        assert!(p.distance(pa) < tol && p.distance(pb) < tol);
    }

    #[test]
    fn no_cache_is_a_null_pointer() {
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let k = Kernel::default();
        let mut ssi: AdvSurfaceIntersector<'_, '_, NoSurfaceHandle> =
            AdvSurfaceIntersector::new(&k, &a, &unit(), &b, &unit(), false).unwrap();
        let mut caches: Vec<SurfaceCache<NoSurfaceHandle>> = Vec::new();
        let e = ssi
            .do_intersection_with_caches(&k, &mut caches, Some(0.5), Some(0.1))
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::NoSurfaceCaches)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        // the tolerances are set first
        assert_eq!(ssi.base.this_approx_tol_3d, 0.5);
        assert_eq!(ssi.base.this_ang_tol_rad, 0.1);
    }

    /// [`do_intersection`] of a unit sphere with the plane z = 0.5 (the surfaces of
    /// `tangent_tracer`'s tests), the start-point loop bounded to `steps` trace steps.
    fn sphere_cut_with_trace_steps(k: &Kernel, steps: u64) -> Result<SurfaceIntersection> {
        let sphere =
            Surface::from(Sphere::create_canonical(k, &Axis2Placement::default(), 1.0).unwrap());
        let plane = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-1.0, -1.0, 0.5),
                Vec3::new(1.0, -1.0, 0.5),
                Vec3::new(-1.0, 1.0, 0.5),
                Vec3::new(1.0, 1.0, 0.5),
            )
            .unwrap(),
        );
        let d1 = sphere.natural_uv_domain_with_nurb(k).unwrap();
        let d2 = plane.natural_uv_domain_with_nurb(k).unwrap();
        // as `do_intersection`, with the bound lowered
        let mut caches: Vec<SurfaceCache<IntersectionSurface>>;
        let mut ssi: AdvSurfaceIntersector<'_, '_, IntersectionSurface> =
            AdvSurfaceIntersector::new(k, &sphere, &d1, &plane, &d2, false).unwrap();
        ssi.base.start_loop_trace_steps = steps;
        caches = intersection_surface_caches(
            k,
            &ssi.base,
            [IntersectionSurface::First, IntersectionSurface::Second],
        )
        .unwrap();
        ssi.do_intersection_with_caches(k, &mut caches, None, None)
    }

    /// The passed-on statuses (WR-662 addendum, fork bcc6f01): with no failing status
    /// the passed-on sites (the boundary intervals and trims, the box intersection, the
    /// start and through points, the degenerate-curve point) refuse nothing. Coverage
    /// only: a sphere cut inside the plane's domain and two planes crossing at their
    /// domains' boundaries give curves.
    #[test]
    fn intersections_are_the_same_with_statuses_passed_on() {
        let sphere_k = Kernel::default();
        let sphere = Surface::from(
            Sphere::create_canonical(&sphere_k, &Axis2Placement::default(), 1.0).unwrap(),
        );
        let cut = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(-1.0, -1.0, 0.5),
                Vec3::new(1.0, -1.0, 0.5),
                Vec3::new(-1.0, 1.0, 0.5),
                Vec3::new(1.0, 1.0, 0.5),
            )
            .unwrap(),
        );
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.5, -0.5], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let run = |s1: &Surface, s2: &Surface| {
            let k = Kernel::default();
            let d1 = s1.natural_uv_domain_with_nurb(&k).unwrap();
            let d2 = s2.natural_uv_domain_with_nurb(&k).unwrap();
            let r = do_intersection(&k, s1, &d1, s2, &d2, [true, true], None, None).unwrap();
            r.curves_3d
                .iter()
                .map(|c| {
                    let ivl = c.natural_interval();
                    (
                        c.evaluate_point(&k, ivl.min()).unwrap(),
                        c.evaluate_point(&k, ivl.max()).unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        for (s1, s2) in [(&sphere, &cut), (&a, &b)] {
            assert!(!run(s1, s2).is_empty());
        }
    }

    /// A curve lies on the surfaces where its points are within the tolerance of both
    /// surfaces' points along its UV curves; one farther off, or one without a UV curve,
    /// is not shown to.
    #[test]
    fn a_curve_off_a_surface_by_more_than_the_tolerance_is_not_on_it() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let flat = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let line = |a: [f64; 3], b: [f64; 3]| {
            Curve::from(
                BSplineCurve::create_line_segment(3, Point3::from(a), Point3::from(b)).unwrap(),
            )
        };
        let tol = 1e-5;
        let at = |z: f64, uv: bool| SurfaceIntersection {
            curves_3d: vec![line([0.2, 0.5, z], [0.8, 0.5, z])],
            surface1_uv_curves: vec![uv.then(|| line([0.2, 0.5, 0.0], [0.8, 0.5, 0.0]))],
            surface2_uv_curves: vec![uv.then(|| line([0.2, 0.5, 0.0], [0.8, 0.5, 0.0]))],
            curve_types: vec![TsectCurveType::default()],
            deviations: vec![z],
        };
        let on = |found: &SurfaceIntersection| {
            curves_on_surfaces(&k, [&flat, &flat], found, tol).unwrap()
        };
        assert!(on(&at(0.5 * tol, true)));
        assert!(!on(&at(2.0 * tol, true)));
        assert!(!on(&at(0.0, false)));
    }

    /// The net's answer is kept only when it holds curves on the definitions: an empty one
    /// is run again with the definitions (outside any scope), a cancellation passes
    /// through, and a round whose bound is past the tolerance is run once, exactly.
    #[test]
    fn a_net_answer_that_shows_nothing_is_run_again_on_the_definition() {
        let (k, round) = crate::surface::extend::test_support::round_blend(1, true);
        let bound = round.definition().bound;
        let round = Surface::from(round);
        let tolerances = std::cell::RefCell::new(Vec::new());
        let run = |answer: fn() -> Result<SurfaceIntersection>| {
            tolerances.borrow_mut().clear();
            let r = on_nets_within_tolerance(&k, [&round, &round], 2.0 * bound, || {
                tolerances.borrow_mut().push(NetScope::tolerance(&k));
                if tolerances.borrow().len() == 1 {
                    answer()
                } else {
                    Ok(SurfaceIntersection::default())
                }
            });
            (r, tolerances.borrow().clone())
        };
        let (r, asked) = run(|| Ok(SurfaceIntersection::default()));
        assert!(r.is_ok());
        assert_eq!(asked, [2.0 * bound, 0.0]);
        // a curve the net found, its deviation past the tolerance: run again exactly
        let (r, asked) = run(|| {
            use crate::nurbs::b_spline_curve::BSplineCurve;
            let line = |a: Point3, b: Point3| {
                Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap())
            };
            let (a, b) = (Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0));
            Ok(SurfaceIntersection {
                curves_3d: vec![line(a, b)],
                surface1_uv_curves: vec![Some(line(a, b))],
                surface2_uv_curves: vec![Some(line(a, b))],
                curve_types: vec![TsectCurveType::default()],
                deviations: vec![f64::INFINITY],
            })
        });
        assert!(r.is_ok_and(|found| found.curves_3d.is_empty()));
        assert_eq!(asked, [2.0 * bound, 0.0]);
        let (r, asked) = run(|| Err(SolidError::cancelled("test")));
        assert!(r.is_err_and(|e| e.is_cancelled()));
        assert_eq!(asked, [2.0 * bound]);
        tolerances.borrow_mut().clear();
        let r = on_nets_within_tolerance(&k, [&round, &round], 0.5 * bound, || {
            tolerances.borrow_mut().push(NetScope::tolerance(&k));
            Ok(SurfaceIntersection::default())
        });
        assert!(r.is_ok());
        assert_eq!(*tolerances.borrow(), [0.0]);
    }

    /// A round whose net lies within the intersection's tolerance is intersected on its
    /// net (the definition is evaluated less), and the section across it found there lies on
    /// the round's definition: the same curves, ends within the tolerance, as the
    /// definition's own intersection, which runs where the tolerance is below the net's
    /// bound.
    #[test]
    fn a_round_within_the_tolerance_is_intersected_on_its_net() {
        let (k, round) = crate::surface::extend::test_support::round_blend(1, true);
        let bound = round.definition().bound;
        let round = Surface::from(round);
        let across = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(5.0, -1.0, -1.0),
                Vec3::new(5.0, 11.0, -1.0),
                Vec3::new(5.0, -1.0, 11.0),
                Vec3::new(5.0, 11.0, 11.0),
            )
            .unwrap(),
        );
        let d1 = round.natural_uv_domain_with_nurb(&k).unwrap();
        let d2 = across.natural_uv_domain_with_nurb(&k).unwrap();
        let solves = || k.blend_counts.get().evaluations;
        let ends = |tol: f64| {
            let r = do_intersection(&k, &round, &d1, &across, &d2, [true, true], Some(tol), None)
                .unwrap();
            assert!(curves_on_surfaces(&k, [&round, &across], &r, tol).unwrap());
            r.curves_3d
                .iter()
                .map(|c| {
                    let ivl = c.natural_interval();
                    let a = c.evaluate_point(&k, ivl.min()).unwrap();
                    let b = c.evaluate_point(&k, ivl.max()).unwrap();
                    if (a.x, a.y, a.z) <= (b.x, b.y, b.z) {
                        (a, b)
                    } else {
                        (b, a)
                    }
                })
                .collect::<Vec<_>>()
        };
        let tol = 1e-5;
        assert!(bound <= tol, "{bound}");
        let before = solves();
        let on_net = ends(tol);
        let on_net_solves = solves() - before;
        let before = solves();
        let exact = ends(0.5 * bound);
        let exact_solves = solves() - before;
        // the net answered the trace: the definition was solved only to check its curves
        assert!(
            on_net_solves < exact_solves,
            "{on_net_solves} {exact_solves}"
        );
        assert_eq!(on_net.len(), exact.len());
        assert!(!on_net.is_empty());
        for ((a, b), (c, d)) in on_net.iter().zip(&exact) {
            assert!(
                a.distance(*c) <= tol && b.distance(*d) <= tol,
                "{a:?} {b:?} {c:?} {d:?}"
            );
        }
    }

    /// HANG-52 through `DoIntersection`: the start-point loop's traces are bounded, the
    /// bound's refusal fails the intersection with the too-many error, and the real
    /// bound changes no curve.
    #[test]
    fn do_intersection_bounds_its_start_point_loop_traces() {
        let k = Kernel::default();
        let on = sphere_cut_with_trace_steps(&k, MAX_START_LOOP_TRACE_STEPS).unwrap();
        assert!(!on.curves_3d.is_empty());

        assert!(matches!(
            sphere_cut_with_trace_steps(&k, 1),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// A cache context whose cache preparation fails (as a caller's identity
    /// resolution can).
    struct FailingContext;

    impl SurfaceSolveContext<NoSurfaceHandle> for FailingContext {
        fn build_surface_cache(
            &mut self,
            _k: &Kernel,
            _surface: &Surface,
            _handle: Option<NoSurfaceHandle>,
        ) -> Result<SurfaceCache<NoSurfaceHandle>> {
            Err(SolidError::invalid_input("test::identity", "no such face"))
        }
        fn face_queries(&self) -> Option<&dyn FaceQueries<NoSurfaceHandle>> {
            None
        }
    }

    #[test]
    fn intersection_caches_keep_the_context_error_as_their_cause() {
        let k = Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let si = SurfaceIntersector::new(&k, &a, &unit(), &b, &unit(), false).unwrap();
        let e = intersection_surface_caches_with_context(
            &k,
            &si,
            [Some(NoSurfaceHandle), Some(NoSurfaceHandle)],
            &mut FailingContext,
        )
        .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::SurfaceCacheNotBuilt)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(
            e.cause(),
            Some(&SolidError::invalid_input("test::identity", "no such face"))
        );
    }

    #[test]
    fn do_intersection_keeps_the_tree_build_error_as_its_cause() {
        let k = Kernel::default();
        let a = plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = plane([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let mut ssi: AdvSurfaceIntersector<'_, '_, NoSurfaceHandle> =
            AdvSurfaceIntersector::new(&k, &a, &unit(), &b, &unit(), false).unwrap();
        // a B-spline surface with no NURB: its tree cannot be built
        let empty = Surface::from(BSplineSurface::new());
        let mut cache: SurfaceCache<NoSurfaceHandle> = SurfaceCache::new(
            empty.clone(),
            unit(),
            crate::surface::surface_cache::SurfaceCacheOptions::default(),
        );
        let built = cache.get_tree(&k).map(|_| ()).unwrap_err();
        let mut caches = vec![
            SurfaceCache::new(
                empty.clone(),
                unit(),
                crate::surface::surface_cache::SurfaceCacheOptions::default(),
            ),
            SurfaceCache::new(
                empty,
                unit(),
                crate::surface::surface_cache::SurfaceCacheOptions::default(),
            ),
        ];
        let e = ssi
            .do_intersection_with_caches(&k, &mut caches, Some(0.5), Some(0.1))
            .unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::SurfaceCacheNotBuilt)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.cause(), Some(&built));
    }

    /// A ribbon closed round a figure eight (#18117): a vertical segment of height 2 swept
    /// along the curve (10 sin t, 10 sin t cos t) from `t = start` round once, closed on a seam
    /// at that point; the eight crosses itself at the origin.
    fn figure_eight_ribbon(start: f64) -> Surface {
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let mut points: Vec<Point3> = (0..16)
            .map(|i| {
                let t = start + std::f64::consts::TAU * f64::from(i) / 16.0;
                Point3::new(10.0 * det::sin(t), 10.0 * det::sin(t) * det::cos(t), 0.0)
            })
            .collect();
        let first = points.first().copied().unwrap();
        points.push(first);
        let path = BSplineCurve::interpolate_points(
            &points,
            None,
            3,
            None,
            None,
            true,
            ParamMethod::ChordLength,
        )
        .unwrap();
        let segment = BSplineCurve::interpolate_points(
            &[Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 2.0)],
            None,
            1,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        Surface::from(
            BSplineSurface::create_sweep_surface(&segment, &path, None, true, 1e-4).unwrap(),
        )
    }

    /// Whether `c` is a vertical line (one x and y along it) through a point within `r` of
    /// the axis.
    fn vertical_line_near_axis(k: &Kernel, c: &Curve, r: f64) -> bool {
        let iv = c.natural_interval();
        let p: Vec<Point3> = [0.0, 0.5, 1.0]
            .iter()
            .map(|&f| c.evaluate_point(k, iv.evaluate(f)).unwrap())
            .collect();
        let first = p.first().copied().unwrap();
        p.iter()
            .all(|q| (q.x - first.x).abs() < 1e-3 && (q.y - first.y).abs() < 1e-3)
            && det::hypot(first.x, first.y) < r
    }

    /// A closed ribbon (#18117): the offset by 0.5 of the figure-eight ribbon closed a quarter
    /// turn from its crossing. Its self intersection is the one vertical line where the ribbon
    /// crosses itself; the seam, where it meets itself by being closed, is no self
    /// intersection.
    #[test]
    fn a_closed_ribbon_crosses_itself_once_and_its_seam_is_no_crossing() {
        use crate::nurbs::b_spline_surface::p1::SurfParamType;
        let k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        // seam at (10, 0), a quarter turn from the crossing at the origin
        let swept = figure_eight_ribbon(std::f64::consts::FRAC_PI_2);
        // (an offset surface: the kind whose validity test asks its self intersection)
        let ribbon = swept.create_offset_surface(&k, 0.5, 1e-4).unwrap().unwrap();
        assert!(matches!(ribbon.kind(), SurfaceKind::OffsetSurface(_)));
        let dom = ribbon.natural_uv_domain_with_nurb(&k).unwrap();
        let closed = |p| ribbon.is_closed(&k, &dom, p, None, false).unwrap().0;
        assert!(
            closed(SurfParamType::U) || closed(SurfParamType::V),
            "the ribbon closes"
        );
        let x = ribbon
            .global_surface_intersect(&k, &dom, &ribbon, &dom, [false, false], None, None)
            .unwrap();
        assert_eq!(x.curves_3d.len(), 1, "{:?}", x.curve_types);
        assert_eq!(x.curve_types.first(), Some(&TsectCurveType::Crossing));
        assert!(
            vertical_line_near_axis(&k, x.curves_3d.first().unwrap(), 5.0),
            "the one curve is the crossing"
        );
    }

    /// The figure-eight ribbon closed at its crossing (#18117): there the ribbon's two
    /// branches cross on the seam line itself, so every point of the crossing is a point of the
    /// seam in space. It is still a crossing (one branch on the seam, the other halfway round)
    /// and is kept; only the seam's two sides meeting is no self intersection.
    #[test]
    fn a_crossing_on_the_seam_line_is_kept() {
        let k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let ribbon = figure_eight_ribbon(0.0);
        let dom = ribbon.natural_uv_domain_with_nurb(&k).unwrap();
        let x = ribbon
            .global_surface_intersect(&k, &dom, &ribbon, &dom, [false, false], None, None)
            .unwrap();
        assert!(!x.curves_3d.is_empty(), "the crossing is kept");
        for (c, t) in x.curves_3d.iter().zip(&x.curve_types) {
            assert_eq!(*t, TsectCurveType::Crossing);
            assert!(
                vertical_line_near_axis(&k, c, 1e-3),
                "the crossing at the origin"
            );
        }
    }

    /// A curve that touches the seam only at some points is no closure (#18117): its first
    /// UV curve is on the seam's low side at its ends and at a quarter, half and three
    /// quarters along, and off it between; its second runs along the seam's high side.
    #[test]
    fn a_curve_touching_the_seam_at_points_is_no_closure() {
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let k = Kernel::default();
        let ribbon = figure_eight_ribbon(std::f64::consts::FRAC_PI_2);
        let dom = ribbon.natural_uv_domain_with_nurb(&k).unwrap();
        let si = SurfaceIntersector::new(&k, &ribbon, &dom, &ribbon, &dom, false).unwrap();
        assert!(si.doing_self_intersection);
        assert!(si.closed_v[0] && !si.closed_u[0], "the ribbon closes in v");
        let (lo, hi) = (dom.v_min(), dom.v_max());
        // polylines through equally spaced points (uniform parameters): along u, the first
        // at v = lo on every other point and 0.05 above it between
        let polyline = |v: &dyn Fn(u32) -> f64| {
            let points: Vec<Point3> = (0..9u32)
                .map(|i| {
                    let u = dom.u_min() + (dom.u_max() - dom.u_min()) * f64::from(i) / 8.0;
                    Point3::new(u, v(i), 0.0)
                })
                .collect();
            Curve::from(
                BSplineCurve::interpolate_points(
                    &points,
                    None,
                    1,
                    None,
                    None,
                    false,
                    ParamMethod::Uniform,
                )
                .unwrap(),
            )
        };
        let touching = polyline(&|i| if i % 2 == 0 { lo } else { lo + 0.05 });
        let along_seam = polyline(&|_| hi);
        let seam = polyline(&|_| lo);
        // at the five points the UV curves are the seam's two sides
        let iv = touching.natural_interval();
        for f in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let p = touching.evaluate_point(&k, iv.evaluate(f)).unwrap();
            assert!((p.y - lo).abs() < 1e-12, "{f}: {p:?}");
        }
        assert!(!is_closure_curve(&si, &touching, &along_seam).unwrap());
        // the seam itself is the closure
        assert!(is_closure_curve(&si, &seam, &along_seam).unwrap());
    }

    /// A ribbon folded back on itself (#18930): a vertical segment of height 2 swept along the
    /// offset by 2 towards its centres of curvature of the parabola y = x^2 / 2 over
    /// [-2, 2] (101 points), a swallowtail: past the apex's radius 1 the offset has two cusps
    /// and crosses itself where 1 + x^2 = 4, at (0, 2.5).
    fn swallowtail_ribbon() -> Surface {
        use crate::nurbs::crv_fit::p1::ParamMethod;
        let points: Vec<Point3> = (0..101)
            .map(|i| {
                let x = -2.0 + 4.0 * f64::from(i) / 100.0;
                let l = (1.0 + x * x).sqrt();
                Point3::new(x - 2.0 * x / l, x * x / 2.0 + 2.0 / l, 0.0)
            })
            .collect();
        let path = BSplineCurve::interpolate_points(
            &points,
            None,
            3,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        let segment = BSplineCurve::interpolate_points(
            &[Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 2.0)],
            None,
            1,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap();
        Surface::from(
            BSplineSurface::create_sweep_surface(&segment, &path, None, false, 1e-4).unwrap(),
        )
    }

    /// A surface folded back on itself (#18930): the swallowtail ribbon's self intersection is
    /// the one vertical line where it crosses itself, at (0, 2.5), over the ribbon's height
    /// 0..2. A self intersection once also returned six tangent curves: seeded beside the two
    /// cusp lines, where the ribbon turns back and its sheets meet at equal parameters, the
    /// tangential curve pass traced the surface against itself.
    #[test]
    fn a_folded_ribbon_crosses_itself_once_with_the_tangent_curve_tracer() {
        let ribbon = swallowtail_ribbon();
        let k = Kernel::default();
        let dom = ribbon.natural_uv_domain_with_nurb(&k).unwrap();
        let x = ribbon
            .global_surface_intersect(&k, &dom, &ribbon, &dom, [false, false], None, None)
            .unwrap();
        assert_eq!(x.curve_types, [TsectCurveType::Crossing]);
        let c = x.curves_3d.first().unwrap();
        let iv = c.natural_interval();
        let mut z = Vec::new();
        for f in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let p = c.evaluate_point(&k, iv.evaluate(f)).unwrap();
            assert!(p.x.abs() < 1e-3 && (p.y - 2.5).abs() < 1e-3, "{f}: {p:?}");
            z.push(p.z);
        }
        // end to end over the height, monotone
        let (z0, z1) = (*z.first().unwrap(), *z.last().unwrap());
        assert!(
            z0.min(z1).abs() < 1e-4 && (z0.max(z1) - 2.0).abs() < 1e-4,
            "{z:?}"
        );
        assert!(
            z.windows(2)
                .all(|w| matches!(w, [a, b] if (b - a) * (z1 - z0) > 0.0)),
            "{z:?}"
        );
    }

    /// Where a self intersection's trivial solution lies (#18930): two domains of one surface
    /// that are the same, overlap or touch both hold the points the surface shares with itself
    /// at equal parameters, so the tangential curve pass does not run; two disjoint domains of
    /// one surface, and two surfaces over the same domain, hold none, so it runs.
    #[test]
    fn a_self_intersection_meets_its_trivial_solution_where_its_domains_overlap_or_touch() {
        let k = Kernel::default();
        let ribbon = swallowtail_ribbon();
        let copy = swallowtail_ribbon();
        let dom = ribbon.natural_uv_domain_with_nurb(&k).unwrap();
        let (u0, u1, v0, v1) = (dom.u_min(), dom.u_max(), dom.v_min(), dom.v_max());
        let part =
            |a: f64, b: f64| Extent2d::from_bounds(u0 + a * (u1 - u0), v0, u0 + b * (u1 - u0), v1);
        let meets = |other: &Surface, d1: &Extent2d, d2: &Extent2d| {
            AdvSurfaceIntersector::<'_, '_, NoSurfaceHandle>::new(&k, &ribbon, d1, other, d2, false)
                .unwrap()
                .trivial_solution_in_both_domains()
        };
        assert!(meets(&ribbon, &dom, &dom), "the same domain");
        assert!(
            meets(&ribbon, &part(0.0, 0.6), &part(0.4, 1.0)),
            "overlapping"
        );
        assert!(meets(&ribbon, &part(0.0, 0.5), &part(0.5, 1.0)), "touching");
        assert!(
            !meets(&ribbon, &part(0.0, 0.4), &part(0.6, 1.0)),
            "disjoint"
        );
        assert!(!meets(&copy, &dom, &dom), "two surfaces");
    }

    /// #27461's case in small: one large curved patch, `z = f(y)` with `f` a parabola
    /// rising 8 mm over its 100 mm width (degree 1 by 2, one Bezier patch), as a lofted
    /// side is.
    fn curved_band() -> Surface {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let net = [0.0, 100.0]
            .iter()
            .map(|&x| {
                vec![
                    CPoint::new(x, 0.0, 0.0, 1.0),
                    CPoint::new(x, 50.0, 16.0, 1.0),
                    CPoint::new(x, 100.0, 0.0, 1.0),
                ]
            })
            .collect();
        let nurb = NurbSurface::new(
            net,
            1,
            2,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .expect("net");
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The band's height at `y`: `32 t (1 - t)` with `t = y / 100`.
    fn band_height(y: f64) -> f64 {
        let t = y / 100.0;
        32.0 * t * (1.0 - t)
    }

    /// A 20 by 20 grid of 5 mm bilinear patches over the band's square at the heights
    /// `height(x, y)`: many small patches, as a shell's dense offset net has.
    fn grid_of(height: impl Fn(f64, f64) -> f64) -> Surface {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let at = |i: usize| 5.0 * f64::from(u32::try_from(i).expect("small"));
        let net = (0..=20)
            .map(|i| {
                (0..=20)
                    .map(|j| CPoint::new(at(i), at(j), height(at(i), at(j)), 1.0))
                    .collect()
            })
            .collect();
        let knots = || {
            let mut k = vec![0.0];
            k.extend((0..=20).map(|i| at(i) / 100.0));
            k.push(1.0);
            k
        };
        let nurb = NurbSurface::new(net, 1, 1, knots(), knots()).expect("net");
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// #27461: a large curved patch and a dense grid 2 mm below it, as a lofted face and its
    /// shell's offset are. The large patch's pseudo box (8 mm thick) meets the boxes of the
    /// grid's patches across the gap, and before the hull test each such pair started a
    /// local solve and a tangent search that found nothing. Now every pair is proved apart
    /// (counted by `ssi_leaf_pairs_apart`; none without the test), so the start points are
    /// not solved (`ssi_starts_skipped`), and the intersection is still empty. The tolerance
    /// is 0.01 mm, as a Boolean's is of this size order (the default, a thousandth of the
    /// surfaces' scale, would be 0.1 mm here): the grid's chords lie below the parabola they sample, so the surfaces are
    /// at least 2 mm apart everywhere.
    #[test]
    fn a_dense_surface_parallel_to_a_large_curved_patch_is_proved_apart_pair_by_pair() {
        let k = Kernel::default();
        let band = curved_band();
        let below = grid_of(|_, y| band_height(y) - 2.0);
        let d1 = band.natural_uv_domain_with_nurb(&k).unwrap();
        let d2 = below.natural_uv_domain_with_nurb(&k).unwrap();
        let r =
            do_intersection(&k, &band, &d1, &below, &d2, [true, true], Some(0.01), None).unwrap();
        assert!(r.curves_3d.is_empty(), "{} curves", r.curves_3d.len());
        let apart = k.work_counters.ssi_leaf_pairs_apart();
        assert!(apart > 0, "no leaf pair proved apart");
        // every pair is apart, so no start point is solved
        let skipped = k.work_counters.ssi_starts_skipped();
        assert!(skipped > 0, "no start point skipped");
    }

    /// #27461: the hull test drops no real intersection. The band cut by a dense flat grid at
    /// height 4 meets it along the two lines where `f(y) = 4`, `y = 50 (1 -+ 1 / sqrt 2)`
    /// (`32 t (1 - t) = 4`), across the whole width. The surfaces meet, so no start point is
    /// skipped: each is solved as before the hull test. The bounds are loose on
    /// purpose: the curves' ends at the band's x = 100 side lie up to 0.04 mm off the grid and
    /// 0.35 mm off the line, with and without the hull test alike (the same on `main`), so
    /// the test checks that both crossings are found, not how closely their ends are fitted.
    #[test]
    fn the_hull_test_keeps_every_crossing_of_a_large_curved_patch() {
        let k = Kernel::default();
        let band = curved_band();
        let flat = grid_of(|_, _| 4.0);
        let d1 = band.natural_uv_domain_with_nurb(&k).unwrap();
        let d2 = flat.natural_uv_domain_with_nurb(&k).unwrap();
        let r = do_intersection(&k, &band, &d1, &flat, &d2, [true, true], None, None).unwrap();
        let half = 50.0 * (1.0 - 1.0 / 2.0_f64.sqrt());
        let lines = [half, 100.0 - half];
        let mut found = [false; 2];
        for c in &r.curves_3d {
            let ivl = c.natural_interval();
            let ends = [ivl.min(), ivl.max()].map(|t| c.evaluate_point(&k, t).unwrap());
            for p in ends {
                assert!((p.z - 4.0).abs() < 0.1, "end {p:?} off the grid's height");
            }
            let line = lines
                .iter()
                .position(|&y| ends.iter().all(|p| (p.y - y).abs() < 1.0))
                .unwrap_or_else(|| panic!("a curve {ends:?} on neither line"));
            // across the band's whole width
            let (x0, x1) = (ends[0].x.min(ends[1].x), ends[0].x.max(ends[1].x));
            assert!(x0 < 1e-6 && x1 > 100.0 - 1e-6, "curve spans {x0}..{x1}");
            found[line] = true;
        }
        assert_eq!(found, [true, true], "{} curves", r.curves_3d.len());
        // the surfaces meet, so every start point is solved, as before the hull test
        assert_eq!(k.work_counters.ssi_starts_skipped(), 0);
    }

    /// #27461: where the surfaces cross in part of their range, the hull test proves the pairs
    /// far from the crossing apart, but no start point is dropped, so the intersection is bit
    /// for bit the one without the test. The grid is tilted (`0.04 x`), so it lies 2 mm below
    /// the band at x = 0 and crosses it near x = 50. The first version of this change dropped
    /// the start points of the pairs proved apart and kept the rest. A dropped start point can
    /// lead Newton to the crossing elsewhere, so the same curve was traced from another start
    /// and its knots moved (5 golden units differed). Dropped start points show here in the
    /// count of start points solved, which must equal the count without the test. The curves
    /// themselves are the same on this small case even with the dropped starts (checked on 20
    /// tilts and offsets): the goldens are where a moved knot shows.
    #[test]
    fn a_partial_crossing_gives_the_same_curves_with_and_without_the_hull_test() {
        use crate::intersect::adv_surface_intersector::HULL_TEST_OFF;
        let run = |off: bool| {
            HULL_TEST_OFF.with(|c| c.set(off));
            let k = Kernel::default();
            let band = curved_band();
            let tilted = grid_of(|x, y| band_height(y) - 2.0 + 0.04 * x);
            let d1 = band.natural_uv_domain_with_nurb(&k).unwrap();
            let d2 = tilted.natural_uv_domain_with_nurb(&k).unwrap();
            let r = do_intersection(&k, &band, &d1, &tilted, &d2, [true, true], Some(0.01), None);
            HULL_TEST_OFF.with(|c| c.set(false));
            let apart = k.work_counters.ssi_leaf_pairs_apart();
            let skipped = k.work_counters.ssi_starts_skipped();
            let solved = k.work_counters.ssi_starts_solved();
            (r.unwrap(), apart, skipped, solved)
        };
        let (with, apart, skipped, solved) = run(false);
        let (without, apart_off, _, solved_off) = run(true);
        assert!(
            !with.curves_3d.is_empty(),
            "the tilted grid crosses the band"
        );
        // the case reaches the mixed path: pairs were proved apart, yet none was skipped
        assert!(apart > 0, "no leaf pair proved apart");
        assert_eq!(apart_off, 0, "the switch turns the hull test off");
        assert_eq!(
            skipped, 0,
            "the surfaces cross, so every start point is solved"
        );
        assert!(solved > 0, "no start point solved");
        assert_eq!(solved, solved_off, "start points dropped by the hull test");
        assert_eq!(
            format!("{with:?}"),
            format!("{without:?}"),
            "the curves differ with the hull test"
        );
    }

    #[test]
    fn two_transverse_crossings_do_not_generate_a_spurious_curve() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let k = Kernel::default();
        let band = {
            let net = [0.0, 100.0]
                .iter()
                .map(|&x| {
                    vec![
                        CPoint::new(x, 0.0, 0.0, 1.0),
                        CPoint::new(x, 50.0, 16.0, 1.0),
                        CPoint::new(x, 100.0, 0.0, 1.0),
                    ]
                })
                .collect();
            Surface::from(BSplineSurface::from_nurb(
                NurbSurface::new(
                    net,
                    1,
                    2,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                )
                .unwrap(),
                false,
            ))
        };
        let grid = {
            let at = |i: usize| 5.0 * i as f64;
            let net = (0..=20)
                .map(|i| {
                    (0..=20)
                        .map(|j| CPoint::new(at(i), at(j), 4.0, 1.0))
                        .collect()
                })
                .collect();
            let knots = || {
                let mut k = vec![0.0];
                k.extend((0..=20).map(|i| at(i) / 100.0));
                k.push(1.0);
                k
            };
            Surface::from(BSplineSurface::from_nurb(
                NurbSurface::new(net, 1, 1, knots(), knots()).unwrap(),
                false,
            ))
        };
        let d1 = band.natural_uv_domain_with_nurb(&k).unwrap();
        let d2 = grid.natural_uv_domain_with_nurb(&k).unwrap();
        let ys = [
            50.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2),
            50.0 * (1.0 + std::f64::consts::FRAC_1_SQRT_2),
        ];
        for tol in [None, Some(0.10)] {
            for (order, (a, da, b, db)) in [(&band, &d1, &grid, &d2), (&grid, &d2, &band, &d1)]
                .into_iter()
                .enumerate()
            {
                let result = do_intersection(&k, a, da, b, db, [true, true], tol, None)
                    .unwrap_or_else(|err| panic!("tol={tol:?}, order={order}: {err:?}"));
                let mut counts = [0; 2];
                let mut full_span = true;
                let mut max_residual = 0.0_f64;
                for (curve, kind) in result.curves_3d.iter().zip(&result.curve_types) {
                    if *kind != TsectCurveType::Crossing {
                        continue;
                    }
                    let ivl = curve.natural_interval();
                    let at = |f: f64| {
                        curve
                            .evaluate_point(&k, ivl.min() + f * (ivl.max() - ivl.min()))
                            .unwrap()
                    };
                    let (start, end) = (at(0.0), at(1.0));
                    full_span &= (start.x.min(end.x)).abs() <= 1e-4
                        && (start.x.max(end.x) - 100.0).abs() <= 1e-4;
                    let line = usize::from(at(0.5).y > 50.0);
                    counts[line] += 1;
                    for n in 0..=20 {
                        let p = at(f64::from(n) / 20.0);
                        let t = p.y / 100.0;
                        max_residual = max_residual
                            .max((p.z - 4.0).abs())
                            .max((p.z - 32.0 * t * (1.0 - t)).abs())
                            .max((p.y - ys[line]).abs());
                    }
                }
                assert_eq!(counts, [1, 1], "tol={tol:?}, order={order}");
                assert!(
                    full_span && max_residual < 1e-6,
                    "tol={tol:?}, order={order}"
                );
            }
        }
    }

    #[test]
    fn nearby_transverse_crossings_remain_separate() {
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let linear_knots = || vec![0.0, 0.0, 1.0, 1.0];
        let length = 10.0_f64;
        // A quadratic arch z = 0.32*t*(1-t) intersected at z = 0.04.
        // The roots are independent of the intersector and stay distinct at either width.
        for width in [0.4_f64, 0.08] {
            let net = [0.0, length]
                .into_iter()
                .map(|x| {
                    vec![
                        CPoint::new(x, 0.0, 0.0, 1.0),
                        CPoint::new(x, width / 2.0, 0.16, 1.0),
                        CPoint::new(x, width, 0.0, 1.0),
                    ]
                })
                .collect();
            let arch = NurbSurface::new(
                net,
                1,
                2,
                linear_knots(),
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            let net = [0.0, length]
                .into_iter()
                .map(|x| {
                    vec![
                        CPoint::new(x, 0.0, 0.04, 1.0),
                        CPoint::new(x, width, 0.04, 1.0),
                    ]
                })
                .collect();
            let plane = NurbSurface::new(net, 1, 1, linear_knots(), linear_knots()).unwrap();
            let [a, b] = [arch, plane].map(|s| Surface::from(BSplineSurface::from_nurb(s, false)));
            let da = a.natural_uv_domain_with_nurb(&k).unwrap();
            let db = b.natural_uv_domain_with_nurb(&k).unwrap();
            let eps = 1e-5_f64;
            let delta = std::f64::consts::FRAC_1_SQRT_2;
            let expected = [width / 2.0 * (1.0 - delta), width / 2.0 * (1.0 + delta)];

            for tol in [None, Some(0.01)] {
                for (order, (s0, d0, s1, d1)) in [(&a, &da, &b, &db), (&b, &db, &a, &da)]
                    .into_iter()
                    .enumerate()
                {
                    let r = do_intersection(&k, s0, d0, s1, d1, [true, true], tol, None).unwrap();
                    assert_eq!(
                        r.curve_types,
                        [TsectCurveType::Crossing; 2],
                        "width={width} tol={tol:?} order={order}"
                    );
                    let mut lines = [0; 2];
                    for c in &r.curves_3d {
                        let iv = c.natural_interval();
                        let p = |t| c.evaluate_point(&k, iv.evaluate(t)).unwrap();
                        let (start, mid, end) = (p(0.0), p(0.5), p(1.0));
                        assert!(start.x.min(end.x).abs() < eps);
                        assert!((start.x.max(end.x) - length).abs() < eps);
                        let line = usize::from(mid.y > width / 2.0);
                        lines[line] += 1;
                        for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                            let s = p(t);
                            assert!((s.y - expected[line]).abs() < eps, "{s:?}");
                            assert!((s.z - 0.04).abs() < eps, "{s:?}");
                        }
                    }
                    assert_eq!(lines, [1, 1], "separate analytic roots");
                }
            }
        }
    }
}
