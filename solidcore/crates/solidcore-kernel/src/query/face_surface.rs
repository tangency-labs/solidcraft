//! Face-aware surface queries without exposing cache-service plumbing: a face's surface
//! intersected with a tool surface, the feet of points on a face's untrimmed surface, and where a
//! whole line meets a face.
//!
//! Upstream: `source/SMLib/src/SmSurface.cpp`, `source/SMLib/src/SmFace.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`face_surface_intersect`] | `SmSurface::GlobalSurfaceIntersect` on a face's surface |
//! | [`face_surface_feet`] | not upstream: `SmSurface::GlobalPointSolve` (minimize) on a face's surface, untrimmed |
//! | [`face_surface_heights`] | not upstream: the same solve, the offset along the normal at the nearest point |
//! | [`face_line_hits`], [`FaceLineHit`] | not upstream: `SmFace::GlobalLineIntersect` over the whole line, each place once |
//!
//! Deviations: this convenience entry point binds the arena face and its trimmed
//! cache before delegating to the existing surface solver. No recursion.

use crate::error::query::QueryFailure;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::nurbs::knots::Side;
use crate::query::brep::BrepFaceServices;
use crate::surface::extend::Continuity;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::side::BoxSide;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceIntersection};
use crate::topology::brep_cache::CacheObject;
use crate::topology::face;
use crate::{Brep, FaceId, Kernel, Point2, Point3, Result, SolidError, Vec3};

/// Intersect a face's surface over its UV domain with an independent tool surface
/// over `tool_domain`, using the face's trimmed cache. Both surfaces' boundary
/// curves participate in the solve; contact points and UV curves are retained in
/// the result, as in `GlobalSurfaceIntersect`.
///
/// This is the face-aware surface solve, not a topological face split or an
/// additional clipping/classification pass on its output curves. `tool` must be
/// usable without another face's cache context. Missing UV trims may be created
/// on `brep`; the face caches live for this call. `None` uses the surface solver's
/// default approximation tolerance and angle tolerance.
///
/// # Errors
/// A dangling face, a face without a surface, or errors from the face domain,
/// evaluation copy, cache construction or surface intersection.
pub fn face_surface_intersect(
    k: &Kernel,
    brep: &mut Brep,
    id: FaceId,
    tool: &Surface,
    tool_domain: &Extent2d,
    approx_tol: Option<f64>,
) -> Result<SurfaceIntersection> {
    let surface = face::surface(brep, id)?
        .ok_or_else(|| {
            SolidError::query(
                "query::face_surface_intersect",
                QueryFailure::FaceWithoutSurface,
            )
        })?
        .clone_for_evaluation()?;
    let domain = face::uv_domain(brep, id)?;
    let mut services = BrepFaceServices::new(brep);
    surface.global_surface_intersect_with_context(
        k,
        [Some(CacheObject::Surface(id)), None],
        &mut services,
        &domain,
        tool,
        tool_domain,
        [true, true],
        approx_tol,
        None,
    )
}

/// A place where a line meets a face ([`face_line_hits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceLineHit {
    /// The signed distance along the line's unit direction from its given point.
    pub parameter: f64,
    /// The face surface's (u, v) there.
    pub uv: Point2,
    /// The line's point at `parameter`.
    pub point: Point3,
}

/// The face surface a line solve names ([`face_line_hits`]): its natural (u, v) domain, the one
/// thing the solve reads of it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LineSurface(Extent2d);

impl SolutionObject for LineSurface {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Surface
    }
    fn natural_uv_domain(&self) -> Option<Extent2d> {
        Some(self.0)
    }
}

/// Where the whole line through `through` along `direction` (both ways, any length but not
/// none) meets face `id` within its trim, ordered along the line: the face's line intersection
/// ([`face::p4::global_line_intersect`] over the face's (u, v) domain, every solution, at the
/// face's own tolerance) on its exact surface, whatever its kind. Each place once: a periodic
/// surface solves a place on its seam on each side of it (u at the start and the end of its
/// period), and two solutions within the face's tolerance of each other are one place. A
/// stretch of the line lying on the face is no single place and is left out. Missing UV trims
/// may be created on `brep`, as a face classification does.
///
/// # Errors
/// A direction the ray refuses ([`crate::query::brep::Ray::new`]); a dangling face;
/// [`SolidError::InvalidInput`] for a face without a surface (as
/// [`crate::query::brep::BrepQuery::first_face_hit`]); those of the line intersection.
pub fn face_line_hits(
    k: &Kernel,
    brep: &mut Brep,
    id: FaceId,
    through: Point3,
    direction: Vec3,
) -> Result<Vec<FaceLineHit>> {
    const OP: &str = "query::face_line_hits";
    let line = crate::query::brep::Ray::new(through, direction)?;
    let (o, d) = (line.origin(), line.direction());
    let surface = face::surface(brep, id)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
    let handle = LineSurface(surface.natural_uv_domain_with_nurb(k)?);
    let domain = face::uv_domain(brep, id)?;
    let tolerance = face::tolerance(brep, id)?;
    let solutions = face::p4::global_line_intersect(
        k, brep, id, handle, &domain, o, d, None, false, tolerance,
    )?;
    let mut hits = Vec::new();
    for s in solutions.as_slice() {
        if s.solution_type != SolutionType::SingleValue {
            continue;
        }
        let parameter = s.start.param(0)?;
        hits.push(FaceLineHit {
            parameter,
            uv: Point2::new(s.start.param(1)?, s.start.param(2)?),
            point: o + d * parameter,
        });
    }
    hits.sort_by(|x, y| x.parameter.total_cmp(&y.parameter));
    hits.dedup_by(|later, kept| later.point.distance(kept.point) <= tolerance);
    Ok(hits)
}

