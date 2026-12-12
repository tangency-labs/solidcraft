//! A wall a cable leans on: the plane's own geometry, and the least-change turns a solve makes
//! against it. The solve itself lives in the feature crate; this is the maths it leans on.

use crate::det::DetMath;
use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// How much an end-tangency row's residual turns as its endpoint moves: a cylinder's
/// normal is its position's own (the shape operator 1/r), so a direction share `dir` that
/// moves the endpoint by `step` along it turns the normal, and the row's own tangent `t`
/// reads its share of the turn. A plane's normal never turns (0).
#[must_use]
pub fn normal_turn(wall: &LeanWall, t: Vec3, normal: Vec3, dir: Vec3, step: f64) -> f64 {
    let LeanWall::Cylinder { axis, radius, .. } = *wall else {
        return 0.0;
    };
    step / radius * (t.dot(dir) - t.dot(normal) * dir.dot(normal) - t.dot(axis) * dir.dot(axis))
}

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

/// A guide's own path for a cable lying along it: a straight support meeting a corner's
/// arc, planar. The parameter is the arc length along the profile from where the line meets
/// the arc: negative along the line (towards the support's far end), positive round the
/// corner (the cable wrapping its outside). The line's direction `along` is the direction of
/// travel; the corner turns the cable away to `along`'s right.
///
/// The guide is a prism along the profile's plane's normal, unbounded either way (the way a
/// cylinder is unbounded along its axis): a cable bowing out of the plane still reads the
/// guide's clearance at its own shadow on the plane. A guide of finite breadth is not this
/// model.
#[derive(Clone, Copy, Debug)]
pub struct GuideProfile {
    /// Where the line meets the arc: the arc's tangent point, the line's tangent there
    /// matching `along`.
    pub join: Vec3,
    /// The line's unit direction, the direction of travel (and the arc's tangent at the
    /// join).
    pub along: Vec3,
    /// The arc's centre: at `radius` from the join, on the line's support's far side.
    pub centre: Vec3,
    /// The arc's own radius to the cable's centreline (the rounding's plus the cable's).
    pub radius: f64,
}

impl GuideProfile {
    /// The profile's point at `t`: along the support before the join, round the corner
    /// after, and down the far edge once the corner's quarter is turned.
    pub fn point(&self, t: f64) -> Vec3 {
        let quarter = self.radius * std::f64::consts::FRAC_PI_2;
        if t <= 0.0 {
            self.join + self.along * t
        } else if t <= quarter {
            let turn = t / self.radius;
            self.centre
                + (self.radial() * turn.det_cos() + self.along * turn.det_sin()) * self.radius
        } else {
            self.edge_start() + self.down() * (t - quarter)
        }
    }

    /// Where the corner's quarter ends and the far edge begins.
    fn edge_start(&self) -> Vec3 {
        self.centre + self.along * self.radius
    }

    /// The far edge's own direction, away from the corner.
    fn down(&self) -> Vec3 {
        self.radial() * -1.0
    }

    /// The profile's tangent at `t`: the support's own, the corner's own, the far edge's
    /// own.
    pub fn tangent(&self, t: f64) -> Vec3 {
        let quarter = self.radius * std::f64::consts::FRAC_PI_2;
        if t <= 0.0 {
            self.along
        } else if t <= quarter {
            let turn = t / self.radius;
            self.along * turn.det_cos() - self.radial() * turn.det_sin()
        } else {
            self.down()
        }
    }

    /// A guide over an edge, from the pick a client makes: `point` on the edge the corner
    /// rounds (the support face's own edge, sharp or virtual), `along` the way the cable
    /// runs over it (the support behind, the far side ahead), `normal` the support face's
    /// outward one, `corner_radius` the rounding, `cable_radius` the cable's own half. The
    /// profile the solve leans on is the centreline's: the corner's arc grown by the
    /// cable's radius, the support plane lifted by it, both about the material's own
    /// corner centre.
    pub fn over_edge(
        point: Vec3,
        along: Vec3,
        normal: Vec3,
        corner_radius: f64,
        cable_radius: f64,
    ) -> Option<Self> {
        let along = along.normalized().filter(|v| v.is_finite())?;
        let normal = normal.normalized().filter(|v| v.is_finite())?;
        // The edge runs along the face: its direction lies in the face's plane.
        if along.dot(normal).abs() > 1e-6 {
            return None;
        }
        if !corner_radius.is_finite()
            || corner_radius <= 0.0
            || corner_radius > 1e6
            || !cable_radius.is_finite()
            || cable_radius < 0.0
        {
            return None;
        }
        Some(GuideProfile {
            join: point + normal * cable_radius - along * corner_radius,
            centre: point - along * corner_radius - normal * corner_radius,
            along,
            radius: corner_radius + cable_radius,
        })
    }

