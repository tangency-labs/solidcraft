//! Points, boxes and directions in space, by their coordinates: how large a box is, whether two points
//! are one, the ways square to a direction. Moved here unchanged from the code that uses them,
//! operation for operation, so its results are bit-identical. Differences and middles of points are
//! the operators of [`Vec3`].

use cad_values::{Vec2, Vec3};

use crate::about_line::off_line;
use crate::vec_geom::Vec3Geom;

/// The three sides of the box from `min` to `max` together.
#[must_use]
pub fn sides(min: Vec3, max: Vec3) -> f64 {
    (max.x - min.x) + (max.y - min.y) + (max.z - min.z)
}

/// `start` and the three sides of the box from `min` to `max`, added to it one after the other.
#[must_use]
pub fn sides_past(start: f64, min: Vec3, max: Vec3) -> f64 {
    start + (max.x - min.x) + (max.y - min.y) + (max.z - min.z)
}

/// The least of `least` and the three sides of the box from `min` to `max`.
#[must_use]
pub fn thinnest_side(least: f64, min: Vec3, max: Vec3) -> f64 {
    least
        .min(max.x - min.x)
        .min(max.y - min.y)
        .min(max.z - min.z)
}

/// A length no shorter than from any plane through the origin to any point of the box from `min` to
/// `max`: its three sides, and its coordinate farthest from 0.
#[must_use]
pub fn reach_through(min: Vec3, max: Vec3) -> f64 {
    (max.x - min.x).abs()
        + (max.y - min.y).abs()
        + (max.z - min.z).abs()
        + [min.x, min.y, min.z, max.x, max.y, max.z]
            .iter()
            .fold(0.0_f64, |m, c| m.max(c.abs()))
}

