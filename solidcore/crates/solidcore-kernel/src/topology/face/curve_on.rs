//! Whether a curve lies on a face (not upstream, #16713): on the face's surface, over the whole
//! of its interval, and inside the face's trim. The test of a section a split makes, which must
//! be a piece of the face it was cut by.
//!
//! The curve is on the surface by the kernel's simple coincidence check
//! ([`crate::surface::surface::Surface::simple_coincidence_checker`], the one the B-rep's
//! coincidence validator runs on an edge and a face), with every sampled point of the interval
//! within the tolerance of the surface and the curve tangent to it there; across a closed
//! surface's seam each sample is dropped by itself. It is inside the trim
//! by the kernel's classification of each part of the interval against the face's boundary
//! (`classify_interval_on_face`): each part is in the face or on
//! an edge of it, none outside.

use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{SolutionArray, SolutionType};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::query::brep::BrepFaceServices;
use crate::surface::surface::p6::COINCIDENT_TANGENT_SINE;
use crate::surface::surface::Surface;
use crate::topology::brep_cache::CacheObject;
use crate::topology::face::{p1, p2};
use crate::topology::{Brep, FaceId};

const OP: &str = "topology::face::curve_on";

/// Whether `curve` over `interval` lies on face `f` of `b` within `tol` (3D): every sampled
/// point of the interval on the face's surface with the curve tangent to it, and the whole
/// interval inside the face's trim loops or on their edges. A curve with a part off the
/// surface or outside the trim is `false`, not an error. The classification may add UV trim
/// curves to `b`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without a surface or for a `tol` that is not finite
/// and positive; [`SolidError::NotFound`] for a dangling id; the kernel's errors from the
/// evaluations and the classification.
pub fn curve_lies_on_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    curve: &Curve,
    interval: Extent1d,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the tolerance is not positive",
        ));
    }
    let domain = p1::calculate_uv_domain_from_uv_trim_curves(k, b, f, true, false, false)?.domain;
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Err(SolidError::invalid_input(OP, "the face has no surface"));
    };
    let surface = surface.clone_for_evaluation()?;
    // Full coincidence (no partial), so a part of the interval off the surface is no. The
    // face's own surface: its trimmed-surface services come from the B-rep.
    let found = {
        let mut services = BrepFaceServices::new(b);
        surface.simple_coincidence_checker_with_context(
            k,
            &domain,
            curve,
            &interval,
            tol,
            false,
            [None::<CacheObject>, Some(CacheObject::Surface(f))],
            None,
            &mut services,
        )?
    };
    let coincident = found.is_some_and(|found| {
        found.solution_type == SolutionType::RangeOfValues
            && found.start.solution_value <= tol
            && found.end.solution_value <= tol
    });
    // The check walks from the middle of the interval to its ends, each sample dropped from the
    // surface parameters of the last. Across a closed surface's seam that walk can stop at the
    // wrong side of it, as it does for a curve whose middle lies on the seam, so a no is
    // asked again of each sample by itself.
    if !coincident && !samples_lie_on_surface(k, b, f, &surface, &domain, curve, &interval, tol)? {
        return Ok(false);
    }
    Ok(
        p2::classify_interval_on_face(k, b, f, curve, interval, tol)?
            .iter()
            .all(|class| matches!(class, PointClassType::Face | PointClassType::Edge)),
    )
}