    /// The profile's parameter at a point: the support's own distance before the join, the
    /// corner's own unwound arc, the far edge's own distance past the quarter.
    pub fn param(&self, p: Vec3) -> f64 {
        let quarter = self.radius * std::f64::consts::FRAC_PI_2;
        let a = angle_on(self.radial(), self.along, self.centre, p);
        if a <= 0.0 {
            (p - self.join).dot(self.along)
        } else if a <= std::f64::consts::FRAC_PI_2 {
            a * self.radius
        } else {
            quarter + (p - self.edge_start()).dot(self.down())
        }
    }

    /// The profile's clearance at a point: above the support before the join, outside the
    /// corner through its quarter, beyond the far edge after - the guide's own boundary, one
    /// piece at a time.
    pub fn clearance(&self, p: Vec3) -> f64 {
        // The guide is a prism: a point's clearance is its own shadow's on the profile's
        // plane (the out-of-plane part is along the prism, not into it).
        let a = angle_on(self.radial(), self.along, self.centre, p);
        if a <= 0.0 {
            (p - self.join).dot(self.radial())
        } else if a <= std::f64::consts::FRAC_PI_2 {
            let d = p - self.centre;
            let in_plane = d - self.prism_dir() * d.dot(self.prism_dir());
            in_plane.len() - self.radius
        } else {
            (p - self.edge_start()).dot(self.along)
        }
    }

    /// The prism's own direction: along the profile's plane, away from it - the radial and
    /// the support's direction both span the plane, and this is the third way.
    fn prism_dir(&self) -> Vec3 {
        self.along.cross(self.radial())
    }

    /// Whether a straight segment clears the guide's own boundary by `tol`: the segment's
    /// clearance minimum taken exactly, piece by piece - the support's and the far edge's
    /// linear along their stretches, the corner's as the segment's own closest approach to
    /// its centre. (Sampling misses a grazing cut's narrow window; the exact minimum does
    /// not.)
    pub fn segment_clears(&self, from: Vec3, to: Vec3, tol: f64) -> bool {
        let d = to - from;
        // Where the segment crosses each branch boundary: the support's start (through the
        // centre, along the support) and the far edge's start (through the centre, along
        // the radial).
        let cross = |base: Vec3, dir: Vec3| -> Option<f64> {
            let den = d.dot(dir);
            if den.abs() < 1e-12 {
                return None;
            }
            let u = (base - from).dot(dir) / den;
            (0.0..=1.0).contains(&u).then_some(u)
        };
        let support_side = cross(self.centre, self.along);
        let edge_side = cross(self.centre, self.radial());
        // The branch of a point at parameter u: before the support's boundary the support,
        // past the edge's boundary the edge, between them the corner.
        let branch = |u: f64| -> u8 {
            let p = from + d * u;
            let a = angle_on(self.radial(), self.along, self.centre, p);
            if a <= 0.0 {
                0
            } else if a <= std::f64::consts::FRAC_PI_2 {
                1
            } else {
                2
            }
        };
        // Every stretch of the segment inside one branch, its clearance minimum taken at the
        // stretch's own ends (the linear pieces) or as the closest approach to the corner's
        // centre (the arc).
        let mut us = vec![0.0_f64, 1.0];
        us.extend(support_side);
        us.extend(edge_side);
        us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        us.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        for w in us.windows(2) {
            let [u0, u1] = *w else { continue };
            if u1 - u0 < 1e-12 {
                continue;
            }
            let mid = (u0 + u1) / 2.0;
            let b = branch(mid);
            let p0 = from + d * u0;
            let p1 = from + d * u1;
            let clear = match b {
                0 => (p0 - self.join)
                    .dot(self.radial())
                    .min((p1 - self.join).dot(self.radial())),
                1 => {
                    // The stretch's closest approach to the corner's centre, in the
                    // profile's plane (the prism's own direction is along it, not into
                    // it); a zero-length stretch is its own endpoint's clearance.
                    let Some(dir) = d.normalized() else {
                        let dd = p0 - self.centre;
                        let in_plane = dd - self.prism_dir() * dd.dot(self.prism_dir());
                        return in_plane.len() - self.radius >= tol;
                    };
                    let c = self.centre - p0;
                    let t = c.dot(dir).clamp(0.0, (p1 - p0).len());
                    let closest = p0 + dir * t;
                    let dd = closest - self.centre;
                    let in_plane = dd - self.prism_dir() * dd.dot(self.prism_dir());
                    in_plane.len() - self.radius
                }
                _ => (p0 - self.edge_start())
                    .dot(self.along)
                    .min((p1 - self.edge_start()).dot(self.along)),
            };
            if clear < tol {
                return false;
            }
        }
        true
    }

