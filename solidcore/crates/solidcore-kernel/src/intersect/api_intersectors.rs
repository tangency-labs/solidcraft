//! `SM_API` intersectors: curve/curve, surface/surface, face/face and B-rep/B-rep
//! intersections and the section of a B-rep by a plane.
//!
//! Upstream: `source/SM_API/src/SmApiIntersectors.cpp`, `source/SM_API/inc/SmApiIntersectors.h`.
//!
//! | Rust                                                  | Upstream                       |
//! |-------------------------------------------------------|--------------------------------|
//! | [`intersect_curves`], [`CurveIntersections`]          | `SmApiIntersectCurves`         |
//! | [`curve_crossings`]                                   | (not upstream)                 |
//! | [`curve_contacts`], [`CurveContacts`]                 | (not upstream)                 |
//! | `crossings_with_kind` (private)                       | (not upstream)                 |
//! | [`curve_plane_crossings`]                             | (not upstream)                 |
//! | [`curve_plane_section`], [`PlaneSection`]             | (not upstream)                 |
//! | [`intersect_surfaces`]                                | `SmApiIntersectSurfaces`       |
//! | [`intersect_surfaces_within`]                         | (not upstream)                 |
//! | `refuse_points_where_a_plane_crosses` (private)       | (not upstream)                 |
//! | [`intersect_faces`], [`FaceBodies`], [`Intersections`] | `SmApiIntersectFaces`         |
//! | [`intersect_faces_read_only`]                         | (not upstream)                 |
//! | [`intersect_breps`], [`BrepOperands`]                 | `SmApiIntersectBreps`          |
//! | [`intersect_curve_surface`], [`CurveHits`]            | `SmApiIntersectCurveSurface`   |
//! | [`intersect_curve_face`]                              | `SmApiIntersectCurveFace`      |
//! | [`intersect_curve_brep`]                              | `SmApiIntersectCurveBrep`      |
//! | `append_curve_surface_hits` (private)                 | `sm_AppendCurveSurfaceHits`    |
//! | `has_own_curve_with_ends` (private)                   | `sm_HasOwnCurveWithEnds`       |
//! | [`intersect_brep_with_plane`]                         | `SmApiIntersectBrepWithPlane`  |
//!
//! Deviations: `SmApiGetOrCreateContext()` (and an object's `GetContext()`) is the
//! caller's [`Kernel`]. Objects are references, so upstream's `SM_ERR_INVALID_INPUT`
//! for a null object or output array has no counterpart; a pointer equality of the
//! two operands (`pCurve1 == pCurve2`, `pBrep1 == pBrep2`) is the operands' identity
//! ([`core::ptr::eq`], or [`BrepOperands::Same`] / [`FaceBodies::One`]). The results are
//! returned: upstream appends to (`SmApiIntersectCurves`,
//! `SmApiIntersectBrepWithPlane`) or fills the caller's arrays, which the caller does
//! with them. [`intersect_breps`] returns its outputs with the status, so the partial
//! outputs of a failed call are kept as upstream leaves them in the caller's arrays
//! (`SmApiIntersectFaces` deletes its own); [`intersect_surfaces`] likewise returns the
//! curves a failed `GlobalSurfaceIntersect` left in the caller's array with its status
//! ([`Surface::global_surface_intersect_with_partial`]). A failed
//! `EvaluatePoint` of an intersection point (status ignored upstream, which then adds
//! the previous point again) repeats the previous point here too, and
//! [`crate::math::Vec3::UNDEF`] before the first. The curve/surface, curve/face and
//! curve/B-rep calls return fresh [`CurveHits`] only on success: upstream appends to the
//! caller's arrays and on a failure removes what it appended (`sm_RestoreCurveSurfaceHits`),
//! so its "own" entries (`lFirstOwnCurve`, `lFirstOwnPoint`) are all of [`CurveHits`] here.
//! Their solve's solutions name the curve and the surface, whose surface domain is read
//! kernel-free (a lazy analytic's NURB-less base answers an empty domain). A face's
//! surface is solved as an evaluation copy (same owner and cache slot) and classified
//! through the B-rep's [`BrepFaceServices`], so it reaches the face's trimmed cache as
//! upstream's does through `GetFace()`; there the curve is a [`CurveFaceObject`] (a free
//! curve with its natural interval). `SM_ASSERT_VALID` and the
//! `SM_DEBUG_CODE` drawing are not ported. Not upstream (tangency-labs/solidcraft#17720):
//! [`intersect_surfaces`] and [`intersect_surfaces_within`] refuse a result of touching
//! points only, any farther from the surfaces than their default tolerance (and than
//! the caller's tolerance of [`intersect_surfaces_within`], when larger),
//! between a plane and a surface the plane crosses
//! ([`IntersectFailure::PointsWhereAPlaneCrosses`]); upstream returns the points.
//! Not upstream (#15130): [`intersect_faces_read_only`] is [`intersect_faces`] on trial
//! copies of the B-reps (`Brep::clone_for_trial_keeping_definitions`), because the face
//! intersection edits the B-reps it classifies on (their faces' UV trim curves, gap caches
//! and trimmed surface caches, a raised edge tolerance) and a caller that only reads a part,
//! as a weld between two parts does, must find it as it was.

use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{ignored, Failure, Result, SolidError, SM_ERR};
use crate::eval::Frame;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::{
    ObjectKind, SolutionArray, SolutionEnd, SolutionObject, SolutionType,
};
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::SurfaceIntersector;
use crate::kernel::Kernel;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::query::brep::{BrepFaceServices, CurveFaceObject, CurveFaceServices};
use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
use crate::surface::plane::Plane;
use crate::surface::surface::{Surface, SurfaceIntersection, SurfaceKind, TsectCurveType};
use crate::surface::surface_cache::face_context::FaceQueries;
use crate::topology::brep::planar_section::{
    create_planar_section_curves, PlanarSectionOptions, SectionOutputs,
};
use crate::topology::brep_cache::CacheObject;
use crate::topology::face::p3::{face_intersect_breps, FaceBreps, FaceIntersectOptions};
use crate::topology::Brep;
use crate::topology::FaceId;
use crate::EntityRef;

const OP: &str = "intersect::api_intersectors::intersect_brep_with_plane";
const OP_CURVES: &str = "intersect::api_intersectors::intersect_curves";
const OP_CROSSINGS: &str = "intersect::api_intersectors::curve_crossings";
const OP_PLANE_SECTION: &str = "intersect::api_intersectors::curve_plane_section";
const OP_SURFACES: &str = "intersect::api_intersectors::intersect_surfaces";

const OP_BREPS: &str = "intersect::api_intersectors::intersect_breps";
const OP_CURVE_SURFACE: &str = "intersect::api_intersectors::intersect_curve_surface";
const OP_CURVE_FACE: &str = "intersect::api_intersectors::intersect_curve_face";
const OP_CURVE_BREP: &str = "intersect::api_intersectors::intersect_curve_brep";

/// `SmApiIntersectCurves`' fixed tolerance (`dTol`).
pub(crate) const CURVE_TOLERANCE: f64 = 0.001;

/// `SmApiIntersectFaces`' and `SmApiIntersectBreps`' angle tolerance (`dAngTol`, degrees).
const ANGLE_TOLERANCE_DEG: f64 = 20.0;

/// The solution object of the unnamed curve solves here (their solutions name no
/// object).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Unnamed;

impl SolutionObject for Unnamed {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Other
    }
}

/// The outputs of [`intersect_curves`], one entry per solution.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CurveIntersections {
    /// `p3DPoints`: the points on the first curve at [`CurveIntersections::params1`]
    /// (when asked).
    pub points: Option<Vec<Point3>>,
    /// `parametersOnCurve1`: each solution's start parameter on the first curve.
    pub params1: Vec<f64>,
    /// `parametersOnCurve2`: each solution's start parameter on the second curve.
    pub params2: Vec<f64>,
}

/// `SmApiIntersectCurves`: the intersections of `curve1` and `curve2` over their natural
/// intervals within the fixed tolerance `0.001` (`GlobalCurveIntersect`), or the
/// self-intersections of `curve1` when both are the same curve
/// (`GlobalCurveSelfIntersect`). An overlap is reported by its start. With
/// `want_points` the points on `curve1` are evaluated too.
///
/// # Errors
///
/// `SM_ERR` when there is no intersection; those of the curve intersection.
pub fn intersect_curves(
    k: &Kernel,
    curve1: &Curve,
    curve2: &Curve,
    want_points: bool,
) -> Result<CurveIntersections> {
    let ivl1 = curve1.natural_interval();
    let solutions = if core::ptr::eq(curve1, curve2) {
        curve1.global_curve_self_intersect::<Unnamed>(k, &ivl1, CURVE_TOLERANCE, None, None)?
    } else {
        curve1.global_curve_intersect::<Unnamed>(
            k,
            &ivl1,
            curve2,
            &curve2.natural_interval(),
            CURVE_TOLERANCE,
            &crate::curve::curve::p8::CurveIntersectOptions::default(),
        )?
    };

    // If no intersections return error
    if solutions.is_empty() {
        // an empty search on valid curves (rule 7)
        return Err(SolidError::intersect(
            OP_CURVES,
            IntersectFailure::NoIntersection,
        ));
    }

    // Extract info from solution array
    let mut out = CurveIntersections {
        points: want_points.then(Vec::new),
        ..CurveIntersections::default()
    };
    let mut pt = Vec3::UNDEF;
    for sol in solutions.as_slice() {
        let t1 = sol.start.param(0)?;
        out.params1.push(t1);
        out.params2.push(sol.start.param(1)?);
        // get all points on curve1 (3d points on curve2 are the same)
        if let Some(points) = out.points.as_mut() {
            if let Some(p) = ignored(curve1.evaluate_point(k, t1))? {
                pt = p;
            }
            points.push(pt);
        }
    }
    Ok(out)
}

