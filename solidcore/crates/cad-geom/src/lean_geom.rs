//! A wall a cable leans on: the plane's own geometry, and the least-change turns a solve makes
//! against it. The solve itself lives in the feature crate; this is the maths it leans on.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// A wall a cable leans on: a plane, or a rounded one (a cylinder). The cable stays where the
/// wall's `clearance` is zero or above, and leans on it where the clearance is zero — the
/// touch's `outward` naming the cable's own side, the side the wall pushes it to.
#[derive(Clone, Copy, Debug)]
pub enum LeanWall {
    /// The plane through `point`, the cable's side of it the one `normal` names.
    Plane {
        /// A point on the plane.
        point: Vec3,
        /// The unit normal, naming the cable's own side of the wall.
        normal: Vec3,
    },
    /// The cylinder of `radius` about the axis through `origin` along unit `axis`, the cable
    /// outside it.
    Cylinder {
        /// A point on the axis.
        origin: Vec3,
        /// The unit axis direction.
        axis: Vec3,
        /// The cylinder's radius, in mm.
        radius: f64,
    },
}

/// A constraint vector from a values one, for the one plane distance.
fn v_of(p: Vec3) -> crate::constraint::V<f64> {
    crate::constraint::V::of([p.x, p.y, p.z])
}

impl LeanWall {
    /// The wall's clearance at `p`, in mm: zero on its surface, above it where the cable may
    /// be, below it where the cable would cross the wall. A plane's is the plane's own signed
    /// distance, the one implementation of it; a cylinder's is its radial one.
    pub fn clearance(&self, p: Vec3) -> f64 {
        match *self {
            LeanWall::Plane { point, normal } => {
                crate::constraint::plane_distance(v_of(p), v_of(point), v_of(normal))
            }
            LeanWall::Cylinder {
                origin,
                axis,
                radius,
            } => (p - origin - axis * (p - origin).dot(axis)).len() - radius,
        }
    }

    /// The wall's unit normal at the point on its surface nearest `p`, naming the cable's own
    /// side. `None` where the wall has no normal to name a side (a point on a cylinder's axis).
    /// A rounded wall's turns with the touch; a plane's never moves.
    pub fn outward(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            LeanWall::Plane { normal, .. } => Some(normal),
            LeanWall::Cylinder { origin, axis, .. } => {
                (p - origin - axis * (p - origin).dot(axis)).normalized()
            }
        }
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

/// A cylinder's radial basis at a point: the unit radial pointing at the point's own
/// projection on the plane `axis` spans, and the side a quarter turn further (the direction
/// of increasing angle). `None` where the point sits on the axis itself.
pub fn cyl_basis(origin: Vec3, axis: Vec3, point: Vec3) -> Option<(Vec3, Vec3)> {
    let d = point - origin;
    let radial = (d - axis * d.dot(axis)).normalized()?;
    let side = axis.cross(radial);
    Some((radial, side))
}

/// A point's own shadow on a wall's plane: the point moved onto the plane along its normal.
pub fn plane_shadow(point: Vec3, wall_point: Vec3, normal: Vec3) -> Vec3 {
    point - normal * (point - wall_point).dot(normal)
}

/// A direction's own shadow on a wall's plane, unit: the chord's part that runs along the
/// wall. `None` where the chord runs straight into the plane.
pub fn shadow_dir(chord: Vec3, normal: Vec3) -> Option<Vec3> {
    (chord - normal * chord.dot(normal)).normalized()
}

/// A point's parameter along a line: how far along `along` from `base` its own shadow sits.
pub fn line_param(base: Vec3, along: Vec3, point: Vec3) -> f64 {
    (point - base).dot(along)
}

/// A cylinder's surface point at `angle` round its axis: `origin` plus the radial basis
/// `(radial, side)` turned by the angle, at `radius`.
pub fn cyl_point(origin: Vec3, radial: Vec3, side: Vec3, radius: f64, angle: f64) -> Vec3 {
    origin + (radial * angle.cos() + side * angle.sin()) * radius
}

/// The cylinder's own tangent at `angle`: the direction of increasing angle, the radial
/// basis `(radial, side)` turned a quarter turn.
pub fn cyl_tangent(radial: Vec3, side: Vec3, angle: f64) -> Vec3 {
    side * angle.cos() - radial * angle.sin()
}

/// The angle of a point's own projection on the radial basis `(radial, side)`: `atan2`
/// spelled out, the disallowed method's own form.
pub fn angle_on(radial: Vec3, side: Vec3, origin: Vec3, point: Vec3) -> f64 {
    let d = point - origin;
    let (x, y) = (d.dot(radial), d.dot(side));
    if x > 0.0 {
        (y / x).atan()
    } else if x < 0.0 {
        if y >= 0.0 {
            (y / x).atan() + std::f64::consts::PI
        } else {
            (y / x).atan() - std::f64::consts::PI
        }
    } else if y > 0.0 {
        std::f64::consts::FRAC_PI_2
    } else if y < 0.0 {
        -std::f64::consts::FRAC_PI_2
    } else {
        0.0
    }
}

/// A direction's share along `normal`: its component towards the wall's own side.
pub fn normal_share(t: Vec3, normal: Vec3) -> f64 {
    t.dot(normal)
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
        let wall = LeanWall::Plane {
            point: v(0.0, 0.0, 0.0),
            normal: v(0.0, 1.0, 0.0),
        };
        assert_eq!(wall.clearance(v(0.0, 2.0, 0.0)), 2.0);
        assert_eq!(wall.clearance(v(0.0, -1.0, 5.0)), -1.0);
        assert_eq!(wall.clearance(v(7.0, 0.0, 0.0)), 0.0);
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
    fn a_cylinders_clearance_reads_outside_it() {
        // The cylinder of radius 3 about the z axis through the origin.
        let wall = LeanWall::Cylinder {
            origin: v(0.0, 0.0, 0.0),
            axis: v(0.0, 0.0, 1.0),
            radius: 3.0,
        };
        // Outside, on, and inside by a millimetre — the height over the axis counts, not z.
        assert_eq!(wall.clearance(v(5.0, 0.0, 100.0)), 2.0);
        assert_eq!(wall.clearance(v(0.0, -3.0, -7.0)), 0.0);
        assert_eq!(wall.clearance(v(2.0, 0.0, 0.0)), -1.0);
        // The outward normal at a point is the radial one, from the axis to it.
        assert_eq!(wall.outward(v(5.0, 0.0, 4.0)), Some(v(1.0, 0.0, 0.0)));
        assert_eq!(wall.outward(v(0.0, -2.0, 9.0)), Some(v(0.0, -1.0, 0.0)));
        // On the axis it has no side to name.
        assert_eq!(wall.outward(v(0.0, 0.0, 5.0)), None);
    }

    #[test]
    fn tangent_shares_split_the_normal_on_the_basis() {
        let u = v(1.0, 0.0, 0.0);
        let w = v(0.0, 1.0, 0.0);
        let normal = v(0.6, 0.8, 0.0);
        assert_eq!(tangent_shares(u, w, normal), [0.6, 0.8]);
    }
}
