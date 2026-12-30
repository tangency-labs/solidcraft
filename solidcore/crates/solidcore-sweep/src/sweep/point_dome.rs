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
//!
//! A loft can also leave the section more smoothly, or leave it smoothly and still end in a sharp
//! point ([`smooth_wall_net`]). To agree with the section's straight extrusion in `k` derivatives,
//! the wall takes, with `m = k + 1` and `t` from 0 to 1,
//!
//! ```text
//! S(u, t) = F + (1 - t^m) (C(u) - F) + z(t) (apex - F)
//! z(t) = t                        ending in a sharp point
//! z(t) = (m t - t^m) / (m - 1)    ending tangent to the point's plane
//! ```
//!
//! which is polynomial of degree `m` across. Every section is the base scaled about `F`, so the
//! wall never meets itself, and the volume is the base's area times `h` times the integral of
//! `(1 - t^m)^2 z'(t)`.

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
    let net = points
        .iter()
        .flat_map(|&p| [p, p + normal * (apex - p).dot(normal), apex])
        .collect();
    let net_weights = (0..points.len())
        .flat_map(|i| {
            let w = weights.get(i).copied().unwrap_or(1.0);
            [w, w * FRAC_1_SQRT_2, w]
        })
        .collect();
    (net, net_weights)
}

/// The control points and weights of the wall from a curve of a planar section to `apex` that
/// agrees with the section's straight extrusion in the first `order` derivatives (at least 1), and
/// ends there in a sharp point, or, `rounded`, tangent to the plane through `apex` parallel to
/// the section's: `order + 2` across for each of the curve's `points`, evenly spaced along
/// `normal` (the section's unit normal) up to the last, `apex`, each with the point's own weight.
/// A point with no entry in `weights` weighs 1.
pub fn smooth_wall_net(
    points: &[Point3],
    weights: &[f64],
    normal: Vec3,
    apex: Point3,
    order: u32,
    rounded: bool,
) -> (Vec<Point3>, Vec<f64>) {
    let degree = order.saturating_add(1);
    // Rounded, the row before the point already lies in the point's plane.
    let steps = f64::from(if rounded { order.max(1) } else { degree });
    let net = points
        .iter()
        .flat_map(|&p| {
            let rise = normal * (apex - p).dot(normal);
            (0..degree)
                .map(move |row| p + rise * (f64::from(row) / steps))
                .chain([apex])
        })
        .collect();
    let net_weights = (0..points.len())
        .flat_map(|i| {
            let w = weights.get(i).copied().unwrap_or(1.0);
            (0..=degree).map(move |_| w)
        })
        .collect();
    (net, net_weights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smooth_walls_net_rises_in_even_steps_to_the_apex() {
        let normal = Vec3::new(0.0, 0.0, 1.0);
        let apex = Point3::new(1.0, 2.0, 6.0);
        let at = |z: f64| Point3::new(3.0, 0.0, z);
        let net =
            |order, rounded| smooth_wall_net(&[at(0.0)], &[0.5], normal, apex, order, rounded);
        assert_eq!(net(1, false), (vec![at(0.0), at(3.0), apex], vec![0.5; 3]));
        assert_eq!(
            net(2, false),
            (vec![at(0.0), at(2.0), at(4.0), apex], vec![0.5; 4])
        );
        assert_eq!(
            net(2, true),
            (vec![at(0.0), at(3.0), at(6.0), apex], vec![0.5; 4])
        );
        assert_eq!(
            net(3, true),
            (vec![at(0.0), at(2.0), at(4.0), at(6.0), apex], vec![0.5; 5])
        );
    }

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
