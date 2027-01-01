//! The surface of a part's face (a plane, a cylinder, or a ball's, a cone's or a ring's, with the
//! side its material is on), the curve a section plane cuts on it, and how two such faces lie to
//! each other: where they meet, which way each runs from there, whether one carries on the other.
//! A cut is a straight line, or on a cylinder a piece of an ellipse read by its angle about the
//! axis. Lengths are in millimetres.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::round_form::{PlaneCut, RoundForm};
use crate::vec_geom::Vec3Geom;

/// Below this cosine between a cylinder's axis and a section plane's normal the plane runs along
/// the axis: its cut is a ruling, a straight line.
const ALONG_AXIS: f64 = 1e-7;
/// How far (mm) a point may lie off a straight cut and still be on it.
const ON_LINE: f64 = 1e-4;
/// The most a leg may turn round a cylinder (radians of its section's angle).
const REACH: f64 = 2.0;

/// The sine of the angle between two surfaces under which they only touch, for the line in which they
/// cross. The line's direction is off by as much as the two normals are, divided by this sine. A place
/// held on a face within 1e-6 of its radius (2.4e-7 measured, a tube on edges rounded with 2 to 12 mm)
/// turns its normal by 1e-6 at most, so the line is known to 4e-5 here, half of what
/// [`along_crossing`] is there to correct (8e-5), and the better the steeper they cross. (Under 3
/// degrees there is no corner for a bead either.)
const CROSS_SINE: f64 = 0.05;
/// How far (rad) the end tangent of a curve fitted to the line in which two surfaces cross leans off it
/// at most. At the end of a leg of 10 mm that is 0.01 mm, which is as far as two ends may lie apart and
/// still be taken for one: a fit that is off by more could not have been meant for this line. The most
/// seen is 8e-5, on an edge rounded with 3 mm.
const FIT_LEAN: f64 = 1e-3;

/// The surface of a stock face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surf {
    /// `normal` points out of the material.
    Plane {
        /// A point of it.
        point: Vec3,
        /// Its unit normal.
        normal: Vec3,
    },
    /// `out` is 1 where the material is inside the cylinder (a tube's outside), -1 for a bore.
    Cylinder {
        /// A point of the axis.
        origin: Vec3,
        /// The axis' unit direction.
        axis: Vec3,
        /// The radius.
        radius: f64,
        /// 1 or -1.
        out: f64,
    },
    /// A ball, a cone or a ring.
    Round {
        /// The surface.
        form: RoundForm,
        /// As a cylinder's.
        out: f64,
    },
}

impl Surf {
    /// Whether it is a ball's, a cone's or a ring's.
    #[must_use]
    pub fn round(&self) -> bool {
        matches!(self, Surf::Round { .. })
    }

