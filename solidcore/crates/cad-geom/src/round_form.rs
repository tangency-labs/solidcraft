//! A ball's, a cone's or a ring's surface as a formula: how far a point lies off it, its normal,
//! and the curve a plane square to the surface cuts on it, read by its travel along the line it
//! starts off on. (On a cone or a ring that curve has no simple form; each of its points is found
//! by Newton steps, a few to a point.)

use cad_values::Vec3;

use crate::about_line::{off_line, same_line};
use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// A point this near (mm) the surface is on it: a Newton step further changes nothing.
const FOUND: f64 = 1e-12;
/// A point no nearer than this (mm) after the last step is no point of the cut.
const LOST: f64 = 1e-9;
/// The most Newton steps to a point of a cut.
const STEPS: usize = 12;
/// The least cosine between the surface's normal and the way a cut's height is measured.
const UPRIGHT: f64 = 0.1;
/// How far a cut is followed, as a share of the surface's tightest radius where it starts: a
/// circle has turned 64 degrees there.
const FOLLOWED: f64 = 0.9;

/// The surface. Directions are unit vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoundForm {
    /// A ball's skin.
    Sphere {
        /// The ball's middle.
        center: Vec3,
        /// The ball's radius.
        radius: f64,
    },
    /// A cone's side: `axis` points from its apex into it.
    Cone {
        /// The cone's point.
        apex: Vec3,
        /// The way from the point into the cone.
        axis: Vec3,
        /// The angle (radians) between the axis and the side.
        half_angle: f64,
    },
    /// A ring's skin (a pipe elbow, a dished head's knuckle).
    Torus {
        /// The ring's middle.
        center: Vec3,
        /// The line the ring runs round.
        axis: Vec3,
        /// The radius of the ring's centre line.
        major: f64,
        /// The radius of the round that runs along it.
        minor: f64,
    },
}

impl RoundForm {
    /// How far `p` lies off the surface: positive away from the ball's middle, the cone's axis or
    /// the ring's centre line.
    #[must_use]
    pub fn off(&self, p: Vec3) -> f64 {
        match *self {
            RoundForm::Sphere { center, radius } => (p - center).len() - radius,
            RoundForm::Cone {
                apex,
                axis,
                half_angle,
            } => {
                let (sin, cos) = half_angle.det_sin_cos();
                off_line(p, apex, axis).len() * cos - (p - apex).dot(axis) * sin
            }
            RoundForm::Torus {
                center,
                axis,
                major,
                minor,
            } => {
                let out = off_line(p, center, axis).len() - major;
                let up = (p - center).dot(axis);
                (out * out + up * up).sqrt() - minor
            }
        }
    }

    /// The unit normal at `p`, the way [`RoundForm::off`] grows. `None` where there is none (at a
    /// ball's middle, on an axis, on a ring's centre line).
    #[must_use]
    pub fn normal(&self, p: Vec3) -> Option<Vec3> {
        match *self {
            RoundForm::Sphere { center, .. } => (p - center).normalized(),
            RoundForm::Cone {
                apex,
                axis,
                half_angle,
            } => {
                let (sin, cos) = half_angle.det_sin_cos();
                Some(off_line(p, apex, axis).normalized()? * cos - axis * sin)
            }
            RoundForm::Torus {
                center,
                axis,
                major,
                ..
            } => {
                let round = center + off_line(p, center, axis).normalized()? * major;
                (p - round).normalized()
            }
        }
    }

    /// The point of the surface nearest `p`; `p` itself where the surface has no normal there.
    #[must_use]
    pub fn onto(&self, p: Vec3) -> Vec3 {
        self.normal(p).map_or(p, |n| p - n * self.off(p))
    }

    /// The radius of the tightest the surface bends at `p`.
    #[must_use]
    pub fn tightest(&self, p: Vec3) -> f64 {
        match *self {
            RoundForm::Sphere { radius, .. } => radius,
            RoundForm::Cone {
                apex,
                axis,
                half_angle,
            } => off_line(p, apex, axis).len() / half_angle.det_cos(),
            RoundForm::Torus { major, minor, .. } => minor.min(major - minor),
        }
    }

    /// Whether `other` is this surface, its lengths within `near` (mm) and its directions within a
    /// billionth.
    #[must_use]
    pub fn same(&self, other: &RoundForm, near: f64) -> bool {
        const LEAN: f64 = 1e-9;
        match (*self, *other) {
            (
                RoundForm::Sphere { center, radius },
                RoundForm::Sphere {
                    center: c,
                    radius: r,
                },
            ) => center.dist(c) < near && (radius - r).abs() < near,
            (
                RoundForm::Cone {
                    apex,
                    axis,
                    half_angle,
                },
                RoundForm::Cone {
                    apex: a,
                    axis: x,
                    half_angle: h,
                },
            ) => {
                apex.dist(a) < near
                    && axis.dot(x) > 0.0
                    && same_line((apex, axis), (a, x), LEAN, near)
                    && (half_angle - h).abs() < LEAN
            }
            (
                RoundForm::Torus {
                    center,
                    axis,
                    major,
                    minor,
                },
                RoundForm::Torus {
                    center: c,
                    axis: x,
                    major: m,
                    minor: n,
                },
            ) => {
                center.dist(c) < near
                    && same_line((center, axis), (c, x), LEAN, near)
                    && (major - m).abs() < near
                    && (minor - n).abs() < near
            }
            _ => false,
        }
    }

