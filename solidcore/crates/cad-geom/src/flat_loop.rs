//! Closed loops of curves that lie in a plane: the plane, proved from the curves' own data, and
//! which loops bound one flat face together (an outline and the holes in it).

use cad_values::Vec3;
use cad_values::brep::{Curve, Frame, Surface};

use crate::vec_geom::Vec3Geom;

/// A closed loop that lies in a plane.
#[derive(Clone, Debug)]
pub struct FlatLoop {
    /// Points along its curves, in the loop's order.
    points: Vec<Vec3>,
    /// The points' mean.
    mean: Vec3,
    /// The plane's unit normal, about which the loop runs counter-clockwise.
    normal: Vec3,
}

impl FlatLoop {
    /// The loop of `curves` through `points` (points along the curves, in the loop's order) when
    /// it certainly lies in one plane within `tol`, `None` otherwise. The plane goes through the
    /// points' mean, its normal the loop's area vector; each curve is then certified
    /// conservatively: a line by its ends, a polyline or spline by its control points (the curve
    /// lies in their convex hull, weights positive), a circle or ellipse by its centre and how
    /// far its axes tilt out of the plane, a traced intersection only when one of its two
    /// surfaces is a plane that the loop's points lie on. Points alone are never trusted: a
    /// spline can bulge out of the plane between them.
    #[must_use]
    pub fn through(points: Vec<Vec3>, curves: &[&Curve], tol: f64) -> Option<Self> {
        let mean =
            points.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / points.len().max(1) as f64);
        let normal = area_vector(&points, mean).normalized()?;
        lies_flat(curves, &points, mean, normal, tol).then_some(Self {
            points,
            mean,
            normal,
        })
    }

    /// The loop's plane, its natural normal the one the loop runs counter-clockwise about.
    #[must_use]
    pub fn surface(&self) -> Option<Surface> {
        let n = self.normal;
        let t = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let u = (t - n * t.dot(n)).normalized()?;
        let arr = |p: Vec3| [p.x, p.y, p.z];
        Some(Surface::Plane {
            origin: arr(self.mean),
            u_axis: arr(u),
            v_axis: arr(n.cross(u)),
        })
    }

    /// Twice the area the points' polygon encloses.
    fn double_area(&self) -> f64 {
        area_vector(&self.points, self.mean).dot(self.normal)
    }

    /// The smallest box round the points, its low and high corners.
    fn bounds(&self) -> (Vec3, Vec3) {
        self.points
            .iter()
            .fold((self.mean, self.mean), |(l, h), p| (l.min(*p), h.max(*p)))
    }

    /// Whether `p`, a point of the loop's plane, is inside the points' polygon: a ray from it in
    /// the plane crosses the polygon an odd number of times.
    fn encloses(&self, p: Vec3) -> bool {
        let n = self.normal;
        let across = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let Some(u) = across.cross(n).normalized() else {
            return false;
        };
        let v = n.cross(u);
        let at = |q: Vec3| ((q - p).dot(u), (q - p).dot(v));
        let mut inside = false;
        for (a, z) in self.points.iter().zip(self.points.iter().cycle().skip(1)) {
            let ((ax, ay), (zx, zy)) = (at(*a), at(*z));
            if (ay > 0.0) != (zy > 0.0) && ax + (zx - ax) * ay / (ay - zy) > 0.0 {
                inside = !inside;
            }
        }
        inside
    }
}

/// Loops that bound one flat face together, by their place in the list given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoledOutline {
    /// The loop round the face.
    pub outline: usize,
    /// The holes in it, each with whether its loop runs counter-clockwise about the outline's
    /// normal, as the outline does (a face's hole runs the other way).
    pub holes: Vec<(usize, bool)>,
}

/// Which of `loops` (each with its curves; none crosses another) bound one flat face together:
/// an outline and the loops straight inside it in its plane, within `tol`. A loop in a hole of
/// that face is the outline of a face of its own, with or without holes (a pin in a bore). A
/// loop with none inside or round it is in no answer.
#[must_use]
pub fn holed_outlines(loops: &[(FlatLoop, Vec<&Curve>)], tol: f64) -> Vec<HoledOutline> {
    if loops.len() < 2 {
        return Vec::new();
    }
    let sizes: Vec<(f64, (Vec3, Vec3))> = loops
        .iter()
        .map(|(l, _)| (l.double_area(), l.bounds()))
        .collect();
    let within = |i: usize, j: usize| {
        let (Some((a, curves)), Some((z, _))) = (loops.get(i), loops.get(j)) else {
            return false;
        };
        let (Some((small, (al, ah))), Some((large, (zl, zh)))) = (sizes.get(i), sizes.get(j))
        else {
            return false;
        };
        let apart = [
            (al.x, ah.x, zl.x, zh.x),
            (al.y, ah.y, zl.y, zh.y),
            (al.z, ah.z, zl.z, zh.z),
        ];
        // The loops do not cross, so most of a loop's points in another is all of it.
        small < large
            && apart
                .iter()
                .all(|&(lo, hi, l, h)| lo <= h + tol && hi >= l - tol)
            && lies_flat(curves, &a.points, z.mean, z.normal, tol)
            && a.points.iter().filter(|p| z.encloses(**p)).count() * 2 > a.points.len()
    };
    let around: Vec<Vec<usize>> = (0..loops.len())
        .map(|i| {
            (0..loops.len())
                .filter(|&j| i != j && within(i, j))
                .collect()
        })
        .collect();
    let mut out = Vec::new();
    for (outline, ((flat, _), outside)) in loops.iter().zip(&around).enumerate() {
        if outside.len() % 2 == 1 {
            continue;
        }
        let holes: Vec<(usize, bool)> = loops
            .iter()
            .zip(&around)
            .enumerate()
            .filter(|(_, (_, a))| a.len() == outside.len() + 1 && a.contains(&outline))
            .map(|(k, ((hole, _), _))| (k, hole.normal.dot(flat.normal) > 0.0))
            .collect();
        if !holes.is_empty() || !outside.is_empty() {
            out.push(HoledOutline { outline, holes });
        }
    }
    out
}

