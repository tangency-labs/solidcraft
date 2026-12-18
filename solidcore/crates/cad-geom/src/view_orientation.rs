//! A drawing view's line of sight and its turn in the paper plane, from the view's paper basis.
//! The basis is paper x and paper y; the view looks along `y × x`.

use cad_values::{Vec2, Vec3};

use crate::det;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// Two unit sight directions closer than this (one minus their dot product) are the same view.
const SAME_SIGHT: f64 = 1e-6;

/// The direction a paper basis `(x, y)` looks along: `y × x`.
#[must_use]
pub fn paper_sight(x: Vec3, y: Vec3) -> Vec3 {
    y.cross(x)
}

/// Sight direction and `up` for paper basis `(x, y)` turned anticlockwise by an angle whose sine
/// and cosine are `sin` and `cos`. `up` is `x sin + y cos`, which is paper y at a turn of zero.
#[must_use]
pub fn turned_looking(x: Vec3, y: Vec3, sin: f64, cos: f64) -> (Vec3, Vec3) {
    (paper_sight(x, y), x * sin + y * cos)
}

/// Whether `a` and `b` are the same sight direction.
#[must_use]
pub fn same_sight(a: Vec3, b: Vec3) -> bool {
    a.dot(b) > 1.0 - SAME_SIGHT
}

/// Anticlockwise degrees of paper `y` measured in the basis `(base_x, base_y)`.
#[must_use]
pub fn in_plane_degrees(y: Vec3, base_x: Vec3, base_y: Vec3) -> f64 {
    det::atan2(y.dot(base_x), y.dot(base_y)).to_degrees()
}

/// Why a requested line alignment cannot be resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlignmentRefused(pub &'static str);

impl std::fmt::Display for AlignmentRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for AlignmentRefused {}

/// The longest of the supplied exact straight outer edges. Equal lengths retain their source order.
/// The caller supplies only actual line segments, never display chords or hole boundaries.
pub fn longest_straight(
    edges: impl IntoIterator<Item = [Vec2; 2]>,
) -> Result<[Vec2; 2], AlignmentRefused> {
    let mut best = None;
    for edge in edges {
        let [a, b] = edge;
        let length = (b - a).len();
        if !edge.iter().all(|p| p.is_finite()) || !length.is_finite() {
            return Err(AlignmentRefused("the outer edge is not finite"));
        }
        if length > 0.0 && best.as_ref().is_none_or(|(_, previous)| length > *previous) {
            best = Some((edge, length));
        }
    }
    best.map(|(edge, _)| edge)
        .ok_or(AlignmentRefused("the flat has no straight outer edge"))
}

/// Additional rotation for `edge` to lie horizontal (`vertical` false) or vertical on paper.
/// `quarter` is the legacy flat turn, `rotation` its existing additional turn, all in degrees.
/// The two undirected solutions differ by 180 degrees; choose the one nearest the current pose.
/// At an exact quarter-turn tie, choose the clockwise solution. The caller applies saved rounding.
pub fn aligned_rotation(
    edge: [Vec2; 2],
    vertical: bool,
    quarter: f64,
    rotation: f64,
) -> Result<f64, AlignmentRefused> {
    let [a, b] = edge;
    let delta = b - a;
    if !edge.iter().all(|p| p.is_finite())
        || !delta.is_finite()
        || !quarter.is_finite()
        || !rotation.is_finite()
    {
        return Err(AlignmentRefused("the alignment is not finite"));
    }
    if delta == Vec2::ZERO {
        return Err(AlignmentRefused("the selected line has no direction"));
    }
    let target = if vertical { 90.0 } else { 0.0 };
    let angle = det::atan2(delta.y, delta.x).to_degrees();
    let current = quarter.rem_euclid(360.0) + rotation.rem_euclid(360.0);
    let by = (target - angle - current + 90.0).rem_euclid(180.0) - 90.0;
    Ok((rotation.rem_euclid(360.0) + by).rem_euclid(360.0))
}

/// How squarely a view looks at a plane: the absolute cosine between the view's `sight` and the
/// plane's unit `normal`, 1 face on and 0 edge on.
#[must_use]
pub fn facing_cos(sight: Vec3, normal: Vec3) -> f64 {
    sight.dot(normal).abs()
}

#[cfg(test)]
mod tests {
    use cad_values::{Vec2, Vec3};

    use super::{
        aligned_rotation, facing_cos, in_plane_degrees, longest_straight, paper_sight, same_sight,
        turned_looking,
    };

    #[test]
    fn a_quarter_turn_of_the_front_basis_looks_along_y_with_x_up() {
        let (direction, up) = turned_looking(Vec3::X, Vec3::Z, 1.0, 0.0);
        assert_eq!(direction, Vec3::Y);
        assert_eq!(up, Vec3::X);
        assert!(same_sight(paper_sight(Vec3::X, Vec3::Z), direction));
        assert!(!same_sight(direction, Vec3::Z));
        assert_eq!(in_plane_degrees(up, Vec3::X, Vec3::Z), 90.0);

        let (direction, up) = turned_looking(Vec3::X, Vec3::Z, 0.0, 1.0);
        assert_eq!(direction, Vec3::Y);
        assert_eq!(up, Vec3::Z);
        assert_eq!(in_plane_degrees(up, Vec3::X, Vec3::Z), 0.0);
    }
    #[test]
    fn line_alignment_keeps_the_nearest_half_turn_and_existing_quarter_turn() {
        let edge = [Vec2::ZERO, Vec2::new(1.0, 1.0)];
        for (vertical, quarter, current, expected) in [
            (false, 0.0, 0.0, 315.0),
            (true, 0.0, 0.0, 45.0),
            (false, 90.0, 0.0, 45.0),
            (false, 0.0, 200.0, 135.0),
            (false, 0.0, 720.0, 315.0),
        ] {
            for selected in [edge, [edge[1], edge[0]]] {
                assert_eq!(
                    aligned_rotation(selected, vertical, quarter, current).unwrap(),
                    expected
                );
            }
        }
        assert_eq!(
            aligned_rotation([Vec2::ZERO, Vec2::Y], false, 0.0, 0.0).unwrap(),
            270.0,
            "clockwise at a tie"
        );
    }

    #[test]
    fn longest_straight_keeps_source_order_at_equal_lengths_and_rejects_bad_lines() {
        let first = [Vec2::ZERO, Vec2::new(3.0, 4.0)];
        let same = [Vec2::ZERO, Vec2::new(0.0, 5.0)];
        assert_eq!(
            longest_straight([[Vec2::ZERO; 2], first, same]).unwrap(),
            first
        );
        assert!(longest_straight([]).is_err());
        assert!(longest_straight([[Vec2::ZERO; 2]]).is_err());
        assert!(longest_straight([first, [Vec2::ZERO, Vec2::new(f64::INFINITY, 0.0)]]).is_err());
        assert!(aligned_rotation([Vec2::ZERO; 2], false, 0.0, 0.0).is_err());
        assert!(aligned_rotation(first, false, f64::NAN, 0.0).is_err());
        assert!(aligned_rotation(first, false, 0.0, f64::INFINITY).is_err());
    }

    #[test]
    fn facing_cos_is_one_face_on_and_zero_edge_on() {
        assert!((facing_cos(Vec3::new(0.0, 0.0, -1.0), Vec3::Z) - 1.0).abs() < 1e-12);
        assert!(facing_cos(Vec3::Z, Vec3::X).abs() < 1e-12);
    }
}