    /// The curve the plane through `from` (a point of the surface) square to `across` cuts on the
    /// surface, from there the way `toward` points. `None` where the plane only touches it.
    #[must_use]
    pub fn cut(&self, from: Vec3, across: Vec3, toward: Vec3) -> Option<PlaneCut> {
        let way = self.normal(from)?.cross(across).normalized()?;
        let way = if way.dot(toward) < 0.0 { -way } else { way };
        Some(PlaneCut {
            form: *self,
            from,
            way,
            up: across.cross(way),
            reach: FOLLOWED * self.tightest(from),
        })
    }
}

/// The curve a plane cuts on a [`RoundForm`], by its travel: how far (mm) a point of it is from
/// the start along the line the curve starts off on.
#[derive(Clone, Copy, Debug)]
pub struct PlaneCut {
    form: RoundForm,
    from: Vec3,
    way: Vec3,
    up: Vec3,
    reach: f64,
}

impl PlaneCut {
    /// The point at travel `s`. Not a number where the curve does not get that far.
    #[must_use]
    pub fn at(&self, s: f64) -> Vec3 {
        let level = self.from + self.way * s;
        let (mut p, mut height) = (level, 0.0);
        for _ in 0..STEPS {
            let off = self.form.off(p);
            if off.abs() < FOUND {
                return p;
            }
            let steep = self.form.normal(p).map_or(0.0, |n| n.dot(self.up));
            if steep.abs() < UPRIGHT {
                break;
            }
            height -= off / steep;
            p = level + self.up * height;
        }
        if self.form.off(p).abs() < LOST {
            p
        } else {
            Vec3::new(f64::NAN, f64::NAN, f64::NAN)
        }
    }

    /// How fast the point moves with the travel, at `s`.
    #[must_use]
    pub fn rate(&self, s: f64) -> Vec3 {
        let n = self.form.normal(self.at(s)).unwrap_or(self.up);
        self.way - self.up * (n.dot(self.way) / n.dot(self.up))
    }

    /// The travel to `x`, a point of the curve within `near` (mm): negative behind the start.
    /// `None` for a point that is not on it.
    #[must_use]
    pub fn travel_to(&self, x: Vec3, near: f64) -> Option<f64> {
        let s = (x - self.from).dot(self.way);
        ((self.at(s) - x).len() <= near).then_some(s)
    }

    /// The most travel the curve is followed for.
    #[must_use]
    pub fn reach(&self) -> f64 {
        self.reach
    }
}

/// How many flat rows a strip `long` (mm) across takes on a surface bent to `radius`, for none of
/// them to stand further than `dip` (mm) off it.
#[must_use]
pub fn flat_rows(radius: f64, long: f64, dip: f64) -> usize {
    // half a chord squared is `dip (2 radius - dip)`
    let across = dip * (2.0 * radius - dip).max(radius);
    (0.5 * long / across.sqrt()).ceil().max(1.0) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cuts on a ball, a cone and a ring: every point on the surface and in the plane, the rate the
    /// curve's own, the travel found back from the point.
    #[test]
    fn a_cut_stays_on_its_surface_and_in_its_plane() {
        let ball = RoundForm::Sphere {
            center: Vec3::new(3.0, -2.0, 1.0),
            radius: 50.0,
        };
        let cone = RoundForm::Cone {
            apex: Vec3::new(0.0, 0.0, 100.0),
            axis: -Vec3::Z,
            half_angle: 0.5,
        };
        let ring = RoundForm::Torus {
            center: Vec3::ZERO,
            axis: Vec3::Z,
            major: 90.0,
            minor: 30.0,
        };
        for form in [ball, cone, ring] {
            let from = form.onto(Vec3::new(40.0, 25.0, 30.0));
            let across = form
                .normal(from)
                .unwrap()
                .cross(Vec3::new(0.3, 0.5, 0.8))
                .normalized()
                .unwrap();
            for toward in [Vec3::Y, -Vec3::Y] {
                let cut = form.cut(from, across, toward).unwrap();
                assert!(cut.rate(0.0).dot(toward) > 0.0);
                for s in [0.0, 0.5, 3.0, 8.0] {
                    let p = cut.at(s);
                    assert!(
                        form.off(p).abs() < 1e-9 && (p - from).dot(across).abs() < 1e-9,
                        "{form:?} {s}: {p:?}"
                    );
                    let step = (cut.at(s + 1e-5) - cut.at(s - 1e-5)) * 5e4;
                    assert!((step - cut.rate(s)).len() < 1e-6, "{form:?} {s}");
                    assert!((cut.travel_to(p, 1e-6).unwrap() - s).abs() < 1e-9);
                }
                assert!(cut.travel_to(from + Vec3::Z * 9.0, 1e-4).is_none());
            }
            assert!(form.same(&form, 1e-6));
        }
        assert!(!ball.same(&ring, 1e-6));
        // past the ball's side there is no point: 60 mm along a tangent of a 50 mm ball
        let top = ball
            .cut(Vec3::new(3.0, -2.0, 51.0), Vec3::X, Vec3::Y)
            .unwrap();
        assert!(top.at(60.0).len().is_nan());
    }

    /// 5 mm on a 50 mm ball, 0.01 mm deep at most: one flat row bows 5 x 5 / (8 x 50) = 0.0625 mm,
    /// three 0.0069.
    #[test]
    fn rows_keep_within_their_dip() {
        assert_eq!(flat_rows(50.0, 5.0, 0.01), 3);
        assert_eq!(flat_rows(5000.0, 5.0, 0.01), 1);
        // 200 - sqrt(200^2 - 2^2) is 0.01000025: one row of 4 is just too long
        assert_eq!(flat_rows(200.0, 4.0, 0.01), 2);
    }
}