/// The foot of a point on a face's untrimmed surface ([`face_surface_feet`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceFoot {
    /// The foot's (u, v) on the surface.
    pub uv: Point2,
    /// The foot.
    pub point: Point3,
    /// The distance from the point to its foot.
    pub distance: f64,
}

/// For each of `points`, its foot on face `id`'s surface untrimmed: the surface's point nearest
/// it (the face's trims play no part), where the segment from the point to it is square to the
/// surface there; `None` for a point beside the surface, whose nearest point is held on a side
/// of its domain without being square to it.
///
/// **The surface is its definition** ([`untrimmed`]): a B-spline over its natural domain; a
/// plane, cylinder, cone, sphere or torus as that analytic surface continued, since the box
/// its stored form spans is bookkeeping (a sheet's plane is made a little larger than its
/// curves' bounding sphere), not where the surface ends.
///
/// The nearest point is the global solve's (`Surface::global_point_solve`, minimize, every
/// solution, the trim test off), the nearest of its solutions, never a local solve from a
/// guess. A closed direction (a periodic seam) and a collapsed side (a pole, an apex) bound no
/// part of the surface: a foot there is square to the surface like any other, so it is kept.
/// A foot held on an open side is not square there (the zero-cosine test of point inversion,
/// in distance rather than angle): the point's offset along the surface, `|(p - foot) x n|`
/// with `n` the unit normal at the foot, is the distance the side cut off. It is within the
/// face's tolerance exactly where the point lies over the surface (a point square over the
/// side itself included), and the foot is kept there.
///
/// The surface and its domain are made once for all the points.
///
/// # Errors
/// A dangling face, a face without a surface; those of the evaluation copy, the continuation
/// ([`untrimmed`]), the natural domain, the global solve and the evaluations at the foot.
pub fn face_surface_feet(
    k: &Kernel,
    brep: &Brep,
    id: FaceId,
    points: &[Point3],
) -> Result<Vec<Option<SurfaceFoot>>> {
    let stored = face::surface(brep, id)?
        .ok_or_else(|| {
            SolidError::query("query::face_surface_feet", QueryFailure::FaceWithoutSurface)
        })?
        .clone_for_evaluation()?;
    let surface = untrimmed(k, stored, points)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let tolerance = face::tolerance(brep, id)?;
    points
        .iter()
        .map(|&p| surface_foot(k, &surface, &domain, tolerance, p))
        .collect()
}

/// `surface` as far as its definition reaches for `points` ([`face_surface_feet`]): a surface
/// that is not an analytic kind as it is; an analytic one continued Natural past every side of
/// its box by `reach` (`Surface::extended_sides`: exact, the same analytic, its stored part
/// bit for bit), a side that closes, collapses or is unbounded left as it is and one toward an
/// apex, pole or full turn taken up to it.
///
/// `reach` is the largest distance from a point to `c`, the surface's point at the middle of
/// its box, and it is enough: a point's foot on a plane, or its axial or generator coordinate
/// on a cylinder or cone, is its projection there, which moves no further from `c` (or from
/// `c` turned about the axis to the point's side, no further from the point than `c`) than
/// the point is. So no foot is cut off by a side the continuation added.
fn untrimmed(k: &Kernel, surface: Surface, points: &[Point3]) -> Result<Surface> {
    if AnalyticSupport::of(&surface).is_none() {
        return Ok(surface);
    }
    let middle = surface
        .natural_uv_domain_with_nurb(k)?
        .evaluate(MIDDLE, MIDDLE);
    let c = surface.evaluate_point(k, middle)?;
    let reach = points.iter().map(|p| p.distance(c)).fold(0.0, f64::max);
    // every point at the middle: the box already holds each foot
    if reach <= 0.0 {
        return Ok(surface);
    }
    Ok(surface
        .extended_sides(k, &BoxSide::ALL, Continuity::Natural, reach)?
        .surface)
}

/// The middle of a box side's normalised parameter.
const MIDDLE: f64 = 0.5;

/// One point's foot on `surface` over `domain` ([`face_surface_feet`]).
fn surface_foot(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    tolerance: f64,
    p: Point3,
) -> Result<Option<SurfaceFoot>> {
    let Some((foot, normal)) = nearest_on(k, surface, domain, tolerance, p)? else {
        return Ok(None);
    };
    let along = (p - foot.point).cross(normal).length();
    Ok((along <= tolerance).then_some(foot))
}