/// Not upstream: where `curve1` over `interval1` and `curve2` over `interval2` cross within
/// `tolerance`, each crossing by its parameter on both curves, in their order along
/// `curve1`; none is an empty list. In space with `along` `None`; with a direction, as seen
/// along it: both curves projected along it onto the plane through the origin square to it
/// (the projection moves the control points and keeps the weights, so each curve keeps its
/// parameters), then intersected (`GlobalCurveIntersect`). An overlap is reported by its
/// start, as [`intersect_curves`] reports it; a crossing found twice (at both ends of a
/// closed curve's seam) once, at its first parameter.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a tolerance not finite and positive, or a direction of
/// no length; those of the projection and the curve intersection.
pub fn curve_crossings(
    k: &Kernel,
    curve1: &Curve,
    interval1: &Extent1d,
    curve2: &Curve,
    interval2: &Extent1d,
    along: Option<Vec3>,
    tolerance: f64,
) -> Result<Vec<(f64, f64)>> {
    Ok(
        crossings_with_kind(k, curve1, interval1, curve2, interval2, along, tolerance)?
            .into_iter()
            .map(|(t1, t2, _)| (t1, t2))
            .collect(),
    )
}

/// Not upstream: where `curve1` over `interval1` and `curve2` over `interval2` meet within
/// `tolerance`, as [`curve_crossings`] finds them, told apart: the points where they meet (a
/// crossing, or a touch the curve intersection places where they are nearest and proves is
/// their only contact there), each by its parameter on both curves, in their order along
/// `curve1`; and the stretches the intersection keeps as ranges (an overlap, or a contact it
/// cannot tell from one), each by its two ends' parameters on both curves. A point at either
/// end of a stretch is the stretch's.
///
/// # Errors
///
/// Those of [`curve_crossings`].
pub fn curve_contacts(
    k: &Kernel,
    curve1: &Curve,
    interval1: &Extent1d,
    curve2: &Curve,
    interval2: &Extent1d,
    tolerance: f64,
) -> Result<CurveContacts> {
    let mut contacts = CurveContacts::default();
    let mut points = Vec::new();
    for (t1, t2, end) in
        crossings_with_kind(k, curve1, interval1, curve2, interval2, None, tolerance)?
    {
        match end {
            None => points.push((t1, t2)),
            Some(end) => contacts.stretches.push([(t1, t2), end]),
        }
    }
    // a point at either end of a stretch is the stretch's (at its start the crossings
    // already merged it)
    let mut ends = Vec::new();
    for &[_, (e1, e2)] in &contacts.stretches {
        ends.push((curve1.evaluate_point(k, e1)?, curve2.evaluate_point(k, e2)?));
    }
    for (t1, t2) in points {
        let (p1, p2) = (curve1.evaluate_point(k, t1)?, curve2.evaluate_point(k, t2)?);
        if !ends
            .iter()
            .any(|(q1, q2)| p1.distance(*q1) <= tolerance && p2.distance(*q2) <= tolerance)
        {
            contacts.points.push((t1, t2));
        }
    }
    Ok(contacts)
}

/// [`curve_contacts`]'s answer: the points where two curves meet and the stretches where they
/// run together, by their parameters on both curves (`(t1, t2)`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct CurveContacts {
    /// The points, in their order along the first curve.
    pub points: Vec<(f64, f64)>,
    /// Each stretch's start and end.
    pub stretches: Vec<[(f64, f64); 2]>,
}

/// A crossing by its parameters on both curves, with the end of its range where it starts one.
type Crossing = (f64, f64, Option<(f64, f64)>);

/// [`curve_crossings`]'s crossings, each with the end of its range where the intersection
/// found it as the start of one (also where a point and a range's start are one place), `None`
/// for a point.
fn crossings_with_kind(
    k: &Kernel,
    curve1: &Curve,
    interval1: &Extent1d,
    curve2: &Curve,
    interval2: &Extent1d,
    along: Option<Vec3>,
    tolerance: f64,
) -> Result<Vec<Crossing>> {
    if !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(SolidError::invalid_input(
            OP_CROSSINGS,
            "the tolerance is not positive",
        ));
    }
    let projected = match along {
        Some(d) => {
            let l = d.length_squared();
            if l.is_nan() || l <= 0.0 {
                return Err(SolidError::invalid_input(
                    OP_CROSSINGS,
                    "the direction has no length",
                ));
            }
            let flat = |c: &Curve| {
                crate::topology::api_projection::plane_projection(k, c, Point3::ZERO, d, d)
            };
            Some((flat(curve1)?, flat(curve2)?))
        }
        None => None,
    };
    let (c1, c2) = match &projected {
        Some((a, b)) => (a, b),
        None => (curve1, curve2),
    };
    let solutions = c1.global_curve_intersect::<Unnamed>(
        k,
        interval1,
        c2,
        interval2,
        tolerance,
        &crate::curve::curve::p8::CurveIntersectOptions::default(),
    )?;
    let mut found = Vec::new();
    for sol in solutions.as_slice() {
        let end = if sol.solution_type == SolutionType::RangeOfValues {
            Some((sol.end.param(0)?, sol.end.param(1)?))
        } else {
            None
        };
        found.push((sol.start.param(0)?, sol.start.param(1)?, end));
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    // a closed curve's seam is met at both its ends: one crossing, at the first. A place met
    // as a point and as a range's start (within the tolerance on both curves) is the range's,
    // whichever sorted first: an overlap's end is not a touch
    let mut out: Vec<Crossing> = Vec::new();
    let mut kept: Vec<(Point3, Point3)> = Vec::new();
    for (t1, t2, end) in found {
        let (p1, p2) = (c1.evaluate_point(k, t1)?, c2.evaluate_point(k, t2)?);
        let seen = kept
            .iter()
            .position(|(q1, q2)| p1.distance(*q1) <= tolerance && p2.distance(*q2) <= tolerance);
        if let Some(first) = seen.and_then(|i| out.get_mut(i)) {
            if first.2.is_none() {
                first.2 = end;
            }
        } else {
            kept.push((p1, p2));
            out.push((t1, t2, end));
        }
    }
    Ok(out)
}

/// `SmApiIntersectSurfaces`: the 3D intersection curves of `surface1` and `surface2`
/// over their natural domains (`GlobalSurfaceIntersect`, both surfaces' edges used to
/// find start points, the default tolerances), with the status. On a failed
/// intersection the curves are those it left in the output array (a special-case
/// intersection's curves appended before its error,
/// [`Surface::global_surface_intersect_with_partial`]), as upstream leaves them in the
/// caller's array.
///
/// # Errors
///
/// In the status: `SM_ERR` when there is no intersection curve;
/// [`IntersectFailure::PointsWhereAPlaneCrosses`] (with no curves) when one surface is a
/// plane, the intersection found only touching points, and the plane provably crosses the
/// other surface (not upstream, which reports the points); those of the surface
/// intersection.
pub fn intersect_surfaces(
    k: &Kernel,
    surface1: &Surface,
    surface2: &Surface,
) -> (Vec<Curve>, Result<()>) {
    intersect_surfaces_within(k, surface1, surface2, None)
}

/// [`intersect_surfaces`] traced to `approx_tol_3d` (`GlobalSurfaceIntersect`'s
/// approximation tolerance; `None`: the intersector's default, a thousandth of the size
/// of the surfaces' domains, which on large surfaces is far coarser than the kernel's
/// tolerances). Not upstream: `SmApiIntersectSurfaces` takes no tolerance.
///
/// # Errors
///
/// In the status: those of [`intersect_surfaces`].
pub fn intersect_surfaces_within(
    k: &Kernel,
    surface1: &Surface,
    surface2: &Surface,
    approx_tol_3d: Option<f64>,
) -> (Vec<Curve>, Result<()>) {
    let domains = surface1
        .natural_uv_domain_with_nurb(k)
        .and_then(|d1| Ok((d1, surface2.natural_uv_domain_with_nurb(k)?)));
    let (domain1, domain2) = match domains {
        Ok(d) => d,
        Err(e) => return (Vec::new(), Err(e)),
    };
    let (result, status) = surface1.global_surface_intersect_with_partial(
        k,
        &domain1,
        surface2,
        &domain2,
        [true, true],
        approx_tol_3d,
        None,
    );
    // check result
    let status = status.and_then(|()| {
        if result.curves_3d.is_empty() {
            Err(SolidError::intersect(
                OP_SURFACES,
                IntersectFailure::NoIntersection,
            ))
        } else {
            Ok(())
        }
    });
    if status.is_ok() {
        let surfaces = [surface1, surface2];
        let domains = [&domain1, &domain2];
        if let Err(e) =
            refuse_points_where_a_plane_crosses(k, surfaces, domains, approx_tol_3d, &result)
        {
            return (Vec::new(), Err(e));
        }
    }
    (result.curves_3d, status)
}

/// The witness grid of [`refuse_points_where_a_plane_crosses`]: the other surface is
/// evaluated at `(i / N, j / N)` of its domain, `0 <= i, j <= N`.
const CROSSING_WITNESS_STEPS: u32 = 16;

/// How far, relative to the size of the points involved, a witness must lie from the
/// plane: far above the rounding of the surface's evaluation and of the signed distance.
const CROSSING_WITNESS_REL: f64 = 1e-9;