    /// The unit radial at the join: from the corner's centre to the join, the line's
    /// support's own normal to the cable's side.
    fn radial(&self) -> Vec3 {
        (self.join - self.centre).normalized().unwrap_or(self.along)
    }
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
    origin + (radial * angle.det_cos() + side * angle.det_sin()) * radius
}

/// The cylinder's own tangent at `angle`: the direction of increasing angle, the radial
/// basis `(radial, side)` turned a quarter turn.
pub fn cyl_tangent(radial: Vec3, side: Vec3, angle: f64) -> Vec3 {
    side * angle.det_cos() - radial * angle.det_sin()
}

/// The angle of a point's own projection on the radial basis `(radial, side)`: `atan2`
/// spelled out, the disallowed method's own form.
pub fn angle_on(radial: Vec3, side: Vec3, origin: Vec3, point: Vec3) -> f64 {
    let d = point - origin;
    let (x, y) = (d.dot(radial), d.dot(side));
    if x > 0.0 {
        (y / x).det_atan()
    } else if x < 0.0 {
        if y >= 0.0 {
            (y / x).det_atan() + std::f64::consts::PI
        } else {
            (y / x).det_atan() - std::f64::consts::PI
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
mod guide_tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    #[test]
    fn a_guide_over_an_edge_derives_its_own_profile() {
        // The fixed-cut reference's own numbers: the edge at the origin, the support face's
        // normal up, the cable's way +x, the corner R8, the cable OD 4 (its radius 2). The
        // centreline's profile: the tangency 2 above the face and 8 back along it, the arc
        // about the material's own corner centre, the radius grown by the cable's own.
        let profile = GuideProfile::over_edge(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            8.0,
            2.0,
        )
        .unwrap();
        assert_eq!(profile.join, Vec3::new(-8.0, 2.0, 0.0));
        assert_eq!(profile.centre, Vec3::new(-8.0, -8.0, 0.0));
        assert_eq!(profile.along, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(profile.radius, 10.0);
        // An `along` that leaves the face is no edge: refused.
        assert!(
            GuideProfile::over_edge(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 1.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                8.0,
                2.0
            )
            .is_none()
        );
        // A corner of no radius is no corner: refused.
        assert!(
            GuideProfile::over_edge(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                0.0,
                2.0
            )
            .is_none()
        );
    }
    #[test]
    fn the_guides_own_path_walks_line_then_corner() {
        // The fixed-cut guide's R8 corner: the join at (-8, 2), the centre at (-8, -8), the
        // centreline's own radius 10.
        let g = GuideProfile {
            join: v(-8.0, 2.0),
            along: v(1.0, 0.0),
            centre: v(-8.0, -8.0),
            radius: 10.0,
        };
        // The line: 40 mm back from the join is the eye A's own station.
        let a = g.point(-40.0);
        assert!(
            (a.x - (-48.0)).abs() < 1e-9 && (a.y - 2.0).abs() < 1e-9,
            "{a:?}"
        );
        assert!((g.param(a) - (-40.0)).abs() < 1e-9);
        // The join itself: the line's tangent and the arc's meet.
        assert!((g.point(0.0) - g.join).len() < 1e-9);
        assert!((g.tangent(0.0) - g.along).len() < 1e-9);
        // A quarter turn: the arc's own rightmost point, the tangent pointing down.
        let q = g.point(10.0 * std::f64::consts::FRAC_PI_2);
        assert!(
            (q.x - 2.0).abs() < 1e-9 && (q.y - (-8.0)).abs() < 1e-9,
            "{q:?}"
        );
        let t = g.tangent(10.0 * std::f64::consts::FRAC_PI_2);
        assert!(
            (t.x - 0.0).abs() < 1e-9 && (t.y - (-1.0)).abs() < 1e-9,
            "{t:?}"
        );
        assert!((g.param(q) - 10.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        // The clearance: above the line and outside the corner, the nearer of the two.
        assert!((g.clearance(v(-20.0, 5.0)) - 3.0).abs() < 1e-9);
        assert!((g.clearance(v(5.0, -8.0)) - 3.0).abs() < 1e-9);
        assert!(
            g.clearance(v(-20.0, 0.0)) < 0.0,
            "inside the guide's offset"
        );
    }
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
