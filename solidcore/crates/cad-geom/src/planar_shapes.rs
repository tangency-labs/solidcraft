//! Shapes that lie in one plane: the middle of two points, the way out of a polygon square to a side,
//! and the plane of a net of points that is flat.

use cad_values::{Plane, Vec2, Vec3};

use crate::prelude::*;

/// The point halfway between `a` and `b`, each coordinate the half of their sum.
#[must_use]
pub fn middle_of(a: Vec2, b: Vec2) -> Vec2 {
    Vec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
}

/// The unit way out of a polygon square to its side from `a` to `b`: the side's right where the
/// polygon runs counter-clockwise (`ccw`), else its left. `None` for a side no longer than `least`.
#[must_use]
pub fn way_out(a: Vec2, b: Vec2, ccw: bool, least: f64) -> Option<Vec2> {
    let d = b - a;
    let long = d.length();
    if long <= least {
        return None;
    }
    let turn = if ccw { 1.0 } else { -1.0 };
    Some(Vec2::new(turn * d.y / long, -turn * d.x / long))
}

/// The plane a net of points (rows along v, one after the other along u) lies in, facing as a
/// surface with these control points and equal weights does: through the first point, its x along
/// the sum of the net's steps along u. `None` where a point stands more than `tol` off it, or where
/// the net may fold over.
///
/// The surface's derivatives are positive sums of the net's steps along u and along v. Where every
/// step along v lies less than half a turn counter-clockwise of every step along u, the normal
/// keeps one side everywhere.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(.. > 0.0)`: a NaN is refused
pub fn flat_net(net: &[Vec<Vec3>], tol: f64) -> Option<Plane> {
    let along_v: Vec<Vec3> = net
        .iter()
        .flat_map(|row| row.iter().zip(row.iter().skip(1)).map(|(a, b)| *b - *a))
        .collect();
    let along_u: Vec<Vec3> = net
        .iter()
        .zip(net.iter().skip(1))
        .flat_map(|(p, q)| p.iter().zip(q).map(|(a, b)| *b - *a))
        .collect();
    let sum = |steps: &[Vec3]| steps.iter().fold(Vec3::ZERO, |s, d| s + *d);
    let u = sum(&along_u).normalized()?;
    let n = u.cross(sum(&along_v)).normalized()?;
    let origin = *net.first()?.first()?;
    let off = |p: &Vec3| (*p - origin).dot(n).abs();
    if !net.iter().flatten().all(|p| off(p) <= tol) {
        return None;
    }
    let turns = |a: Vec3, b: Vec3| a.cross(b).dot(n) > 0.0;
    // The steps furthest clockwise and counter-clockwise, all within a quarter turn of the first.
    let fan = |steps: &[Vec3]| -> Option<[Vec3; 2]> {
        let first = *steps.first()?;
        let (mut low, mut high) = (first, first);
        for &d in steps {
            if !(d.dot(first) > 0.0) {
                return None;
            }
            if turns(d, low) {
                low = d;
            }
            if turns(high, d) {
                high = d;
            }
        }
        Some([low, high])
    };
    let ([u_low, u_high], [v_low, v_high]) = (fan(&along_u)?, fan(&along_v)?);
    if !(turns(u_high, v_low) && turns(u_low, v_low) && turns(u_low, v_high)) {
        return None;
    }
    Some(Plane {
        origin,
        x: u,
        y: n.cross(u),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn the_middle_is_the_half_of_the_sum() {
        assert_eq!(middle_of(p(1.0, 2.0), p(4.0, -6.0)), p(2.5, -2.0));
    }

    /// Out of a side 4 across and 3 up, 5 long, is (3, -4) / 5 on its right and the opposite on its
    /// left.
    #[test]
    fn the_way_out_of_a_side_is_square_to_it() {
        let (o, slope) = (p(0.0, 0.0), p(4.0, 3.0));
        assert_eq!(way_out(o, slope, true, 0.0), Some(p(0.6, -0.8)));
        assert_eq!(way_out(o, slope, false, 0.0), Some(p(-0.6, 0.8)));
        assert_eq!(way_out(o, slope, true, 5.0), None);
    }

    /// A 10 by 10 square at height 5, u along x and v along y, faces up. With a corner lifted by
    /// 0.001 it is flat within 0.01, not within 1e-7. With its last corner drawn in to (3, 3) it is
    /// folded: the steps there, (3, -7) along u and (-7, 3) along v, turn clockwise
    /// (3 * 3 - 7 * 7 < 0).
    #[test]
    fn a_flat_net_gives_its_plane() {
        let v = Vec3::new;
        let net = |last: Vec3| {
            [
                vec![v(0.0, 0.0, 5.0), v(0.0, 10.0, 5.0)],
                vec![v(10.0, 0.0, 5.0), last],
            ]
        };
        let square = Plane {
            origin: v(0.0, 0.0, 5.0),
            x: Vec3::X,
            y: Vec3::Y,
        };
        assert_eq!(flat_net(&net(v(10.0, 10.0, 5.0)), 1e-7), Some(square));
        assert_eq!(flat_net(&net(v(10.0, 10.0, 5.001)), 1e-7), None);
        assert!(flat_net(&net(v(10.0, 10.0, 5.001)), 0.01).is_some());
        assert_eq!(flat_net(&net(v(3.0, 3.0, 5.0)), 1e-7), None);
        assert_eq!(flat_net(&[vec![v(0.0, 0.0, 0.0)]], 1e-7), None);
    }
}
