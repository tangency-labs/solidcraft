//! Plain reads and builds of record values that need no kernel: the record curve a sketch
//! segment, ellipse or control point spline is on its plane, the edges a face uses, and the
//! analytic surface a face lies on with its outward side ([`Surf`]), and the heap bytes a record
//! curve holds ([`record_curve_heap_bytes`]). Every kernel's adapter and the features
//! that build faces themselves share them.

use solidcore_record::brep::{self, Brep, Frame, Loop, Shell, Surface};
use solidcore_record::{Plane, Vec2, Vec3};

/// A sketch segment on `plane` as the record curve that is it, on its interval, running the
/// segment's way: a line, a circle (an arc's; clockwise ones on the frame turned over), a cubic
/// or Bézier as a spline of its degree, a conic as a rational quadratic. `None` for a segment
/// with non-finite numbers.
pub fn sketch_record_curve(plane: &Plane, s: &solidcore_record::Seg2) -> Option<(brep::Curve, [f64; 2])> {
    use solidcore_record::Seg2;
    let w = |p: solidcore_record::Vec2| {
        let q = cad_geom::sketch::plane_to_world(plane, p);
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
            let (y, t0) = if sweep >= 0.0 { (plane.y, start) } else { (cad_geom::sketch::plane_turned_over(plane).y, -start) };
            let frame = brep::Frame { origin: w(center), x_axis: d(plane.x), y_axis: d(y) };
            (brep::Curve::Circle { frame, radius }, [t0, t0 + sweep.abs()])
        }
        Seg2::Cubic { p0, p1, p2, p3 } => bezier(&[p0, p1, p2, p3])?,
        Seg2::Bezier { n, p } => bezier(p.get(..=usize::from(n))?)?,
        Seg2::Conic { a, apex, b, w: wt } => {
            let h = |p: solidcore_record::Vec2, k: f64| cad_geom::sketch::plane_to_world_weighted(plane, p, k);
            (
                brep::Curve::RationalSpline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], homogeneous: vec![h(a, 1.0), h(apex, wt), h(b, 1.0)] },
                [0.0, 1.0],
            )
        }
        Seg2::Rational { n, p, w: weights } => {
            let k = usize::from(n);
            let homogeneous: Vec<[f64; 4]> =
                p.iter().zip(&weights).take(k + 1).map(|(q, wt)| cad_geom::sketch::plane_to_world_weighted(plane, *q, *wt)).collect();
            let knots = std::iter::repeat_n(0.0, k + 1).chain(std::iter::repeat_n(1.0, k + 1)).collect();
            (brep::Curve::RationalSpline { knots, homogeneous }, [0.0, 1.0])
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

/// A whole ellipse drawn on `plane` as the record curve that is it, on its interval: its centre,
/// the end of its major axis and its minor radius. `None` where it is none: numbers that are not
/// finite, or an axis with no length.
pub fn sketch_record_ellipse(plane: &Plane, center: Vec2, major: Vec2, minor: f64) -> Option<(brep::Curve, [f64; 2])> {
    let v = |v: Vec3| [v.x, v.y, v.z];
    let axis = cad_geom::sketch::line_direction(center, major)?;
    let reach = cad_geom::sketch::along(major - center, axis);
    let frame = Frame {
        origin: v(cad_geom::sketch::plane_to_world(plane, center)),
        x_axis: v(cad_geom::sketch::plane_dir_to_world(plane, axis)),
        y_axis: v(cad_geom::sketch::plane_dir_to_world(plane, Vec2::new(-axis.y, axis.x))),
    };
    let finite = frame.origin.iter().chain(&frame.x_axis).chain(&frame.y_axis).all(|x| x.is_finite());
    let sized = [reach, minor].iter().all(|r| r.is_finite() && *r > 0.0);
    (finite && sized).then_some((brep::Curve::Ellipse { frame, radii: [reach, minor] }, [0.0, std::f64::consts::TAU]))
}

/// A control point spline drawn on `plane` as the record curve that is it, on its domain: its
/// degree, its full `knots`, a weight for each point and its control points. All weights alike
/// make a plain B-spline; others are taken with the largest as 1, which leaves the curve as it is
/// and keeps the weighted points finite. `None` where the counts do not fit, a weight is not positive or a number
/// is not finite.
pub fn sketch_record_spline(plane: &Plane, degree: usize, knots: &[f64], weights: &[f64], points: &[Vec2]) -> Option<(brep::Curve, [f64; 2])> {
    let n = points.len();
    let counts = degree >= 1 && n > degree && weights.len() == n && Some(knots.len()) == n.checked_add(degree)?.checked_add(1);
    let finite = knots.iter().chain(weights).all(|x| x.is_finite()) && points.iter().all(|p| p.x.is_finite() && p.y.is_finite());
    if !counts || !finite || weights.iter().any(|w| *w <= 0.0) {
        return None;
    }
    let interval = [*knots.get(degree)?, *knots.get(n)?];
    let knots = knots.to_vec();
    let curve = if weights.windows(2).any(|w| matches!(w, [a, b] if a != b)) {
        let largest = weights.iter().copied().fold(0.0, f64::max);
        let homogeneous: Vec<[f64; 4]> =
            points.iter().zip(weights).map(|(p, w)| cad_geom::sketch::plane_to_world_weighted(plane, *p, *w / largest)).collect();
        if !homogeneous.iter().all(|q| q.iter().all(|x| x.is_finite()) && q[3] > 0.0) {
            return None;
        }
        brep::Curve::RationalSpline { knots, homogeneous }
    } else {
        let on = |p: &Vec2| cad_geom::sketch::plane_to_world(plane, *p);
        brep::Curve::Spline { knots, points: points.iter().map(on).map(|q| [q.x, q.y, q.z]).collect() }
    };
    (interval[0] < interval[1]).then_some((curve, interval))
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

/// The analytic surface a face lies on, with its outward side: `cad-geom`'s ([`surf_from`]).
pub use cad_geom::surf::Surf;

/// A record frame as `cad-geom`'s axes: its origin, x and y axes.
fn axes(f: &Frame) -> cad_geom::forms::Axes {
    [f.origin, f.x_axis, f.y_axis]
}

/// What surface `surface` is, for a face whose normal out of the material is the surface's own
/// normal when `out` (`None` for a free-form surface). The record's analytic surfaces have their
/// natural normals away from their axis or centre, so a face is convex when its shell uses its
/// natural side. Reads the record's surface and forwards to [`Surf`]'s builders.
pub fn surf_from(surface: &Surface, out: bool) -> Option<Surf> {
    match surface {
        Surface::Plane { origin, u_axis, v_axis } => Surf::plane(*origin, *u_axis, *v_axis, out),
        Surface::PlaneThrough { origin, u_point, v_point } => Surf::plane_through(*origin, *u_point, *v_point, out),
        Surface::Cylinder { frame, radius } => Surf::cylinder(axes(frame), *radius, out),
        Surface::Sphere { frame, radius } => Some(Surf::sphere(frame.origin, *radius, out)),
        Surface::BallPatch { center, radius } => Some(Surf::sphere(*center, *radius, out)),
        Surface::Cone { frame, radius_at_origin, half_angle } => Surf::cone(axes(frame), *radius_at_origin, *half_angle, out),
        Surface::Torus { frame, major_radius, minor_radius, .. } => Surf::torus(axes(frame), *major_radius, *minor_radius, out),
        Surface::Spline { .. }
        | Surface::RationalSpline { .. }
        | Surface::PlacedRevolution { .. }
        | Surface::Blend { .. }
        | Surface::Sweep { .. } => None,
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

/// Heap bytes allocated inside a [`solidcore_record::brep::Curve`] (points/knots/homogeneous buffers).
pub fn record_curve_heap_bytes(curve: &solidcore_record::brep::Curve) -> usize {
    match curve {
        solidcore_record::brep::Curve::Polyline { points } => points.capacity().saturating_mul(std::mem::size_of::<[f64; 3]>()),
        solidcore_record::brep::Curve::Spline { knots, points } => knots
            .capacity()
            .saturating_mul(std::mem::size_of::<f64>())
            .saturating_add(points.capacity().saturating_mul(std::mem::size_of::<[f64; 3]>())),
        solidcore_record::brep::Curve::RationalSpline { knots, homogeneous } => knots
            .capacity()
            .saturating_mul(std::mem::size_of::<f64>())
            .saturating_add(homogeneous.capacity().saturating_mul(std::mem::size_of::<[f64; 4]>())),
        _ => 0,
    }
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

    /// An ellipse and a control point spline of a sketch are the record curves they are on its plane
    /// (here YZ-like: x along world Y, y along world Z), weights carried where they differ.
    #[test]
    fn sketch_ellipses_and_splines_become_their_record_curves() {
        let plane = Plane { origin: Vec3::new(5.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        let v = Vec2::new;
        let frame = brep::Frame { origin: [5.0, 1.0, 2.0], x_axis: [0.0, 0.0, 1.0], y_axis: [0.0, -1.0, 0.0] };
        let ellipse = sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 8.0), 3.0);
        assert_eq!(ellipse, Some((brep::Curve::Ellipse { frame, radii: [6.0, 3.0] }, [0.0, std::f64::consts::TAU])));
        assert_eq!(sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 2.0), 3.0), None);
        assert_eq!(sketch_record_ellipse(&plane, v(1.0, 2.0), v(1.0, 8.0), 0.0), None);

        let (knots, points) = ([0.0, 0.0, 0.0, 2.0, 2.0, 2.0], [v(0.0, 0.0), v(1.0, 2.0), v(3.0, 0.0)]);
        let flat = brep::Curve::Spline { knots: knots.to_vec(), points: vec![[5.0, 0.0, 0.0], [5.0, 1.0, 2.0], [5.0, 3.0, 0.0]] };
        assert_eq!(sketch_record_spline(&plane, 2, &knots, &[1.0; 3], &points), Some((flat, [0.0, 2.0])));
        let homogeneous = vec![[5.0, 0.0, 0.0, 1.0], [2.5, 0.5, 1.0, 0.5], [5.0, 3.0, 0.0, 1.0]];
        let weighted = brep::Curve::RationalSpline { knots: knots.to_vec(), homogeneous };
        // The same curve whatever the scale of its weights, also where a weight times a coordinate
        // is past the largest number.
        for weights in [[1.0, 0.5, 1.0], [2.0, 1.0, 2.0], [1e308, 5e307, 1e308]] {
            assert_eq!(sketch_record_spline(&plane, 2, &knots, &weights, &points), Some((weighted.clone(), [0.0, 2.0])), "{weights:?}");
        }
        for (degree, weights) in [(3, vec![1.0; 3]), (2, vec![1.0; 2]), (2, vec![1.0, 0.0, 1.0]), (usize::MAX, vec![1.0; 3])] {
            assert_eq!(sketch_record_spline(&plane, degree, &knots, &weights, &points), None, "{degree} {weights:?}");
        }
    }
}
