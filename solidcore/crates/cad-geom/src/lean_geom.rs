//! A wall a cable leans on: the plane's own geometry, and the least-change turns a solve makes
//! against it. The solve itself lives in the feature crate; this is the maths it leans on.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// A planar wall a cable leans on: the plane through `point`, the cable's own side of it the
/// one its unit `normal` names — the cable stays where `(p − point)·normal` is zero or above.
#[derive(Clone, Copy, Debug)]
pub struct LeanWall {
    /// A point on the plane.
    pub point: Vec3,
    /// The unit normal, naming the cable's own side of the wall.
    pub normal: Vec3,
}

impl LeanWall {
    /// The wall's clearance at `p`, in mm: zero on the plane, above it where the cable may
    /// be, below it where the cable would cross the wall.
    pub fn clearance(&self, p: Vec3) -> f64 {
        (p - self.point).dot(self.normal)
    }

    /// The wall's unit normal at `p`, naming the cable's own side. `None` where the wall has
    /// no normal to name a side.
    pub fn outward(&self, _p: Vec3) -> Option<Vec3> {
        Some(self.normal)
    }
}

/// A unit direction's squared share along `normal`: how far it can turn towards the normal at
/// once, `1 − (t·n)²` for a unit `t` — the wall's least-change correction's own weight.
pub fn turn_share(t: Vec3, normal: Vec3) -> f64 {
    let along = t.dot(normal);
    1.0 - along * along
}

/// A unit direction slid `amount` along `normal` as far as it can go staying unit: the
/// least-change turn off the wall's own side (the correction's `amount` carries its sign —
/// a node under the wall turns a negative amount, towards it). `None` if the result has no
/// length.
pub fn slid_off(t: Vec3, normal: Vec3, amount: f64) -> Option<Vec3> {
    let along = normal - t * t.dot(normal);
    (t - along * amount).normalized()
}

/// `normal`'s shares on a tangent basis `(u, v)`: a solve's row along the wall, the direction's
/// own part in the held node's clearance.
pub fn tangent_shares(u: Vec3, v: Vec3, normal: Vec3) -> [f64; 2] {
    [u.dot(normal), v.dot(normal)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    #[test]
    fn clearance_reads_the_side_the_normal_names() {
        let wall = LeanWall {
            point: v(0.0, 0.0, 0.0),
            normal: v(0.0, 1.0, 0.0),
        };
        assert_eq!(wall.clearance(v(0.0, 2.0, 0.0)), 2.0);
        assert_eq!(wall.clearance(v(0.0, -1.0, 5.0)), -1.0);
        assert_eq!(wall.clearance(v(7.0, 0.0, 0.0)), 0.0);
        assert_eq!(wall.outward(v(1.0, 2.0, 3.0)), Some(v(0.0, 1.0, 0.0)));
    }

    #[test]
    fn a_direction_slid_off_the_normal_stays_unit() {
        let t = v(1.0, 0.0, 0.0);
        let normal = v(0.0, 1.0, 0.0);
        // A positive amount turns off the wall's side, a negative one towards it: the
        // correction's own sign.
        let off = slid_off(t, normal, 0.5).unwrap();
        assert!((off.len() - 1.0).abs() < 1e-12);
        assert!((off.y + 0.5 / (1.25_f64).sqrt()).abs() < 1e-12, "{off:?}");
        let on = slid_off(t, normal, -0.5).unwrap();
        assert!((on.y - 0.5 / (1.25_f64).sqrt()).abs() < 1e-12, "{on:?}");
        // Square to the wall it cannot turn at all.
        assert_eq!(turn_share(t, t), 0.0);
        assert!((turn_share(t, normal) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn tangent_shares_split_the_normal_on_the_basis() {
        let u = v(1.0, 0.0, 0.0);
        let w = v(0.0, 1.0, 0.0);
        let normal = v(0.6, 0.8, 0.0);
        assert_eq!(tangent_shares(u, w, normal), [0.6, 0.8]);
    }
}
