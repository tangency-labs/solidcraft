//! The circles and rulings of a cylinder that a gap in its face closes over.

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::geom::geom_utility::p1::line_coplanar_circle_intersect;
use crate::geom::geom_utility::p2::{intersect_two_planes, PlanesIntersection};
use crate::math::{det, Vec3};

/// A cylinder: a point of its axis, its unit axis and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    /// A point of the axis.
    pub origin: Vec3,
    /// The unit axis.
    pub axis: Vec3,
    /// The radius.
    pub radius: f64,
}

impl Cylinder {
    /// How far `p` lies along the axis from [`Cylinder::origin`].
    #[must_use]
    pub fn height(&self, p: Vec3) -> f64 {
        (p - self.origin).dot(self.axis)
    }

    /// The point of the axis level with `p`.
    #[must_use]
    pub fn centre_at(&self, p: Vec3) -> Vec3 {
        self.origin + self.axis * self.height(p)
    }

    /// The circle frame at `p`: `x_axis` radial to `p`, `y_axis` the axis crossed with it.
    #[must_use]
    pub fn frame_at(&self, p: Vec3) -> (Vec3, Vec3) {
        let radial = p - self.centre_at(p);
        let x_axis = radial * (1.0 / radial.length());
        (x_axis, self.axis.cross(x_axis))
    }

    /// Whether `p` lies within `tol` of the cylinder's circle at `height`.
    #[must_use]
    pub fn on_circle(&self, p: Vec3, height: f64, tol: f64) -> bool {
        (self.height(p) - height).abs() <= tol
            && ((p - self.centre_at(p)).length() - self.radius).abs() <= tol
    }

    /// Whether the circle of centre `origin`, frame `x_axis` and `y_axis` and `radius` is this
    /// cylinder's circle at `height` within `tol` (a tilt `s` moves its rim `radius * s`).
    #[must_use]
    pub fn is_circle_at(
        &self,
        origin: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
        height: f64,
        tol: f64,
    ) -> bool {
        x_axis.cross(y_axis).cross(self.axis).length() <= tol / radius.max(1.0)
            && (origin - self.centre_at(origin)).length() <= tol
            && (self.height(origin) - height).abs() <= tol
            && (radius - self.radius).abs() <= tol
    }

    /// Whether `p` and `q` lie on one circle of the cylinder's: the same height within `tol`.
    #[must_use]
    pub fn same_circle(&self, p: Vec3, q: Vec3, tol: f64) -> bool {
        (self.height(p) - self.height(q)).abs() <= tol
    }

    /// Whether the line from `start` to `end` runs along the axis within `tol`, as a ruling does.
    #[must_use]
    pub fn is_ruling(&self, start: Vec3, end: Vec3, tol: f64) -> bool {
        (end - start).cross(self.axis).length() <= tol
    }

    /// The centre of the circle where the plane `normal · x = d`, square to the axis, cuts the
    /// cylinder, when `a` and `b` both lie on that circle within `tol`.
    #[must_use]
    pub fn plane_circle(&self, normal: Vec3, d: f64, a: Vec3, b: Vec3, tol: f64) -> Option<Vec3> {
        let across = normal.dot(self.axis);
        if normal.cross(self.axis).length() * self.radius > tol || across == 0.0 {
            return None;
        }
        let c = self.origin + self.axis * ((d - normal.dot(self.origin)) / across);
        let on = |p: Vec3| {
            (p.distance(c) - self.radius).abs() <= tol && (normal.dot(p) - d).abs() <= tol
        };
        (on(a) && on(b)).then_some(c)
    }
    /// Whether `other` is this cylinder: the same radius and axis within `tol`, a tilt counted at
    /// the rim (`|a × b| · radius <= tol`).
    #[must_use]
    pub fn same_cylinder(&self, other: &Cylinder, tol: f64) -> bool {
        let across = other.origin - self.origin;
        (self.radius - other.radius).abs() <= tol
            && self.axis.cross(other.axis).length() * self.radius <= tol
            && (across - self.axis * across.dot(self.axis)).length() <= tol
    }