/// Not upstream (tangency-labs/solidcraft#17720): refuses a result of touching points
/// only between a plane and a surface the plane crosses.
///
/// With one operand a plane, the signed distance `f(uv) = n . (S(uv) - O)` of the other
/// surface `S` is continuous on its rectangular domain. A point of the grid with `f`
/// above the witness margin and one with `f` below minus it show that the zero set of
/// `f` separates them in the domain, so it holds a continuum, not isolated points. When
/// the other surface's box lies over the plane's domain, every zero is a point of both
/// surfaces, so the intersection has a curve. Touching points are still an answer when
/// each lies within the surfaces' default tolerance of both surfaces (its deviation),
/// as for a crossing curve smaller than that tolerance, or within `approx_tol_3d` when
/// the caller gives a larger one (an answer at the size the caller asked for); a point
/// farther apart than both is the wrong answer, and the result is refused. The grid
/// only finds witnesses: a result with no witness on one side is kept as before, as is
/// one whose tolerances cannot be computed. The default is the same in either order
/// ([`SurfaceIntersector::new`]), so this is a post-condition on any plane pair: a
/// crossing loop between that tolerance and about a hundred times it can still be
/// traced as one touching point.
///
/// # Errors
///
/// [`IntersectFailure::PointsWhereAPlaneCrosses`] when the result is touching points
/// only and the plane crosses the other surface.
fn refuse_points_where_a_plane_crosses(
    k: &Kernel,
    surfaces: [&Surface; 2],
    domains: [&Extent2d; 2],
    approx_tol_3d: Option<f64>,
    result: &SurfaceIntersection,
) -> Result<()> {
    let only_touching = !result.curve_types.is_empty()
        && result
            .curve_types
            .iter()
            .all(|t| *t == TsectCurveType::Touching);
    if !only_touching {
        return Ok(());
    }
    let (plane_at, plane) = match (surfaces[0].kind(), surfaces[1].kind()) {
        (SurfaceKind::Plane(p), _) => (0, p),
        (_, SurfaceKind::Plane(p)) => (1, p),
        _ => return Ok(()),
    };
    let other_at = 1 - plane_at;
    let (Some(&plane_surface), Some(&other), Some(&plane_domain), Some(&other_domain)) = (
        surfaces.get(plane_at),
        surfaces.get(other_at),
        domains.get(plane_at),
        domains.get(other_at),
    ) else {
        return Ok(());
    };
    let (origin, normal, _) = plane.is_planar();

    // every point of the other surface lies over the plane's domain: its box's corners
    // project strictly inside the plane's parameter rectangle (orthogonal axes)
    let Ok(boxes) = other.calculate_bounding_box(k, other_domain, [true, false, false], false)
    else {
        return Ok(());
    };
    let Some(other_box) = boxes.normal_box.filter(Extent3d::is_defined) else {
        return Ok(());
    };
    let corner = |s: f64, t: f64| plane_surface.evaluate_point(k, plane_domain.evaluate(s, t));
    let (Ok(c00), Ok(c10), Ok(c01)) = (corner(0.0, 0.0), corner(1.0, 0.0), corner(0.0, 1.0)) else {
        return Ok(());
    };
    let (du, dv) = (c10 - c00, c01 - c00);
    let (du2, dv2) = (du.dot(du), dv.dot(dv));
    if !(du2 > 0.0 && dv2 > 0.0) {
        return Ok(());
    }
    for corner_at in 0..8u32 {
        let q = other_box.evaluate(
            f64::from(corner_at & 1),
            f64::from((corner_at >> 1) & 1),
            f64::from((corner_at >> 2) & 1),
        );
        let (a, b) = ((q - c00).dot(du) / du2, (q - c00).dot(dv) / dv2);
        // (written so that NaN keeps the result)
        let inside = a > CROSSING_WITNESS_REL
            && a < 1.0 - CROSSING_WITNESS_REL
            && b > CROSSING_WITNESS_REL
            && b < 1.0 - CROSSING_WITNESS_REL;
        if !inside {
            return Ok(());
        }
    }

    // a witness on each side of the plane
    let mut sides = [false, false];
    let n = f64::from(CROSSING_WITNESS_STEPS);
    for i in 0..=CROSSING_WITNESS_STEPS {
        for j in 0..=CROSSING_WITNESS_STEPS {
            let uv = other_domain.evaluate(f64::from(i) / n, f64::from(j) / n);
            let Ok(p) = other.evaluate_point(k, uv) else {
                continue;
            };
            let f = normal.dot(p - origin);
            let margin = CROSSING_WITNESS_REL * (p.length() + origin.length());
            if f > margin {
                sides[0] = true;
            } else if f < -margin {
                sides[1] = true;
            }
        }
    }
    if sides != [true, true] {
        return Ok(());
    }

    // (a tolerance that cannot be computed keeps the result, as the checks above do)
    let Ok(other_first) =
        SurfaceIntersector::new(k, other, other_domain, plane_surface, plane_domain, false)
    else {
        return Ok(());
    };
    let surface_tolerance = other_first.this_approx_tol_3d;
    // a point within the default tolerance of both surfaces is an answer at the
    // surfaces' size (a crossing curve smaller than the tolerance, as at a cone's
    // apex), and one within the caller's tolerance is an answer at the size the caller
    // asked for; only points farther apart than both are refused (a NaN deviation is
    // not within)
    let accepted = match approx_tol_3d {
        Some(t) if t > surface_tolerance => t,
        _ => surface_tolerance,
    };
    let within = result.deviations.len() == result.curve_types.len()
        && result.deviations.iter().all(|d| *d <= accepted);
    if within {
        return Ok(());
    }
    let [s1, s2] = surfaces;
    let [d1, d2] = domains;
    let tolerance = match approx_tol_3d {
        Some(t) => t,
        None => match SurfaceIntersector::new(k, s1, d1, s2, d2, false) {
            Ok(si) => si.this_approx_tol_3d,
            Err(_) => return Ok(()),
        },
    };
    Err(SolidError::intersect(
        OP_SURFACES,
        IntersectFailure::PointsWhereAPlaneCrosses {
            tolerance,
            surface_tolerance,
        },
    ))
}

/// The curves and points of [`intersect_faces`] and [`intersect_breps`].
#[derive(Debug, Clone, Default)]
pub struct Intersections {
    /// The 3D intersection curves.
    pub curves: Vec<Curve>,
    /// The single-point intersections (when asked).
    pub points: Option<Vec<Point3>>,
}

/// The B-reps of the two faces of [`intersect_faces`].
#[derive(Debug)]
pub enum FaceBodies<'a> {
    /// Both faces are of this B-rep.
    One(&'a mut Brep),
    /// The first face's B-rep and the second face's.
    Two(&'a mut Brep, &'a mut Brep),
}

/// `SmApiIntersectFaces`: the 3D curves (and, with `want_points`, the single points)
/// where `face1` meets `face2` (`SmFace::FaceIntersect` at the first face's tolerance
/// and an angle tolerance of 20 degrees). No intersection is a success.
///
/// # Errors
///
/// Those of the face intersection (upstream then deletes the partial outputs).
pub fn intersect_faces(
    k: &Kernel,
    bodies: FaceBodies<'_>,
    face1: FaceId,
    face2: FaceId,
    want_points: bool,
) -> Result<Intersections> {
    let breps = match bodies {
        FaceBodies::One(b) => FaceBreps::One(b),
        FaceBodies::Two(b, other) => FaceBreps::Two(b, other),
    };
    let tol = match &breps {
        FaceBreps::One(b) | FaceBreps::Two(b, _) => crate::topology::face::p2::tolerance(b, face1)?,
    };
    let out = face_intersect_breps(
        k,
        breps,
        face1,
        face2,
        tol,
        ANGLE_TOLERANCE_DEG,
        &FaceIntersectOptions {
            want_points,
            ..FaceIntersectOptions::default()
        },
    )?;
    Ok(Intersections {
        curves: out.curves_3d,
        points: out.points_3d,
    })
}

/// [`intersect_faces`] of `face1` of `brep1` and `face2` of `brep2`, B-reps it only reads:
/// it intersects the faces on trial copies of them
/// (`Brep::clone_for_trial_keeping_definitions`: the same ids, owners and geometry, each
/// face surface with a cache slot of its own), so the UV trim curves, gap caches, trimmed
/// surface caches and tolerances the intersection makes or raises stay on the copies. The
/// same B-rep passed twice ([`core::ptr::eq`]) is one copy ([`FaceBodies::One`]), as
/// [`intersect_faces`] takes it. What the copies share with the B-reps is only caches of
/// values they give alike: the edge curves' memos, the cache slots of nested surfaces (an
/// offset's or a STEP surface's base) and of edge curves' surfaces.
///
/// # Errors
///
/// Those of `Brep::clone_for_trial_keeping_definitions` (a trimmed surface cache in use,
/// geometry nested too deeply); those of [`intersect_faces`] on the copies, as on the
/// B-reps (a face not of its B-rep: `NotFound`).
pub fn intersect_faces_read_only(
    k: &Kernel,
    brep1: &Brep,
    face1: FaceId,
    brep2: &Brep,
    face2: FaceId,
    want_points: bool,
) -> Result<Intersections> {
    let mut copy1 = brep1.clone_for_trial_keeping_definitions()?;
    if core::ptr::eq(brep1, brep2) {
        return intersect_faces(k, FaceBodies::One(&mut copy1), face1, face2, want_points);
    }
    let mut copy2 = brep2.clone_for_trial_keeping_definitions()?;
    intersect_faces(
        k,
        FaceBodies::Two(&mut copy1, &mut copy2),
        face1,
        face2,
        want_points,
    )
}

/// The operands of [`intersect_breps`].
#[derive(Debug)]
pub enum BrepOperands<'a> {
    /// One B-rep intersected with itself (`pBrep1 == pBrep2`).
    Same(&'a mut Brep),
    /// Two B-reps.
    Two(&'a mut Brep, &'a mut Brep),
}

/// `SmApiIntersectBreps`: the 3D curves (and, with `want_points`, the singular
/// points) where the faces of the two B-reps meet (`SmBrep::BrepIntersect` at the first
/// B-rep's tolerance and an angle tolerance of 20 degrees), with the status. On a failed
/// face pair the outputs are those the earlier pairs left, as upstream leaves them in
/// the caller's arrays.
///
/// # Errors
///
/// In the status: `SM_ERR` when there is neither a curve nor (asked for) a point; those
/// of the B-rep intersection.
pub fn intersect_breps(
    k: &Kernel,
    breps: BrepOperands<'_>,
    want_points: bool,
) -> (Intersections, Result<()>) {
    let (curves, points, status) = match breps {
        BrepOperands::Same(b) => {
            let tol = b.tolerance();
            crate::topology::brep::p1::brep_intersect_self_with_partial(
                k,
                b,
                tol,
                ANGLE_TOLERANCE_DEG,
                want_points,
            )
        }
        BrepOperands::Two(b, other) => {
            let tol = b.tolerance();
            crate::topology::brep::p1::brep_intersect_mut_with_partial(
                k,
                b,
                other,
                tol,
                ANGLE_TOLERANCE_DEG,
                want_points,
            )
        }
    };
    // check result
    let status = status.and_then(|()| {
        if curves.is_empty() && points.as_ref().is_none_or(Vec::is_empty) {
            Err(SolidError::intersect(
                OP_BREPS,
                IntersectFailure::NoIntersection,
            ))
        } else {
            Ok(())
        }
    });
    (Intersections { curves, points }, status)
}

/// The solution objects of the curve/surface solve of [`intersect_curve_surface`],
/// [`intersect_curve_face`] and [`intersect_curve_brep`]: upstream's solutions name the
/// curve and the surface (`GlobalCurveIntersect`), whose natural interval and domain the
/// solver reads back (`SmSolution::GetParameterInterval`). Compares by identity, like a
/// pointer.
#[derive(Clone, Copy)]
enum Operand<'a> {
    Curve(&'a Curve),
    Surface(&'a Surface),
}

impl PartialEq for Operand<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Curve(a), Self::Curve(b)) => core::ptr::eq(*a, *b),
            (Self::Surface(a), Self::Surface(b)) => core::ptr::eq(*a, *b),
            _ => false,
        }
    }
}

