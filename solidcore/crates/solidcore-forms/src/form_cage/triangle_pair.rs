//! Join triangles: how two triangles that share an edge would look as one four-sided face.

use super::{bad, MAX_FACES};
use solidcore_kernel::{Result, Vec3};
use std::f64::consts::FRAC_PI_2;

/// The shape of two triangles as one four-sided face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PairShape {
    /// The angle between the two triangles across the edge they share, in radians: 0 where they
    /// lie flat.
    pub fold: f64,
    /// How far the corner that differs most from a right angle differs from it, in radians.
    pub skew: f64,
}

/// The shape of each of `pairs`: the four corners in order around the face, of which the first
/// and the third are the ends of the edge the triangles share. None where a triangle has no area.
///
/// # Errors
/// More pairs than a cage has room for, and a corner that is no point.
pub fn pair_shapes(points: &[Vec3], pairs: &[[usize; 4]]) -> Result<Vec<Option<PairShape>>> {
    if pairs.len() > 2 * MAX_FACES {
        return Err(bad("too many pairs of triangles"));
    }
    pairs
        .iter()
        .map(|corners| {
            let mut at = [Vec3::ZERO; 4];
            for (at, &id) in at.iter_mut().zip(corners) {
                *at = *points
                    .get(id)
                    .ok_or_else(|| bad("a corner is no point of the cage"))?;
            }
            Ok(shape(at))
        })
        .collect()
}

fn shape([a, b, c, d]: [Vec3; 4]) -> Option<PairShape> {
    let angle = |u: Vec3, v: Vec3| u.angle_between(v).ok();
    let corners = [
        angle(b - a, c - a)? + angle(c - a, d - a)?,
        angle(a - b, c - b)?,
        angle(b - c, a - c)? + angle(a - c, d - c)?,
        angle(c - d, a - d)?,
    ];
    Some(PairShape {
        fold: angle((b - a).cross(c - a), (c - a).cross(d - a))?,
        skew: corners
            .into_iter()
            .map(|corner| (corner - FRAC_PI_2).abs())
            .fold(0.0, f64::max),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_kernel::math::det;

    fn one(points: [[f64; 3]; 4]) -> Option<PairShape> {
        let points = points.map(|[x, y, z]| Vec3::new(x, y, z));
        pair_shapes(&points, &[[0, 1, 2, 3]]).unwrap()[0]
    }
    fn close(shape: Option<PairShape>, fold: f64, skew: f64) {
        let shape = shape.unwrap();
        assert!(
            (shape.fold.to_degrees() - fold).abs() < 1e-9
                && (shape.skew.to_degrees() - skew).abs() < 1e-9,
            "{shape:?}"
        );
    }

    #[test]
    fn a_flat_pair_has_no_fold_and_its_worst_corner_counts() {
        // A rectangle, whichever of its diagonals the triangles share, and one a hundred times longer.
        close(
            one([[0., 0., 0.], [4., 0., 0.], [4., 3., 0.], [0., 3., 0.]]),
            0.0,
            0.0,
        );
        close(
            one([[4., 0., 0.], [4., 3., 0.], [0., 3., 0.], [0., 0., 0.]]),
            0.0,
            0.0,
        );
        close(
            one([[0., 0., 0.], [400., 0., 0.], [400., 3., 0.], [0., 3., 0.]]),
            0.0,
            0.0,
        );
        // Two halves of a rhombus with corners of 60° and 120°.
        let h = 3f64.sqrt();
        close(
            one([[-1., 0., 0.], [0., -h, 0.], [1., 0., 0.], [0., h, 0.]]),
            0.0,
            30.0,
        );
        // Two triangles that make a bigger one: a straight corner.
        close(
            one([[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [-2., 0., 0.]]),
            0.0,
            90.0,
        );
        // One that bends inwards, at 270°.
        close(
            one([[0., 0., 0.], [1., -1., 0.], [0., 3., 0.], [-1., -1., 0.]]),
            0.0,
            180.0,
        );
    }

    #[test]
    fn a_folded_pair_has_the_angle_between_its_sides() {
        for degrees in [0.001, 30.0, 90.0, 179.0] {
            let (sin, cos) = det::sin_cos(f64::to_radians(degrees));
            let folded = one([[0., 0., 0.], [1., -1., 0.], [2., 0., 0.], [1., cos, sin]]).unwrap();
            assert!(
                (folded.fold.to_degrees() - degrees).abs() < 1e-9,
                "{degrees} {folded:?}"
            );
            assert!(folded.skew < 1e-9, "{folded:?}");
        }
    }

    #[test]
    fn a_triangle_without_area_makes_no_pair_and_bad_corners_are_refused() {
        assert_eq!(
            one([[0., 0., 0.], [1., 0., 0.], [2., 0., 0.], [1., 1., 0.]]),
            None
        );
        assert_eq!(
            one([[0., 0., 0.], [1., -1., 0.], [0., 0., 0.], [1., 1., 0.]]),
            None
        );
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y];
        assert!(pair_shapes(&points, &[[0, 1, 2, 3]]).is_err());
        assert!(pair_shapes(&points, &vec![[0, 1, 2, 0]; 2 * MAX_FACES + 1]).is_err());
        assert_eq!(pair_shapes(&points, &[]).unwrap(), []);
    }
}
