//! Where the closed circular edges of a turned part start.
//!
//! A face round an axis (a cylinder, a cone, a torus) between two whole circles gets its seam from
//! the start of one circle to the start of the other. The seam lies in the face only where both
//! starts lie in one half plane from the face's axis. Circles fitted to measured points are off
//! their axis by part of the fit's tolerance, and so are their starts: a seam between them runs a
//! little beside its half plane, and a solid check refuses the face for it (#36008). A start may
//! lie anywhere on its circle, though, so it can be put exactly where the seam needs it.

use crate::vector::{add, cross, dot, length, non_negative_sqrt, scaled, sub, unit};

/// A start this near its half plane (mm) is on it and stays, bit for bit.
const ON: f64 = 1e-10;

/// A closed circular edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rim {
    /// The circle's centre.
    pub centre: [f64; 3],
    /// The circle's axis, a unit vector.
    pub axis: [f64; 3],
    /// The circle's radius (mm).
    pub radius: f64,
    /// The unit direction from the centre to where the edge starts and ends.
    pub start: [f64; 3],
}

impl Rim {
    /// The point where the edge starts and ends.
    #[must_use]
    pub fn point(&self) -> [f64; 3] {
        add(self.centre, scaled(self.start, self.radius))
    }

    /// The start on the half plane from the axis of `band` through `through`, when it is no more
    /// than `near` and a tenth of the radius from where the start is, which is not on that plane
    /// yet, and the circle runs round that axis.
    fn start_level_with(&self, through: [f64; 3], band: &Band, near: f64) -> Option<[f64; 3]> {
        let near = near.min(0.1 * self.radius);
        let across = |v: [f64; 3]| sub(v, scaled(band.axis, dot(v, band.axis)));
        let to_centre = sub(self.centre, band.origin);
        let round = length(cross(self.axis, band.axis)) * self.radius <= near
            && length(across(to_centre)) <= near;
        let out = unit(across(sub(through, band.origin)))?;
        let side = cross(band.axis, out);
        let off = dot(sub(self.point(), band.origin), side);
        let same_half = dot(sub(self.point(), band.origin), out) > 0.0;
        if !(round && same_half && off.abs() > ON && off.abs() <= near) {
            return None;
        }
        // The point at angle t from the start is a cos t + b sin t + c off the half plane. Of the
        // two places where that is 0, the one nearer the start is the one on this half.
        let quarter = cross(self.axis, self.start);
        let a = dot(self.start, side) * self.radius;
        let b = dot(quarter, side) * self.radius;
        let c = dot(to_centre, side);
        let reach = a * a + b * b;
        let root = non_negative_sqrt(reach - c * c);
        if root <= 0.0 {
            return None;
        }
        let along = if b < 0.0 { -a } else { a };
        let cos = (b.abs() * root - a * c) / reach;
        let sin = (-b * c - along * root) / reach;
        // The way there is longer than the start is off the plane.
        let moved = unit(add(scaled(self.start, cos), scaled(quarter, sin)))?;
        (length(sub(moved, self.start)) * self.radius <= near).then_some(moved)
    }
}

/// A face round an axis, between rims.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    /// A point on the axis the face runs round.
    pub origin: [f64; 3],
    /// The axis, a unit vector.
    pub axis: [f64; 3],
    /// The rims that bound it, as places in the list of rims.
    pub rims: Vec<usize>,
}