impl SolutionObject for Operand<'_> {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve(_) => ObjectKind::Curve,
            Self::Surface(_) => ObjectKind::Surface,
        }
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        match self {
            Self::Curve(c) => Some(c.natural_interval()),
            Self::Surface(_) => None,
        }
    }

    fn natural_uv_domain(&self) -> Option<Extent2d> {
        match self {
            Self::Curve(_) => None,
            // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
            Self::Surface(s) => Some(s.natural_uv_domain_if_built()),
        }
    }
}

/// The curves and points of [`intersect_curve_surface`], [`intersect_curve_face`] and
/// [`intersect_curve_brep`].
#[derive(Debug, Clone, Default)]
pub struct CurveHits {
    /// The overlaps: copies of the curve trimmed to each range where it lies on the
    /// surface.
    pub curves: Vec<Curve>,
    /// The points where the curve meets the surface.
    pub points: Vec<Point3>,
}

/// One solution of the curve/surface solve: whether it is a range
/// (`SM_ST_RANGE_OF_VALUES`), its start and its end (`[curve t, surface u, surface v]`).
type CurveSurfaceSolution = (bool, SolutionEnd, SolutionEnd);

/// Isolated intersections of `curve` over `interval` with the infinite plane of `frame`:
/// the points of [`curve_plane_section`], none for a curve lying in the plane.
///
/// # Errors
/// Those of [`curve_plane_section`].
pub fn curve_plane_crossings(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    frame: &Frame,
) -> Result<Vec<Point2>> {
    Ok(match curve_plane_section(k, curve, interval, frame)? {
        PlaneSection::InPlane => Vec::new(),
        PlaneSection::Meets { points, .. } => points,
    })
}

/// The curve parameters, in curve order, at which `curve` over `interval` meets the plane
/// through `point` square to `normal`: its isolated crossings and the ends of the parts of
/// it that lie in the plane, from the same solve as [`curve_plane_section`] (the kernel's
/// curve/surface solve at the model's zone tolerance). A closed curve's seam is returned
/// once at each end of `interval` it is met at.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a nonfinite or reversed interval, or a nonfinite point
/// or a zero normal; those of the plane constructor and intersection solve.
pub fn curve_plane_parameters(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    point: Point3,
    normal: Vec3,
) -> Result<Vec<f64>> {
    let found = curve_plane_contacts(k, curve, interval, point, normal)?;
    let mut parameters = found.points;
    parameters.extend(found.stretches.into_iter().flatten());
    parameters.sort_by(f64::total_cmp);
    parameters.dedup_by(|a, b| (*a - *b).abs() <= EFF_ZERO);
    Ok(parameters)
}

/// [`curve_plane_contacts`]'s answer, by the curve's parameters, each in curve order.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PlaneContacts {
    /// The isolated crossings and touches.
    pub points: Vec<f64>,
    /// The start and end of each part of the curve that lies in the plane.
    pub stretches: Vec<[f64; 2]>,
}

/// [`curve_plane_parameters`] with the isolated crossings and the parts in the plane apart: from
/// the parameters alone a whole circle in the plane looks like two points at its seam.
///
/// # Errors
/// As [`curve_plane_parameters`].
pub fn curve_plane_contacts(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    point: Point3,
    normal: Vec3,
) -> Result<PlaneContacts> {
    if !interval.min().is_finite()
        || !interval.max().is_finite()
        || interval.min() > interval.max()
        || ![point.x, point.y, point.z].iter().all(|x| x.is_finite())
    {
        return Err(SolidError::invalid_input(
            OP_PLANE_SECTION,
            "the interval or plane point is invalid",
        ));
    }
    let normal = normal.unitize()?;
    let placement = Axis2Placement::from_plane(normal, -normal.dot(point));
    let surface = Surface::from(Plane::create_canonical(&placement)?);
    let tolerance = zone_tol3d(k, USE_DEFAULT);
    let solutions = surface.global_curve_intersect(
        k,
        [Operand::Curve(curve), Operand::Surface(&surface)],
        &surface.natural_uv_domain_with_nurb(k)?,
        curve,
        interval,
        tolerance,
    )?;
    let mut found = PlaneContacts::default();
    for solution in solutions.as_slice() {
        match solution.solution_type {
            SolutionType::SingleValue => found.points.push(solution.start.param(0)?),
            SolutionType::RangeOfValues => {
                let (a, b) = (solution.start.param(0)?, solution.end.param(0)?);
                found.stretches.push([a.min(b), a.max(b)]);
            }
            _ => {}
        }
    }
    found.points.sort_by(f64::total_cmp);
    found.points.dedup_by(|a, b| (*a - *b).abs() <= EFF_ZERO);
    found.stretches.sort_by(|[a, _], [b, _]| a.total_cmp(b));
    Ok(found)
}

/// Where a curve meets a plane ([`curve_plane_section`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneSection {
    /// The curve lies in the plane over the whole interval.
    InPlane,
    /// The curve meets the plane at isolated points and over parts of its interval, or
    /// misses it.
    Meets {
        /// The isolated intersections, in curve order and in the frame's local
        /// coordinates. A point at the end of a range of `in_plane` is not among them.
        points: Vec<Point2>,
        /// The curve parameter ranges over which the curve lies in the plane, in curve
        /// order. Together they never cover the whole interval.
        in_plane: Vec<Extent1d>,
    },
}

/// Where `curve` over `interval` meets the infinite plane of `frame`: the kernel's
/// curve/surface solve at the model's zone tolerance. Its range solutions are the parts of
/// the curve lying in the plane, and the curve lies in the plane when they cover the whole
/// interval end to end, at the kernel's parameter tolerance (`EFF_ZERO`). Its point
/// solutions are the isolated intersections, including contacts at either interval
/// endpoint; a closed curve's seam is returned once. Points are evaluated on the curve's
/// definition, never on display segments.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a nonfinite or reversed interval, or a frame that is
/// not finite and orthonormal; those of the plane constructor and intersection solve.
pub fn curve_plane_section(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    frame: &Frame,
) -> Result<PlaneSection> {
    if !interval.min().is_finite()
        || !interval.max().is_finite()
        || interval.min() > interval.max()
        || !frame.origin.iter().all(|x| x.is_finite())
        || crate::eval::check::frame(frame).is_err()
    {
        return Err(SolidError::invalid_input(
            OP_PLANE_SECTION,
            "the interval or plane frame is invalid",
        ));
    }
    let p3 = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    let (origin, x, y) = (p3(frame.origin), p3(frame.x_axis), p3(frame.y_axis));
    let placement = Axis2Placement::from_stored(origin, x, y);
    let surface = Surface::from(Plane::create_canonical(&placement)?);
    let tolerance = zone_tol3d(k, USE_DEFAULT);
    let solutions = surface.global_curve_intersect(
        k,
        [Operand::Curve(curve), Operand::Surface(&surface)],
        &surface.natural_uv_domain_with_nurb(k)?,
        curve,
        interval,
        tolerance,
    )?;
    let mut parameters = Vec::new();
    let mut in_plane = Vec::new();
    for solution in solutions.as_slice() {
        match solution.solution_type {
            SolutionType::SingleValue => parameters.push(solution.start.param(0)?),
            SolutionType::RangeOfValues => {
                let (a, b) = (solution.start.param(0)?, solution.end.param(0)?);
                in_plane.push(Extent1d::from_min_max(a.min(b), a.max(b)));
            }
            _ => {}
        }
    }
    in_plane.sort_by(|a, b| a.min().total_cmp(&b.min()));
    if covers(&in_plane, interval) {
        return Ok(PlaneSection::InPlane);
    }
    parameters.sort_by(f64::total_cmp);
    let mut kept: Vec<Point3> = Vec::new();
    let mut points = Vec::new();
    for parameter in parameters {
        let point = curve.evaluate_point(k, parameter)?;
        if !kept.iter().any(|p| point.distance(*p) <= tolerance) {
            kept.push(point);
            let relative = point - origin;
            points.push(Point2::new(relative.dot(x), relative.dot(y)));
        }
    }
    Ok(PlaneSection::Meets { points, in_plane })
}

/// Whether the parameter ranges `ranges` (sorted by their starts) cover `interval` end to
/// end: the first starts at the interval's start, each next one starts where the ones
/// before it reach, and they reach the interval's end, each at the kernel's parameter
/// tolerance (`EFF_ZERO`). No ranges cover nothing. Each test accepts, so a range with a
/// NaN end covers nothing.
fn covers(ranges: &[Extent1d], interval: &Extent1d) -> bool {
    let mut reach = interval.min();
    for range in ranges {
        let starts_within_reach = range.min() <= reach
            || matches!(
                range.classify_point(reach, EFF_ZERO),
                ExtentPointType::Start
                    | ExtentPointType::Inside
                    | ExtentPointType::End
                    | ExtentPointType::Both
            );
        if !starts_within_reach {
            return false;
        }
        reach = reach.max(range.max());
    }
    !ranges.is_empty()
        && (reach >= interval.max()
            || matches!(
                interval.classify_point(reach, EFF_ZERO),
                ExtentPointType::End | ExtentPointType::Both
            ))
}

/// The solutions `sm_AppendCurveSurfaceHits` walks: `pSurface->GlobalCurveIntersect` of
/// `curve` over its natural interval and `surface` over `uv_domain`, within the fixed
/// tolerance `0.001`.
fn curve_surface_solutions(
    k: &Kernel,
    curve: &Curve,
    surface: &Surface,
    uv_domain: &Extent2d,
) -> Result<Vec<CurveSurfaceSolution>> {
    let solutions = surface.global_curve_intersect(
        k,
        [Operand::Curve(curve), Operand::Surface(surface)],
        uv_domain,
        curve,
        &curve.natural_interval(),
        CURVE_TOLERANCE,
    )?;
    Ok(solution_list(&solutions))
}

/// [`curve_surface_solutions`] of face `f`'s surface (`surface`, an evaluation copy of
/// it) over the face's UV domain within `tolerance` (upstream's: `0.001`), through the
/// B-rep's face services: the surface reaches
/// its face's trimmed cache (`smsurf_GetSurfaceCache`) as upstream's does through
/// `GetFace()`.
fn curve_face_solutions(
    k: &Kernel,
    curve: &Curve,
    services: &BrepFaceServices<'_>,
    f: FaceId,
    surface: &Surface,
    uv_domain: &Extent2d,
    tolerance: f64,
) -> Result<Vec<CurveSurfaceSolution>> {
    let interval = curve.natural_interval();
    let solutions = surface.global_curve_intersect_with_context(
        k,
        [
            Some(CurveFaceObject::Curve(interval)),
            Some(CurveFaceObject::Brep(CacheObject::Surface(f))),
        ],
        None,
        &mut CurveFaceServices(services),
        uv_domain,
        curve,
        &interval,
        tolerance,
    )?;
    Ok(solution_list(&solutions))
}

