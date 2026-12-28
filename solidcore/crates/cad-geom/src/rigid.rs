//! Rigid motions of the plane, applied exactly to every kind of profile segment, and of space.
//!
//! Not upstream (SolidCraft's sheet development, moved here from SolidCraft's `crates/math`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::det;
use crate::vec_geom::{Vec2Geom, Vec3Geom};
use cad_values::{Loop2, Region2, Seg2};
use cad_values::{Vec2, Vec3};

/// How far from a unit vector, or from square to another, a frame's axis may be.
const FRAME_TOL: f64 = 1e-9;

/// A rigid motion of the plane: a turn about the origin (its cosine and sine), then a shift. It
/// never reflects, so a panel keeps its handedness and an arc its sense of turning.
///
/// Its parts are private, so no value scales or reflects: it is made only by its constructors,
/// as the kernel's `develop::rigid::Rigid2` is.
///
/// ```compile_fail
/// use cad_geom::rigid::Rigid2;
/// use cad_values::Vec2;
/// let scaled = Rigid2 { cos: 2.0, sin: 0.0, shift: Vec2::ZERO };
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid2 {
    /// The turn's cosine.
    cos: f64,
    /// The turn's sine.
    sin: f64,
    /// The shift after the turn.
    shift: Vec2,
}

impl Rigid2 {
    /// The motion that moves nothing.
    pub const IDENTITY: Rigid2 = Rigid2 {
        cos: 1.0,
        sin: 0.0,
        shift: Vec2::ZERO,
    };

    /// The turn by `angle` radians about the origin.
    #[must_use]
    pub fn turn(angle: f64) -> Rigid2 {
        Rigid2 {
            cos: det::cos(angle),
            sin: det::sin(angle),
            shift: Vec2::ZERO,
        }
    }

    /// The pure shift by `by`, no turn.
    #[must_use]
    pub fn shifted(by: Vec2) -> Rigid2 {
        Rigid2 {
            cos: 1.0,
            sin: 0.0,
            shift: by,
        }
    }

    /// The turn that takes the x axis to the unit direction `dir`, then the shift `shift`. `dir`
    /// must have length one: its parts become the turn's cosine and sine as they are.
    #[must_use]
    pub fn along_unit(dir: Vec2, shift: Vec2) -> Rigid2 {
        Rigid2 {
            cos: dir.x,
            sin: dir.y,
            shift,
        }
    }

    /// This motion, then a shift by `by`.
    #[must_use]
    pub fn then_shift(&self, by: Vec2) -> Rigid2 {
        Rigid2 {
            shift: self.shift + by,
            ..*self
        }
    }

    /// The turn's cosine.
    #[must_use]
    pub fn cos(&self) -> f64 {
        self.cos
    }

    /// The turn's sine.
    #[must_use]
    pub fn sin(&self) -> f64 {
        self.sin
    }

    /// The shift after the turn.
    #[must_use]
    pub fn shift(&self) -> Vec2 {
        self.shift
    }

    /// The motion that puts the point `from` on `to` and turns the direction `from_dir` to
    /// `to_dir`. `None` when either direction has no length.
    #[must_use]
    pub fn onto(from: Vec2, from_dir: Vec2, to: Vec2, to_dir: Vec2) -> Option<Rigid2> {
        let (f, t) = (from_dir.normalized()?, to_dir.normalized()?);
        let (cos, sin) = (f.dot(t), f.cross(t));
        let turned = Rigid2 {
            cos,
            sin,
            shift: Vec2::ZERO,
        };
        Some(Rigid2 {
            shift: to - turned.vector(from),
            ..turned
        })
    }

    /// The motion taking each pair's first point to its second: the turn read from the first
    /// pair and the first pair whose start lies apart from it (no turn when every start
    /// coincides), about the first start, then the shift that puts it on its end. `None`
    /// without a pair.
    #[must_use]
    pub fn fitted(pairs: &[(Vec2, Vec2)]) -> Option<Rigid2> {
        let (from, to) = *pairs.first()?;
        let angle = pairs
            .iter()
            .find(|(f, _)| f.dist(from) > 1e-9)
            .map_or(0.0, |(f, t)| {
                let (df, dt) = (*f - from, *t - to);
                det::atan2(dt.y, dt.x) - det::atan2(df.y, df.x)
            });
        let turned = Rigid2::turn(angle);
        Some(turned.then_shift(to - turned.vector(from)))
    }

    /// The turn this motion makes, in radians.
    #[must_use]
    pub fn angle(&self) -> f64 {
        det::atan2(self.sin, self.cos)
    }