    /// Whether `p` lies within `tol` of the cylinder's wall: its distance from the axis is the radius.
    #[must_use]
    pub fn on_wall(&self, p: Vec3, tol: f64) -> bool {
        ((p - self.centre_at(p)).length() - self.radius).abs() <= tol
    }

    /// Whether the line from `a` to `b` is a ruling: `|(b − a) × axis| <= tol`.
    #[must_use]
    pub fn runs_along_axis(&self, a: Vec3, b: Vec3, tol: f64) -> bool {
        (b - a).cross(self.axis).length() <= tol
    }

    /// Where the line `p0 + u·t` (`u` unit) meets the cylinder; empty when it misses or runs along
    /// it (`tol` is a length: `|u × axis| · radius <= tol`).
    #[must_use]
    pub fn line_hits(&self, p0: Vec3, u: Vec3, tol: f64) -> Vec<Vec3> {
        if (u - self.axis * u.dot(self.axis)).length() * self.radius <= tol {
            return Vec::new();
        }
        // The line and the cylinder's circle, both seen along the axis.
        let mut ts =
            line_coplanar_circle_intersect(p0, u, self.origin, self.axis, self.radius, tol)
                .unwrap_or_default();
        ts.sort_by(f64::total_cmp);
        ts.into_iter().map(|t| p0 + u * t).collect()
    }

    /// The centre and outward side of an edge from `a` to `b` round the cylinder, its samples `pts`
    /// and `b` on the circle at `a`'s height within `tol`; the side is the middle sample's.
    #[must_use]
    pub fn round_side(&self, pts: &[Vec3], a: Vec3, b: Vec3, tol: f64) -> Option<(Vec3, Vec3)> {
        let h = self.height(a);
        let on = |p: Vec3| (self.height(p) - h).abs() <= tol && self.on_wall(p, tol);
        let mid = *pts.get(pts.len() / 2)?;
        (pts.iter().all(|p| on(*p)) && (self.height(b) - h).abs() <= tol)
            .then(|| (self.centre_at(a), mid - (a + b) * 0.5))
    }

    /// The section of the cylinder by the plane through `a` and `b` with normal `n`, from `a`
    /// to `b` (both on the cylinder and the plane), exactly: an elliptic arc as a rational
    /// quadratic (t from 0 to 1). `None` for a ruling, a circle's half or more, or a plane along
    /// the axis.
    #[must_use]
    pub fn plane_section(
        &self,
        n: Vec3,
        a: Vec3,
        b: Vec3,
        tol: f64,
    ) -> Option<super::cone_gap::ConicArc> {
        if self.runs_along_axis(a, b, tol) {
            return None;
        }
        let off = |p: Vec3| {
            let w = p - self.origin;
            w - self.axis * w.dot(self.axis)
        };
        super::cone_gap::conic_arc(
            |p| off(p).dot(off(p)) - self.radius * self.radius,
            |p| off(p) * 2.0,
            |p, t| self.on_wall(p, t),
            n,
            a,
            b,
            tol,
        )
    }
}

/// The line where planes `n1·x = d1` and `n2·x = d2` (unit normals) meet: a point and its unit
/// direction; `None` when `|n1 × n2| <= parallel_sine`, a sine, not a length.
#[must_use]
pub fn plane_pair_line(
    n1: Vec3,
    d1: f64,
    n2: Vec3,
    d2: f64,
    parallel_sine: f64,
) -> Option<(Vec3, Vec3)> {
    if n1.cross(n2).length() <= parallel_sine {
        return None;
    }
    match intersect_two_planes(n1 * d1, n1, n2 * d2, n2).ok()? {
        PlanesIntersection::Line { point, direction } => Some((point, direction)),
        PlanesIntersection::Parallel { .. } => None,
    }
}

/// An arc about a centre: from its start along `x_axis`, through `sweep` radians towards
/// `y_axis`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arc {
    /// From the centre towards the start, unit.
    pub x_axis: Vec3,
    /// A quarter turn on from `x_axis`, unit.
    pub y_axis: Vec3,
    /// The radius.
    pub radius: f64,
    /// The angle swept, in (0, 2π].
    pub sweep: f64,
}