/// Whether `p` and `q` stand no more than `tol` apart along each axis.
#[must_use]
pub fn within(p: Vec3, q: Vec3, tol: f64) -> bool {
    (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol && (p.z - q.z).abs() <= tol
}

/// Whether `p` and `q` stand less than `tol` apart along each axis.
#[must_use]
pub fn nearer(p: Vec3, q: Vec3, tol: f64) -> bool {
    (p.x - q.x).abs() < tol && (p.y - q.y).abs() < tol && (p.z - q.z).abs() < tol
}

/// The direction `v`, given in a plane, in space: `x` and `y` are the plane's axes.
#[must_use]
pub fn in_axes([x, y]: [Vec3; 2], v: Vec2) -> Vec3 {
    x * v.x + y * v.y
}

/// The point `v` of the plane through `origin` with the axes `x` and `y`, in space.
#[must_use]
pub fn placed(origin: Vec3, [x, y]: [Vec3; 2], v: Vec2) -> Vec3 {
    origin + x * v.x + y * v.y
}

/// The unit direction square to both `a` and `b`. `None` where they run along one line.
#[must_use]
pub fn square_to_both(a: Vec3, b: Vec3) -> Option<Vec3> {
    a.cross(b).normalized()
}

/// The unit way `out` from an axis, and the way round the unit `axis` there. `None` for no length.
#[must_use]
pub fn spoke(out: Vec3, axis: Vec3) -> Option<[Vec3; 2]> {
    let out = out.normalized()?;
    Some([out, axis.cross(out)])
}

/// A direction in the plane square to the unit `normal`, and the one square to both. The first leans
/// by the parts `cos` and `sin` of a unit off a direction chosen from the design axes, so that it runs
/// along few edges.
#[must_use]
pub fn slanting(normal: Vec3, [cos, sin]: [f64; 2]) -> Option<[Vec3; 2]> {
    let seed = if normal.x.abs() < 0.8 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let u = normal.cross(seed).normalized()?;
    let ahead = u * cos + normal.cross(u) * sin;
    Some([ahead, normal.cross(ahead)])
}

/// The unit way of `run` square to the unit `side`, and the one across both (right-handed: along,
/// `side`, across). A `run` of no length, or along `side`, takes the design axis least along `side`.
#[must_use]
pub fn axes_beside(run: Vec3, side: Vec3) -> [Vec3; 2] {
    let mut u = off_line(run, Vec3::ZERO, side);
    if u.len() <= 1e-9 * (1.0 + run.len()) {
        let [x, y, z] = <[f64; 3]>::from(side).map(f64::abs);
        let axis = if x <= y && x <= z {
            Vec3::X
        } else if y <= z {
            Vec3::Y
        } else {
            Vec3::Z
        };
        u = off_line(axis, Vec3::ZERO, side);
    }
    let u = u.normalized().unwrap_or(Vec3::X);
    [u, u.cross(side)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [Vec3; 2], b: [Vec3; 2]) -> bool {
        within(a[0], b[0], 1e-12) && within(a[1], b[1], 1e-12)
    }

    #[test]
    fn a_box_is_measured_by_its_sides() {
        // 2, 3 and 4 long
        let (min, max) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(3.0, 5.0, 7.0));
        assert_eq!(sides(min, max), 9.0);
        assert_eq!(sides_past(1.5, min, max), 10.5);
        assert_eq!(thinnest_side(f64::INFINITY, min, max), 2.0);
        assert_eq!(thinnest_side(1.0, min, max), 1.0);
        // 9 and the 7; 11 + 3 + 4 and the 8 below 0
        assert_eq!(reach_through(min, max), 16.0);
        assert_eq!(reach_through(Vec3::new(-8.0, 2.0, 3.0), max), 26.0);
    }

    #[test]
    fn two_points_are_one_within_a_tolerance() {
        let (p, q) = (Vec3::ZERO, Vec3::new(1.0, -1.0, 0.5));
        assert!(within(p, q, 1.0) && !within(p, q, 0.9));
        assert!(nearer(p, q, 1.5) && !nearer(p, q, 1.0));
    }

    #[test]
    fn a_plane_s_points_are_placed_in_space() {
        // across is y and up is z: 3 across and 4 up
        let (axes, v) = ([Vec3::Y, Vec3::Z], Vec2::new(3.0, 4.0));
        assert_eq!(in_axes(axes, v), Vec3::new(0.0, 3.0, 4.0));
        let from = Vec3::new(1.0, 1.0, 1.0);
        assert_eq!(placed(from, axes, v), Vec3::new(1.0, 4.0, 5.0));
    }

    #[test]
    fn ways_square_to_a_direction() {
        assert_eq!(square_to_both(Vec3::X * 2.0, Vec3::Y * 3.0), Some(Vec3::Z));
        assert_eq!(square_to_both(Vec3::X, Vec3::X * 3.0), None);
        // (3, 0, 4) is 5 long; y cross (0.6, 0, 0.8) is (0.8, 0, -0.6)
        let round = spoke(Vec3::new(3.0, 0.0, 4.0), Vec3::Y).unwrap();
        let by_hand = [Vec3::new(0.6, 0.0, 0.8), Vec3::new(0.8, 0.0, -0.6)];
        assert!(close(round, by_hand));
        assert_eq!(spoke(Vec3::ZERO, Vec3::Y), None);
    }

    #[test]
    fn a_slanting_way_lies_in_its_plane() {
        // z cross x is y, z cross y is -x: 0.6 of the one and 0.8 of the other
        let flat = slanting(Vec3::Z, [0.6, 0.8]).unwrap();
        let by_hand = [Vec3::new(-0.8, 0.6, 0.0), Vec3::new(-0.6, -0.8, 0.0)];
        assert!(close(flat, by_hand));
        // along x the seed is y: x cross y is z, x cross z is -y
        let upright = slanting(Vec3::X, [0.6, 0.8]).unwrap();
        let by_hand = [Vec3::new(0.0, -0.8, 0.6), Vec3::new(0.0, -0.6, -0.8)];
        assert!(close(upright, by_hand));
    }

    #[test]
    fn a_run_s_axes_stand_beside_its_side() {
        // (3, 0, 4) less its 4 along z is along x; x cross z is -y
        let by_hand = [Vec3::X, -Vec3::Y];
        let run = Vec3::new(3.0, 0.0, 4.0);
        assert!(close(axes_beside(run, Vec3::Z), by_hand));
        // along its side, or no run: x is the first axis with nothing along z
        assert!(close(axes_beside(Vec3::Z * 4.0, Vec3::Z), by_hand));
        assert!(close(axes_beside(Vec3::ZERO, Vec3::Z), by_hand));
    }
}