    /// A vector turned.
    #[must_use]
    pub fn vector(&self, v: Vec2) -> Vec2 {
        Vec2::new(
            self.cos * v.x - self.sin * v.y,
            self.sin * v.x + self.cos * v.y,
        )
    }

    /// A point moved.
    #[must_use]
    pub fn point(&self, p: Vec2) -> Vec2 {
        self.vector(p) + self.shift
    }

    /// This motion, then `next`.
    #[must_use]
    pub fn then(&self, next: &Rigid2) -> Rigid2 {
        let turn = Rigid2 {
            shift: Vec2::ZERO,
            ..*next
        };
        Rigid2 {
            cos: next.cos * self.cos - next.sin * self.sin,
            sin: next.sin * self.cos + next.cos * self.sin,
            shift: turn.vector(self.shift) + next.shift,
        }
    }

    /// The motion undone.
    #[must_use]
    pub fn inverse(&self) -> Rigid2 {
        let back = Rigid2 {
            cos: self.cos,
            sin: -self.sin,
            shift: Vec2::ZERO,
        };
        Rigid2 {
            shift: -back.vector(self.shift),
            ..back
        }
    }

    /// A segment moved: control points move, and an arc keeps its radius and sweep and turns
    /// its start angle. Exact for every kind of segment, since a rigid motion maps each one to
    /// one of its own kind.
    #[must_use]
    pub fn seg(&self, s: &Seg2) -> Seg2 {
        match *s {
            Seg2::Line { a, b } => Seg2::Line {
                a: self.point(a),
                b: self.point(b),
            },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Seg2::Arc {
                center: self.point(center),
                radius,
                start: start + self.angle(),
                sweep,
            },
            Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                p0: self.point(p0),
                p1: self.point(p1),
                p2: self.point(p2),
                p3: self.point(p3),
            },
            Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                a: self.point(a),
                apex: self.point(apex),
                b: self.point(b),
                w,
            },
            Seg2::Bezier { n, mut p } => {
                // Only the first n + 1 points are the curve's; the unused tail stays zero.
                for q in p.iter_mut().take(usize::from(n) + 1) {
                    *q = self.point(*q);
                }
                Seg2::Bezier { n, p }
            }
        }
    }

    /// A loop moved, segment by segment.
    #[must_use]
    pub fn loop2(&self, l: &Loop2) -> Loop2 {
        Loop2 {
            segs: l.segs.iter().map(|s| self.seg(s)).collect(),
        }
    }

    /// A region moved, loop by loop.
    #[must_use]
    pub fn region(&self, r: &Region2) -> Region2 {
        Region2 {
            outer: self.loop2(&r.outer),
            holes: r.holes.iter().map(|h| self.loop2(h)).collect(),
        }
    }
}

/// A rigid motion of space: a turn that puts the axes on `x`, `y` and `z` (unit vectors, square
/// to each other and right-handed), then a shift. It never reflects.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rigid3 {
    /// Where the x axis goes.
    pub x: Vec3,
    /// Where the y axis goes.
    pub y: Vec3,
    /// Where the z axis goes.
    pub z: Vec3,
    /// The shift after the turn.
    pub shift: Vec3,
}

impl Rigid3 {
    /// The motion that moves nothing.
    pub const IDENTITY: Rigid3 = Rigid3 {
        x: Vec3::X,
        y: Vec3::Y,
        z: Vec3::Z,
        shift: Vec3::ZERO,
    };

    /// The frame at `origin` whose axes are `x`, `y` and `x × y`. `None` unless `x` and `y` are
    /// unit vectors square to each other, within [`FRAME_TOL`].
    #[must_use]
    pub fn frame(origin: Vec3, x: Vec3, y: Vec3) -> Option<Rigid3> {
        let unit = |v: Vec3| (v.len() - 1.0).abs() <= FRAME_TOL;
        (origin.is_finite() && unit(x) && unit(y) && x.dot(y).abs() <= FRAME_TOL).then(|| Rigid3 {
            x,
            y,
            z: x.cross(y),
            shift: origin,
        })
    }

