//! Exact distances to a face turned a whole turn about an axis with a straight section: a cylinder
//! or a cone between two rims, a flat disc, a flat ring. In the half plane through the axis and the
//! point the face is one straight piece, so the nearest point of the whole face is the nearest
//! point of that piece: closed form, no search round the ring. Points are `[x, y, z]`.

use crate::vector::{add, cross, dot, scaled, sub};

/// A circle, or an arc of one, that bounds a face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rim {
    /// The circle's centre.
    pub center: [f64; 3],
    /// The unit normal of its plane.
    pub axis: [f64; 3],
    /// Its radius.
    pub radius: f64,
    /// The angle the edge turns through (radians, 2π for a whole circle).
    pub angle: f64,
}

impl Rim {
    /// Whether `other` lies on the same circle, within `tol`.
    fn same_circle(&self, other: &Rim, tol: f64) -> bool {
        let off = sub(self.center, other.center);
        (self.radius - other.radius).abs() <= tol
            && dot(off, off) <= tol * tol
            && self.square_to(other.axis, tol)
    }

    /// Whether the circle turns about a line along the unit `axis` (either way), its rim within
    /// `tol` of square to it.
    fn square_to(&self, axis: [f64; 3], tol: f64) -> bool {
        let lean = cross(self.axis, axis);
        dot(lean, lean).sqrt() * self.radius <= tol
    }

    /// Whether it turns all the way round.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.angle >= std::f64::consts::TAU - 1e-6
    }

    /// Whether the whole circle is a hole in the flat face it bounds, `points` being points of the
    /// face's edges: one of them lies outside the circle, so the face does too.
    #[must_use]
    pub fn is_hole(&self, points: &[[f64; 3]], tol: f64) -> bool {
        points.iter().any(|&p| {
            let v = sub(p, self.center);
            dot(v, v).sqrt() > self.radius + tol
        })
    }

    /// How far `p` is from the circle, where the foot of `p` in the circle's plane lies inside it:
    /// a flat face with this hole comes no nearer. `None` where the foot lies outside.
    #[must_use]
    pub fn across_hole(&self, p: [f64; 3]) -> Option<f64> {
        let edge = TurnedWall {
            origin: self.center,
            axis: self.axis,
            ends: [[0.0, self.radius]; 2],
        };
        (edge.place(p)[1] <= self.radius).then(|| edge.nearest(p).0)
    }
}

/// The circles the arcs `rims` lie on, arcs of one circle within `tol` taken together, their angles
/// added up.
#[must_use]
pub fn circles(rims: &[Rim], tol: f64) -> Vec<Rim> {
    let mut out: Vec<Rim> = Vec::new();
    for rim in rims {
        match out.iter_mut().find(|c| c.same_circle(rim, tol)) {
            Some(c) => c.angle += rim.angle,
            None => out.push(*rim),
        }
    }
    out
}

/// A face turned a whole turn about an axis, its section one straight piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnedWall {
    /// A point of the axis.
    origin: [f64; 3],
    /// The axis's unit direction.
    axis: [f64; 3],
    /// The section's two ends: how far along the axis from `origin`, and how far out from it.
    ends: [[f64; 2]; 2],
}

impl TurnedWall {
    /// The cylinder or cone between the two circles `rims`, or with `flat` the flat ring between
    /// them, or the disc inside the one. `None` for any other count, a circle that is not whole, or
    /// circles not about one axis within `tol`.
    #[must_use]
    pub fn between(rims: &[Rim], flat: bool, tol: f64) -> Option<TurnedWall> {
        if !rims.iter().all(Rim::is_whole) {
            return None;
        }
        let (a, b) = match *rims {
            [a, b] => (a, Some(b)),
            [a] if flat => (a, None),
            _ => return None,
        };
        let mut wall = TurnedWall {
            origin: a.center,
            axis: a.axis,
            ends: [[0.0, a.radius], [0.0, 0.0]],
        };
        if let Some(b) = b {
            let [height, off] = wall.place(b.center);
            if off > tol || !b.square_to(a.axis, tol) || (flat && height.abs() > tol) {
                return None;
            }
            wall.ends[1] = [height, b.radius];
        }
        Some(wall)
    }

