//! A stock face's surface (a plane or a cylinder, with the side its material is on) and the
//! curve a section plane cuts on it: a straight line, or on a cylinder a piece of an ellipse
//! read by its angle about the axis. No kernel call is made here.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

/// Below this cosine between a cylinder's axis and a section plane's normal the plane runs along
/// the axis: its cut is a ruling, a straight line.
const ALONG_AXIS: f64 = 1e-7;
/// How far (mm) a point may lie off a straight cut and still be on it.
const ON_LINE: f64 = 1e-4;
/// The most a leg may turn round a cylinder (radians of its section's angle).
const REACH: f64 = 2.0;

/// The surface of a stock face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Surf {
    /// `normal` points out of the material.
    Plane { point: Vec3, normal: Vec3 },
    /// `out` is 1 where the material is inside the cylinder (a tube's outside), -1 for a bore.
    Cylinder { origin: Vec3, axis: Vec3, radius: f64, out: f64 },
}

impl Surf {
    /// The unit normal out of the material at `p` (a point of the surface, or near it).
    pub(crate) fn normal(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            Surf::Plane { normal, .. } => Some(normal),
            Surf::Cylinder { origin, axis, out, .. } => {
                let v = p - origin;
                (v - axis * v.dot(axis)).normalized().map(|n| n * out)
            }
        }
    }

    /// How far `p` lies off the surface, positive on the side away from the material.
    pub(crate) fn off(&self, p: Vec3) -> f64 {
        match *self {
            Surf::Plane { point, normal } => (p - point).dot(normal),
            Surf::Cylinder { origin, axis, radius, out } => {
                let v = p - origin;
                ((v - axis * v.dot(axis)).len() - radius) * out
            }
        }
    }

    /// The point of the surface nearest `p`.
    pub(crate) fn onto(&self, p: Vec3) -> Vec3 {
        match *self {
            Surf::Plane { point, normal } => p - normal * (p - point).dot(normal),
            Surf::Cylinder { origin, axis, radius, .. } => {
                let v = p - origin;
                let h = v.dot(axis);
                match (v - axis * h).normalized() {
                    Some(u) => origin + axis * h + u * radius,
                    None => p,
                }
            }
        }
    }

    /// The curve the plane through `on` square to `t` (a unit vector) cuts on the surface, from
    /// `start` (a point of both) the way `toward` points.
    pub(crate) fn cut(&self, start: Vec3, on: Vec3, t: Vec3, toward: Vec3) -> Option<Cut> {
        match *self {
            Surf::Plane { normal, .. } => {
                let dir = normal.cross(t).normalized()?;
                Some(Cut::Line { from: start, dir: if dir.dot(toward) < 0.0 { -dir } else { dir } })
            }
            Surf::Cylinder { origin, axis, radius, .. } => {
                let c = axis.dot(t);
                if c.abs() < ALONG_AXIS {
                    return Some(Cut::Line { from: start, dir: if axis.dot(toward) < 0.0 { -axis } else { axis } });
                }
                let v = start - origin;
                let e1 = (v - axis * v.dot(axis)).normalized()?;
                let e2 = axis.cross(e1);
                let turn = |sign: f64| Cut::Turn { origin, axis, e1, e2, radius, k0: (origin - on).dot(t), a1: e1.dot(t), a2: e2.dot(t), c, sign };
                let forward = turn(1.0);
                Some(if forward.rate(0.0).dot(toward) < 0.0 { turn(-1.0) } else { forward })
            }
        }
    }
}

/// The curve a section plane cuts on a surface, from a point of it, by its travel `s`: millimetres
/// along a straight cut, radians about the axis on a cylinder.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cut {
    Line {
        from: Vec3,
        dir: Vec3,
    },
    /// The point at angle `sign * s` from `e1` about `axis`, at the height the plane gives it:
    /// `h = -(k0 + radius (a1 cos + a2 sin)) / c`.
    Turn {
        origin: Vec3,
        axis: Vec3,
        e1: Vec3,
        e2: Vec3,
        radius: f64,
        k0: f64,
        a1: f64,
        a2: f64,
        c: f64,
        sign: f64,
    },
}

impl Cut {
    /// The point at travel `s`.
    pub(crate) fn at(&self, s: f64) -> Vec3 {
        match *self {
            Cut::Line { from, dir } => from + dir * s,
            Cut::Turn { origin, axis, e1, e2, radius, k0, a1, a2, c, sign } => {
                let (sin, cos) = (sign * s).det_sin_cos();
                let h = -(k0 + radius * (a1 * cos + a2 * sin)) / c;
                origin + axis * h + (e1 * cos + e2 * sin) * radius
            }
        }
    }