    /// The unit normal out of the material at `p` (a point of the surface, or near it).
    #[must_use]
    pub fn normal(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            Surf::Plane { normal, .. } => Some(normal),
            Surf::Cylinder {
                origin, axis, out, ..
            } => {
                let v = p - origin;
                (v - axis * v.dot(axis)).normalized().map(|n| n * out)
            }
            Surf::Round { form, out } => form.normal(p).map(|n| n * out),
        }
    }

    /// How far `p` lies off the surface, positive on the side away from the material.
    #[must_use]
    pub fn off(&self, p: Vec3) -> f64 {
        match *self {
            Surf::Plane { point, normal } => (p - point).dot(normal),
            Surf::Cylinder {
                origin,
                axis,
                radius,
                out,
            } => {
                let v = p - origin;
                ((v - axis * v.dot(axis)).len() - radius) * out
            }
            Surf::Round { form, out } => form.off(p) * out,
        }
    }

    /// The point of the surface nearest `p`.
    #[must_use]
    pub fn onto(&self, p: Vec3) -> Vec3 {
        match *self {
            Surf::Plane { point, normal } => p - normal * (p - point).dot(normal),
            Surf::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => {
                let v = p - origin;
                let h = v.dot(axis);
                match (v - axis * h).normalized() {
                    Some(u) => origin + axis * h + u * radius,
                    None => p,
                }
            }
            Surf::Round { form, .. } => form.onto(p),
        }
    }

    /// The curve the plane through `on` square to `t` (a unit vector) cuts on the surface, from
    /// `start` (a point of both) the way `toward` points.
    #[must_use]
    pub fn cut(&self, start: Vec3, on: Vec3, t: Vec3, toward: Vec3) -> Option<Cut> {
        match *self {
            Surf::Plane { normal, .. } => {
                let dir = normal.cross(t).normalized()?;
                let dir = if dir.dot(toward) < 0.0 { -dir } else { dir };
                Some(Cut::Line { from: start, dir })
            }
            Surf::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => {
                let c = axis.dot(t);
                if c.abs() < ALONG_AXIS {
                    let dir = if axis.dot(toward) < 0.0 { -axis } else { axis };
                    return Some(Cut::Line { from: start, dir });
                }
                let v = start - origin;
                let e1 = (v - axis * v.dot(axis)).normalized()?;
                let e2 = axis.cross(e1);
                let turn = |sign: f64| Cut::Turn {
                    origin,
                    axis,
                    e1,
                    e2,
                    radius,
                    k0: (origin - on).dot(t),
                    a1: e1.dot(t),
                    a2: e2.dot(t),
                    c,
                    sign,
                };
                let forward = turn(1.0);
                Some(if forward.rate(0.0).dot(toward) < 0.0 {
                    turn(-1.0)
                } else {
                    forward
                })
            }
            Surf::Round { form, .. } => form.cut(start, t, toward).map(Cut::Round),
        }
    }

    /// Whether this surface runs on smoothly into `beyond` at `p`, a point of both: their normals
    /// there within `cosine` of each other.
    #[must_use]
    pub fn carries_on(&self, beyond: &Surf, p: Vec3, cosine: f64) -> bool {
        self.normal(p)
            .zip(beyond.normal(p))
            .is_some_and(|(a, b)| a.dot(b) >= cosine)
    }

    /// Whether it is a cylinder about the line through `origin` along `along` (a unit vector),
    /// within `near`: the sine of the angle between the two, and how far its own origin lies off.
    #[must_use]
    pub fn about(&self, origin: Vec3, along: Vec3, near: f64) -> bool {
        matches!(*self, Surf::Cylinder { origin: o, axis, .. }
            if axis.cross(along).len() < near && (o - origin).cross(along).len() < near)
    }

    /// Whether it is a bore whose axis runs along `along` (a unit vector), the sine of the angle
    /// between them within `near`.
    #[must_use]
    pub fn bored_along(&self, along: Vec3, near: f64) -> bool {
        matches!(*self, Surf::Cylinder { axis, out, .. }
            if out < 0.0 && axis.cross(along).len() < near)
    }

    /// How far (radians) it is round a cylinder's axis from `a` to `b`; 0 on any other surface,
    /// and for a point on the axis.
    #[must_use]
    pub fn swing(&self, a: Vec3, b: Vec3) -> f64 {
        let Surf::Cylinder { origin, axis, .. } = *self else {
            return 0.0;
        };
        let radial = |p: Vec3| ((p - origin) - axis * (p - origin).dot(axis)).normalized();
        match (radial(a), radial(b)) {
            (Some(u), Some(v)) => u.dot(v).clamp(-1.0, 1.0).det_acos(),
            _ => 0.0,
        }
    }

    /// The way to the left of a line that runs along `along` through `p`, looked at from outside.
    #[must_use]
    pub fn left_of(&self, p: Vec3, along: Vec3) -> Option<Vec3> {
        self.normal(p)?.cross(along).normalized()
    }

    /// The piece of a cylinder that holds `points`, as the turn of a ruling about the axis: two
    /// points of the ruling (the first level with `middle`, a point of the cylinder amid them) and
    /// how far it turns (radians), `margin` to spare at either end. `None` on any other surface.
    #[must_use]
    pub fn patch(
        &self,
        middle: Vec3,
        points: impl IntoIterator<Item = Vec3>,
        margin: f64,
    ) -> Option<([Vec3; 2], f64)> {
        let Surf::Cylinder {
            origin,
            axis,
            radius,
            ..
        } = *self
        else {
            return None;
        };
        let v = middle - origin;
        let h = v.dot(axis);
        let e1 = (v - axis * h).normalized()?;
        let e2 = axis.cross(e1);
        // How far round the axis the points reach, either way from the middle.
        let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
        for q in points {
            let w = q - origin;
            let angle = w.dot(e2).det_atan2(w.dot(e1));
            lo = lo.min(angle);
            hi = hi.max(angle);
        }
        let (sin, cos) = (lo - margin).det_sin_cos();
        let a = origin + axis * h + (e1 * cos + e2 * sin) * radius;
        Some(([a, a + axis * radius.max(10.0)], hi - lo + 2.0 * margin))
    }
}

