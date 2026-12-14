//! Boundary measurements shared by the projected and free patch fits.

use cad_geom::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The loop's area normal and twice its largest radius about its mean point.
pub fn rim_frame(rim: &[Vec3], linear_tolerance: f64) -> Option<(Vec3, f64)> {
    let origin = rim.iter().copied().fold(Vec3::ZERO, |a, b| a + b) / rim.len() as f64;
    let area = rim
        .iter()
        .zip(rim.iter().cycle().skip(1))
        .fold(Vec3::ZERO, |a, (&p, &q)| a + (p - origin).cross(q - origin));
    let up = area.normalized()?;
    let size = 2.0
        * rim
            .iter()
            .map(|&p| p.dist(origin))
            .fold(linear_tolerance, f64::max);
    Some((up, size))
}

/// Whether the adjacent tangents turn, and whether the available support normals disagree.
pub fn corner_conditions(
    directions: Option<(Vec3, Vec3)>,
    normals: Option<(Vec3, Vec3)>,
    turn: f64,
    normal_limit: f64,
) -> (bool, bool) {
    let corner = directions.is_none_or(|(a, b)| a.dot(b) < turn);
    let clash = normals.is_some_and(|(a, b)| a.dot(b).abs() < normal_limit);
    (corner, clash)
}

/// The oriented unit normal of the edge tangent and the direction across the patch.
pub fn station_up(tangent: Vec3, across: Vec3) -> Option<Vec3> {
    tangent.cross(across).normalized()
}
