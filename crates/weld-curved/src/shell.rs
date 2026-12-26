//! The bead's faces as the sewing takes them: a leg's piece on its part's own plane or cylinder,
//! a strip of the bead's face ruled between two of its curves, and a flat end.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{EdgeSpec, FaceSpec, SurfSpec};

use crate::fit::{ends, points_of};
use crate::surf::Surf;

/// How far (radians) before a cylinder face's first point its surface is taken to start.
const MARGIN: f64 = 0.05;

/// The loop `edges` (each starting where the one before ends) turned to run counter-clockwise
/// about `outward`. `None` for a loop with no area.
pub(crate) fn orient(edges: Vec<EdgeSpec>, outward: Vec3) -> Option<Vec<EdgeSpec>> {
    let points: Vec<Vec3> = edges.iter().flat_map(points_of).collect();
    let mean = points.iter().fold(Vec3::ZERO, |sum, p| sum + *p) / points.len().max(1) as f64;
    let mut area = Vec3::ZERO;
    for (i, p) in points.iter().enumerate() {
        let next = points.get(i + 1).or(points.first())?;
        area += (*p - mean).cross(*next - mean);
    }
    if !(area.len() > 1e-12) {
        return None;
    }
    if area.dot(outward) >= 0.0 {
        return Some(edges);
    }
    Some(edges.iter().rev().map(EdgeSpec::reversed).collect())
}

/// A face of the bead lying on a part's own surface `surf`, bounded by `edges`; `inside` is a
/// point near the face's middle. The bead's material is on the far side of the part's surface,
/// so the face looks into the part.
pub(crate) fn stock_face(surf: &Surf, edges: Vec<EdgeSpec>, inside: Vec3) -> Option<FaceSpec> {
    let p = surf.onto(inside);
    let outward = -surf.normal(p)?;
    let edges = orient(edges, outward)?;
    match *surf {
        Surf::Plane { .. } => Some(FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None }),
        Surf::Cylinder { origin, axis, radius, .. } => {
            let v = p - origin;
            let h = v.dot(axis);
            let e1 = (v - axis * h).normalized()?;
            let e2 = axis.cross(e1);
            // How far round the axis the face reaches, either way from its middle.
            let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
            for q in edges.iter().flat_map(points_of) {
                let w = q - origin;
                let angle = w.dot(e2).det_atan2(w.dot(e1));
                lo = lo.min(angle);
                hi = hi.max(angle);
            }
            // The surface starts on a ruling a little before the face, as the sewing's own
            // cylinder faces start on their first edge.
            let (sin, cos) = (lo - MARGIN).det_sin_cos();
            let a = origin + axis * h + (e1 * cos + e2 * sin) * radius;
            let surface = SurfSpec::Revolved { a, b: a + axis * radius.max(10.0), axis_origin: origin, axis, angle: hi - lo + 2.0 * MARGIN };
            Some(FaceSpec { loops: vec![edges], surface, probe: Some((p, outward)) })
        }
    }
}

/// A strip of the bead's face, ruled between the curves `a` and `b` (two chains of as many
/// pieces, running the same way); `probe` is a point of it and `outward` the way out of the bead
/// there.
pub(crate) fn strip(a: &EdgeSpec, b: &EdgeSpec, probe: Vec3, outward: Vec3) -> Option<FaceSpec> {
    let ((a0, a1), (b0, b1)) = (ends(a)?, ends(b)?);
    let edges = vec![a.clone(), EdgeSpec::Line { a: a1, b: b1 }, b.reversed(), EdgeSpec::Line { a: b0, b: a0 }];
    Some(FaceSpec { loops: vec![orient(edges, outward)?], surface: SurfSpec::Ruled { a: a.clone(), b: b.clone() }, probe: Some((probe, outward)) })
}

/// A flat end of the bead, bounded by `edges`, looking along `outward`.
pub(crate) fn cap(edges: Vec<EdgeSpec>, outward: Vec3) -> Option<FaceSpec> {
    Some(FaceSpec { loops: vec![orient(edges, outward)?], surface: SurfSpec::Plane, probe: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_is_turned_to_run_counter_clockwise_about_the_way_out() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let square = vec![line(p(0., 0.), p(1., 0.)), line(p(1., 0.), p(1., 1.)), line(p(1., 1.), p(0., 1.)), line(p(0., 1.), p(0., 0.))];
        assert_eq!(orient(square.clone(), Vec3::Z), Some(square.clone()));
        let turned = orient(square.clone(), -Vec3::Z).unwrap();
        assert_eq!(turned[0], line(p(0., 0.), p(0., 1.)));
        assert_eq!(turned[3], line(p(1., 0.), p(0., 0.)));
        let flat = vec![line(p(0., 0.), p(1., 0.)), line(p(1., 0.), p(0., 0.))];
        assert_eq!(orient(flat, Vec3::Z), None);
    }

    /// A face on a post's cylinder starts its surface on a ruling just before the face and looks
    /// into the post.
    #[test]
    fn a_face_on_a_cylinder_looks_into_its_part() {
        let surf = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let at = |angle: f64, z: f64| Vec3::new(19.0 * angle.det_cos(), 19.0 * angle.det_sin(), z);
        let arc = |a: f64, b: f64, z: f64| EdgeSpec::Arc { a: at(a, z), b: at(b, z), mid: at(0.5 * (a + b), z) };
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let edges = vec![arc(0.2, 0.6, 0.0), line(at(0.6, 0.0), at(0.6, 4.0)), arc(0.6, 0.2, 4.0), line(at(0.2, 4.0), at(0.2, 0.0))];
        let face = stock_face(&surf, edges, at(0.4, 2.0) + at(0.4, 0.0) * 0.01).unwrap();
        let (probe, outward) = face.probe.unwrap();
        assert!((probe - at(0.4, 2.0)).len() < 1e-9 && (outward + at(0.4, 0.0) / 19.0).len() < 1e-9);
        // Given counter-clockwise seen from outside the post, the loop is turned round: up the
        // near ruling, then along the top the way the bottom ran.
        assert_eq!(face.loops[0][0], line(at(0.2, 0.0), at(0.2, 4.0)));
        assert_eq!(face.loops[0][1], arc(0.2, 0.6, 4.0));
        let SurfSpec::Revolved { a, b, angle, .. } = face.surface else { panic!() };
        assert!((a - at(0.2 - MARGIN, 2.0)).len() < 1e-9 && ((b - a) - Vec3::Z * 19.0).len() < 1e-9);
        assert!((angle - (0.4 + 2.0 * MARGIN)).abs() < 1e-9);
    }
}
