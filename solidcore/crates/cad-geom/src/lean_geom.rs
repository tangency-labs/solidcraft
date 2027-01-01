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

/// Displacement from the axis to `p`, in the plane normal to the unit `axis`.
fn radial_offset(origin: Vec3, axis: Vec3, p: Vec3) -> Vec3 {
    plane_shadow(p - origin, Vec3::ZERO, axis)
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
            } => radial_offset(origin, axis, p).len() - radius,
        }
    }

    /// Minimum signed clearance in mm along the straight segment, including its ends.
    /// Plane clearance is linear. For a cylinder, project the segment normal to the
    /// axis before finding its closest point: the axial displacement does not count.
    pub fn segment_clearance(&self, from: Vec3, to: Vec3) -> f64 {
        if !from.is_finite() || !to.is_finite() {
            return f64::NAN;
        }
        match *self {
            LeanWall::Plane { .. } => self.clearance(from).min(self.clearance(to)),
            LeanWall::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let a = radial_offset(origin, axis, from);
                let b = radial_offset(origin, axis, to);
                Vec3::ZERO.dist_to_segment(a, b) - radius
            }
        }
    }

    /// Contact of a straight, non-penetrating segment, as fractions of its length.
    /// A straight line can lie on a cylinder only parallel to its axis. Otherwise
    /// it touches at the foot in cross section, which need not be a mesh node.
    pub fn touch_interval(&self, from: Vec3, to: Vec3, tol: f64) -> Option<(f64, f64)> {
        let gap = self.segment_clearance(from, to);
        if !gap.is_finite() || !tol.is_finite() || gap.abs() > tol {
            return None;
        }
        let t = match *self {
            Self::Plane { .. } => {
                let a = self.clearance(from);
                let b = self.clearance(to);
                if a.max(b) <= tol {
                    return Some((0.0, 1.0));
                }
                if a < b { 0.0 } else { 1.0 }
            }
            Self::Cylinder { origin, axis, .. } => {
                let a = radial_offset(origin, axis, from);
                let b = radial_offset(origin, axis, to);
                let step = b - a;
                let length = step.len();
                if length <= tol && self.clearance(from).max(self.clearance(to)) <= tol {
                    return Some((0.0, 1.0));
                }
                // A foot at an eye can round into the open segment. Compare
                // the station in mm, not its fraction of a possibly long span.
                let station = -a.dot(step);
                if station <= tol * length {
                    0.0
                } else if b.dot(step) <= tol * length {
                    1.0
                } else {
                    (station / step.len2()).clamp(0.0, 1.0)
                }
            }
        };
        t.is_finite().then_some((t, t))
    }

    /// Signed turn in radians about the cylinder's axis, including complete revolutions.
    /// The polyline chooses the winding, not the clearance: even a chord through the wall
    /// has a turn, unless it crosses the axis. `None` there, for a plane or for no segments.
    pub fn wrap_angle(&self, points: &[Vec3]) -> Option<f64> {
        let LeanWall::Cylinder { axis, .. } = *self else {
            return None;
        };
        let (&start, rest) = points.split_first()?;
        if rest.is_empty() {
            return None;
        }
        let mut radial = self.outward(start)?;
        let mut turn = 0.0;
        for &p in rest {
            let next = self.outward(p)?;
            // Each straight segment turns by less than pi. Antipodal ends have no
            // preferred side, so never choose one from the sign of a rounded zero.
            let step = angle_on(radial, axis.cross(radial), Vec3::ZERO, next);
            if step.abs() >= std::f64::consts::PI {
                return None;
            }
            turn += step;
            radial = next;
        }
        turn.is_finite().then_some(turn)
    }

    /// Shortest exterior path in mm between the ends with the polyline's winding.
    /// `None` for an end inside the cylinder or where [`Self::wrap_angle`] is undefined.
    pub fn wrap_length(&self, points: &[Vec3]) -> Option<f64> {
        self.path_at_turn(
            *points.first()?,
            *points.last()?,
            self.wrap_angle(points)?,
            0.0,
        )
        .map(|(length, _)| length)
    }

    /// In cross section, the tangents from a point at distance d reach through an angle
    /// atan2(sqrt(d² − r²), r) on either side. If the two angular intervals overlap the
    /// chord clears. Otherwise the shortest path takes both tangents and the intervening
    /// arc. A constant axial slope along that path attains the 3D length lower bound.
    fn path_at_turn(&self, a: Vec3, b: Vec3, turn: f64, tol: f64) -> Option<(f64, f64)> {
        let LeanWall::Cylinder {
            origin,
            axis,
            radius,
        } = *self
        else {
            return None;
        };
        if !(radius.is_finite() && radius > 0.0 && turn.is_finite()) {
            return None;
        }
        let da = radial_offset(origin, axis, a).len();
        let db = radial_offset(origin, axis, b).len();
        // At a rounded touch an end can be just inside by rounding. The
        // inscribed cylinder through that end still gives a lower bound.
        if !(da - radius >= -tol && db - radius >= -tol && da > 0.0 && db > 0.0) {
            return None;
        }
        let radius = radius.min(da).min(db);
        let tangent = |d: f64| ((d - radius) * (d + radius)).sqrt();
        let (u, v) = (tangent(da), tangent(db));
        let arc = turn.abs() - (u.det_atan2(radius) + v.det_atan2(radius));
        let (length, difference) = if arc <= 0.0 {
            (a.dist(b), u - v)
        } else {
            let s = u + v + radius * arc;
            let length = s.det_hypot((b - a).dot(axis));
            (length, (u - v) / s * length)
        };
        (length.is_finite() && difference.is_finite()).then_some((length, difference))
    }

    /// The wall's unit normal at the point on its surface nearest `p`, naming the cable's own
    /// side. `None` where the wall has no normal to name a side (a point on a cylinder's axis).
    /// A rounded wall's turns with the touch; a plane's never moves.
    pub fn outward(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            LeanWall::Plane { normal, .. } => Some(normal),
            LeanWall::Cylinder { origin, axis, .. } => radial_offset(origin, axis, p).normalized(),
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
        // Travel *across* the edge runs in the support face. The edge itself
        // runs along the cross product of that direction and the normal.
        if along.dot(normal).abs() > 1e-9 {
            return None;
        }
        if !point.is_finite()
            || !corner_radius.is_finite()
            || corner_radius <= 0.0
            || corner_radius > 1e6
            || !cable_radius.is_finite()
            || cable_radius < 0.0
        {
            return None;
        }
        let normal = shadow_dir(normal, along)?;
        Some(GuideProfile {
            join: point + normal * cable_radius - along * corner_radius,
            centre: point - along * corner_radius - normal * corner_radius,
            along,
            radius: corner_radius + cable_radius,
        })
    }

    /// Where a rounded corner's faces would meet: the cylinder rounding it — its axis through
    /// `origin` along `axis` at `radius` — carries the corner the edge replaced, and its two
    /// tangent flats' outward directions, `support` out of the face the cable leans on and
    /// `far` across the corner, meet again at the pick's own station on the axis, an R√2 step
    /// along each. `None` for an axis or a pick with no length, or numbers that do not read.
    pub fn rounded_corner_point(
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        pick: Vec3,
        support: Vec3,
        far: Vec3,
    ) -> Option<Vec3> {
        let axis = axis.normalized().filter(|v| v.is_finite())?;
        if !origin.is_finite()
            || !pick.is_finite()
            || !radius.is_finite()
            || radius <= 0.0
            || !support.is_finite()
            || !far.is_finite()
        {
            return None;
        }
        let station = origin + axis * (pick - origin).dot(axis);
        Some(station + support * radius + far * radius)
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
        self.wall_at(p).clearance(p)
    }

    /// The wall at `p`'s station: the support, the rounded corner or the far edge.
    /// The joins belong to the preceding piece, as in [`Self::tangent`].
    pub fn wall_at(&self, p: Vec3) -> LeanWall {
        let a = angle_on(self.radial(), self.along, self.centre, p);
        if a <= 0.0 {
            LeanWall::Plane {
                point: self.join,
                normal: self.radial(),
            }
        } else if a <= std::f64::consts::FRAC_PI_2 {
            self.corner()
        } else {
            LeanWall::Plane {
                point: self.edge_start(),
                normal: self.along,
            }
        }
    }

    /// The join defines a radius normal to the unit direction of travel.
    /// Use the same check for the solve and its length bound: subtracting
    /// world points to recover that radius can lose precision far from zero.
    pub fn is_valid(&self) -> bool {
        let r = self.join - self.centre;
        self.radius > 0.0
            && self.radius.is_finite()
            && self.join.is_finite()
            && self.centre.is_finite()
            && self.along.is_finite()
            && (self.along.len2() - 1.0).abs() <= 1e-9
            && (r.len() - self.radius).abs() <= 1e-9 * self.radius
            && r.dot(self.along).abs() <= 1e-9 * self.radius
    }

    /// Shortest path in mm outside this prism, or `None` for an unusable profile or
    /// an end inside. Every exterior point sees a supporting tangent to the quarter
    /// circle. If those visible intervals are disjoint, the gap is on the quarter
    /// itself. Measure the angle from the join without reducing the difference modulo
    /// a turn: the other way around the circle would pass through the solid guide.
    pub fn shortest_length(&self, a: Vec3, b: Vec3) -> Option<f64> {
        self.shortest_path(a, b, 0.0).map(|(length, _)| length)
    }

    /// Minimum length and difference of the tangent legs (a's minus b's), in mm.
    /// Allow the same endpoint rounding `tol` as the clearance check. The legs
    /// take the same axial slope as the wrap. A clear chord has no wrap: use
    /// the tangent difference in cross section only as a guess for where a bow
    /// might rest, not as a contact.
    pub fn shortest_path(&self, a: Vec3, b: Vec3, tol: f64) -> Option<(f64, f64)> {
        if !(self.is_valid()
            && tol.is_finite()
            && tol >= 0.0
            && self.clearance(a) >= -tol
            && self.clearance(b) >= -tol)
        {
            return None;
        }
        let angle = |p| angle_on(self.radial(), self.along, self.centre, p);
        self.corner().path_at_turn(a, b, angle(b) - angle(a), tol)
    }

    /// The quarter circle extends along the prism, so its wall is cylindrical.
    fn corner(&self) -> LeanWall {
        LeanWall::Cylinder {
            origin: self.centre,
            axis: self.along.cross(self.radial()),
            radius: self.radius,
        }
    }

    /// Whether a straight segment clears the guide's own boundary by `tol`: the segment's
    /// clearance minimum taken exactly, piece by piece - the support's and the far edge's
    /// linear along their stretches, the corner's as the segment's own closest approach to
    /// its centre. (Sampling misses a grazing cut's narrow window; the exact minimum does
    /// not.)
    pub fn segment_clears(&self, from: Vec3, to: Vec3, tol: f64) -> bool {
        from.is_finite()
            && to.is_finite()
            && self.pieces(from, to, 0.0).all(|(wall, u, v)| {
                let clear = wall.segment_clearance(from.lerp(to, u), from.lerp(to, v));
                clear.is_finite() && clear >= tol
            })
    }

    /// Contact of a straight, non-penetrating segment with the prism, as fractions
    /// of its length. The straight runs stop at the joins, not at the end of the
    /// segment. A tangent to the corner can touch between the segment ends.
    pub fn touch_interval(&self, from: Vec3, to: Vec3, tol: f64) -> Option<(f64, f64)> {
        let mut touch = None;
        for (wall, u, v) in self.pieces(from, to, tol) {
            if let Some((s, t)) = wall.touch_interval(from.lerp(to, u), from.lerp(to, v), tol) {
                let a = u + s * (v - u);
                let b = u + t * (v - u);
                // A straight landing can only lie along one face or along
                // the axis. Never join two near touches into a false stretch.
                if a < b {
                    return Some((a, b));
                }
                if touch.is_none_or(|old| {
                    self.clearance(from.lerp(to, a)) < self.clearance(from.lerp(to, old))
                }) {
                    touch = Some(a);
                }
            }
        }
        touch.map(|t| (t, t))
    }

    /// Split at the two joins, in segment order. At most three pieces.
    fn pieces(&self, from: Vec3, to: Vec3, tol: f64) -> impl Iterator<Item = (LeanWall, f64, f64)> {
        let d = to - from;
        // Where the segment crosses each branch boundary: the support's start (through the
        // centre, along the support) and the far edge's start (through the centre, along
        // the radial).
        let cross = |dir: Vec3| {
            // For contact, do not split an axial run lying on the join into
            // two shorter landings by rounding. Clearance still checks every cut.
            let a = (self.centre - from).dot(dir);
            let b = (self.centre - to).dot(dir);
            if (a > tol && b < -tol) || (a < -tol && b > tol) {
                a / (a - b)
            } else {
                0.0
            }
        };
        let mut cuts = [cross(self.along), cross(self.radial())];
        cuts.sort_by(f64::total_cmp);
        let [s, t] = cuts;
        [(0.0, s), (s, t), (t, 1.0)]
            .into_iter()
            .filter(|&(u, v)| u < v)
            .map(move |(u, v)| (self.wall_at(from + d * ((u + v) / 2.0)), u, v))
    }

    /// The unit radial at the join: from the corner's centre to the join, the line's
    /// support's own normal to the cable's side.
    fn radial(&self) -> Vec3 {
        (radial_offset(self.centre, self.along, self.join) / self.radius)
            .normalized()
            .unwrap_or(self.along)
    }
}

