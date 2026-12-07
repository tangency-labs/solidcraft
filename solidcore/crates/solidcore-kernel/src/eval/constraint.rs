//! Numbers that carry their derivatives (forward-mode automatic differentiation) and the 3D
//! constraint residuals written over them are cad-geom's (`cad_geom::constraint`), re-exported
//! here under their old paths: one implementation, which a sketch solver without a kernel runs
//! too. The helpers on solidcore's plane [`Frame`](super::Frame) stay here.

use crate::math::det;

pub use cad_geom::constraint::*;

/// Three points on a planar arc's circle, starting at the arc's first point.
pub fn arc_circle_points(c: [f64; 2], start: [f64; 2], frame: &super::Frame) -> [[f64; 3]; 3] {
    let [cx, cy] = c;
    let [ax, ay] = start;
    let (dx, dy) = (ax - cx, ay - cy);
    let radius = (dx * dx + dy * dy).sqrt();
    circle_points(
        V::of(plane_point(frame, c)),
        V::of(frame.x_axis),
        V::of(frame.y_axis),
        radius,
        det::atan2(dy, dx),
    )
}

/// Whether two orthonormal planes share a support, allowing 1e-6 mm of height.
pub fn same_plane(a: &super::Frame, b: &super::Frame) -> bool {
    use crate::geom::vector3d::Vec3;
    let vector = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
    crate::geom::plane_height::is_square_plane_at(
        vector(a.origin),
        vector(plane_normal(a)),
        vector(b.origin),
        vector(plane_normal(b)),
        0.0,
        1e-6,
    )
}

/// The normal of an orthonormal plane frame.
pub fn plane_normal(frame: &super::Frame) -> [f64; 3] {
    V::<f64>::of(frame.x_axis).cross(V::of(frame.y_axis)).xyz()
}

/// A point expressed in a plane frame, in the coordinates that frame is defined in.
pub fn plane_point(frame: &super::Frame, [u, v]: [f64; 2]) -> [f64; 3] {
    (V::of(frame.origin) + V::of(frame.x_axis).scale(u) + V::of(frame.y_axis).scale(v)).xyz()
}