/// The axes of a circle turned so they are unit and square to rounding, as a circle's frame has
/// to be: `x` in the plane normal to `axis`, `y` a quarter turn on from it on its own side. An arc
/// drawn from a point a little off its circle's plane (a part whose faces meet only within its
/// tolerance) has an `x` that leans out of it. `None` where `x` runs along the axis.
#[must_use]
pub fn square_axes(x: Vec3, y: Vec3, axis: Vec3) -> Option<(Vec3, Vec3)> {
    let n = axis.unitize().ok()?;
    // Twice: the first leaves round-off of the lean it takes away.
    let flat = |v: Vec3| (v - n * v.dot(n)).unitize().ok();
    let x = flat(flat(x)?)?;
    let across = n.cross(x).unitize().ok()?;
    let y = if across.dot(y) < 0.0 {
        across * -1.0
    } else {
        across
    };
    Some((x, y))
}

/// The angle an arc of `radius` starts or ends at, or the whole number of quarter turns it lies
/// within `tol` (a length along the arc) of. A circle's form has a piece per quarter: an arc past
/// one by round-off alone would have a piece of no length there.
#[must_use]
pub fn angle_to_quarter(angle: f64, radius: f64, tol: f64) -> f64 {
    let whole = (angle / FRAC_PI_2).round() * FRAC_PI_2;
    if (angle - whole).abs() * radius <= tol {
        whole
    } else {
        angle
    }
}

/// The arc from `a` to `b` about `centre` in the plane normal to the unit `axis`, the way round
/// whose middle lies on the side `out` points to from the chord `a`–`b`. `None` for a radius of
/// `tol` or less, or when neither way's middle lies more than `tol` to that side. An end less
/// than `tol` along the circle from the start makes a full turn.
#[must_use]
pub fn arc_toward(a: Vec3, b: Vec3, centre: Vec3, axis: Vec3, out: Vec3, tol: f64) -> Option<Arc> {
    let radius = a.distance(centre);
    if radius.is_nan() || radius <= tol {
        return None;
    }
    let x_axis = (a - centre) * (1.0 / radius);
    let chord = (a + b) * 0.5;
    let side = out * (1.0 / out.length());
    let way = |n: Vec3| {
        let y_axis = n.cross(x_axis);
        let mut sweep = det::atan2((b - centre).dot(y_axis), (b - centre).dot(x_axis));
        // An arc length, not an angle, against the length tolerance.
        if sweep * radius <= tol {
            sweep += TAU;
        }
        let half = sweep / 2.0;
        let mid = centre + (x_axis * det::cos(half) + y_axis * det::sin(half)) * radius;
        (
            Arc {
                x_axis,
                y_axis,
                radius,
                sweep,
            },
            (mid - chord).dot(side),
        )
    };
    let (one, s1) = way(axis);
    let (other, s2) = way(axis * -1.0);
    (s1.max(s2) > tol).then_some(if s1 >= s2 { one } else { other })
}