    /// A vector turned.
    #[must_use]
    pub fn vector(&self, v: Vec3) -> Vec3 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }

    /// A point moved.
    #[must_use]
    pub fn point(&self, p: Vec3) -> Vec3 {
        self.vector(p) + self.shift
    }

    /// This motion, then `next`.
    #[must_use]
    pub fn then(&self, next: &Rigid3) -> Rigid3 {
        Rigid3 {
            x: next.vector(self.x),
            y: next.vector(self.y),
            z: next.vector(self.z),
            shift: next.point(self.shift),
        }
    }

    /// The motion undone.
    #[must_use]
    pub fn inverse(&self) -> Rigid3 {
        // The turn's transpose.
        let (x, y, z) = (self.x, self.y, self.z);
        let back = Rigid3 {
            x: Vec3::new(x.x, y.x, z.x),
            y: Vec3::new(x.y, y.y, z.y),
            z: Vec3::new(x.z, y.z, z.z),
            shift: Vec3::ZERO,
        };
        Rigid3 {
            shift: -back.vector(self.shift),
            ..back
        }
    }

    /// How far a point moved as seen from something that may have moved itself: the point went
    /// from `was` to `is` while what it is seen from went from this frame to `now`. Zero when both
    /// made the same move.
    #[must_use]
    pub fn seen_apart(&self, was: Vec3, now: &Rigid3, is: Vec3) -> f64 {
        self.inverse().point(was).distance(now.inverse().point(is))
    }

    /// The angle of the turn from this motion's to `other`'s, in radians.
    #[must_use]
    pub fn angle_to(&self, other: &Rigid3) -> f64 {
        let trace = self.x.dot(other.x) + self.y.dot(other.y) + self.z.dot(other.z);
        det::acos(((trace - 1.0) / 2.0).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(origin: [f64; 3], x: [f64; 3], y: [f64; 3]) -> Rigid3 {
        Rigid3::frame(origin.into(), x.into(), y.into()).unwrap()
    }

    /// A point is seen where it stands from what it is seen from: a move of that alone, or of the
    /// point alone, shows in full, and a move both make does not show.
    #[test]
    fn a_point_moves_only_against_what_it_is_seen_from() {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let plate = frame([30.0, 20.0, 5.0], x, y);
        let (was, is) = (Vec3::new(55.0, 35.0, 7.5), Vec3::new(50.0, 35.0, 7.5));
        // The point alone, 5 along x; then the frame alone, 3-4-0 the other way.
        assert_eq!(plate.seen_apart(was, &plate, is), 5.0);
        assert_eq!(
            plate.seen_apart(was, &frame([33.0, 24.0, 5.0], x, y), was),
            5.0
        );
        // Both by the same shift, and both by the same quarter turn about z: nothing to see.
        let together = Vec3::new(65.0, 35.0, 7.5);
        assert_eq!(
            plate.seen_apart(was, &frame([40.0, 20.0, 5.0], x, y), together),
            0.0
        );
        let turned = frame([-20.0, 30.0, 5.0], y, [-1.0, 0.0, 0.0]);
        assert_eq!(
            plate.seen_apart(was, &turned, Vec3::new(-35.0, 55.0, 7.5)),
            0.0
        );
        // The frame turned on the spot by a quarter: the point 25 along x and 15 along y of it is
        // now 15 along x and -25 along y, √(10² + 40²) from where it was.
        let spun = frame([30.0, 20.0, 5.0], y, [-1.0, 0.0, 0.0]);
        let apart = plate.seen_apart(was, &spun, was);
        assert!((apart - 1700.0_f64.sqrt()).abs() < 1e-12, "{apart}");
    }

    #[test]
    fn fitted_turns_and_shifts_each_pair_onto_its_end() {
        let motion = Rigid2::turn(0.7).then_shift(Vec2::new(3.0, -2.0));
        let starts = [
            Vec2::new(1.0, 1.0),
            Vec2::new(4.0, -1.0),
            Vec2::new(-2.0, 5.0),
        ];
        let pairs: Vec<_> = starts.iter().map(|&p| (p, motion.point(p))).collect();
        let fit = Rigid2::fitted(&pairs).expect("a pair");
        for &p in &starts {
            let (a, b) = (fit.point(p), motion.point(p));
            assert!(
                (a - b).x.abs() < 1e-9 && (a - b).y.abs() < 1e-9,
                "{a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn fitted_shifts_alone_when_every_start_coincides_and_needs_a_pair() {
        let p = Vec2::new(1.0, 2.0);
        let fit = Rigid2::fitted(&[(p, Vec2::new(4.0, 6.0))]).expect("a pair");
        assert_eq!(fit.angle(), 0.0);
        assert_eq!(fit.point(Vec2::new(0.0, 0.0)), Vec2::new(3.0, 4.0));
        assert!(Rigid2::fitted(&[]).is_none());
    }
}
