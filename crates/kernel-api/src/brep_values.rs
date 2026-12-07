//! Plain reads and builds of record values that need no kernel: the record curve a sketch
//! segment is on its plane, the edges a face uses, and the analytic surface a face lies on with
//! its outward side ([`Surf`]). Every kernel's adapter and the features
//! that build faces themselves share them.

use crate::vec_maths::VecMaths;
use solidcore_record::brep::{self, Brep, Frame, Loop, Shell, Surface};
use solidcore_record::{Plane, Vec3};

/// A sketch segment on `plane` as the record curve that is it, on its interval, running the
/// segment's way: a line, a circle (an arc's; clockwise ones on the frame turned over), a cubic
/// or Bézier as a spline of its degree, a conic as a rational quadratic. `None` for a segment
/// with non-finite numbers.
pub fn sketch_record_curve(plane: &Plane, s: &solidcore_record::Seg2) -> Option<(brep::Curve, [f64; 2])> {
    use solidcore_record::Seg2;
    let w = |p: solidcore_record::Vec2| {
        let q = plane.origin + plane.x * p.x + plane.y * p.y;
        [q.x, q.y, q.z]
    };
    let d = |v: Vec3| [v.x, v.y, v.z];
    let bezier = |pts: &[solidcore_record::Vec2]| {
        let n = pts.len().checked_sub(1)?;
        let knots = std::iter::repeat_n(0.0, n + 1).chain(std::iter::repeat_n(1.0, n + 1)).collect();
        Some((brep::Curve::Spline { knots, points: pts.iter().map(|p| w(*p)).collect() }, [0.0, 1.0]))
    };
    let out = match *s {
        Seg2::Line { a, b } => (brep::Curve::Line { start: w(a), end: w(b) }, [0.0, 1.0]),
        Seg2::Arc { center, radius, start, sweep } => {
            let (y, t0) = if sweep >= 0.0 { (plane.y, start) } else { (plane.y * -1.0, -start) };
            let frame = brep::Frame { origin: w(center), x_axis: d(plane.x), y_axis: d(y) };
            (brep::Curve::Circle { frame, radius }, [t0, t0 + sweep.abs()])
        }
        Seg2::Cubic { p0, p1, p2, p3 } => bezier(&[p0, p1, p2, p3])?,
        Seg2::Bezier { n, p } => bezier(p.get(..=usize::from(n))?)?,
        Seg2::Conic { a, apex, b, w: wt } => {
            let h = |p: solidcore_record::Vec2, k: f64| {
                let q = w(p);
                [q[0] * k, q[1] * k, q[2] * k, k]
            };
            (
                brep::Curve::RationalSpline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], homogeneous: vec![h(a, 1.0), h(apex, wt), h(b, 1.0)] },
                [0.0, 1.0],
            )
        }
    };
    let finite = |q: &[f64]| q.iter().all(|x| x.is_finite());
    let ok = match &out.0 {
        brep::Curve::Line { start, end } => finite(start) && finite(end),
        brep::Curve::Circle { frame, radius } => finite(&frame.origin) && radius.is_finite() && *radius > 0.0,
        brep::Curve::Spline { points, .. } => points.iter().all(|q| finite(q)),
        brep::Curve::RationalSpline { homogeneous, .. } => homogeneous.iter().all(|q| finite(q) && q[3] > 0.0),
        _ => false,
    };
    (ok && out.1.iter().all(|t| t.is_finite())).then_some(out)
}

/// The record edges each face of `b` uses.
pub fn face_edges(b: &Brep, face: usize) -> Vec<u32> {
    let mut out: Vec<u32> = b
        .faces
        .get(face)
        .into_iter()
        .flat_map(|f| &f.loops)
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges.iter().map(|u| u.edge).collect(),
            Loop::Vertex { .. } => Vec::new(),
        })
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::{Seg2, Vec2};

    #[test]
    fn sketch_segments_become_their_record_curves() {
        let plane = Plane::XY;
        let line = Seg2::Line { a: Vec2::new(1.0, 2.0), b: Vec2::new(4.0, 6.0) };
        assert_eq!(sketch_record_curve(&plane, &line), Some((brep::Curve::Line { start: [1.0, 2.0, 0.0], end: [4.0, 6.0, 0.0] }, [0.0, 1.0])));
        // A clockwise arc is on the frame turned over, running forwards from minus its start.
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 2.0, start: 0.5, sweep: -1.0 };
        let frame = brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, -1.0, 0.0] };
        assert_eq!(sketch_record_curve(&plane, &arc), Some((brep::Curve::Circle { frame, radius: 2.0 }, [-0.5, 0.5])));
        assert_eq!(sketch_record_curve(&plane, &Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::new(1.0, 0.0) }), None);
    }
}