/// The curve a section plane cuts on a surface, from a point of it, by its travel `s`: millimetres
/// along a straight cut, radians about the axis on a cylinder.
#[derive(Clone, Copy, Debug)]
pub enum Cut {
    /// A straight cut.
    Line {
        /// Where it starts.
        from: Vec3,
        /// Its unit direction.
        dir: Vec3,
    },
    /// The point at angle `sign * s` from `e1` about `axis`, at the height the plane gives it:
    /// `h = -(k0 + radius (a1 cos + a2 sin)) / c`.
    Turn {
        /// A point of the axis.
        origin: Vec3,
        /// The axis' unit direction.
        axis: Vec3,
        /// From the axis to the start, a unit vector.
        e1: Vec3,
        /// Square to `axis` and `e1`.
        e2: Vec3,
        /// The radius.
        radius: f64,
        /// How far the origin lies before the plane.
        k0: f64,
        /// `e1` along the plane's normal.
        a1: f64,
        /// `e2` along the plane's normal.
        a2: f64,
        /// `axis` along the plane's normal.
        c: f64,
        /// 1 or -1: the way round.
        sign: f64,
    },
    /// On a ball, a cone or a ring: by millimetres along the line it starts off on.
    Round(PlaneCut),
}

impl Cut {
    /// The point at travel `s`.
    #[must_use]
    pub fn at(&self, s: f64) -> Vec3 {
        match *self {
            Cut::Line { from, dir } => from + dir * s,
            Cut::Turn {
                origin,
                axis,
                e1,
                e2,
                radius,
                k0,
                a1,
                a2,
                c,
                sign,
            } => {
                let (sin, cos) = (sign * s).det_sin_cos();
                let h = -(k0 + radius * (a1 * cos + a2 * sin)) / c;
                origin + axis * h + (e1 * cos + e2 * sin) * radius
            }
            Cut::Round(cut) => cut.at(s),
        }
    }

    /// How fast the point moves with the travel, at `s`.
    #[must_use]
    pub fn rate(&self, s: f64) -> Vec3 {
        match *self {
            Cut::Line { dir, .. } => dir,
            Cut::Turn {
                axis,
                e1,
                e2,
                radius,
                a1,
                a2,
                c,
                sign,
                ..
            } => {
                let (sin, cos) = (sign * s).det_sin_cos();
                let dh = radius * (a1 * sin - a2 * cos) / c;
                (axis * dh + (e2 * cos - e1 * sin) * radius) * sign
            }
            Cut::Round(cut) => cut.rate(s),
        }
    }

    /// The travel to `x`, a point of the same plane and surface: negative behind the start.
    /// `None` for a point that is not on a straight cut (a cylinder's other ruling).
    #[must_use]
    pub fn travel_to(&self, x: Vec3) -> Option<f64> {
        match *self {
            Cut::Line { from, dir } => {
                let v = x - from;
                let s = v.dot(dir);
                ((v - dir * s).len() <= ON_LINE).then_some(s)
            }
            Cut::Turn {
                origin,
                e1,
                e2,
                sign,
                ..
            } => {
                let v = x - origin;
                Some(v.dot(e2).det_atan2(v.dot(e1)) * sign)
            }
            Cut::Round(cut) => cut.travel_to(x, ON_LINE),
        }
    }

    /// The travel that is `mm` long at the start.
    #[must_use]
    pub fn step(&self, mm: f64) -> f64 {
        mm / self.rate(0.0).len().max(1e-12)
    }

    /// The most travel a leg is followed for.
    #[must_use]
    pub fn reach(&self) -> f64 {
        match self {
            Cut::Line { .. } => f64::INFINITY,
            Cut::Turn { .. } => REACH,
            Cut::Round(cut) => cut.reach(),
        }
    }