/// The arc from `a` to `b` about `centre` whose middle lies on `mid`'s side ([`arc_toward`]).
#[must_use]
pub fn circle_arc_through(
    a: Vec3,
    mid: Vec3,
    b: Vec3,
    centre: Vec3,
    axis: Vec3,
    tol: f64,
) -> Option<Arc> {
    arc_toward(a, b, centre, axis, mid - (a + b) * 0.5, tol)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cylinder() -> Cylinder {
        Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 2.0,
        }
    }

    #[test]
    fn a_circle_about_the_axis_at_its_height_is_on_the_cylinder() {
        let (ex, ey) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert!(cylinder().is_circle_at(Vec3::new(0.0, 0.0, 5.0), ex, ey, 2.0, 5.0, 1e-9));
    }

    #[test]
    fn a_tilted_or_off_axis_or_other_radius_circle_is_not() {
        let c = cylinder();
        let (ex, ey) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let at = Vec3::new(0.0, 0.0, 5.0);
        let s = 1.0 / 2f64.sqrt();
        // Its normal x × y is (s, 0, s): tilted 45 degrees.
        let (tx, ty) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(-s, 0.0, s));
        assert!(!c.is_circle_at(at, tx, ty, 2.0, 5.0, 1e-9), "tilted");
        assert!(
            !c.is_circle_at(Vec3::new(0.5, 0.0, 5.0), ex, ey, 2.0, 5.0, 1e-9),
            "off the axis"
        );
        assert!(!c.is_circle_at(at, ex, ey, 3.0, 5.0, 1e-9), "other radius");
        assert!(!c.is_circle_at(at, ex, ey, 2.0, 6.0, 1e-9), "other height");
    }

    #[test]
    fn the_frame_at_a_point_starts_on_its_radial_side() {
        let c = cylinder();
        let p = Vec3::new(0.0, 2.0, 5.0);
        let (x, y) = c.frame_at(p);
        assert!(x.dot(c.axis).abs() < 1e-12, "x square to the axis");
        assert!((x.length() - 1.0).abs() < 1e-12, "x unit");
        assert!((y - c.axis.cross(x)).length() < 1e-12, "y is axis × x");
        assert!((p - c.centre_at(p)).dot(x) > 0.0, "p on the +x side");
        assert!(
            (x - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-12,
            "x points at p"
        );
    }

    #[test]
    fn points_at_one_height_share_a_circle() {
        let c = cylinder();
        assert!(c.same_circle(Vec3::new(1.0, 0.0, 3.0), Vec3::new(0.0, 2.0, 3.0), 1e-9));
        assert!(!c.same_circle(Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, 3.5), 0.1));
    }

    #[test]
    fn a_short_arc_on_a_large_circle_is_not_a_full_turn() {
        let r = 1.0e5;
        let (a, b) = (
            Vec3::new(r, 0.0, 0.0),
            Vec3::new(r * det::cos(0.02), r * det::sin(0.02), 0.0),
        );
        let arc = arc_toward(
            a,
            b,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            0.024,
        )
        .unwrap();
        assert!((arc.sweep - 0.02).abs() < 1e-12, "{}", arc.sweep);
    }

    #[test]
    fn a_short_arc_through_its_midpoint_is_an_arc() {
        let at = |deg: f64| {
            let t = deg.to_radians();
            Vec3::new(10.0 * det::cos(t), 10.0 * det::sin(t), 0.0)
        };
        let arc = circle_arc_through(
            at(0.0),
            at(1.0),
            at(2.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            1e-3,
        )
        .unwrap();
        assert!(
            (arc.sweep - 2f64.to_radians()).abs() < 1e-9,
            "{}",
            arc.sweep
        );
    }

    #[test]
    fn a_half_circle_through_its_top_point_goes_the_top_way() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let arc = circle_arc_through(
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            z,
            1e-9,
        )
        .unwrap();
        assert!(
            (arc.sweep - std::f64::consts::PI).abs() < 1e-12,
            "{}",
            arc.sweep
        );
        let half = arc.sweep / 2.0;
        let mid = (arc.x_axis * det::cos(half) + arc.y_axis * det::sin(half)) * arc.radius;
        assert!((mid - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-9, "{mid:?}");
    }

    #[test]
    fn the_arc_goes_round_on_the_side_asked() {
        let (a, b) = (Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -10.0, 0.0));
        let z = Vec3::new(0.0, 0.0, 1.0);
        for (out, mid_x) in [(1.0, 10.0), (-1.0, -10.0)] {
            let arc = arc_toward(
                a,
                b,
                Vec3::new(0.0, 0.0, 0.0),
                z,
                Vec3::new(out, 0.0, 0.0),
                1e-9,
            )
            .unwrap();
            let half = arc.sweep / 2.0;
            let mid = (arc.x_axis * det::cos(half) + arc.y_axis * det::sin(half)) * arc.radius;
            assert!((mid.x - mid_x).abs() < 1e-9, "{mid:?}");
        }
        assert!(arc_toward(
            a,
            a,
            Vec3::new(0.0, 0.0, 0.0),
            z,
            Vec3::new(0.0, 0.0, 0.0),
            1e-9
        )
        .is_none());
    }

    #[test]
    fn a_plane_square_to_the_axis_cuts_the_circle_its_points_lie_on() {
        let c = Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 10.0,
        };
        let z = Vec3::new(0.0, 0.0, 1.0);
        let (a, b) = (Vec3::new(10.0, 0.0, 4.0), Vec3::new(0.0, 10.0, 4.0));
        assert_eq!(
            c.plane_circle(z, 4.0, a, b, 1e-9),
            Some(Vec3::new(0.0, 0.0, 4.0))
        );
        assert_eq!(c.plane_circle(z, 5.0, a, b, 1e-9), None);
        assert_eq!(
            c.plane_circle(Vec3::new(1.0, 0.0, 0.0), 4.0, a, b, 1e-9),
            None
        );
        assert!(c.on_circle(a, 4.0, 1e-9) && !c.on_circle(a, 3.0, 1e-9));
        let origin = Vec3::new(0.0, 0.0, 0.0);
        assert!(
            c.is_ruling(origin, z * -3.0, 1e-9)
                && !c.is_ruling(origin, Vec3::new(1.0, 0.0, 1.0), 1e-9)
        );
    }

    #[test]
    fn a_ruling_tilted_just_inside_tol_is_one_and_just_outside_is_not() {
        let c = cylinder();
        let start = Vec3::new(2.0, 0.0, 0.0);
        let tol = 0.01;
        let end = |dx: f64| start + Vec3::new(dx, 0.0, 10.0);
        assert!(c.is_ruling(start, end(0.009), tol), "inside tol");
        assert!(!c.is_ruling(start, end(0.011), tol), "outside tol");
    }

    #[test]
    fn a_circle_tilted_just_inside_tol_is_one_and_just_outside_is_not() {
        let c = cylinder();
        let at = Vec3::new(0.0, 0.0, 5.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let tilted = |s: f64| Vec3::new(0.0, (1.0 - s * s).sqrt(), s);
        let tol = 0.02;
        assert!(
            c.is_circle_at(at, x, tilted(0.009), 2.0, 5.0, tol),
            "inside tol"
        );
        assert!(
            !c.is_circle_at(at, x, tilted(0.011), 2.0, 5.0, tol),
            "outside tol"
        );
    }

    #[test]
    fn two_planes_meet_in_a_line_on_both_planes() {
        let (p0, u) = plane_pair_line(
            Vec3::new(1.0, 0.0, 0.0),
            2.0,
            Vec3::new(0.0, 1.0, 0.0),
            3.0,
            1e-9,
        )
        .expect("the planes meet");
        assert!(
            (p0 - Vec3::new(2.0, 3.0, 0.0)).length() < 1e-12,
            "p0 on both planes"
        );
        assert!(
            (u - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-12,
            "u along the line"
        );
        assert!(
            plane_pair_line(
                Vec3::new(1.0, 0.0, 0.0),
                2.0,
                Vec3::new(2.0, 0.0, 0.0),
                3.0,
                1e-9
            )
            .is_none(),
            "parallel planes"
        );
    }

    #[test]
    fn a_line_meets_the_cylinder_at_its_two_roots_or_misses() {
        let c = cylinder();
        let hits = c.line_hits(Vec3::new(0.0, 0.0, 7.0), Vec3::new(1.0, 0.0, 0.0), 1e-9);
        assert_eq!(hits.len(), 2);
        assert!((hits[0] - Vec3::new(-2.0, 0.0, 7.0)).length() < 1e-12);
        assert!((hits[1] - Vec3::new(2.0, 0.0, 7.0)).length() < 1e-12);
        assert!(c
            .line_hits(Vec3::new(0.0, 5.0, 7.0), Vec3::new(1.0, 0.0, 0.0), 1e-9)
            .is_empty());
    }

    #[test]
    fn planes_are_parallel_by_the_sine_between_them_at_any_size() {
        let tilted = |s: f64| Vec3::new(s, 0.0, (1.0 - s * s).sqrt());
        let z = Vec3::new(0.0, 0.0, 1.0);
        for d in [1.0e-3, 2.0e5] {
            assert!(plane_pair_line(z, d, tilted(0.1), d, 1e-6).is_some(), "{d}");
            assert!(
                plane_pair_line(z, d, tilted(1e-7), d, 1e-6).is_none(),
                "{d}"
            );
        }
    }

    #[test]
    fn a_line_runs_along_the_cylinder_by_its_drift_over_one_radius() {
        let leaning = |s: f64| Vec3::new(s, 0.0, (1.0 - s * s).sqrt());
        for r in [5.0e-4, 1.0e5] {
            let c = Cylinder {
                radius: r,
                ..cylinder()
            };
            // A length tolerance of 1e-6 of the diameter.
            let tol = 2.0 * r * 1e-6;
            let p0 = Vec3::new(0.0, 0.0, 0.0);
            assert_eq!(c.line_hits(p0, leaning(0.1), tol).len(), 2, "{r}");
            assert!(c.line_hits(p0, leaning(1e-6), tol).is_empty(), "{r}");
        }
    }

    #[test]
    fn a_cylinder_with_the_same_axis_and_radius_is_the_same_one() {
        let c = cylinder();
        let shifted = Cylinder {
            origin: Vec3::new(0.0, 0.0, 9.0),
            ..c
        };
        assert!(c.same_cylinder(&shifted, 1e-9), "a point of the same axis");
        let off = Cylinder {
            origin: Vec3::new(0.5, 0.0, 0.0),
            ..c
        };
        assert!(!c.same_cylinder(&off, 1e-9), "another axis");
        let wider = Cylinder { radius: 3.0, ..c };
        assert!(!c.same_cylinder(&wider, 1e-9), "another radius");
    }

    #[test]
    fn a_point_on_the_wall_is_within_tol_of_it() {
        let c = cylinder();
        assert!(c.on_wall(Vec3::new(2.0, 0.0, 5.0), 1e-9));
        assert!(!c.on_wall(Vec3::new(1.0, 0.0, 5.0), 1e-9));
    }

    #[test]
    fn a_line_runs_along_the_axis_only_within_tol() {
        let c = cylinder();
        let (o, up) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.1, 0.0, 3.0));
        assert!(c.runs_along_axis(o, Vec3::new(0.0, 0.0, 3.0), 1e-6));
        assert!(!c.runs_along_axis(o, up, 1e-6), "leans off the axis");
        assert!(c.runs_along_axis(o, up, 0.2), "within a looser tol");
    }

    #[test]
    fn a_round_edge_arcs_about_the_axis_on_the_middle_samples_side() {
        let c = cylinder();
        let at = |deg: f64, z: f64| {
            let t = deg.to_radians();
            Vec3::new(2.0 * det::cos(t), 2.0 * det::sin(t), z)
        };
        let pts: Vec<Vec3> = (0..=4).map(|i| at(f64::from(i) * 22.5, 5.0)).collect();
        let (centre, out) = c
            .round_side(&pts, at(0.0, 5.0), at(90.0, 5.0), 1e-9)
            .expect("round");
        assert!(
            (centre - Vec3::new(0.0, 0.0, 5.0)).length() < 1e-12,
            "centre on the axis"
        );
        assert!(
            out.dot(Vec3::new(1.0, 1.0, 0.0)) > 0.0,
            "the middle's side of the chord"
        );
        assert!(
            c.round_side(&pts, at(0.0, 5.0), at(90.0, 6.0), 1e-9)
                .is_none(),
            "b off the height"
        );
    }

    #[test]
    fn a_slanted_plane_cuts_the_cylinder_in_an_exact_elliptic_arc() {
        let c = cylinder();
        // The plane z = x tilts 45 degrees to the axis: its section is an ellipse.
        let n = Vec3::new(1.0, 0.0, -1.0) * (1.0 / det::sqrt(2.0));
        let (a, b) = (Vec3::new(2.0, 0.0, 2.0), Vec3::new(0.0, 2.0, 0.0));
        let arc = c.plane_section(n, a, b, 1e-9).expect("an elliptic arc");
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let basis = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let mut h = [0.0; 4];
            for (row, bw) in arc.iter().zip(basis) {
                for (x, r) in h.iter_mut().zip(row) {
                    *x += bw * r;
                }
            }
            let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
            assert!(c.on_wall(p, 1e-9), "{p:?} off the wall");
            assert!((p.x - p.z).abs() <= 1e-9, "{p:?} off the plane");
            assert!(p.x >= -1e-9 && p.y >= -1e-9, "{p:?} on the far side");
        }
        assert!(
            c.plane_section(n, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 5.0), 1e-9)
                .is_none(),
            "a ruling"
        );
    }

    /// The unit cylinder cut by the plane z = 4 x, a quarter turn from (0.6, -0.8, 2.4) to
    /// (0.8, 0.6, 3.2): the tangent at the start points away from the chord (its dot with it is
    /// -1.56), and the arc is still the short one between them.
    #[test]
    fn an_end_tangent_pointing_away_from_the_chord_still_gives_the_elliptic_arc() {
        let c = Cylinder {
            radius: 1.0,
            ..cylinder()
        };
        let n = Vec3::new(4.0, 0.0, -1.0) * (1.0 / det::sqrt(17.0));
        let (a, b) = (Vec3::new(0.6, -0.8, 2.4), Vec3::new(0.8, 0.6, 3.2));
        let arc = c.plane_section(n, a, b, 1e-9).expect("an elliptic arc");
        assert!(arc[1][3] > 0.0, "a positive middle weight");
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let basis = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let mut h = [0.0; 4];
            for (row, bw) in arc.iter().zip(basis) {
                for (x, r) in h.iter_mut().zip(row) {
                    *x += bw * r;
                }
            }
            let p = Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
            assert!(c.on_wall(p, 1e-9), "{p:?} off the wall");
            assert!((p.z - 4.0 * p.x).abs() <= 1e-9, "{p:?} off the plane");
            // the short way round: x stays at 0.6 or more
            assert!(p.x >= 0.6 - 1e-9, "{p:?} the long way round");
        }
    }

    #[test]
    fn leaning_axes_come_out_unit_and_square_on_their_own_side() {
        // x leans 1e-6 out of the plane z = 0; y runs clockwise about z
        let z = Vec3::new(0.0, 0.0, 1.0);
        let (x, y) = square_axes(Vec3::new(0.6, 0.8, 1e-6), Vec3::new(0.8, -0.6, 0.0), z).unwrap();
        let round = 8.0 * f64::EPSILON;
        assert!((x.dot(x) - 1.0).abs() <= round && (y.dot(y) - 1.0).abs() <= round);
        assert!(x.dot(y).abs() <= round && x.z.abs() <= round && y.z.abs() <= round);
        assert!(x.dot(Vec3::new(0.6, 0.8, 0.0)) > 1.0 - 1e-11);
        assert!(y.dot(Vec3::new(0.8, -0.6, 0.0)) > 1.0 - 1e-11);
        // no direction across the axis
        assert!(square_axes(z, Vec3::new(1.0, 0.0, 0.0), z).is_none());
    }

    #[test]
    fn an_arc_ends_on_the_quarter_it_misses_by_round_off_and_on_no_other() {
        // 2e-11 rad at radius 1.5 is 3e-11 past the quarter; 1e-3 rad is 1.5e-3
        assert_eq!(angle_to_quarter(FRAC_PI_2 + 2e-11, 1.5, 1e-9), FRAC_PI_2);
        assert_eq!(
            angle_to_quarter(2.0 * FRAC_PI_2 - 2e-11, 1.5, 1e-9),
            2.0 * FRAC_PI_2
        );
        assert_eq!(angle_to_quarter(-2e-11, 1.5, 1e-9), 0.0);
        let past = FRAC_PI_2 + 1e-3;
        assert_eq!(angle_to_quarter(past, 1.5, 1e-9), past);
    }
}