/// The point of `surface` over `domain` nearest `p`, held on a side or not, and the unit normal
/// there; `None` where the solve finds none.
fn nearest_on(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    tolerance: f64,
    p: Point3,
) -> Result<Option<(SurfaceFoot, Vec3)>> {
    let solutions = surface.global_point_solve_point_test_off::<NoObject>(
        k,
        None,
        domain,
        SolverOperation::Minimize,
        p,
        tolerance,
        None,
        SolutionRequested::All,
    )?;
    let mut nearest: Option<SurfaceFoot> = None;
    for s in solutions.as_slice() {
        let uv = Point2::new(s.start.param(0)?, s.start.param(1)?);
        let point = surface.evaluate_point(k, uv)?;
        let distance = p.distance(point);
        if nearest.is_none_or(|n| distance < n.distance) {
            nearest = Some(SurfaceFoot {
                uv,
                point,
                distance,
            });
        }
    }
    let Some(foot) = nearest else {
        return Ok(None);
    };
    let normal = surface.evaluate_normal(k, foot.uv, Side::Left, Side::Left)?;
    Ok(Some((foot, normal)))
}

/// How a point lies to a face's surface continued ([`face_surface_heights`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHeight {
    /// The point's distance from the tangent plane at the surface's nearest point.
    pub height: f64,
    /// The unit normal of the surface there.
    pub normal: Vec3,
}

/// For each of `points`, its height over face `id`'s surface continued: the surface as
/// [`face_surface_feet`] takes it, and past a side of a B-spline's domain, where the surface has
/// no more definition, the tangent plane at the side's nearest point. That plane holds the
/// straight continuation of the surface past the side, so a point the continuation runs through
/// has no height, where [`face_surface_feet`] has no foot for it. `None` where the solve finds
/// no nearest point, and for a point that is not finite.
///
/// # Errors
/// Those of [`face_surface_feet`].
pub fn face_surface_heights(
    k: &Kernel,
    brep: &Brep,
    id: FaceId,
    points: &[Point3],
) -> Result<Vec<Option<SurfaceHeight>>> {
    let stored = face::surface(brep, id)?
        .ok_or_else(|| {
            SolidError::query(
                "query::face_surface_heights",
                QueryFailure::FaceWithoutSurface,
            )
        })?
        .clone_for_evaluation()?;
    let finite = |p: &Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    // A plane needs no solve: its nearest point is the projection.
    if let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(&stored) {
        let (origin, normal) = (placement.origin(), placement.z_axis());
        let over = |p: &Point3| {
            let height = (*p - origin).dot(normal).abs();
            finite(p).then_some(SurfaceHeight { height, normal })
        };
        return Ok(points.iter().map(over).collect());
    }
    let reached: Vec<Point3> = points.iter().copied().filter(finite).collect();
    let surface = untrimmed(k, stored, &reached)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let tolerance = face::tolerance(brep, id)?;
    points
        .iter()
        .map(|&p| {
            if !finite(&p) {
                return Ok(None);
            }
            let nearest = nearest_on(k, &surface, &domain, tolerance, p)?;
            Ok(nearest.map(|(foot, normal)| SurfaceHeight {
                height: (p - foot.point).dot(normal).abs(),
                normal,
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::query::QueryFailure;

    /// A face of the caller's body without a surface is the caller's input, named, with
    /// upstream's null-pointer status.
    #[test]
    fn a_face_without_a_surface_is_refused_by_name() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = crate::query::face::p2::tests::square(&mut b);
        b.face_mut(f).unwrap().surface = None;
        let e = face_surface_feet(&k, &b, f, &[Point3::new(0.0, 0.0, 0.0)]).unwrap_err();
        assert_eq!(
            e.query_failure(),
            Some(&QueryFailure::FaceWithoutSurface),
            "{e}"
        );
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    /// Over a square in z = 0 a point 2 up is 2 high, and one with a coordinate that is no number or
    /// not finite has no height; it takes none from the point beside it.
    #[test]
    fn a_point_that_is_not_finite_has_no_height() {
        let mut k = Kernel::default();
        let origin = Point3::new(0.0, 0.0, 0.0);
        let b = crate::primitive::api_primitives::create_plane(&mut k, origin, 10.0, 10.0).unwrap();
        let f = crate::query::api_queries::get_faces(&b).unwrap()[0];
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for at in [
                Point3::new(bad, 5.0, 2.0),
                Point3::new(5.0, bad, 2.0),
                Point3::new(5.0, 5.0, bad),
            ] {
                let points = [at, Point3::new(5.0, 5.0, 2.0)];
                let over = face_surface_heights(&k, &b, f, &points).unwrap();
                let heights: Vec<_> = over.iter().map(|h| h.map(|h| h.height)).collect();
                assert_eq!(heights, [None, Some(2.0)], "{at:?}");
            }
        }
    }
}