/// Each solution's [`CurveSurfaceSolution`].
fn solution_list<O: SolutionObject>(solutions: &SolutionArray<O>) -> Vec<CurveSurfaceSolution> {
    solutions
        .as_slice()
        .iter()
        .map(|sol| {
            (
                sol.solution_type == SolutionType::RangeOfValues,
                sol.start,
                sol.end,
            )
        })
        .collect()
}

/// `sm_HasOwnCurveWithEnds`: whether one of `curves` (this call's own overlaps) starts
/// and ends within `tol` of `start` and `end`, either way round.
fn has_own_curve_with_ends(
    k: &Kernel,
    curves: &[Curve],
    start: Point3,
    end: Point3,
    tol: f64,
) -> Result<bool> {
    for curve in curves {
        let ivl = curve.natural_interval();
        let curve_start = curve.evaluate_point(k, ivl.min())?;
        let curve_end = curve.evaluate_point(k, ivl.max())?;
        if (curve_start.distance(start) <= tol && curve_end.distance(end) <= tol)
            || (curve_start.distance(end) <= tol && curve_end.distance(start) <= tol)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `sm_AppendCurveSurfaceHits` after the solve: appends to `hits` the overlaps (a copy of
/// `curve` trimmed to each range) and the points (`curve` at each point solution) of
/// `solutions`. With `face` (its B-rep's face services and the face), a solution whose
/// surface UV (a range's UV midpoint) the face classifies outside (`SM_PC_UNKNOWN`) is
/// dropped. With `skip_duplicates`, a point
/// within `0.001` of one already in `hits`, or a range whose ends match those of an
/// overlap already in `hits`, is skipped.
fn append_curve_surface_hits(
    k: &Kernel,
    curve: &Curve,
    solutions: &[CurveSurfaceSolution],
    face: Option<(&BrepFaceServices<'_>, FaceId)>,
    skip_duplicates: bool,
    hits: &mut CurveHits,
) -> Result<()> {
    let tol = CURVE_TOLERANCE;
    for &(range, start, end) in solutions {
        if let Some((services, f)) = face {
            let mut uv = Point2::new(start.param(1)?, start.param(2)?);
            if range {
                uv = Point2::new(
                    0.5 * (start.param(1)? + end.param(1)?),
                    0.5 * (start.param(2)? + end.param(2)?),
                );
            }
            // pFace->PointClassify(sUV, SmTol::GetZoneTol3d(pFace), FALSE, TRUE, sPC) of a
            // default SmPointClassification (the zone tolerance argument is not used:
            // the classification's own tolerance is the default one)
            let (class, _) = services.face_point_classify(
                k,
                CacheObject::Face(f),
                uv,
                zone_tol3d(k, USE_DEFAULT),
            )?;
            if class == PointClassType::Unknown.code() {
                continue;
            }
        }

        if range {
            if skip_duplicates {
                let range_start = curve.evaluate_point(k, start.param(0)?)?;
                let range_end = curve.evaluate_point(k, end.param(0)?)?;
                if has_own_curve_with_ends(k, &hits.curves, range_start, range_end, tol)? {
                    continue;
                }
            }

            let mut trimmed = curve.copy(k)?;
            let mut ivl = Extent1d::from_min_max(start.param(0)?, end.param(0)?);
            trimmed.trim(k, &mut ivl, TrimMode::Notify)?;
            hits.curves.push(trimmed);
            continue;
        }

        let pt = curve.evaluate_point(k, start.param(0)?)?;
        let duplicate = skip_duplicates && hits.points.iter().any(|p| p.distance(pt) <= tol);
        if !duplicate {
            hits.points.push(pt);
        }
    }
    Ok(())
}

/// `SM_ERR` when a call found neither an overlap nor a point.
fn found(hits: CurveHits, op: &'static str) -> Result<CurveHits> {
    if hits.points.is_empty() && hits.curves.is_empty() {
        return Err(SolidError::intersect(op, IntersectFailure::NoIntersection));
    }
    Ok(hits)
}

/// `SmApiIntersectCurveSurface`: where `curve` (over its natural interval) meets
/// `surface` (over its natural domain) within the fixed tolerance `0.001`
/// (`GlobalCurveIntersect`): the overlaps as copies of the curve trimmed to them, and the
/// points.
///
/// # Errors
///
/// `SM_ERR` when there is neither an overlap nor a point; those of the solve, of the
/// copies and trims and of the evaluations.
pub fn intersect_curve_surface(k: &Kernel, curve: &Curve, surface: &Surface) -> Result<CurveHits> {
    let solutions =
        curve_surface_solutions(k, curve, surface, &surface.natural_uv_domain_with_nurb(k)?)?;
    let mut hits = CurveHits::default();
    append_curve_surface_hits(k, curve, &solutions, None, false, &mut hits)?;
    found(hits, OP_CURVE_SURFACE)
}

/// `SmApiIntersectCurveFace`: [`intersect_curve_surface`] with the surface of face `f`
/// of `b` over the face's UV domain, keeping only the hits the face classifies inside or
/// on its boundary (an overlap by its UV midpoint; overlaps are not clipped to the face).
///
/// # Errors
///
/// `SM_ERR` for a face without surface or when there is neither an overlap nor a point;
/// those of the solve, of the face classification, of the copies and trims and of the
/// evaluations.
pub fn intersect_curve_face(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
) -> Result<CurveHits> {
    intersect_curve_face_within(k, curve, b, f, CURVE_TOLERANCE)
}

/// (Not upstream) [`intersect_curve_face`] with the solve within `tolerance` instead of
/// the fixed `0.001`.
///
/// # Errors
///
/// Those of [`intersect_curve_face`].
pub(crate) fn intersect_curve_face_within(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    tolerance: f64,
) -> Result<CurveHits> {
    intersect_curve_face_on(k, curve, &BrepFaceServices::new(b), f, tolerance)
}

/// (Not upstream) [`intersect_curve_face_within`] on the B-rep `services` holds: the face's
/// trimmed cache is the one `services` keeps, made there when it is not, for the next solve of
/// the same B-rep.
///
/// # Errors
///
/// Those of [`intersect_curve_face`].
pub(crate) fn intersect_curve_face_on(
    k: &Kernel,
    curve: &Curve,
    services: &BrepFaceServices<'_>,
    f: FaceId,
    tolerance: f64,
) -> Result<CurveHits> {
    let (surface, uv_domain) = services.with_brep(|b| {
        // (an evaluation copy of the face's surface: same owner and cache slot)
        let surface = crate::topology::face::p2::surface(b, f)?
            .ok_or_else(|| {
                // the caller's face (rule 9), keeping upstream's SM_ERR
                Failure::new(OP_CURVE_FACE, IntersectFailure::FaceWithoutSurface)
                    .with_status(SM_ERR)
                    .into_error()
            })?
            .clone_for_evaluation()?;
        Ok((surface, crate::topology::face::p2::uv_domain(b, f)?))
    })?;
    let solutions = curve_face_solutions(k, curve, services, f, &surface, &uv_domain, tolerance)?;
    let mut hits = CurveHits::default();
    append_curve_surface_hits(k, curve, &solutions, Some((services, f)), false, &mut hits)?;
    found(hits, OP_CURVE_FACE)
}

/// Where a curve meets a face, and how the face classifies the meeting ([`curve_face_contacts`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Contact {
    /// Inside the face, off its boundary.
    Inside,
    /// On an edge of the face's boundary.
    Edge(crate::topology::EdgeId),
    /// On a vertex of the face's boundary.
    Vertex(crate::topology::VertexId),
    /// On the boundary, the face's classification naming no edge or vertex.
    Boundary,
}

/// One meeting of a curve with a face ([`curve_face_contacts`]): the curve's parameters where
/// it starts and ends (equal for a point), and where it lies against the face (a range by its
/// UV middle).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceContact {
    /// The curve's parameters, `[start, end]`.
    pub t: [f64; 2],
    /// Where it lies against the face.
    pub contact: Contact,
}

/// (Not upstream) [`intersect_curve_face_within`]'s solutions, each with the face's own
/// classification of it: inside the face, or on its boundary at an edge or a vertex. A point is
/// classified at its (u, v) ([`BrepFaceServices::face_point_classify`] at the default zone
/// tolerance, as the hits are kept). A range where the curve lies on the face's surface is cut
/// where the curve meets an edge of the face (crossing a trim, or starting or ending along one),
/// and each piece is classified at its middle point dropped to the face
/// ([`point_3d_classify_at`]): a range can cross a hole or a trim between its ends, so no one
/// point of it speaks for all of it. A solution or piece the face classifies outside is dropped,
/// as there. Every one is kept, so a caller tells a curve that crosses a face's inside from one
/// that only meets its rim, which the hits' points alone do not say. In order along the curve.
///
/// # Errors
///
/// `SM_ERR` for a face without surface; those of the solve, the face classification and the
/// curve crossings with the face's edges. No solution is an empty list, not an error.
pub fn curve_face_contacts(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    tolerance: f64,
) -> Result<Vec<FaceContact>> {
    let surface = crate::topology::face::p2::surface(b, f)?
        .ok_or_else(|| {
            Failure::new(OP_CURVE_FACE, IntersectFailure::FaceWithoutSurface)
                .with_status(SM_ERR)
                .into_error()
        })?
        .clone_for_evaluation()?;
    let uv_domain = crate::topology::face::p2::uv_domain(b, f)?;
    let mut out = Vec::new();
    let mut ranges = Vec::new();
    {
        let services = BrepFaceServices::new(b);
        let solutions =
            curve_face_solutions(k, curve, &services, f, &surface, &uv_domain, tolerance)?;
        for (range, start, end) in solutions {
            let t0 = start.param(0)?;
            if range {
                let t1 = end.param(0)?;
                ranges.push([t0.min(t1), t0.max(t1)]);
                continue;
            }
            let uv = Point2::new(start.param(1)?, start.param(2)?);
            let (class, object) = services.face_point_classify(
                k,
                CacheObject::Face(f),
                uv,
                zone_tol3d(k, USE_DEFAULT),
            )?;
            let contact = if class == PointClassType::Face.code() {
                Contact::Inside
            } else if class == PointClassType::Edge.code() {
                match object {
                    Some(CacheObject::Edge(e) | CacheObject::Curve(e)) => Contact::Edge(e),
                    _ => Contact::Boundary,
                }
            } else if class == PointClassType::Vertex.code() {
                match object {
                    Some(CacheObject::Vertex(v)) => Contact::Vertex(v),
                    _ => Contact::Boundary,
                }
            } else {
                continue;
            };
            out.push(FaceContact {
                t: [t0, t0],
                contact,
            });
        }
    }
    for range in ranges {
        range_contacts(k, curve, b, f, range, tolerance, &mut out)?;
    }
    out.sort_by(|x, y| x.t[0].total_cmp(&y.t[0]));
    Ok(out)
}

/// [`curve_face_contacts`] of a range `[t0, t1]` where `curve` lies on face `f`'s surface: the
/// range cut at every parameter where the curve meets an edge of the face within `tolerance`
/// ([`curve_contacts`]: a crossing, or either end of a stretch along the edge), each piece
/// classified at its middle point ([`point_3d_classify_at`]) and pushed onto `out`, a piece
/// outside the face left out.
fn range_contacts(
    k: &Kernel,
    curve: &Curve,
    b: &mut Brep,
    f: FaceId,
    [t0, t1]: [f64; 2],
    tolerance: f64,
    out: &mut Vec<FaceContact>,
) -> Result<()> {
    let mut cuts = vec![t0, t1];
    if t1 > t0 {
        let along = Extent1d::from_min_max(t0, t1);
        let mut seen = Vec::new();
        for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            let Some(edge_curve) = crate::topology::edge::curve(b, e)? else {
                continue;
            };
            let edge_curve = edge_curve.copy(k)?;
            let interval = crate::topology::edge::interval(b, e)?;
            let met = curve_contacts(k, curve, &along, &edge_curve, &interval, tolerance)?;
            cuts.extend(met.points.iter().map(|&(t, _)| t));
            for [(a, _), (z, _)] in met.stretches {
                cuts.push(a);
                cuts.push(z);
            }
        }
        cuts.retain(|t| (t0..=t1).contains(t));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
    }
    // a range of no length is one point, asked as itself
    let pieces: Vec<[f64; 2]> = if t1 > t0 {
        cuts.windows(2)
            .filter_map(|w| match w {
                [a, z] if z > a => Some([*a, *z]),
                _ => None,
            })
            .collect()
    } else {
        vec![[t0, t0]]
    };
    for [a, z] in pieces {
        let p = curve.evaluate_point(k, 0.5 * (a + z))?;
        let mut pc = PointClassification::new(zone_tol3d(k, USE_DEFAULT));
        let at = point_3d_classify_at(
            k,
            b,
            f,
            p,
            tolerance,
            true,
            &mut pc,
            Point3dClassifyOptions::default(),
        )?;
        if at.is_none() {
            continue;
        }
        let contact = match (pc.point_class(), pc.object()) {
            (PointClassType::Face, _) => Contact::Inside,
            (PointClassType::Edge, Some(EntityRef::Edge(e))) => Contact::Edge(e),
            (PointClassType::Vertex, Some(EntityRef::Vertex(v))) => Contact::Vertex(v),
            (PointClassType::Edge | PointClassType::Vertex, _) => Contact::Boundary,
            _ => continue,
        };
        out.push(FaceContact { t: [a, z], contact });
    }
    Ok(())
}

/// `SmApiIntersectCurveBrep`: [`intersect_curve_face`] over every face of `b` with a
/// surface (`GetFaces` order), each point or overlap reported once: a point within
/// `0.001` of an earlier one, or an overlap whose ends match an earlier one (a curve
/// crossing or lying along a shared edge), is skipped.
///
/// # Errors
///
/// `SM_ERR` when there is neither an overlap nor a point; those of
/// [`intersect_curve_face`] on any face (no partial result is returned).
pub fn intersect_curve_brep(k: &Kernel, curve: &Curve, b: &mut Brep) -> Result<CurveHits> {
    let faces = crate::topology::brep::p1::faces(b, None)?;
    // (one set of face services for the call: each face's cache is kept, as upstream's
    // on its surface)
    let services = BrepFaceServices::new(b);
    let mut hits = CurveHits::default();
    for f in faces {
        // (an evaluation copy of the face's surface: same owner and cache slot)
        let face_surface = services.with_brep(|b| {
            let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
                return Ok(None);
            };
            Ok(Some((
                surface.clone_for_evaluation()?,
                crate::topology::face::p2::uv_domain(b, f)?,
            )))
        })?;
        let Some((surface, uv_domain)) = face_surface else {
            continue;
        };
        let solutions = curve_face_solutions(
            k,
            curve,
            &services,
            f,
            &surface,
            &uv_domain,
            CURVE_TOLERANCE,
        )?;
        append_curve_surface_hits(k, curve, &solutions, Some((&services, f)), true, &mut hits)?;
    }
    found(hits, OP_CURVE_BREP)
}

