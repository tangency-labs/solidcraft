//! (not upstream) The side of a cone's tip a ray reaches it from (tangency-labs/solidcraft#37969).
//!
//! A ray that ends on a vertex is told its region by the edges there, each by the planes tangent
//! to its two faces ([`super::p2::local_curve_sector`]). At the tip of a cone those planes are
//! not the cone: a ray can come from between a tangent plane and the cone, and the vote of that
//! edge, often the only one (the seam), is then wrong. A point in the plane of a cone's tip was
//! read outside the material round it that way, and a point beside a cone inside it.
//!
//! [`tip_of_face`] finds the cone of the tangents a face has at its tip, and
//! [`Tip::misread_by`] whether an edge's vote is one of those wrong ones: the cone and the plane
//! tangent to it along the edge have the ray on different sides. With `a` the axis into the cone,
//! `c` the cosine of its half angle, `r` the edge's direction from the tip and `d` the direction
//! back along the ray (all unit), the ray is outside the cone where `d.a < c`, and outside the
//! tangent plane where `d.(c r - a) > 0`: `c r - a` is square to `r` and points away from the axis.
//!
//! Where a surface is smooth at such a point (a ball's pole) its tangents lie in one plane, which
//! is the tangent plane of every edge there, so no vote is wrong.

use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::surface::Surface;

/// How far from round, or from one side, the reading of a tip is left undecided.
const SLACK: f64 = 1e-9;

/// How far a tip's tangents may be from one round cone.
const ROUND: f64 = 1e-6;

/// The cone of a face's tangents at a point its surface comes to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tip {
    /// The unit axis, into the cone.
    axis: Vec3,
    /// The cosine of the half angle.
    cosine: f64,
    /// Whether the tangents lie on the round cone: on another the two cannot be told apart here.
    round: bool,
    /// Parameters of the surface a little off the tip.
    pub(super) beside: Point2,
    /// The direction from the tip to the point at [`Tip::beside`].
    ruling: Vec3,
}

impl Tip {
    /// Whether the unit direction `d` from the tip runs outside the cone; `None` where it runs
    /// along it, or the tip is not round.
    pub(super) fn outside(&self, d: Vec3) -> Option<bool> {
        let past = self.cosine - d.dot(self.axis);
        (self.round && past.abs() > SLACK).then_some(past > 0.0)
    }

    /// Square to the cone along [`Tip::ruling`], away from its axis.
    pub(super) fn outward(&self) -> Vec3 {
        self.ruling * self.cosine - self.axis
    }

    /// Whether an edge that leaves the tip along the unit `ruling` reads `d` on the wrong side of
    /// the cone, or that cannot be told.
    pub(super) fn misread_by(&self, ruling: Vec3, d: Vec3) -> bool {
        let plane = d.dot(ruling * self.cosine - self.axis);
        // an edge that does not run along the cone (one between two other faces there) has
        // planes of its own
        if (ruling.dot(self.axis) - self.cosine).abs() > ROUND {
            return false;
        }
        self.outside(d) != Some(plane > 0.0)
    }
}

/// A side of a surface's box: the place on it of a share along it, that a step into the box;
/// whether the way in is along u; and the way's sign.
type Side = (fn(f64, f64) -> (f64, f64), bool, f64);

/// The tip `surface` has at `point`, a corner of a face of it over `domain`: a side of `domain`
/// lies in that one point within `tolerance`, and the surface leaves it along a cone. `None`
/// where there is no such side, or the surface is flat there.
///
/// # Errors
///
/// Those of the surface's evaluation.
pub(super) fn tip_of_face(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Tip>> {
    let sides: [Side; 4] = [
        (|t, s| (t, s), false, 1.0),
        (|t, s| (t, 1.0 - s), false, -1.0),
        (|t, s| (s, t), true, 1.0),
        (|t, s| (1.0 - s, t), true, -1.0),
    ];
    let at = |(x, y): (f64, f64)| domain.evaluate(x, y);
    'sides: for (place, along_u, sign) in sides {
        let mut tangents = [Vec3::ZERO; 4];
        for (tangent, share) in tangents.iter_mut().zip([0.125, 0.375, 0.625, 0.875]) {
            let uv = at(place(share, 0.0));
            let p = surface.evaluate_point(k, uv)?;
            let away = p.distance(point);
            if away.is_nan() || away > tolerance {
                continue 'sides;
            }
            let d = surface.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
            let [i, j] = if along_u { [1, 0] } else { [0, 1] };
            let Some((_, unit)) = d
                .get(i)
                .and_then(|row| row.get(j))
                .and_then(|&d| (d * sign).length_and_unit())
            else {
                continue 'sides;
            };
            *tangent = unit;
        }
        let [t0, t1, t2, t3] = tangents;
        // the three ends lie on one circle about the axis
        let Some((size, mut axis)) = (t1 - t0).cross(t2 - t0).length_and_unit() else {
            continue;
        };
        let mut cosine = axis.dot(t0);
        if cosine < 0.0 {
            (axis, cosine) = (-axis, -cosine);
        }
        if size <= EFF_ZERO || cosine <= SLACK {
            continue;
        }
        return Ok(Some(Tip {
            axis,
            cosine,
            round: (axis.dot(t3) - cosine).abs() <= ROUND,
            beside: at(place(0.125, 1e-3)),
            ruling: t0,
        }));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::surf_of_revolution::SurfOfRevolution;

    /// The line from the origin to `end` turned about Z.
    fn turned(k: &Kernel, end: Point3) -> (Surface, Extent2d) {
        let line = BSplineCurve::create_line_segment(3, Point3::ZERO, end).unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 360.0, 1.0);
        let line = Curve::from(line);
        let mut s =
            SurfOfRevolution::new(k, line, Point3::ZERO, Vec3::X, Vec3::Y, domain, false).unwrap();
        s.make_nurb(k).unwrap();
        let s = Surface::from(s);
        let domain = s.natural_uv_domain_with_nurb(k).unwrap();
        (s, domain)
    }

    #[test]
    fn a_cone_s_tip_is_found_and_tells_its_side() {
        let k = Kernel::default();
        let (cone, domain) = turned(&k, Point3::new(3.0, 0.0, -4.0));
        let tip = tip_of_face(&k, &cone, &domain, Point3::ZERO, 1e-6)
            .unwrap()
            .expect("a tip");
        assert!(tip.round && tip.axis.distance(-Vec3::Z) < 1e-12);
        assert!((tip.cosine - 0.8).abs() < 1e-12);
        // level with the tip, away from an edge along +x: outside the cone, but inside the plane
        // tangent along that edge
        let edge = Vec3::new(0.6, 0.0, -0.8);
        assert_eq!(tip.outside(-Vec3::X), Some(true));
        assert!(tip.misread_by(edge, -Vec3::X));
        assert!(!tip.misread_by(edge, Vec3::X));
        assert!(!tip.misread_by(edge, -Vec3::Z));
        // along the cone itself neither side
        assert_eq!(tip.outside(edge), None);
        assert!(tip.outward().dot(edge).abs() < 1.0);
        // another point is no tip
        let off = Point3::new(0.0, 0.0, 1.0);
        assert!(tip_of_face(&k, &cone, &domain, off, 1e-6)
            .unwrap()
            .is_none());
    }

    #[test]
    fn a_flat_pole_is_no_tip() {
        let k = Kernel::default();
        let (disc, domain) = turned(&k, Point3::new(3.0, 0.0, 0.0));
        assert!(tip_of_face(&k, &disc, &domain, Point3::ZERO, 1e-6)
            .unwrap()
            .is_none());
    }
}
