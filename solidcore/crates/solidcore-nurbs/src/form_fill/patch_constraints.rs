//! Boundary measurements shared by trimmed patch fits.

use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The tangential and transverse components of a derivative that leaves the rim
/// into the patch. A derivative pointing back into the support cannot set a target.
pub fn leaving_derivative(derivative: Vec3, normal: Vec3, leave: Vec3) -> Option<[f64; 2]> {
    let ahead = derivative.dot(leave);
    (ahead > 0.0).then(|| [derivative.dot(normal.cross(leave)), ahead])
}

/// The parameter direction for the orthogonal projection of a model-space
/// direction onto the fitted surface's tangent plane.
pub fn projected_direction([su, sv]: [Vec3; 2], leave: Vec3) -> Option<[f64; 2]> {
    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = e * g - f * f;
    if !(det > 0.0) {
        return None;
    }
    let (x, y) = (leave.dot(su), leave.dot(sv));
    Some([(g * x - f * y) / det, (e * y - f * x) / det])
}

/// Absolute jump in normal curvature along a parameter direction, with the
/// two normals oriented alike. A zero-speed direction has no measurement.
pub fn curvature_jump(
    [su, sv]: [Vec3; 2],
    [uu, uv, vv]: [Vec3; 3],
    [u, v]: [f64; 2],
    [normal, wanted]: [Vec3; 2],
    bend: Vec3,
) -> Option<f64> {
    let first = su * u + sv * v;
    let second = uu * (u * u) + uv * (2.0 * u * v) + vv * (v * v);
    let speed2 = first.dot(first);
    (speed2 > 0.0).then(|| (normal.dot(second) / speed2 - wanted.dot(bend)).abs())
}

/// Position in the height chart of a matched patch, including height over
/// the chart plane.
pub fn height_coordinates(point: Vec3, origin: Vec3, [x, y, normal]: [Vec3; 3]) -> ([f64; 2], f64) {
    let offset = point - origin;
    (in_plane_coordinates(offset, [x, y]), offset.dot(normal))
}

/// Coordinates of a vector projected into the matched patch's chart plane.
pub fn in_plane_coordinates(vector: Vec3, [x, y]: [Vec3; 2]) -> [f64; 2] {
    [vector.dot(x), vector.dot(y)]
}

/// The chord length of a constrained side if its samples are in the support
/// plane, to the planar-transition tolerance relative to that chord.
pub fn planar_side_extent(
    start: Vec3,
    end: Vec3,
    normal: Vec3,
    mut samples: impl Iterator<Item = Vec3>,
) -> Option<f64> {
    let extent = start.dist(end);
    if extent <= 0.0 || samples.any(|p| (p - start).dot(normal).abs() > 1e-10 * extent) {
        return None;
    }
    Some(extent)
}

/// Whether a chord at a transition corner leaves the support's tangent plane
/// by more than the permitted angle, expressed as its sine.
pub fn leaves_support_plane(from: Vec3, to: Vec3, normal: Vec3, angle_sine: f64) -> bool {
    (from - to)
        .normalized()
        .is_some_and(|d| d.dot(normal).abs() > angle_sine)
}