/// `SmApiIntersectBrepWithPlane`: the section curves of `b` by the infinite plane
/// through `plane_point` with normal `plane_normal` (any length; it is unitized):
/// `SmBrep::CreatePlanarSectionCurves` with the default tolerances, 3D curves only.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] (`SM_ERR_INVALID_INPUT`) for a zero normal; those of
/// [`create_planar_section_curves`].
pub fn intersect_brep_with_plane(
    k: &Kernel,
    b: &mut Brep,
    plane_point: Point3,
    plane_normal: Vec3,
) -> Result<Vec<Curve>> {
    let unit_normal = plane_normal
        .unitize()
        .map_err(|_| SolidError::invalid_input(OP, "zero plane normal"))?;

    // The kernel resets the array it is given, so collect into a local one (the caller
    // appends it, keeping any curves already in its array).
    let section = create_planar_section_curves(
        k,
        b,
        plane_point,
        unit_normal,
        &PlanarSectionOptions {
            outputs: SectionOutputs {
                curves_3d: true,
                ..SectionOutputs::default()
            },
            ..PlanarSectionOptions::default()
        },
    )?;
    Ok(section.curves_3d.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_plane_crossings_include_both_arc_ends_and_respect_the_interval() {
        use std::f64::consts::{PI, TAU};

        let k = Kernel::default();
        let circle = crate::eval::Curve::Circle {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let frame = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 0.0, -1.0],
        };
        let intersect = |range| {
            let made = crate::curve::from_parameters::from_parameters(&k, &circle, range).unwrap();
            curve_plane_crossings(&k, &made.curve, &made.interval, &frame).unwrap()
        };
        // Both directions of the reported semicircle, including the roundoff of radians.
        for range in [[0.0, PI], [PI, TAU], [PI - 1e-15, TAU - 1e-15], [0.0, TAU]] {
            let mut hits = intersect(range);
            hits.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert_eq!(hits.len(), 2, "{range:?}: {hits:?}");
            for (hit, x) in hits.iter().zip([-10.0, 10.0]) {
                assert!((hit.x - x).abs() < 1e-9 && hit.y.abs() < 1e-9, "{hit:?}");
            }
        }
        assert!(intersect([0.1, PI - 0.1]).is_empty());
        let hits = intersect([0.0, PI / 2.0]);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].x - 10.0).abs() < 1e-9);
    }

    #[test]
    fn curve_plane_crossings_find_interior_contacts_but_not_coplanar_ranges() {
        use std::f64::consts::PI;

        let k = Kernel::default();
        let xy = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let circle = crate::eval::Curve::Circle {
            frame: xy.clone(),
            radius: 10.0,
        };
        let made = crate::curve::from_parameters::from_parameters(&k, &circle, [0.0, PI]).unwrap();
        let intersect = |y| {
            curve_plane_crossings(
                &k,
                &made.curve,
                &made.interval,
                &Frame {
                    origin: [0.0, y, 0.0],
                    x_axis: [1.0, 0.0, 0.0],
                    y_axis: [0.0, 0.0, -1.0],
                },
            )
            .unwrap()
        };
        let hits = intersect(6.0);
        assert_eq!(hits.len(), 2, "{hits:?}");
        for (hit, x) in hits.iter().zip([8.0, -8.0]) {
            assert!((hit.x - x).abs() < 1e-7 && hit.y.abs() < 1e-9, "{hit:?}");
        }
        let tangent = intersect(10.0);
        assert_eq!(tangent.len(), 1, "{tangent:?}");
        assert!(tangent[0].x.abs() < 1e-7 && tangent[0].y.abs() < 1e-9);
        assert!(intersect(11.0).is_empty());
        assert!(curve_plane_crossings(&k, &made.curve, &made.interval, &xy)
            .unwrap()
            .is_empty());
    }

    /// A curve lying in the plane lies in it over its whole interval, and over part of
    /// its range too: a line, a circle, an arc, a polyline (one range per segment, end to
    /// end) and a cubic spline, all in Z = 0. Moved 1 off the plane, each misses it.
    #[test]
    fn a_curve_lying_in_a_plane_is_in_it_over_its_whole_interval() {
        use crate::eval::Curve as Record;
        use std::f64::consts::{PI, TAU};

        let k = Kernel::default();
        let at = |z: f64| Frame {
            origin: [0.0, 0.0, z],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let spline = Record::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [0.0, 0.0, 0.0],
                [1.0, 2.0, 0.0],
                [3.0, -1.0, 0.0],
                [4.0, 3.0, 0.0],
                [6.0, 0.0, 0.0],
            ],
        };
        let line = Record::Line {
            start: [0.0, 0.0, 0.0],
            end: [40.0, 3.0, 0.0],
        };
        let curves = [
            (line.clone(), [0.0, 1.0]),
            (line, [0.2, 0.7]),
            (
                Record::Circle {
                    frame: at(0.0),
                    radius: 10.0,
                },
                [0.0, TAU],
            ),
            (
                Record::Circle {
                    frame: at(0.0),
                    radius: 500.0,
                },
                [0.3, PI],
            ),
            (
                Record::Polyline {
                    points: vec![[0.0, 0.0, 0.0], [5.0, 1.0, 0.0], [7.0, 9.0, 0.0]],
                },
                [0.0, 2.0],
            ),
            (spline.clone(), [0.0, 1.0]),
            (spline, [0.1, 0.8]),
        ];
        for (record, range) in curves {
            let made = crate::curve::from_parameters::from_parameters(&k, &record, range).unwrap();
            let section = |z| curve_plane_section(&k, &made.curve, &made.interval, &at(z)).unwrap();
            assert_eq!(section(0.0), PlaneSection::InPlane, "{record:?} {range:?}");
            assert_eq!(
                section(1.0),
                PlaneSection::Meets {
                    points: Vec::new(),
                    in_plane: Vec::new(),
                },
                "{record:?} {range:?}"
            );
        }
    }

    /// Ranges cover an interval only end to end: a gap, a missing end, a range with a NaN
    /// end or no range at all leaves part of it uncovered.
    #[test]
    fn ranges_cover_an_interval_only_end_to_end() {
        let r = Extent1d::from_min_max;
        let whole = r(0.0, 2.0);
        assert!(covers(&[r(0.0, 2.0)], &whole));
        assert!(covers(&[r(0.0, 1.0), r(1.0, 2.0)], &whole));
        assert!(covers(&[r(0.0, 1.5), r(1.0, 2.0)], &whole));
        assert!(!covers(&[r(0.0, 1.0), r(1.1, 2.0)], &whole));
        assert!(!covers(&[r(0.1, 2.0)], &whole));
        assert!(!covers(&[r(0.0, 1.9)], &whole));
        assert!(!covers(&[], &whole));
        assert!(!covers(&[r(f64::NAN, 2.0)], &whole));
        assert!(!covers(&[r(0.0, f64::NAN)], &whole));
        assert!(!covers(&[r(0.0, 1.0), r(f64::NAN, 2.0)], &whole));
    }

    /// A curve that lies in the plane over one span and leaves it in a low wave (#41551): over the
    /// part past that span it only touches the plane at both ends, with the wave 0.004 deep
    /// between. A solve that takes the touches gives no range there; any other takes the wave for
    /// on the plane, and notes how far it is from it.
    #[test]
    fn a_low_wave_between_two_touches_is_no_range() {
        use crate::kernel::{AddedCrossings, ContactReadings};

        let k = Kernel::default();
        let plane = Surface::from(
            Plane::create_canonical(&Axis2Placement::from_stored(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ))
            .unwrap(),
        );
        let heights = [
            0.0, -0.01956, 0.0, 0.0, 0.0, 0.0, -0.005589, -0.002743, 0.0, 0.0,
        ];
        let points: Vec<[f64; 3]> = heights
            .iter()
            .enumerate()
            .map(|(i, &z)| [i as f64, 0.0, z])
            .collect();
        let c = curve(&points);
        let knots = c.knots(&k, None).unwrap().0;
        let past = Extent1d::from_min_max(knots[3], knots[7]);
        let low = c.evaluate_point(&k, past.evaluate(0.4)).unwrap().z;
        assert!(low < -0.003, "{low}");
        for tol in [1e-5, 2e-6] {
            for crossings in [AddedCrossings::default(), AddedCrossings::with_touches()] {
                let mut k = Kernel::default();
                k.set_contact_readings(ContactReadings::default().with_crossings(&crossings));
                let sols = plane
                    .global_curve_intersect(
                        &k,
                        [Operand::Curve(&c), Operand::Surface(&plane)],
                        &plane.natural_uv_domain_with_nurb(&k).unwrap(),
                        &c,
                        &past,
                        tol,
                    )
                    .unwrap();
                let long = sols.as_slice().iter().any(|sol| {
                    sol.solution_type == SolutionType::RangeOfValues
                        && sol.end.parameters[0] - sol.start.parameters[0] > 0.2 * past.length()
                });
                let deepest = crossings
                    .withheld()
                    .iter()
                    .map(|dip| dip.at[2])
                    .fold(0.0, f64::min);
                if crossings.takes_touches() {
                    assert!(!long && crossings.withheld().is_empty(), "{tol}");
                } else {
                    assert!(long && deepest < -0.003, "{tol} {deepest}");
                }
            }
        }
    }

    /// A cubic B-spline whose first four control points lie in Z = 0 lies in that
    /// plane over its first knot span (a span depends on four control points) and
    /// leaves it after (#19912). The solve gives that span as a range, without a point
    /// at its end. When the curve then crosses the plane, the crossing is a point and
    /// `curve_plane_crossings` keeps it: after the zeros the control heights 1, -2, -1
    /// change sign once, so the curve crosses once (variation diminishing).
    #[test]
    fn a_curve_partly_in_a_plane_gives_a_range_and_keeps_its_crossings() {
        let k = Kernel::default();
        let xy = Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let placement = Axis2Placement::from_stored(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let plane = Surface::from(Plane::create_canonical(&placement).unwrap());
        let tol = zone_tol3d(&k, USE_DEFAULT);
        let solve = |c: &Curve| {
            let sols = plane
                .global_curve_intersect(
                    &k,
                    [Operand::Curve(c), Operand::Surface(&plane)],
                    &plane.natural_uv_domain_with_nurb(&k).unwrap(),
                    c,
                    &c.natural_interval(),
                    tol,
                )
                .unwrap();
            sols.as_slice()
                .iter()
                .map(|s| (s.solution_type, s.start.parameters[0], s.end.parameters[0]))
                .collect::<Vec<_>>()
        };
        let in_plane = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 0.0, 0.0],
        ];
        let first_span = |c: &Curve| {
            (
                SolutionType::RangeOfValues,
                0.0,
                c.knots(&k, None).unwrap().0[1],
            )
        };

        let rises = curve(&[in_plane.as_slice(), &[[4.0, 0.0, 1.0], [5.0, 0.0, 2.0]]].concat());
        assert_eq!(solve(&rises), [first_span(&rises)]);
        assert!(
            curve_plane_crossings(&k, &rises, &rises.natural_interval(), &xy)
                .unwrap()
                .is_empty()
        );
        // The first span lies in the plane, not the whole curve.
        let (_, lo, hi) = first_span(&rises);
        assert_eq!(
            curve_plane_section(&k, &rises, &rises.natural_interval(), &xy).unwrap(),
            PlaneSection::Meets {
                points: Vec::new(),
                in_plane: vec![Extent1d::from_min_max(lo, hi)],
            }
        );

        // In the plane over its first and last spans, with a bump above it between: both
        // ends lie in the plane and there is no crossing, but the curve does not lie in it.
        let bump = curve(
            &[
                in_plane.as_slice(),
                &[[4.0, 0.0, 1.0]],
                &[
                    [5.0, 0.0, 0.0],
                    [6.0, 1.0, 0.0],
                    [7.0, 0.0, 0.0],
                    [8.0, 0.0, 0.0],
                ],
            ]
            .concat(),
        );
        let knots = bump.knots(&k, None).unwrap().0;
        let (first, last) = (knots[1], knots[knots.len() - 2]);
        assert_eq!(
            curve_plane_section(&k, &bump, &bump.natural_interval(), &xy).unwrap(),
            PlaneSection::Meets {
                points: Vec::new(),
                in_plane: vec![
                    Extent1d::from_min_max(0.0, first),
                    Extent1d::from_min_max(last, 1.0),
                ],
            }
        );

        let wave = curve(
            &[
                in_plane.as_slice(),
                &[[4.0, 0.0, 1.0], [5.0, 0.0, -2.0], [6.0, 0.0, -1.0]],
            ]
            .concat(),
        );
        let sols = solve(&wave);
        let [range, (kind, t, _)] = sols[..] else {
            panic!("{sols:?}")
        };
        assert_eq!(range, first_span(&wave));
        assert_eq!(kind, SolutionType::SingleValue);
        let crossing = wave.evaluate_point(&k, t).unwrap();
        assert!(t > range.2 && crossing.z.abs() <= tol, "{t} {crossing:?}");
        let hits = curve_plane_crossings(&k, &wave, &wave.natural_interval(), &xy).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(
            hits[0].distance(Point2::new(crossing.x, crossing.y)) <= tol,
            "{hits:?}"
        );

        // Heights 1, 1, -1 after the zeros cross once, and the curve ends on the
        // plane coming up from below, at its start: where the range starts, but at
        // the other end of the curve, so that end is a point of its own.
        let returns = curve(
            &[
                in_plane.as_slice(),
                &[
                    [4.0, 0.0, 1.0],
                    [2.0, -3.0, 1.0],
                    [1.0, -1.0, -1.0],
                    [0.0, 0.0, 0.0],
                ],
            ]
            .concat(),
        );
        let sols = solve(&returns);
        let [range, (kind, t, _), (end_kind, end, _)] = sols[..] else {
            panic!("{sols:?}")
        };
        assert_eq!(range, first_span(&returns));
        assert_eq!(
            (kind, end_kind),
            (SolutionType::SingleValue, SolutionType::SingleValue)
        );
        let crossing = returns.evaluate_point(&k, t).unwrap();
        assert!(t > range.2 && crossing.z.abs() <= tol, "{t} {crossing:?}");
        assert_eq!(end, 1.0);
        let hits = curve_plane_crossings(&k, &returns, &returns.natural_interval(), &xy).unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!(
            hits.iter()
                .any(|h| h.distance(Point2::new(0.0, 0.0)) <= tol),
            "{hits:?}"
        );
    }

    fn curve(points: &[[f64; 3]]) -> Curve {
        let points: Vec<Point3> = points
            .iter()
            .map(|p| Point3::new(p[0], p[1], p[2]))
            .collect();
        Curve::from(crate::primitive::api_curves::create_curve(&points).unwrap())
    }

    /// Two segments of one line that overlap from x = 4 to x = 10 meet in one stretch, by both
    /// its ends, and in no point (the points at the stretch's ends are the stretch's); two
    /// segments that cross at (5, 0, 0) meet in that one point and no stretch.
    #[test]
    fn curve_contacts_tell_points_from_stretches() {
        let k = Kernel::default();
        let a = curve(&[[0., 0., 0.], [3., 0., 0.], [7., 0., 0.], [10., 0., 0.]]);
        let b = curve(&[[4., 0., 0.], [7., 0., 0.], [11., 0., 0.], [14., 0., 0.]]);
        let (ia, ib) = (a.natural_interval(), b.natural_interval());
        let met = curve_contacts(&k, &a, &ia, &b, &ib, 1e-6).unwrap();
        assert!(met.points.is_empty(), "{met:?}");
        assert_eq!(met.stretches.len(), 1, "{met:?}");
        let [(s1, _), (e1, _)] = met.stretches[0];
        let (s, e) = (
            a.evaluate_point(&k, s1).unwrap(),
            a.evaluate_point(&k, e1).unwrap(),
        );
        let mut xs = [s.x, e.x];
        xs.sort_by(f64::total_cmp);
        assert!(
            (xs[0] - 4.0).abs() < 1e-6 && (xs[1] - 10.0).abs() < 1e-6,
            "{xs:?}"
        );

        let c = curve(&[[5., -5., 0.], [5., -2., 0.], [5., 2., 0.], [5., 5., 0.]]);
        let ic = c.natural_interval();
        let met = curve_contacts(&k, &a, &ia, &c, &ic, 1e-6).unwrap();
        assert!(met.stretches.is_empty(), "{met:?}");
        assert_eq!(met.points.len(), 1, "{met:?}");
        let p = a.evaluate_point(&k, met.points[0].0).unwrap();
        assert!(p.distance(Point3::new(5., 0., 0.)) < 1e-6, "{p:?}");
    }

    /// Two curves in planes 4 apart meet nowhere in space; seen along the planes' normal they
    /// cross, at parameters whose points lie one above the other, 4 apart. A zero tolerance
    /// or direction is refused.
    #[test]
    fn curve_crossings_are_found_in_space_or_as_seen_along_a_direction() {
        let k = Kernel::default();
        let a = curve(&[[0., 0., 0.], [10., -3., 0.], [20., 3., 0.], [30., -6., 0.]]);
        let b = curve(&[[10., -5., 4.], [15., -3., 4.], [10., 3., 4.], [20., 6., 4.]]);
        let (ia, ib) = (a.natural_interval(), b.natural_interval());
        assert!(curve_crossings(&k, &a, &ia, &b, &ib, None, 1e-6)
            .unwrap()
            .is_empty());
        let seen =
            curve_crossings(&k, &a, &ia, &b, &ib, Some(Vec3::new(0., 0., 1.)), 1e-6).unwrap();
        assert!(!seen.is_empty());
        for (t1, t2) in seen {
            let (p, q) = (
                a.evaluate_point(&k, t1).unwrap(),
                b.evaluate_point(&k, t2).unwrap(),
            );
            assert!(
                (p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6,
                "{p:?} {q:?}"
            );
            assert!((q.z - p.z - 4.0).abs() < 1e-9, "{p:?} {q:?}");
        }
        assert!(curve_crossings(&k, &a, &ia, &b, &ib, None, 0.0).is_err());
        assert!(curve_crossings(&k, &a, &ia, &b, &ib, Some(Vec3::ZERO), 1e-6).is_err());
    }

    #[test]
    fn intersect_curves_reports_the_crossings_and_no_crossing_is_an_error() {
        // SM_API_test TestSmIntersectCurves
        let k = Kernel::default();
        let a = curve(&[[0., 0., 0.], [10., -3., 0.], [20., 3., 0.], [30., -6., 0.]]);
        let b = curve(&[[10., -5., 0.], [15., -3., 0.], [10., 3., 0.], [20., 6., 0.]]);
        let r = intersect_curves(&k, &a, &b, true).unwrap();
        assert!(!r.params1.is_empty());
        assert_eq!(r.params1.len(), r.params2.len());
        let points = r.points.unwrap();
        assert_eq!(points.len(), r.params1.len());
        for (p, t) in points.iter().zip(&r.params1) {
            assert_eq!(*p, a.evaluate_point(&k, *t).unwrap());
        }
        let far = curve(&[
            [0., 50., 0.],
            [10., 51., 0.],
            [20., 52., 0.],
            [30., 53., 0.],
        ]);
        let e = intersect_curves(&k, &a, &far, false).unwrap_err();
        assert_eq!(
            e,
            SolidError::intersect(OP_CURVES, IntersectFailure::NoIntersection)
        );
    }

    #[test]
    fn intersect_breps_of_overlapping_boxes_gives_curves() {
        // SM_API_test TestSmIntersectBreps (with a second box for speed)
        let mut k = Kernel::default();
        let mut a =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 5.0, 10.0, 15.0)
                .unwrap();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(3.0, 5.0, 2.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let (r, status) = intersect_breps(&k, BrepOperands::Two(&mut a, &mut b), true);
        status.unwrap();
        assert!(!r.curves.is_empty());
        assert!(r.points.is_some());
    }

    #[test]
    fn curve_through_a_box_meets_two_faces_and_misses_far_away() {
        // SM_API_test TestSmIntersectCurveBrep / CurveFace / CurveSurface
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let line = Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(3.0, 4.0, -5.0),
                Point3::new(3.0, 4.0, 15.0),
            )
            .unwrap(),
        );
        let hits = intersect_curve_brep(&k, &line, &mut b).unwrap();
        assert!(hits.curves.is_empty());
        assert_eq!(hits.points.len(), 2, "{:?}", hits.points);
        for p in &hits.points {
            assert!((p.x - 3.0).abs() < 1e-9 && (p.y - 4.0).abs() < 1e-9);
        }

        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        let on_faces: usize = faces
            .iter()
            .map(|&f| intersect_curve_face(&k, &line, &mut b, f).map_or(0, |h| h.points.len()))
            .sum();
        assert_eq!(on_faces, 2);

        let far = Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(30.0, 40.0, -5.0),
                Point3::new(30.0, 40.0, 15.0),
            )
            .unwrap(),
        );
        let e = intersect_curve_brep(&k, &far, &mut b).unwrap_err();
        assert_eq!(
            e.intersect_failure(),
            Some(&IntersectFailure::NoIntersection),
            "{e:?}"
        );
        assert_eq!(e.sm_status(), Some(SM_ERR), "{e:?}");
    }

    #[test]
    fn intersect_surfaces_returns_the_curves_with_the_status() {
        let k = Kernel::default();
        let frame = |z: f64| {
            let mut f = Axis2Placement::default();
            f.set_canonical(Point3::new(0.0, 0.0, z), Vec3::X, Vec3::Y)
                .unwrap();
            f
        };
        let sphere = Surface::from(
            crate::surface::sphere::Sphere::create_canonical(&k, &frame(0.0), 2.0).unwrap(),
        );
        let plane = |z: f64| Surface::from(Plane::create_canonical(&frame(z)).unwrap());
        let (curves, status) = intersect_surfaces(&k, &sphere, &plane(1.0));
        status.unwrap();
        assert!(!curves.is_empty());
        let (curves, status) = intersect_surfaces(&k, &sphere, &plane(5.0));
        assert!(
            matches!(&status, Err(e) if *e == SolidError::intersect(OP_SURFACES, IntersectFailure::NoIntersection)),
            "{status:?}"
        );
        assert!(curves.is_empty());
    }

    #[test]
    fn zero_normal_is_invalid_input_and_length_does_not_matter() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 5.0, 10.0, 15.0)
                .unwrap();
        let at = Point3::new(0.0, 0.0, 7.0);
        let r = intersect_brep_with_plane(&k, &mut b, at, Vec3::ZERO);
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
        let unit = intersect_brep_with_plane(&k, &mut b, at, Vec3::Z).unwrap();
        let long = intersect_brep_with_plane(&k, &mut b, at, Vec3::new(0.0, 0.0, 5.0)).unwrap();
        assert_eq!(unit.len(), 4);
        assert_eq!(long.len(), unit.len());
    }

    /// tangency-labs/solidcraft#17720: `refuse_points_where_a_plane_crosses` is a
    /// post-condition on the result, whatever tolerance found it. The plane `z = 0` over its
    /// natural domain crosses the unit sphere about `(0, 0, 0.3)` (its points reach `z =
    /// 1.3` and `z = -0.7`). A result of one touching point, deviation 0.2, is refused in
    /// either order, naming the default tolerance (the same in either order); within the
    /// default, within a caller's larger tolerance, or with the sphere wholly above the
    /// plane, it is kept. (Since the default no longer runs at the plane's size, no
    /// plane-first case of the goldens reaches the refusal: a loop on the barrel of
    /// `ssi-revolution-plane-near-profile-extremum` is found down to about 4 tolerances
    /// across and missed below, never traced as a lone touching point.)
    #[test]
    fn touching_points_where_a_plane_crosses_are_refused() {
        use crate::error::ErrorKind;
        let k = Kernel::default();
        let frame = |o: Point3| {
            let mut f = Axis2Placement::default();
            f.set_canonical(o, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0))
                .unwrap();
            f
        };
        let plane = Surface::from(Plane::create_canonical(&frame(Point3::ZERO)).unwrap());
        let sphere_at = |z: f64| {
            Surface::from(
                crate::surface::sphere::Sphere::create_canonical(
                    &k,
                    &frame(Point3::new(0.0, 0.0, z)),
                    1.0,
                )
                .unwrap(),
            )
        };
        let touching = |deviation: f64| SurfaceIntersection {
            curve_types: vec![TsectCurveType::Touching],
            deviations: vec![deviation],
            ..SurfaceIntersection::default()
        };
        let refuse = |a: &Surface, b: &Surface, tol: Option<f64>, r: &SurfaceIntersection| {
            let da = a.natural_uv_domain_with_nurb(&k).unwrap();
            let db = b.natural_uv_domain_with_nurb(&k).unwrap();
            refuse_points_where_a_plane_crosses(&k, [a, b], [&da, &db], tol, r)
        };
        let sphere = sphere_at(0.3);
        let dp = plane.natural_uv_domain_with_nurb(&k).unwrap();
        let ds = sphere.natural_uv_domain_with_nurb(&k).unwrap();
        let tolerance = SurfaceIntersector::new(&k, &plane, &dp, &sphere, &ds, false)
            .unwrap()
            .this_approx_tol_3d;
        assert!(tolerance < 0.01, "{tolerance}");
        for (a, b) in [(&plane, &sphere), (&sphere, &plane)] {
            let e = refuse(a, b, None, &touching(0.2)).unwrap_err();
            assert_eq!(
                e.intersect_failure(),
                Some(&IntersectFailure::PointsWhereAPlaneCrosses {
                    tolerance,
                    surface_tolerance: tolerance
                }),
                "{e}"
            );
            assert_eq!(e.kind(), ErrorKind::NotWithinTolerance);
            refuse(a, b, None, &touching(0.5 * tolerance)).unwrap();
            refuse(a, b, Some(0.5), &touching(0.2)).unwrap();
        }
        refuse(&plane, &sphere_at(5.0), None, &touching(0.2)).unwrap();
    }
}