    /// How fast the point moves with the travel, at `s`.
    pub(crate) fn rate(&self, s: f64) -> Vec3 {
        match *self {
            Cut::Line { dir, .. } => dir,
            Cut::Turn { axis, e1, e2, radius, a1, a2, c, sign, .. } => {
                let (sin, cos) = (sign * s).det_sin_cos();
                let dh = radius * (a1 * sin - a2 * cos) / c;
                (axis * dh + (e2 * cos - e1 * sin) * radius) * sign
            }
        }
    }

    /// The travel to `x`, a point of the same plane and surface: negative behind the start.
    /// `None` for a point that is not on a straight cut (a cylinder's other ruling).
    pub(crate) fn travel_to(&self, x: Vec3) -> Option<f64> {
        match *self {
            Cut::Line { from, dir } => {
                let v = x - from;
                let s = v.dot(dir);
                ((v - dir * s).len() <= ON_LINE).then_some(s)
            }
            Cut::Turn { origin, e1, e2, sign, .. } => {
                let v = x - origin;
                Some(v.dot(e2).det_atan2(v.dot(e1)) * sign)
            }
        }
    }

    /// The travel that is `mm` long at the start.
    pub(crate) fn step(&self, mm: f64) -> f64 {
        mm / self.rate(0.0).len().max(1e-12)
    }

    /// The most travel a leg is followed for.
    pub(crate) fn reach(&self) -> f64 {
        match self {
            Cut::Line { .. } => f64::INFINITY,
            Cut::Turn { .. } => REACH,
        }
    }

    /// The first travel, not past `limit`, at which the cut is the chord `z` from `root`: where a
    /// leg gauge of that size set on the root touches the surface. `None` when the cut does not
    /// get that far within the limit.
    pub(crate) fn chord(&self, root: Vec3, z: f64, limit: f64) -> Option<f64> {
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
            Cut::Turn { .. } => {
                let limit = limit.min(REACH);
                let stride = self.step(0.25 * z).min(0.05);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plane_cut_is_the_line_square_to_the_section() {
        let surf = Surf::Plane { point: Vec3::ZERO, normal: Vec3::Z };
        let cut = surf.cut(Vec3::new(1.0, 2.0, 0.0), Vec3::new(1.0, 2.0, 0.0), Vec3::X, Vec3::Y).unwrap();
        let s = cut.chord(Vec3::new(1.0, 2.0, 0.0), 4.0, f64::INFINITY).unwrap();
        assert!((cut.at(s) - Vec3::new(1.0, 6.0, 0.0)).len() < 1e-12);
        assert!(cut.chord(Vec3::new(1.0, 2.0, 0.0), 4.0, 3.0).is_none());
    }

    /// A plane leaning 30 degrees off a cylinder's axis cuts an ellipse on it: every point of the
    /// cut is on the cylinder and in the plane, its rate is its derivative, and the toe is the
    /// chord away.
    #[test]
    fn a_cylinder_cut_stays_on_the_cylinder_and_in_the_plane() {
        let surf = Surf::Cylinder { origin: Vec3::new(3.0, -2.0, 1.0), axis: Vec3::Z, radius: 19.0, out: 1.0 };
        let start = Vec3::new(3.0 + 19.0, -2.0, 5.0);
        let t = Vec3::new(0.0, 0.5, 0.75_f64.sqrt());
        let cut = surf.cut(start, start, t, Vec3::Y).unwrap();
        assert!((cut.at(0.0) - start).len() < 1e-9);
        for k in 0..=20 {
            let s = 0.05 * f64::from(k);
            let p = cut.at(s);
            assert!(surf.off(p).abs() < 1e-9 && (p - start).dot(t).abs() < 1e-9, "{s}: {p:?}");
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
        let surf = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 6.0, out: 1.0 };
        let start = Vec3::new(6.0, 0.0, 2.0);
        let cut = surf.cut(start, start, Vec3::Y, -Vec3::Z).unwrap();
        assert!(matches!(cut, Cut::Line { .. }));
        assert!((cut.at(3.0) - Vec3::new(6.0, 0.0, -1.0)).len() < 1e-12);
        assert_eq!(surf.normal(start), Some(Vec3::X));
        let bore = Surf::Cylinder { origin: Vec3::ZERO, axis: Vec3::Z, radius: 6.0, out: -1.0 };
        assert_eq!(bore.normal(start), Some(-Vec3::X));
        assert!(bore.off(Vec3::new(5.0, 0.0, 0.0)) > 0.0 && surf.off(Vec3::new(5.0, 0.0, 0.0)) < 0.0);
        assert!((surf.onto(Vec3::new(9.0, 0.0, 4.0)) - Vec3::new(6.0, 0.0, 4.0)).len() < 1e-12);
    }
}