/// Twice the vector area of the closed polygon `points`, taken about `mean`.
fn area_vector(points: &[Vec3], mean: Vec3) -> Vec3 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .fold(Vec3::ZERO, |n, (p, q)| n + (*p - mean).cross(*q - mean))
}

/// Whether `curves`, with `points` along them, certainly lie within `tol` of the plane through
/// `mean` with unit normal `n` ([`FlatLoop::through`]).
fn lies_flat(curves: &[&Curve], points: &[Vec3], mean: Vec3, n: Vec3, tol: f64) -> bool {
    let off = |p: Vec3| (p - mean).dot(n).abs();
    let on = |p: [f64; 3]| off(Vec3::new(p[0], p[1], p[2])) <= tol;
    if !points.iter().all(|p| off(*p) <= tol) {
        return false;
    }
    let holds = |s: &Surface| -> bool {
        let Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } = s
        else {
            return false;
        };
        let (u, v) = (
            Vec3::new(u_axis[0], u_axis[1], u_axis[2]),
            Vec3::new(v_axis[0], v_axis[1], v_axis[2]),
        );
        let o = Vec3::new(origin[0], origin[1], origin[2]);
        let Some(q) = u.cross(v).normalized() else {
            return false;
        };
        points.iter().all(|p| {
            (*p - o).dot(q).abs() <= tol && (*p - n * (*p - mean).dot(n) - o).dot(q).abs() <= tol
        })
    };
    curves.iter().all(|curve| match curve {
        Curve::Line { start, end } => on(*start) && on(*end),
        Curve::Polyline { points } | Curve::Spline { points, .. } => points.iter().all(|p| on(*p)),
        Curve::RationalSpline { homogeneous, .. } => homogeneous
            .iter()
            .all(|h| h[3] > 0.0 && on([h[0] / h[3], h[1] / h[3], h[2] / h[3]])),
        Curve::Circle { frame, radius } => conic_on(frame, [*radius; 2], &on, n, tol),
        Curve::Ellipse { frame, radii } => conic_on(frame, *radii, &on, n, tol),
        Curve::SurfaceIntersection { surfaces, .. } => surfaces.iter().any(|s| holds(s)),
    })
}

/// A conic lies within `tol` of the plane (normal `n`) when its centre does and its axes, scaled by
/// its radii, tilt out of the plane by no more than that together.
fn conic_on(
    frame: &Frame,
    radii: [f64; 2],
    on: &dyn Fn([f64; 3]) -> bool,
    n: Vec3,
    tol: f64,
) -> bool {
    let axis = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]).dot(n).abs();
    on(frame.origin) && radii[0] * axis(frame.x_axis) + radii[1] * axis(frame.y_axis) <= tol
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square of half side `r` about (`x`, 0, `z`), counter-clockwise seen from above unless
    /// `back`, as one closed polyline.
    fn square(x: f64, z: f64, r: f64, back: bool) -> (Vec<Vec3>, Curve) {
        let mut c = vec![[x - r, -r, z], [x + r, -r, z], [x + r, r, z], [x - r, r, z]];
        if back {
            c.reverse();
        }
        let points = c.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        c.push(c[0]);
        (points, Curve::Polyline { points: c })
    }

    fn groups(squares: &[(Vec<Vec3>, Curve)]) -> Vec<HoledOutline> {
        let loops: Vec<_> = squares
            .iter()
            .map(|(p, c)| (FlatLoop::through(p.clone(), &[c], 1e-6).unwrap(), vec![c]))
            .collect();
        holed_outlines(&loops, 1e-6)
    }

    #[test]
    fn a_loop_in_a_hole_is_the_outline_of_a_face_of_its_own() {
        // A hole at 5 that runs the outline's way, one at -5 that runs the other way with a pin
        // in it, and a square beside them all.
        let found = groups(&[
            square(5.0, 0.0, 2.0, false),
            square(0.0, 0.0, 10.0, false),
            square(-5.0, 0.0, 3.0, true),
            square(-5.0, 0.0, 1.0, false),
            square(30.0, 0.0, 1.0, false),
        ]);
        let want = [
            HoledOutline {
                outline: 1,
                holes: vec![(0, true), (2, false)],
            },
            HoledOutline {
                outline: 3,
                holes: vec![],
            },
        ];
        assert_eq!(found, want);
    }

    #[test]
    fn loops_in_other_planes_or_beside_each_other_are_apart() {
        let outline = square(0.0, 0.0, 10.0, false);
        assert!(groups(&[outline.clone(), square(0.0, 1.0, 2.0, false)]).is_empty());
        assert!(groups(&[outline.clone(), square(13.0, 0.0, 2.0, false)]).is_empty());
        assert!(groups(&[outline]).is_empty());
    }

    #[test]
    fn a_spline_that_leaves_the_plane_between_the_points_is_not_flat() {
        let (points, flat) = square(0.0, 0.0, 10.0, false);
        let bulge = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[-10.0, -10.0, 0.0], [0.0, -10.0, 0.1], [10.0, -10.0, 0.0]],
        };
        assert!(FlatLoop::through(points.clone(), &[&flat], 1e-6).is_some());
        assert!(FlatLoop::through(points, &[&flat, &bulge], 1e-6).is_none());
    }
}