/// The analytic surface a face lies on, with its outward side ([`surf_from`]).
#[derive(Clone, Copy, Debug)]
pub enum Surf {
    /// Outward normal and offset: n·x = d.
    Plane { n: Vec3, d: f64 },
    /// Axis point and direction, radius; `convex` when the outward normal points away from
    /// the axis.
    Cylinder { o: Vec3, a: Vec3, r: f64, convex: bool },
    /// Centre and radius; `convex` when the outward normal points away from the centre.
    Sphere { c: Vec3, r: f64, convex: bool },
    /// Apex, unit axis (into the cone, away from the apex) and half-angle; `convex` when the
    /// outward normal points away from the axis.
    Cone { v: Vec3, a: Vec3, half: f64, convex: bool },
    /// Axis point and unit axis, the tube's centre circle (radius `big` at height `h` along the
    /// axis) and the tube radius; `convex` when the outward normal points away from the tube's
    /// centre.
    Torus { o: Vec3, a: Vec3, big: f64, h: f64, r: f64, convex: bool },
}

fn axes(f: &Frame) -> Option<(Vec3, Vec3)> {
    let (x, y) = (Vec3::from(f.x_axis), Vec3::from(f.y_axis));
    Some((Vec3::from(f.origin), x.cross(y).normalized()?))
}

/// What surface `surface` is, for a face whose normal out of the material is the surface's own
/// normal when `out` (`None` for a free-form surface). The record's analytic surfaces have their
/// natural normals away from their axis or centre, so a face is convex when its shell uses its
/// natural side.
pub fn surf_from(surface: &Surface, out: bool) -> Option<Surf> {
    let sign = if out { 1.0 } else { -1.0 };
    Some(match surface {
        Surface::Plane { origin, u_axis, v_axis } => {
            let n = Vec3::from(*u_axis).cross(Vec3::from(*v_axis)).normalized()? * sign;
            Surf::Plane { n, d: n.dot(Vec3::from(*origin)) }
        }
        Surface::PlaneThrough { origin, u_point, v_point } => {
            let o = Vec3::from(*origin);
            let n = (Vec3::from(*u_point) - o).cross(Vec3::from(*v_point) - o).normalized()? * sign;
            Surf::Plane { n, d: n.dot(o) }
        }
        Surface::Cylinder { frame, radius } => {
            let (o, a) = axes(frame)?;
            Surf::Cylinder { o, a, r: *radius, convex: out }
        }
        Surface::Sphere { frame, radius } => Surf::Sphere { c: Vec3::from(frame.origin), r: *radius, convex: out },
        Surface::BallPatch { center, radius } => Surf::Sphere { c: Vec3::from(*center), r: *radius, convex: out },
        Surface::Cone { frame, radius_at_origin, half_angle } => {
            let (o, z) = axes(frame)?;
            let apex = o + z * (-radius_at_origin / half_angle.tan());
            let a = if *half_angle > 0.0 { z } else { -z };
            Surf::Cone { v: apex, a, half: half_angle.abs(), convex: out }
        }
        Surface::Torus { frame, major_radius, minor_radius, .. } => {
            let (o, a) = axes(frame)?;
            Surf::Torus { o, a, big: *major_radius, h: 0.0, r: *minor_radius, convex: out }
        }
        Surface::Spline { .. }
        | Surface::RationalSpline { .. }
        | Surface::PlacedRevolution { .. }
        | Surface::Blend { .. }
        | Surface::Sweep { .. } => return None,
    })
}

impl Surf {
    /// Whether `other` is this surface, with the same outward side, within `tol`.
    pub fn same(&self, other: &Surf, tol: f64) -> bool {
        match (*self, *other) {
            (Surf::Plane { n, d }, Surf::Plane { n: m, d: e }) => n.dot(m) > 1.0 - 1e-9 && (d - e).abs() < tol,
            (Surf::Cylinder { o, a, r, convex }, Surf::Cylinder { o: o2, a: a2, r: r2, convex: c2 }) => {
                a.dot(a2).abs() > 1.0 - 1e-9 && (r - r2).abs() < tol && convex == c2 && (o2 - o - a * (o2 - o).dot(a)).len() < tol
            }
            (Surf::Sphere { c, r, convex }, Surf::Sphere { c: c2, r: r2, convex: k2 }) => c.dist(c2) < tol && (r - r2).abs() < tol && convex == k2,
            (Surf::Cone { v, a, half, convex }, Surf::Cone { v: v2, a: a2, half: h2, convex: k2 }) => {
                v.dist(v2) < tol && a.dot(a2) > 1.0 - 1e-9 && (half - h2).abs() < 1e-9 && convex == k2
            }
            (Surf::Torus { o, a, big, h, r, convex }, Surf::Torus { o: o2, a: a2, big: b2, h: h2, r: r2, convex: k2 }) => {
                (o + a * h).dist(o2 + a2 * h2) < tol && a.dot(a2).abs() > 1.0 - 1e-9 && (big - b2).abs() < tol && (r - r2).abs() < tol && convex == k2
            }
            _ => false,
        }
    }
}

/// Whether the face `face` of `b` has its natural normal out of the material: its use's
/// `forward` in the first shell that holds it.
pub fn natural_out(b: &Brep, face: usize) -> Option<bool> {
    b.shells.iter().find_map(|s| match s {
        Shell::Faces { faces, .. } => faces.iter().find(|f| f.face as usize == face).map(|f| f.forward),
        _ => None,
    })
}