    /// The first travel, not past `limit`, at which the cut is the chord `z` from `root`: where a
    /// leg gauge of that size set on the root touches the surface. `None` when the cut does not
    /// get that far within the limit.
    #[must_use]
    pub fn chord(&self, root: Vec3, z: f64, limit: f64) -> Option<f64> {
        let past = |s: f64| (self.at(s) - root).len() - z;
        if past(0.0) >= 0.0 {
            return Some(0.0);
        }
        match *self {
            Cut::Line { from, dir } => {
                let w = from - root;
                let b = w.dot(dir);
                let s = -b + (b * b - (w.len2() - z * z)).max(0.0).sqrt();
                (s <= limit).then_some(s)
            }
            Cut::Turn { .. } | Cut::Round(_) => {
                let limit = limit.min(self.reach());
                let stride = self.step(0.25 * z).min(self.reach() / 40.0);
                let mut hi = 0.0;
                while hi < limit {
                    let mut lo = hi;
                    hi = (hi + stride).min(limit);
                    if past(hi) >= 0.0 {
                        for _ in 0..80 {
                            let mid = 0.5 * (lo + hi);
                            if mid <= lo || mid >= hi {
                                break;
                            }
                            if past(mid) >= 0.0 {
                                hi = mid;
                            } else {
                                lo = mid;
                            }
                        }
                        return Some(hi);
                    }
                }
                None
            }
        }
    }
}

/// How far off either surface [`meet`]'s point may lie (mm), as near as a sewing takes two edges for one.
const MET: f64 = 1e-6;

/// The point of both surfaces in the plane through `r` square to `tan`, nearest `r`. `None` where
/// the two run alongside each other there, or do not meet near it.
#[must_use]
pub fn meet(a: &Surf, b: &Surf, r: Vec3, tan: Vec3) -> Option<Vec3> {
    let mut x = r;
    for step in 0..12 {
        let f = [a.off(x), b.off(x), (x - r).dot(tan)];
        // (past the sixth step only where the surfaces cross so flat that it is not there yet)
        let near = if step < 6 { 1e-13 } else { MET };
        if f.iter().all(|v| v.abs() < near) {
            break;
        }
        let (na, nb) = (a.normal(x)?, b.normal(x)?);
        let det = na.dot(nb.cross(tan));
        if det.abs() < 1e-9 {
            return None;
        }
        x -= (nb.cross(tan) * f[0] + tan.cross(na) * f[1] + na.cross(nb) * f[2]) / det;
    }
    let left = [a.off(x), b.off(x), (x - r).dot(tan)];
    left.iter().all(|v| v.abs() <= MET).then_some(x)
}

/// The normals of the surfaces `a` and `b` at `r`, and the way each runs from there: square to
/// `tan`, away from the other.
#[must_use]
pub fn sides(a: &Surf, b: &Surf, r: Vec3, tan: Vec3) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
    let (na, nb) = (a.normal(r)?, b.normal(r)?);
    let away = |n: Vec3, other: Vec3| {
        n.cross(tan)
            .normalized()
            .map(|d| if d.dot(other) < 0.0 { -d } else { d })
    };
    Some((na, nb, away(na, nb)?, away(nb, na)?))
}

/// The way the line in which the surfaces `a` and `b` cross runs at `r`, a point of both, towards `tan`, the tangent there of a
/// curve fitted to that line. The curve's own is off by up to 1e-4 rad at its ends, and two curves that go on into one another
/// so end square to two different planes. `None` where the surfaces touch without crossing, and where `tan` runs another way
/// than their line by more than such a fit is off: `r` is then no place of it.
#[must_use]
pub fn along_crossing(a: &Surf, b: &Surf, r: Vec3, tan: Vec3) -> Option<Vec3> {
    let across = a.normal(r)?.cross(b.normal(r)?);
    let way = (across.len() > CROSS_SINE)
        .then_some(across)?
        .normalized()?;
    let way = if way.dot(tan) < 0.0 { way * -1.0 } else { way };
    ((way - tan.normalized()?).len() <= FIT_LEAN).then_some(way)
}

