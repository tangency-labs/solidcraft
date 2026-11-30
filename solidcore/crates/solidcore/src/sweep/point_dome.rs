//! Not upstream: the control net of a wall that rounds a planar section into a point.
//!
//! A loft to a point with a tangent tip closes in a dome: every wall leaves the section square
//! to its plane and reaches the point tangent to the plane through it parallel to the section's.
//! With `n` the section's unit normal and `F` the point's foot on the section's plane, the wall
//! over a curve `C(u)` of the section is
//!
//! ```text
//! S(u, t) = F + cos t (C(u) - F) + sin t (apex - F),   t in [0, pi / 2]
//! ```
//!
//! a quarter ellipse from `C(u)` to the point for every `u`. As a rational quadratic across, its
//! rows are the curve's control points `P[i]`, the same moved along `n` into the point's plane,
//! and the point, with the curve's weights times `1, 1/sqrt 2, 1` ([`dome_wall_net`]). The
//! section at height `z` of `h = |apex - F|` is the base scaled about `F` by
//! `sqrt(1 - (z / h)^2)`, so the dome's volume is 2/3 of the base's area times `h`.

use core::f64::consts::FRAC_1_SQRT_2;

use crate::math::{Point3, Vec3};

/// The control points and weights of the wall from a curve of a planar section to `apex`, three
/// across for each of the curve's `points`: the point, the same moved along `normal` (the
/// section's unit normal) into the plane through `apex`, and `apex`, with the point's weight
/// times `1, 1/sqrt 2, 1`. A point with no entry in `weights` weighs 1.
pub fn dome_wall_net(
    points: &[Point3],
    weights: &[f64],
    normal: Vec3,
    apex: Point3,
) -> (Vec<Point3>, Vec<f64>) {
    let mut net = Vec::with_capacity(points.len() * 3);
    let mut net_weights = Vec::with_capacity(points.len() * 3);
    for (i, &p) in points.iter().enumerate() {
        let w = weights.get(i).copied().unwrap_or(1.0);
        net.extend([p, p + normal * (apex - p).dot(normal), apex]);
        net_weights.extend([w, w * FRAC_1_SQRT_2, w]);
    }
    (net, net_weights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walls_net_lifts_each_point_into_the_apexs_plane() {
        let normal = Vec3::new(0.0, 0.0, 1.0);
        let apex = Point3::new(1.0, 2.0, 5.0);
        let points = [Point3::new(3.0, 0.0, 0.0), Point3::new(0.0, 4.0, 0.0)];
        let (net, weights) = dome_wall_net(&points, &[1.0, 0.5], normal, apex);
        assert_eq!(
            net,
            vec![
                points[0],
                Point3::new(3.0, 0.0, 5.0),
                apex,
                points[1],
                Point3::new(0.0, 4.0, 5.0),
                apex,
            ]
        );
        assert_eq!(
            weights,
            vec![1.0, FRAC_1_SQRT_2, 1.0, 0.5, 0.5 * FRAC_1_SQRT_2, 0.5]
        );
        // no weights: every point weighs 1
        assert_eq!(
            dome_wall_net(&points, &[], normal, apex).1[3..],
            [1.0, FRAC_1_SQRT_2, 1.0]
        );
    }
}