    /// Where `p` stands: how far along the axis, and how far out from it.
    fn place(&self, p: [f64; 3]) -> [f64; 2] {
        let v = sub(p, self.origin);
        let along = dot(v, self.axis);
        let out = sub(v, scaled(self.axis, along));
        [along, dot(out, out).sqrt()]
    }

    /// The distance from `p` to the face, and the face's point nearest `p`: no point where `p` lies
    /// on the axis and a whole ring of the face is as near.
    #[must_use]
    pub fn nearest(&self, p: [f64; 3]) -> (f64, Option<[f64; 3]>) {
        let [along, out] = self.place(p);
        let [a, b] = self.ends;
        let run = [b[0] - a[0], b[1] - a[1]];
        let length_2 = run[0] * run[0] + run[1] * run[1];
        let t = if length_2 > 0.0 {
            (((along - a[0]) * run[0] + (out - a[1]) * run[1]) / length_2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let foot = [a[0] + t * run[0], a[1] + t * run[1]];
        let gap = [along - foot[0], out - foot[1]];
        let distance = (gap[0] * gap[0] + gap[1] * gap[1]).sqrt();
        let on_axis = add(self.origin, scaled(self.axis, foot[0]));
        let point = if foot[1] <= 1e-12 {
            Some(on_axis)
        } else if out <= 1e-9 {
            None
        } else {
            let way = sub(sub(p, self.origin), scaled(self.axis, along));
            Some(add(on_axis, scaled(way, foot[1] / out)))
        };
        (distance, point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn rim(height: f64, radius: f64, angle: f64) -> Rim {
        Rim {
            center: [0.0, 0.0, height],
            axis: Z,
            radius,
            angle,
        }
    }

    #[test]
    fn a_cone_is_measured_square_to_it_and_past_its_rims() {
        // 45 degrees, from radius 10 at height 0 to radius 14 at height 4
        let cone = TurnedWall::between(&[rim(0.0, 10.0, TAU), rim(4.0, 14.0, TAU)], false, 1e-6);
        let cone = cone.expect("two rims about one axis");
        let (d, at) = cone.nearest([0.0, 10.0, 2.0]);
        assert!((d - 2.0_f64.sqrt()).abs() < 1e-12, "{d}");
        let at = at.expect("off the axis");
        assert!((at[1] - 11.0).abs() < 1e-12 && (at[2] - 1.0).abs() < 1e-12);
        // under the lower rim, inside it: the rim
        let (d, _) = cone.nearest([7.0, 0.0, -4.0]);
        assert!((d - 5.0).abs() < 1e-12, "{d}");
        // on the axis a ring is as near everywhere
        assert!(cone.nearest([0.0, 0.0, 5.0]).1.is_none());
    }

    #[test]
    fn a_disc_and_a_hole_in_a_flat_face() {
        let disc = TurnedWall::between(&[rim(3.0, 5.0, TAU)], true, 1e-6).expect("a disc");
        assert!((disc.nearest([1.0, 1.0, 7.0]).0 - 4.0).abs() < 1e-12);
        assert!((disc.nearest([8.0, 0.0, 7.0]).0 - 5.0).abs() < 1e-12);
        let hole = rim(0.0, 5.0, TAU);
        assert!(hole.is_hole(&[[9.0, 9.0, 0.0]], 1e-6) && !hole.is_hole(&[[1.0, 1.0, 0.0]], 1e-6));
        assert_eq!(hole.across_hole([2.0, 0.0, 4.0]), Some(5.0));
        assert_eq!(hole.across_hole([6.0, 0.0, 4.0]), None);
    }

    #[test]
    fn arcs_make_whole_circles_or_none() {
        let halves = [rim(0.0, 5.0, PI), rim(0.0, 5.0, PI)];
        let whole = circles(&halves, 1e-6);
        assert!(whole.len() == 1 && whole[0].is_whole());
        assert!(!circles(&halves[..1], 1e-6)[0].is_whole());
        let aside = Rim {
            center: [1.0, 0.0, 4.0],
            ..rim(4.0, 5.0, TAU)
        };
        assert!(TurnedWall::between(&[rim(0.0, 5.0, TAU), aside], false, 1e-6).is_none());
    }
}