/// The share of `way` that runs to the left of a line along `along` on a face of the unit normal
/// `normal`, looked at from outside: 1 square to the line, below 0 to its right.
#[must_use]
pub fn leftward(way: Vec3, normal: Vec3, along: Vec3) -> f64 {
    way.dot(normal.cross(along)) / way.len().max(1e-12)
}

/// How far (radians) an evenly turning curve drawn as the straight strips between `points` turns
/// from end to end. Its first and last strips differ by one strip's share less.
#[must_use]
pub fn strips_turn(points: &[Vec3]) -> f64 {
    let n = points.len().saturating_sub(1);
    if n < 2 {
        return 0.0;
    }
    let way = |k: usize| (*points.get(k + 1)? - *points.get(k)?).normalized();
    let between = way(0)
        .zip(way(n - 1))
        .map_or(0.0, |(a, b)| a.dot(b).clamp(-1.0, 1.0).det_acos());
    between * n as f64 / (n - 1) as f64
}

/// Whether the closed loop through `points` runs counter-clockwise about `outward`. `None` for a
/// loop with no area.
#[must_use]
pub fn runs_about(points: &[Vec3], outward: Vec3) -> Option<bool> {
    let mean = points.iter().fold(Vec3::ZERO, |sum, p| sum + *p) / points.len().max(1) as f64;
    let mut area = Vec3::ZERO;
    for (p, next) in points.iter().zip(points.iter().cycle().skip(1)) {
        area += (*p - mean).cross(*next - mean);
    }
    (area.len() > 1e-12).then(|| area.dot(outward) >= 0.0)
}