/// A cylinder's radial basis at a point: the unit radial pointing at the point's own
/// projection on the plane `axis` spans, and the side a quarter turn further (the direction
/// of increasing angle). `None` where the point sits on the axis itself.
pub fn cyl_basis(origin: Vec3, axis: Vec3, point: Vec3) -> Option<(Vec3, Vec3)> {
    let radial = radial_offset(origin, axis, point).normalized()?;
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
    crate::det::atan2(d.dot(side), d.dot(radial))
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
    fn the_shortest_path_uses_the_exposed_quarter_even_past_half_a_turn() {
        let guide = GuideProfile {
            join: Vec3::Y,
            along: Vec3::X,
            centre: Vec3::ZERO,
            radius: 1.0,
        };
        let a = v(-4.0, 1.0);
        let b = Vec3::new(1.0, -3.0, 5.0);
        // Both ends on the flats: four along the support, the full quarter,
        // then three down the far edge, gaining five axially at a uniform slope.
        let expected = (7.0 + std::f64::consts::FRAC_PI_2).det_hypot(5.0);
        for (p, q) in [(a, b), (b, a)] {
            assert!((guide.shortest_length(p, q).unwrap() - expected).abs() < 1e-12);
        }
        assert_eq!(guide.wall_at(a).outward(a), Some(Vec3::Y));
        assert_eq!(guide.wall_at(b).outward(b), Some(Vec3::X));
        assert!(matches!(
            guide.wall_at(v(1.0, 1.0)),
            LeanWall::Cylinder { .. }
        ));
        assert_eq!(guide.shortest_length(a, v(4.0, 1.0)), Some(8.0));
        assert_eq!(guide.shortest_length(a, v(-2.0, 0.5)), None);
    }

    #[test]
    fn the_sharp_fixed_cut_is_short_by_the_departure_tangent() {
        let guide = GuideProfile {
            join: v(-0.5, 2.0),
            along: Vec3::X,
            centre: v(-0.5, -0.5),
            radius: 2.5,
        };
        // At -60 degrees, A to the join is 47.5. B's tangent has length
        // t = sqrt(|B-C|² - 2.5²); its radius makes the angle phi with +x.
        let a = v(-48.0, 2.0);
        let b = v(27.5, -27.5 * 3.0_f64.sqrt());
        let d = b - guide.centre;
        let t = (d.len2() - 2.5 * 2.5).sqrt();
        let phi = d.y.det_atan2(d.x) + t.det_atan2(2.5);
        let expected = 47.5 + 2.5 * (std::f64::consts::FRAC_PI_2 - phi) + t;
        assert!((expected - 104.96510).abs() < 5e-6);
        assert!((guide.shortest_length(a, b).unwrap() - expected).abs() < 1e-12);
    }

    #[test]
    fn the_corner_bound_is_the_same_far_from_the_world_origin() {
        // Ends 10 either side of the centre and 5 above it. On R10 each
        // tangent is 5 long and the two contact radii are (+/-6, 8).
        let expected = 10.0 + 20.0 * 6.0_f64.det_atan2(8.0);
        for x in [0.0, 1_000_000.0] {
            let guide =
                GuideProfile::over_edge(v(x, 0.0), v(1.0, 1.0), v(-1.0, 1.0), 8.0, 2.0).unwrap();
            let y = 5.0 - 8.0 * 2.0_f64.sqrt();
            let d = guide
                .shortest_length(v(x - 10.0, y), v(x + 10.0, y))
                .unwrap();
            assert!((d - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn the_leg_difference_follows_the_wrap_not_the_picked_cross_section() {
        // In section: 30 along the face, a quarter of R10, 20 down the edge.
        // Climb one mm axially per mm in section, so *both* legs grow by sqrt(2).
        let planar = 50.0 + 5.0 * std::f64::consts::PI;
        let a = v(-38.0, 2.0);
        let b = Vec3::new(2.0, -28.0, planar);
        for z in [0.0, 200.0, -50.0] {
            let g = GuideProfile::over_edge(Vec3::Z * z, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
            for (p, q, sign) in [(a, b, 1.0), (b, a, -1.0)] {
                let (length, legs) = g.shortest_path(p, q, 0.0).unwrap();
                assert!((length - planar * 2.0_f64.sqrt()).abs() < 1e-12);
                assert!((legs - sign * 10.0 * 2.0_f64.sqrt()).abs() < 1e-12);
            }
            // The same endpoint test for a plane and for the quarter circle:
            // allow rounding at the end, never an anchor inside the material.
            for p in [a, g.join] {
                let rounded = p - Vec3::Y * 1e-14;
                assert!(g.shortest_path(rounded, b, 1e-9).is_some());
                assert_eq!(g.shortest_path(p - Vec3::Y * 1e-5, b, 1e-9), None);
            }
        }
    }

    #[test]
    fn a_straight_landing_ends_at_the_join_or_touches_between_stations() {
        let g = GuideProfile::over_edge(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, 2.0).unwrap();
        // Contact from the start to x=-8, and from y=-8 to the end.
        let tol = 1e-9;
        let a = v(-40.0, 2.0);
        let b = v(20.0, 2.0);
        assert_eq!(g.touch_interval(a, b, tol), Some((0.0, 32.0 / 60.0)));
        assert_eq!(g.touch_interval(b, a, tol), Some((28.0 / 60.0, 1.0)));
        assert_eq!(
            g.touch_interval(v(2.0, 10.0), v(2.0, -30.0), tol),
            Some((18.0 / 40.0, 1.0))
        );
        // (-2,0) - C = (6,8), perpendicular to the projected line (4,-3).
        // The axial rise is 21 so the touch is at z=10.
        let p = v(-42.0, 30.0);
        let q = Vec3::new(42.0, -33.0, 21.0);
        let (s, t) = g.touch_interval(p, q, tol).unwrap();
        assert_eq!(s, t);
        assert!((p.lerp(q, t) - Vec3::new(-2.0, 0.0, 10.0)).len() < 1e-12);
        let d = Vec3::Y * 0.001;
        assert_eq!(g.touch_interval(p + d, q + d, tol), None);
        assert!(!g.segment_clears(p - d, q - d, -tol));
        let axial = v(-2.0, 0.0);
        assert_eq!(
            g.touch_interval(axial, axial + Vec3::Z, tol),
            Some((0.0, 1.0))
        );
    }

    #[test]
    fn a_rotated_join_is_not_an_extra_lift_off() {
        // Both the axial line and the departure tangent meet at the join.
        // Rounding the two ends onto different branches must not shorten an
        // axial landing or put the tangent's endpoint in the open segment.
        let t = std::f64::consts::PI / 36.0;
        let x = Vec3::new(t.det_cos(), 0.0, t.det_sin());
        let g = GuideProfile::over_edge(Vec3::ZERO, x, Vec3::Y, 8.0, 2.0).unwrap();
        let axis = x.cross(Vec3::Y);
        let a = g.join - axis * 25.0;
        let b = g.join + axis * 75.0;
        assert_eq!(g.touch_interval(a, b, 1e-9), Some((0.0, 1.0)));
        assert_eq!(g.touch_interval(a, a + x * 100.0, 1e-9), Some((0.0, 0.0)));
    }

    #[test]
    fn an_oblique_segment_can_cut_the_corner_far_along_the_prism() {
        let guide = GuideProfile {
            join: v(0.0, 10.0),
            along: Vec3::X,
            centre: Vec3::ZERO,
            radius: 10.0,
        };
        // Both ends clear. The shadow of the midpoint is (6, 6), inside R10,
        // though the 3D point nearest the centre is close to the first end.
        let a = v(1.0, 11.0);
        let b = Vec3::new(11.0, 1.0, 100.0);
        assert!(guide.clearance(a) > 0.0 && guide.clearance(b) > 0.0);
        assert!(!guide.segment_clears(a, b, 0.0));
        // The line 3x + 4y = 50 touches the corner at (6, 8).
        assert!(guide.segment_clears(v(2.0, 11.0), Vec3::new(14.0, 2.0, 100.0), -1e-12));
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
    fn a_rounded_corners_point_stands_where_its_faces_would_meet() {
        // The bracket's round: the edge at (40, 0, z) of a block, rounded R8, its cylinder's
        // axis through (32, 8), the flats x = 40 and y = 0 facing out along +x and -y.
        let (origin, axis, radius) = (v(32.0, 8.0, 0.0), v(0.0, 0.0, 1.0), 8.0);
        let support = v(1.0, 0.0, 0.0);
        let far = v(0.0, -1.0, 0.0);
        // From the end arc's own 45° point the corner stands at the edge the round replaced.
        let pick = v(
            32.0 + 8.0 / std::f64::consts::SQRT_2,
            8.0 - 8.0 / std::f64::consts::SQRT_2,
            0.0,
        );
        let point =
            GuideProfile::rounded_corner_point(origin, axis, radius, pick, support, far).unwrap();
        assert!((point - v(40.0, 0.0, 0.0)).len() < 1e-9, "{point:?}");
        // From a tangent edge's own station, z taken along the axis, the same corner.
        let point = GuideProfile::rounded_corner_point(
            origin,
            axis,
            radius,
            v(40.0, 8.0, 5.0),
            support,
            far,
        )
        .unwrap();
        assert!((point - v(40.0, 0.0, 5.0)).len() < 1e-9, "{point:?}");
        // And the profile over it leans a cable radius off the flats, as over_edge does.
        let profile = GuideProfile::over_edge(point, far, support, radius, 2.0).unwrap();
        assert!(
            (profile.clearance(profile.join) - 0.0).abs() < 1e-9,
            "{profile:?}"
        );
        assert!(
            (profile.clearance(profile.centre + profile.along * profile.radius) - 0.0).abs() < 1e-9,
            "{profile:?}"
        );
        // A degenerate axis or radius reads as nothing.
        assert!(
            GuideProfile::rounded_corner_point(
                origin,
                v(0.0, 0.0, 0.0),
                radius,
                pick,
                support,
                far
            )
            .is_none()
        );
        assert!(
            GuideProfile::rounded_corner_point(origin, axis, -1.0, pick, support, far).is_none()
        );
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
    fn segment_clearance_includes_the_ends_and_the_interior() {
        let a = v(80.0, 0.0, -2.0);
        let b = v(81.0, 0.0, 8.0);
        let wall = LeanWall::Cylinder {
            origin: v(80.5, 2.48, 0.0),
            axis: Vec3::Z,
            radius: 2.5,
        };
        // The ends are sqrt(2.48² + 0.5²) from the axis, the midpoint just 2.48.
        assert!(wall.clearance(a) > 0.0 && wall.clearance(b) > 0.0);
        assert!((wall.segment_clearance(a, b) + 0.02).abs() < 1e-12);
        assert!((wall.segment_clearance(b, a) + 0.02).abs() < 1e-12);
        // A point, an axial segment, and a segment directed away from the axis.
        for end in [a, a + Vec3::Z, a - Vec3::X] {
            assert_eq!(wall.segment_clearance(a, end), wall.clearance(a));
        }
        let plane = LeanWall::Plane {
            point: Vec3::ZERO,
            normal: Vec3::Z,
        };
        assert_eq!(plane.segment_clearance(b, a), -2.0);
    }

    #[test]
    fn cylinder_length_follows_the_winding_not_just_the_ends() {
        use std::f64::consts::PI;

        let wall = LeanWall::Cylinder {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 1.0,
        };
        let a = v(1.0, 1.0, 0.0);
        let b = v(1.0, -1.0, 3.0);
        let c = v(-1.0, 1.0, 0.0);
        let d = v(-1.0, -1.0, 0.0);
        // The chord touches x = 1. The other way takes two unit tangents
        // and half the unit circle, plus a full turn for each extra loop.
        assert_eq!(wall.wrap_length(&[a, b]), Some(a.dist(b)));
        let mut around = [a, c, d, b];
        assert!((wall.wrap_angle(&around).unwrap() - 1.5 * PI).abs() < 1e-12);
        around.reverse();
        assert!((wall.wrap_angle(&around).unwrap() + 1.5 * PI).abs() < 1e-12);
        assert!((wall.wrap_length(&around).unwrap() - (2.0 + PI).det_hypot(3.0)).abs() < 1e-12);
        let twice = [a, c, d, b, a, c, d, b];
        assert!(
            (wall.wrap_length(&twice).unwrap() - (2.0 + 3.0 * PI).det_hypot(3.0)).abs() < 1e-12
        );
        assert_eq!(wall.wrap_angle(&[a, d]), None);
        assert_eq!(wall.wrap_angle(&[a, Vec3::ZERO, b]), None);
        assert_eq!(wall.wrap_length(&[a, a * 0.5]), None);
    }

    #[test]
    fn tangent_shares_split_the_normal_on_the_basis() {
        let u = v(1.0, 0.0, 0.0);
        let w = v(0.0, 1.0, 0.0);
        let normal = v(0.6, 0.8, 0.0);
        assert_eq!(tangent_shares(u, w, normal), [0.6, 0.8]);
    }
}