/// Moves the starts of `rims` along their circles, by `near` (mm) or a tenth of the radius at
/// most, until those of each band lie in one half plane from its axis.
///
/// The faces of one turned part need not agree on the axis, so no half plane serves them all. But
/// each start has only its own circle to stay on, so they are set one after another: the first rim
/// stays, and every next one is moved to the half plane of the face it shares with one already
/// set. Where bands form a ring, the last one keeps the step that is left. A rim farther off than
/// `near`, or one that does not run round the band's axis, stays as it is.
pub fn line_up_starts(rims: &mut [Rim], bands: &[Band], near: f64) {
    let mut of_rim: Vec<Vec<usize>> = rims.iter().map(|_| Vec::new()).collect();
    for (i, band) in bands.iter().enumerate() {
        for &rim in &band.rims {
            if let Some(list) = of_rim.get_mut(rim) {
                list.push(i);
            }
        }
    }
    let mut waiting: Vec<Option<&Band>> = bands.iter().map(Some).collect();
    let mut set: Vec<bool> = rims.iter().map(|_| false).collect();
    let mut first_time = |rim: usize| match set.get_mut(rim) {
        Some(done) => !std::mem::replace(done, true),
        None => false,
    };
    for first in 0..rims.len() {
        if !first_time(first) {
            continue;
        }
        let mut open = vec![first];
        while let Some(from) = open.pop() {
            let Some(through) = rims.get(from).map(Rim::point) else {
                continue;
            };
            for &i in of_rim.get(from).into_iter().flatten() {
                // Once a band was walked from one of its rims, all of them are set.
                let Some(band) = waiting.get_mut(i).and_then(Option::take) else {
                    continue;
                };
                for &next in &band.rims {
                    if !first_time(next) {
                        continue;
                    }
                    open.push(next);
                    if let Some(rim) = rims.get_mut(next)
                        && let Some(start) = rim.start_level_with(through, band, near)
                    {
                        rim.start = start;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// A rim about an axis along z, its centre `off` it in x and y, starting at `angle`.
    fn rim(off: [f64; 2], z: f64, radius: f64, angle: f64) -> Rim {
        let start = [angle.det_cos(), angle.det_sin(), 0.0];
        Rim {
            centre: [off[0], off[1], z],
            axis: [0.0, 0.0, 1.0],
            radius,
            start,
        }
    }

    fn band(off: [f64; 2], rims: &[usize]) -> Band {
        Band {
            origin: [off[0], off[1], 5.0],
            axis: [0.0, 0.0, 1.0],
            rims: rims.to_vec(),
        }
    }

    /// How far the start of `b` lies off the half plane from the band's axis through the start of
    /// `a`, worked out in the plane across the axis.
    fn step(a: &Rim, b: &Rim, band: &Band) -> f64 {
        let ([ax, ay, _], [bx, by, _], [ox, oy, _]) = (a.point(), b.point(), band.origin);
        let (u, v, p, q) = (ax - ox, ay - oy, bx - ox, by - oy);
        assert!(u * p + v * q > 0.0, "on the other half");
        ((u * q - v * p) / (u * u + v * v).sqrt()).abs()
    }

    /// Four rims of a turned part and three faces whose axes differ by a few um, as a fit leaves
    /// them: every face's starts come to lie in its own half plane, on their own circles, no more
    /// than `near` from where they were, and the first one is not touched. One half plane for the
    /// whole part would leave a step on two of the faces.
    #[test]
    fn starts_line_up_on_every_face_of_a_turned_part_whose_axes_differ() {
        let was = [
            rim([0.003, -0.004], 0.0, 30.0, 1.77),
            rim([-0.002, 0.004], 8.0, 30.0, 1.77),
            rim([0.004, 0.001], 11.0, 15.0, 1.77),
            rim([-0.004, -0.003], 22.0, 15.0, 1.77),
        ];
        let bands = [
            band([0.001, 0.002], &[0, 1]),
            band([-0.003, 0.0], &[2, 1]),
            band([0.0, -0.002], &[2, 3]),
        ];
        let steps = |r: &[Rim; 4]| {
            [
                step(&r[0], &r[1], &bands[0]),
                step(&r[1], &r[2], &bands[1]),
                step(&r[2], &r[3], &bands[2]),
            ]
        };
        assert!(steps(&was).iter().all(|&s| s > 1e-3), "{:?}", steps(&was));
        let mut now = was;
        line_up_starts(&mut now, &bands, 0.1);
        assert!(steps(&now).iter().all(|&s| s < 1e-12), "{:?}", steps(&now));
        assert_eq!(now[0], was[0]);
        for (a, b) in was.iter().zip(&now) {
            assert!((length(b.start) - 1.0).abs() < 1e-14 && b.start[2].abs() < 1e-15);
            assert!(length(sub(a.point(), b.point())) < 0.1);
            assert_eq!((a.centre, a.radius), (b.centre, b.radius));
        }
    }

    /// `near` bounds the way a start moves, which is longer than how far it is off the half plane:
    /// here 0.1 off it, but 0.100126 away on its circle.
    #[test]
    fn a_start_moves_no_farther_than_near() {
        let far = Rim {
            start: [0.99_f64.sqrt(), 0.1, 0.0],
            ..rim([0.0; 2], 8.0, 1.0, 0.0)
        };
        let was = [rim([0.0; 2], 0.0, 1.0, 0.0), far];
        let mut now = was;
        line_up_starts(&mut now, &[band([0.0; 2], &[0, 1])], 0.1);
        assert_eq!(now, was);
        let near = rim([0.0; 2], 8.0, 1.0, 0.0999);
        let mut now = [was[0], near];
        line_up_starts(&mut now, &[band([0.0; 2], &[0, 1])], 0.1);
        assert!(length(sub(now[1].point(), [1.0, 0.0, 8.0])) < 1e-15);
    }

    /// What is no seam's end stays bit for bit: a start already on its half plane, one farther off
    /// than `near`, one on the other half, a circle round another axis (the tube of a torus), and
    /// rims the list does not hold. Bands in a ring end the walk.
    #[test]
    fn a_start_that_needs_no_move_or_too_long_a_one_stays() {
        let tube = Rim {
            centre: [20.0, 0.0, 5.0],
            axis: [0.0, 1.0, 0.0],
            radius: 5.0,
            start: [1.0, 0.0, 0.0],
        };
        let was = [
            rim([0.0, 0.0], 0.0, 30.0, 0.3),
            rim([0.0, 0.0], 8.0, 30.0, 0.3),
            rim([0.0, 0.0], 8.0, 30.0, 0.31),
            rim([0.0, 0.001], 8.0, 30.0, 0.3 + std::f64::consts::PI),
            tube,
        ];
        let mut now = was;
        line_up_starts(&mut now, &[band([0.0, 0.0], &[0, 1, 2, 3, 4, 9])], 0.1);
        assert_eq!(now, was);
        let mut ring = [
            rim([0.003, 0.0], 0.0, 30.0, 1.0),
            rim([0.0, 0.003], 8.0, 30.0, 1.0),
        ];
        line_up_starts(
            &mut ring,
            &[band([0.0, 0.0], &[0, 1]), band([0.002, 0.0], &[1, 0])],
            0.1,
        );
        assert!(step(&ring[0], &ring[1], &band([0.0, 0.0], &[])) < 1e-12);
    }
}