/// The way a curve runs near `p` (a point of it), from the `points` read along it.
#[must_use]
pub fn runs_near(points: &[Vec3], p: Vec3) -> Option<Vec3> {
    let (nearest, _) = points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (**a - p).len().total_cmp(&(**b - p).len()))?;
    let before = points.get(nearest.saturating_sub(1))?;
    let after = points.get((nearest + 1).min(points.len() - 1))?;
    (*after - *before).normalized()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tube of radius 30 round z crosses a level plane in a circle: at (30, 0) it runs along y, whichever way and up to 1e-3 rad off
    /// a curve fitted to it says. One that runs another way, and a plane that only touches the tube, give none.
    #[test]
    fn two_surfaces_cross_along_their_own_line() {
        let tube = Surf::Cylinder {
            origin: Vec3::ZERO,
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 30.0,
            out: 1.0,
        };
        let level = Surf::Plane {
            point: Vec3::new(0.0, 0.0, 30.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let at = Vec3::new(30.0, 0.0, 30.0);
        for (tan, way) in [
            (Vec3::new(8e-5, 1.0, -8e-5), 1.0),
            (Vec3::new(8e-5, -1.0, 0.0), -1.0),
        ] {
            let along = along_crossing(&tube, &level, at, tan).unwrap();
            assert!(
                (along - Vec3::new(0.0, way, 0.0)).len() < 1e-15,
                "{along:?}"
            );
        }
        assert!(along_crossing(&tube, &level, at, Vec3::new(0.01, 1.0, 0.0)).is_none());
        // just within each limit and just past it: how far the curve leans, and how flat the two cross
        for (lean, given) in [(0.95 * FIT_LEAN, true), (1.05 * FIT_LEAN, false)] {
            let tan = Vec3::new(lean, 1.0, 0.0);
            assert_eq!(
                along_crossing(&tube, &level, at, tan).is_some(),
                given,
                "{lean}"
            );
        }
        for (sine, given) in [(1.02 * CROSS_SINE, true), (0.98 * CROSS_SINE, false)] {
            let flat = Surf::Plane {
                point: at,
                normal: Vec3::new((1.0 - sine * sine).sqrt(), 0.0, sine),
            };
            let along = along_crossing(&tube, &flat, at, Vec3::new(0.0, 1.0, 0.0));
            assert_eq!(along.is_some(), given, "{sine}");
        }
        let beside = Surf::Plane {
            point: Vec3::new(30.0, 0.0, 0.0),
            normal: Vec3::new(-1.0, 0.0, 0.0),
        };
        assert!(along_crossing(&tube, &beside, at, Vec3::new(0.0, 1.0, 0.0)).is_none());
    }

    /// A ball of radius 1 and a level plane: at 0.99 they meet where `x^2 + z^2` is 1 in the plane through
    /// the root, at 1.001 nowhere, and a place off the ball is not given for one. At 0.999, looked for from
    /// 0.9 along, the sixth step is 2.4e-5 off and the seventh 1.4e-7.
    #[test]
    fn two_surfaces_that_do_not_meet_give_no_point() {
        let ball = Surf::Round {
            form: RoundForm::Sphere {
                center: Vec3::ZERO,
                radius: 1.0,
            },
            out: 1.0,
        };
        let from = |x: f64, z: f64| {
            let level = Surf::Plane {
                point: Vec3::Z * z,
                normal: Vec3::Z,
            };
            meet(
                &ball,
                &level,
                Vec3::new(x, 0.0, (1.0 - x * x).sqrt()),
                Vec3::Y,
            )
        };
        let met = from(0.03, 0.99).unwrap();
        assert!(
            (met.len() - 1.0).abs() < 1e-9 && (met.z - 0.99).abs() < 1e-9,
            "{met:?}"
        );
        assert!(from(0.03, 1.001).is_none());
        let far = from(0.9, 0.999).unwrap();
        assert!(
            (far.len() - 1.0).abs() <= MET && (far.z - 0.999).abs() <= MET,
            "{far:?}"
        );
    }

    #[test]
    fn a_plane_cut_is_the_line_square_to_the_section() {
        let surf = Surf::Plane {
            point: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let start = Vec3::new(1.0, 2.0, 0.0);
        let cut = surf.cut(start, start, Vec3::X, Vec3::Y).unwrap();
        let s = cut.chord(start, 4.0, f64::INFINITY).unwrap();
        assert!((cut.at(s) - Vec3::new(1.0, 6.0, 0.0)).len() < 1e-12);
        assert!(cut.chord(start, 4.0, 3.0).is_none());
    }

    /// A plane leaning 30 degrees off a cylinder's axis cuts an ellipse on it: every point of the
    /// cut is on the cylinder and in the plane, its rate is its derivative, and the toe is the
    /// chord away.
    #[test]
    fn a_cylinder_cut_stays_on_the_cylinder_and_in_the_plane() {
        let surf = Surf::Cylinder {
            origin: Vec3::new(3.0, -2.0, 1.0),
            axis: Vec3::Z,
            radius: 19.0,
            out: 1.0,
        };
        let start = Vec3::new(3.0 + 19.0, -2.0, 5.0);
        let t = Vec3::new(0.0, 0.5, 0.75_f64.sqrt());
        let cut = surf.cut(start, start, t, Vec3::Y).unwrap();
        assert!((cut.at(0.0) - start).len() < 1e-9);
        for k in 0..=20 {
            let s = 0.05 * f64::from(k);
            let p = cut.at(s);
            assert!(
                surf.off(p).abs() < 1e-9 && (p - start).dot(t).abs() < 1e-9,
                "{s}: {p:?}"
            );
            let fd = (cut.at(s + 1e-6) - cut.at(s - 1e-6)) / 2e-6;
            assert!((fd - cut.rate(s)).len() < 1e-6, "{s}");
        }
        assert!(cut.rate(0.0).dot(Vec3::Y) > 0.0);
        let s = cut.chord(start, 4.24, f64::INFINITY).unwrap();
        assert!(((cut.at(s) - start).len() - 4.24).abs() < 1e-9);
        assert!((cut.travel_to(cut.at(s)).unwrap() - s).abs() < 1e-9);
        // The other way round, the travel still counts up from the start.
        let back = surf.cut(start, start, t, -Vec3::Y).unwrap();
        assert!(back.at(0.1).y < start.y && back.travel_to(back.at(0.1)).unwrap() > 0.0);
    }

    /// A section plane along the axis cuts a ruling.
    #[test]
    fn a_section_along_the_axis_cuts_a_ruling() {
        let surf = Surf::Cylinder {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 6.0,
            out: 1.0,
        };
        let start = Vec3::new(6.0, 0.0, 2.0);
        let cut = surf.cut(start, start, Vec3::Y, -Vec3::Z).unwrap();
        assert!(matches!(cut, Cut::Line { .. }));
        assert!((cut.at(3.0) - Vec3::new(6.0, 0.0, -1.0)).len() < 1e-12);
        assert_eq!(surf.normal(start), Some(Vec3::X));
        let bore = Surf::Cylinder {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 6.0,
            out: -1.0,
        };
        assert_eq!(bore.normal(start), Some(-Vec3::X));
        let within = Vec3::new(5.0, 0.0, 0.0);
        assert!(bore.off(within) > 0.0 && surf.off(within) < 0.0);
        assert!((surf.onto(Vec3::new(9.0, 0.0, 4.0)) - Vec3::new(6.0, 0.0, 4.0)).len() < 1e-12);
    }
    /// A wall x = 0 on a seat z = 0 meet along Y: from a point off both the root is level
    /// with it, and the legs run up the wall and out along the seat.
    #[test]
    fn two_planes_meet_in_their_root() {
        let wall = Surf::Plane {
            point: Vec3::ZERO,
            normal: Vec3::X,
        };
        let seat = Surf::Plane {
            point: Vec3::ZERO,
            normal: Vec3::Z,
        };
        let root = meet(&wall, &seat, Vec3::new(0.3, 5.0, 0.2), Vec3::Y).unwrap();
        assert!((root - Vec3::new(0.0, 5.0, 0.0)).len() < 1e-12);
        assert_eq!(
            sides(&wall, &seat, root, Vec3::Y),
            Some((Vec3::X, Vec3::Z, Vec3::Z, Vec3::X))
        );
        assert!(meet(&seat, &seat, Vec3::new(0.0, 0.0, 1.0), Vec3::Y).is_none());
        assert!(!wall.carries_on(&seat, root, 0.99) && seat.carries_on(&seat, root, 0.99));
        // Left of a line along X on the seat is Y (Z x X).
        assert_eq!(seat.left_of(root, Vec3::X), Some(Vec3::Y));
        let way = Vec3::new(3.0, 4.0, 0.0);
        assert!((leftward(way, Vec3::Z, Vec3::X) - 0.8).abs() < 1e-12);
    }

    /// Round a cylinder of radius 6 about Z: from X to Y is a quarter turn, whatever the heights. A
    /// patch over the angles 0 to 1 radian from its middle at 0.5, with 0.1 to spare, is a ruling
    /// at -0.1 turned by 1.2, its second point 10 up (a radius under 10 counts as 10).
    #[test]
    fn a_cylinder_is_turned_about_its_axis() {
        let at = |angle: f64, z: f64| Vec3::new(6.0 * angle.det_cos(), 6.0 * angle.det_sin(), z);
        let bore = Surf::Cylinder {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius: 6.0,
            out: -1.0,
        };
        let quarter = bore.swing(Vec3::new(6.0, 0.0, 1.0), Vec3::new(0.0, 6.0, 4.0));
        assert!((quarter - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let ([a, b], turn) = bore
            .patch(at(0.5, 2.0), [at(0.0, 0.0), at(1.0, 4.0)], 0.1)
            .unwrap();
        assert!((a - at(-0.1, 2.0)).len() < 1e-12 && (b - at(-0.1, 12.0)).len() < 1e-12);
        assert!((turn - 1.2).abs() < 1e-12);
        assert!(bore.bored_along(-Vec3::Z, 1e-6) && !bore.bored_along(Vec3::X, 1e-6));
        assert!(bore.about(Vec3::new(0.0, 0.0, 9.0), Vec3::Z, 1e-6));
        assert!(!bore.about(Vec3::new(0.1, 0.0, 9.0), Vec3::Z, 1e-6));
    }

    /// A square run counter-clockwise about Z, and the other way about -Z; two strips square to
    /// each other are the ends of an even half turn (90 degrees x 2 / 1).
    #[test]
    fn loops_and_strips_are_read_from_their_points() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let square = [p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)];
        assert_eq!(runs_about(&square, Vec3::Z), Some(true));
        assert_eq!(runs_about(&square, -Vec3::Z), Some(false));
        assert_eq!(runs_about(&square[..2], Vec3::Z), None);
        assert_eq!(runs_near(&square, p(0.1, 0.0)), Some(Vec3::X));
        assert!((strips_turn(&square[..3]) - std::f64::consts::PI).abs() < 1e-12);
        assert!(strips_turn(&square[..2]).abs() < 1e-12);
    }
}
