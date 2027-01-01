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
//! | [`face_surface_heights`], [`Continued`] | not upstream: the same solve, the offset along the normal at the nearest point |
//! | [`face_line_hits`], [`FaceLineHit`] | not upstream: `SmFace::GlobalLineIntersect` over the whole line, each place once |
//!
//! Deviations: this convenience entry point binds the arena face and its trimmed
//! cache before delegating to the existing surface solver. No recursion.

use crate::error::query::QueryFailure;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::math::det;
use crate::nurbs::knots::Side;
use crate::query::brep::BrepFaceServices;
use crate::surface::extend::Continuity;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::side::BoxSide;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceIntersection, SurfaceKind};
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
    let reach = reach_of(k, &surface, points)?;
    continued_by(k, surface, reach)
}

/// How far [`untrimmed`] continues `surface` for `points`; 0 for one that is not an analytic kind.
fn reach_of(k: &Kernel, surface: &Surface, points: &[Point3]) -> Result<f64> {
    if AnalyticSupport::of(surface).is_none() {
        return Ok(0.0);
    }
    let middle = surface
        .natural_uv_domain_with_nurb(k)?
        .evaluate(MIDDLE, MIDDLE);
    let c = surface.evaluate_point(k, middle)?;
    Ok(points.iter().map(|p| p.distance(c)).fold(0.0, f64::max))
}