/// Whether every sample of `curve` over `interval`, as many as the coincidence check takes and
/// evenly spaced, lies within `tol` of `surface`, the surface of face `f`, over `domain`, with the
/// curve tangent to it there. Each is dropped to the surface by a global solve, with no guess.
#[allow(clippy::too_many_arguments)]
fn samples_lie_on_surface(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    tol: f64,
) -> Result<bool> {
    let steps = 2 * (curve.degree()? + 5);
    let mut services = BrepFaceServices::new(b);
    for step in 0..=steps {
        let t = interval.evaluate(step as f64 / steps as f64);
        let at = curve.evaluate(k, t, 1, true, true)?;
        let (Some(point), Some(tangent)) = (at.first(), at.get(1)) else {
            return Ok(false);
        };
        let mut nearest = SolutionArray::new();
        surface.global_point_solve_into_with_context(
            k,
            Some(CacheObject::Surface(f)),
            None,
            &mut services,
            domain,
            SolverOperation::Minimize,
            *point,
            tol,
            None,
            SolutionRequested::Single,
            &mut nearest,
        )?;
        let Some(nearest) = nearest.as_slice().first() else {
            return Ok(false);
        };
        if nearest.start.solution_value > tol {
            return Ok(false);
        }
        let uv = Point2::new(nearest.start.param(0)?, nearest.start.param(1)?);
        let normal = surface.evaluate_normal(k, uv, Side::Right, Side::Right)?;
        if tangent.dot(normal).abs() >= COINCIDENT_TANGENT_SINE * tangent.length().max(EFF_ZERO) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::curve::arc_of::arc_of_circle;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::line::Line;
    use crate::eval::Frame;
    use crate::math::Point3;
    use crate::primitive::api_primitives::{create_box, create_cylinder};
    use crate::topology::brep::p1 as brep1;

    /// The faces of a 10 by 20 by 30 box at the origin that the segment `p` to `q` lies on.
    fn faces_holding(p: [f64; 3], q: [f64; 3]) -> usize {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(p[0], p[1], p[2]),
                Point3::new(q[0], q[1], q[2]),
                None,
            )
            .unwrap(),
        );
        let interval = line.natural_interval();
        brep1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|f| curve_lies_on_face(&k, &mut b, *f, &line, interval, 1.0e-6).unwrap())
            .count()
    }

    #[test]
    fn a_segment_across_a_face_lies_on_that_face_only() {
        assert_eq!(faces_holding([2.0, 3.0, 30.0], [8.0, 15.0, 30.0]), 1);
        assert_eq!(faces_holding([0.0, 5.0, 10.0], [0.0, 15.0, 20.0]), 1);
    }

    #[test]
    fn a_segment_off_the_surface_or_past_the_trim_lies_on_no_face() {
        assert_eq!(
            faces_holding([2.0, 3.0, 29.0], [8.0, 15.0, 29.0]),
            0,
            "inside the box"
        );
        assert_eq!(
            faces_holding([2.0, 3.0, 31.0], [8.0, 15.0, 31.0]),
            0,
            "above the box"
        );
        assert_eq!(
            faces_holding([-5.0, 3.0, 30.0], [8.0, 15.0, 30.0]),
            0,
            "on the top's plane, running past its edge"
        );
        assert_eq!(
            faces_holding([2.0, 3.0, 29.0], [8.0, 15.0, 30.0]),
            0,
            "tilted off the top"
        );
    }

    /// An arc of a cylinder's wall 0.6 radians long, turned round the wall: over the seam (at 0)
    /// with its middle on it, a hair beside it, off the middle, and away from it. It lies on the
    /// wall every time, and on neither end. Moved 0.001 out of the wall, it never does.
    #[test]
    fn an_arc_across_a_cylinder_s_seam_lies_on_the_wall() {
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 30.0).unwrap();
        let faces = brep1::faces(&b, None).unwrap();
        let mut held = |radius: f64, start: f64| {
            let circle = Frame {
                origin: [0.0, 0.0, 12.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            };
            let arc = arc_of_circle(&circle, radius, [start, start + 0.6]).unwrap();
            let arc = Curve::from(Ellipse::arc(&k, &arc).unwrap());
            let interval = arc.natural_interval();
            faces
                .iter()
                .filter(|f| curve_lies_on_face(&k, &mut b, **f, &arc, interval, 1.0e-6).unwrap())
                .count()
        };
        for start in [
            -0.3,
            -0.3 + 1.0e-9,
            -0.3 - 1.0e-9,
            -0.45,
            -0.15,
            -0.5,
            0.0,
            1.2,
        ] {
            assert_eq!(held(10.0, start), 1, "from {start}");
            assert_eq!(held(10.001, start), 0, "from {start}, off the wall");
        }
    }

    #[test]
    fn a_tolerance_that_is_not_positive_is_refused() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let line = Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(0.2, 0.2, 1.0),
                Point3::new(0.8, 0.8, 1.0),
                None,
            )
            .unwrap(),
        );
        let f = brep1::faces(&b, None).unwrap()[0];
        assert!(curve_lies_on_face(&k, &mut b, f, &line, line.natural_interval(), 0.0).is_err());
    }
}