/// `surface` continued by `reach` past every side of its box ([`untrimmed`]).
fn continued_by(k: &Kernel, surface: Surface, reach: f64) -> Result<Surface> {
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
/// no nearest point.
///
/// # Errors
/// Those of [`face_surface_feet`].
pub fn face_surface_heights(
    k: &Kernel,
    brep: &Brep,
    id: FaceId,
    points: &[Point3],
) -> Result<Vec<Option<SurfaceHeight>>> {
    let mut over = Continued::over(k, brep, id, points)?;
    points.iter().map(|&p| over.height(k, p)).collect()
}

/// Face `id`'s surface continued for some points ([`face_surface_heights`]), to ask for the height
/// of one at a time. The surface is continued when the first height is asked for.
pub(super) struct Continued(Over);

enum Over {
    /// A plane needs no solve: a point's nearest point is its projection.
    Flat {
        origin: Point3,
        normal: Vec3,
    },
    Curved(Box<Curved>),
}

struct Curved {
    /// The face's own surface.
    stored: Surface,
    /// How far it is to be continued for the points ([`reach_of`]).
    reach: f64,
    /// The face's.
    tolerance: f64,
    /// The surface continued, with its domain, once a height was asked for.
    made: Option<(Surface, Extent2d)>,
    sweep: Option<Sweep>,
}

/// The part of a cylinder's turn that it surely covers once continued ([`Continued::misses`]).
struct Sweep {
    origin: Point3,
    x: Vec3,
    y: Vec3,
    /// Its middle and its half, radians.
    middle: f64,
    half: f64,
}

/// A full turn, radians.
const TURN: f64 = 2.0 * std::f64::consts::PI;

impl Sweep {
    /// `None` for a surface that is no cylinder, or whose form does not prove that it is one.
    ///
    /// The continuation turns a cylinder on past either side by `reach` along its circle, and by no
    /// more than a quarter of the turn it leaves open ([`Surface::extended_sides`]). Half of that is
    /// taken here, far from how exactly the continuation meets its distance.
    fn of(k: &Kernel, surface: &Surface, reach: f64) -> Result<Option<Self>> {
        let Some(AnalyticSupport::Cylinder { placement, radius }) = AnalyticSupport::of(surface)
        else {
            return Ok(None);
        };
        if !AnalyticSupport::label_stands(k, surface)? {
            return Ok(None);
        }
        let box_side = surface.step_uv_domain().u_interval();
        let covered = box_side.length().to_radians();
        let past = (reach / radius.abs()).min(0.25 * (TURN - covered)).max(0.0);
        Ok(Some(Self {
            origin: placement.origin(),
            x: placement.x_axis(),
            y: placement.y_axis(),
            middle: box_side.evaluate(MIDDLE).to_radians(),
            half: 0.5 * covered + 0.5 * past,
        }))
    }

    /// Whether the cylinder's ruling nearest `p` is one it covers.
    fn faces(&self, p: Point3) -> bool {
        let d = p - self.origin;
        let off = det::atan2(d.dot(self.y), d.dot(self.x)) - self.middle;
        (off - TURN * (off / TURN).round()).abs() <= self.half
    }
}

impl Continued {
    /// The surface of face `id`, to be continued as far as `points` need.
    ///
    /// # Errors
    /// Those of [`face_surface_heights`] but the continuation's and the solves'.
    pub(super) fn over(k: &Kernel, brep: &Brep, id: FaceId, points: &[Point3]) -> Result<Self> {
        let stored = face::surface(brep, id)?
            .ok_or_else(|| {
                SolidError::query(
                    "query::face_surface_heights",
                    QueryFailure::FaceWithoutSurface,
                )
            })?
            .clone_for_evaluation()?;
        if let Some(AnalyticSupport::Plane { placement, .. }) = AnalyticSupport::of(&stored) {
            let (origin, normal) = (placement.origin(), placement.z_axis());
            return Ok(Self(Over::Flat { origin, normal }));
        }
        let reach = reach_of(k, &stored, points)?;
        let sweep = Sweep::of(k, &stored, reach)?;
        let tolerance = face::tolerance(brep, id)?;
        Ok(Self(Over::Curved(Box::new(Curved {
            stored,
            reach,
            tolerance,
            made: None,
            sweep,
        }))))
    }

    /// Whether a height over it takes a solve: it is no plane.
    pub(super) fn is_curved(&self) -> bool {
        matches!(self.0, Over::Curved(_))
    }

    /// Whether it is a cylinder, which [`Continued::misses`] answers for.
    pub(super) fn is_cylinder(&self) -> bool {
        matches!(&self.0, Over::Curved(c) if c.sweep.is_some())
    }

    /// Whether it is the same surface whatever points it is continued for.
    pub(super) fn is_whole(&self) -> bool {
        match &self.0 {
            Over::Flat { .. } => true,
            Over::Curved(c) => AnalyticSupport::of(&c.stored).is_none(),
        }
    }

    /// Whether `p`, one of the points it is continued for, is known without a solve to be higher
    /// over it than `tolerance`; `false` says nothing.
    ///
    /// Known of a cylinder only, and of a point that faces a ruling the continued cylinder covers
    /// ([`Sweep`]). It covers the point's place along the axis too ([`untrimmed`]), so the nearest
    /// point is the one square below, and the height is the distance to the whole cylinder, which
    /// has a closed form. Twice the tolerance is asked for, so that the solve's rounding does not
    /// decide otherwise.
    pub(super) fn misses(&self, p: Point3, tolerance: f64) -> bool {
        let Over::Curved(c) = &self.0 else {
            return false;
        };
        match (c.stored.kind(), &c.sweep) {
            (SurfaceKind::Cone(cylinder), Some(sweep)) => {
                cylinder.misses_by(p, 2.0 * tolerance) && sweep.faces(p)
            }
            _ => false,
        }
    }

    /// The height of `p`, one of the points it is continued for; `None` where the solve finds no
    /// nearest point.
    ///
    /// # Errors
    /// Those of the continuation and of the solve.
    pub(super) fn height(&mut self, k: &Kernel, p: Point3) -> Result<Option<SurfaceHeight>> {
        let c = match &mut self.0 {
            Over::Flat { origin, normal } => {
                let (height, normal) = ((p - *origin).dot(*normal).abs(), *normal);
                return Ok(Some(SurfaceHeight { height, normal }));
            }
            Over::Curved(c) => c,
        };
        if c.made.is_none() {
            let surface = continued_by(k, c.stored.clone_for_evaluation()?, c.reach)?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            c.made = Some((surface, domain));
        }
        let Some((surface, domain)) = &c.made else {
            return Ok(None);
        };
        #[cfg(test)]
        counted::add();
        let nearest = nearest_on(k, surface, domain, c.tolerance, p)?;
        Ok(nearest.map(|(foot, normal)| SurfaceHeight {
            height: (p - foot.point).dot(normal).abs(),
            normal,
        }))
    }
}

/// The solves [`Continued::height`] made on this thread, for the tests that count them.
#[cfg(test)]
pub(super) mod counted {
    use std::cell::Cell;

    thread_local! {
        static SOLVES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn add() {
        SOLVES.with(|c| c.set(c.get() + 1));
    }

    /// The solves since the last ask.
    pub(in crate::query) fn take() -> usize {
        SOLVES.with(|c| c.replace(0))
    }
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
}
