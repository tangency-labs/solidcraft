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

    /// The angle of the turn from this motion's to `other`'s, in radians.
    #[must_use]
    pub fn angle_to(&self, other: &Rigid3) -> f64 {
        let trace = self.x.dot(other.x) + self.y.dot(other.y) + self.z.dot(other.z);
        det::acos(((trace - 1.0) / 2.0).clamp(-1.0, 1.0))
    }

    /// Travel along a local line to put the nearest point of a normal
    /// extrusion at a signed distance from a plane. The line has already
    /// been inset by `inset` in the plane normal's in-chart direction.
    /// Also return the inset travel per unit of normal distance.
    fn offset_to_plane(
        &self,
        line: (Vec2, Vec2),
        plane: (Vec3, Vec3),
        depth: f64,
        distance: f64,
        inset: f64,
    ) -> Option<(f64, f64)> {
        let (point, normal) = plane;
        let rate = normal.dot(self.vector(line.1.extend(0.0)));
        let projection = normal.cross(self.z).len();
        if rate.abs() <= FRAME_TOL || projection <= FRAME_TOL {
            return None;
        }
        let near = (depth * normal.dot(self.z)).min(0.0);
        let delta = normal.dot(point - self.point(line.0.extend(0.0))) + distance
            - near
            - inset * projection;
        let travel = delta / rate;
        travel.is_finite().then_some((travel, projection.recip()))
    }
}

/// The dividing plane between two rays in different charts. Translating
/// the plane changes the intersection points but not these directions.
#[derive(Clone, Copy, Debug)]
pub struct RayBisector {
    /// Unit normal pointing toward the first ray.
    pub normal: Vec3,
    /// Intersection direction in each chart, pointing into its chosen half.
    pub directions: [Vec2; 2],
    /// Mean direction of the two intersections in space.
    pub line: Vec3,
    /// Signed turn between the faces about that direction, first face on the left.
    pub turn: f64,
}

/// The insets on two charts that held a given distance to a common
/// plane. Moving a cut one unit in its chart changes that distance by
/// the length of the plane normal projected onto the chart.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlaneInsets {
    distance: f64,
    insets: (f64, f64),
    per_distance: [f64; 2],
}

impl PlaneInsets {
    /// Always measure from the original pair, so repeated edits do
    /// not accumulate error.
    #[must_use]
    pub fn at_distance(&self, distance: f64) -> (f64, f64) {
        let delta = distance - self.distance;
        (
            self.insets.0 + delta * self.per_distance[0],
            self.insets.1 + delta * self.per_distance[1],
        )
    }
}

impl RayBisector {
    /// Place the divider halfway between two points on lines in the rays'
    /// charts. Each line is (origin, direction, parameter at the point).
    /// Return the line parameters that clear the divider by `distance` on
    /// opposite sides after the insets, the midpoint in space and how
    /// to adjust the insets for a new distance.
    #[must_use]
    pub fn offset_lines(
        &self,
        [a, b]: [Rigid3; 2],
        lines: [(Vec2, Vec2, f64); 2],
        depth: f64,
        distance: f64,
        insets: (f64, f64),
    ) -> Option<([f64; 2], Vec3, PlaneInsets)> {
        let [(pa, da, ta), (pb, db, tb)] = lines.map(|(o, d, t)| (o + d * t, d, t));
        let middle = a.point(pa.extend(0.0)).lerp(b.point(pb.extend(0.0)), 0.5);
        let (dx, sa) =
            a.offset_to_plane((pa, da), (middle, self.normal), depth, distance, insets.0)?;
        let (dy, sb) =
            b.offset_to_plane((pb, db), (middle, -self.normal), depth, distance, insets.1)?;
        let (x, y) = (ta + dx, tb + dy);
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let offsets = PlaneInsets {
            distance,
            insets,
            per_distance: [sa, sb],
        };
        Some(([x, y], middle, offsets))
    }
}

/// Bisect two rays directed away from a corner. Each ray has a unit
/// direction in its chart and a direction into the desired half of it.
/// Returns none for parallel planes, a tilt beyond `max_tilt` radians or
/// when the directions do not select a unique oriented intersection.
#[must_use]
pub fn bisect_rays(
    frames: [Rigid3; 2],
    rays: [Vec2; 2],
    into: [Vec2; 2],
    max_tilt: f64,
) -> Option<RayBisector> {
    let [a, b] = frames;
    if !(0.0..=std::f64::consts::PI).contains(&max_tilt) || a.z.dot(b.z) < det::cos(max_tilt) {
        return None;
    }
    a.z.cross(b.z).normalized()?;
    let normal = (a.vector(rays[0].extend(0.0)) - b.vector(rays[1].extend(0.0))).normalized()?;
    let cut = |frame: Rigid3, inward: Vec2| {
        let line = frame.z.cross(normal).normalized()?;
        let local = frame.inverse().vector(line);
        let dir = Vec2::new(local.x, local.y);
        let side = dir.dot(inward);
        (side.abs() > FRAME_TOL).then_some((dir * side.signum(), line * side.signum()))
    };
    let ((da, la), (db, lb)) = (cut(a, into[0])?, cut(b, into[1])?);
    // Opposite halves part as they leave the corner. Averaging their
    // directions would invent a seam even for an arbitrarily small tilt.
    if la.dot(lb) <= 0.0 {
        return None;
    }
    let line = (la + lb).normalized()?;
    let way = if da.perp().dot(rays[0]) > 0.0 {
        line
    } else {
        -line
    };
    let across = (-b.z).cross(way);
    let turn = det::atan2(across.dot(a.z), across.dot(way.cross(a.z)));
    Some(RayBisector {
        normal,
        directions: [da, db],
        line,
        turn,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_divider_uses_the_midpoint_in_space_and_offsets_in_each_chart() {
        let b =
            Rigid3::frame(Vec3::new(4.0, 1.0, 2.0), Vec3::Y, Vec3::new(-0.8, 0.0, 0.6)).unwrap();
        let frames = [Rigid3::IDENTITY, b];
        let cut = bisect_rays(frames, [Vec2::X; 2], [Vec2::Y, -Vec2::Y], 1.0).unwrap();
        // The points in space are (2, 0, 0) and (4, 2, 2). Both lie on
        // x - y = 2. A unit step along either line clears it by 1/sqrt(2).
        let lines = [(Vec2::X, Vec2::X, 1.0), (-Vec2::X, Vec2::X, 2.0)];
        let (at, middle, offsets) = cut
            .offset_lines(
                frames,
                lines,
                0.0,
                std::f64::consts::FRAC_1_SQRT_2,
                (0.0, 0.0),
            )
            .unwrap();
        assert_eq!(middle, Vec3::new(3.0, 1.0, 1.0));
        assert!((at[0] - 2.0).abs() < 1e-12 && (at[1] - 3.0).abs() < 1e-12);
        // In B the tilted chart sees only sqrt(1 - 0.6²/2) of the normal.
        let (da, db) = offsets.at_distance(std::f64::consts::FRAC_1_SQRT_2 + 0.15);
        assert!((da - 0.15).abs() < 1e-12);
        assert!((db * 0.82_f64.sqrt() - 0.15).abs() < 1e-12);
    }

    #[test]
    fn swapping_the_rays_preserves_the_divider_and_reverses_its_normal() {
        let a = Rigid3::IDENTITY;
        let b = Rigid3::frame(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(0.0, 1.0, 0.1).normalized().unwrap(),
        )
        .unwrap();
        let x = bisect_rays([a, b], [Vec2::X, Vec2::Y], [Vec2::Y, Vec2::X], 0.2).unwrap();
        let y = bisect_rays([b, a], [Vec2::Y, Vec2::X], [Vec2::X, Vec2::Y], 0.2).unwrap();
        assert!((x.normal + y.normal).len() < 1e-12);
        assert!(x.directions[0].dist(y.directions[1]) < 1e-12);
        assert!(x.directions[1].dist(y.directions[0]) < 1e-12);
        assert!(bisect_rays([a, b], [Vec2::X; 2], [Vec2::Y; 2], 0.2).is_none());
        assert!(bisect_rays([a, b], [Vec2::X, Vec2::Y], [Vec2::Y, -Vec2::X], 0.2).is_none());
        assert!(bisect_rays([a, b], [Vec2::X, Vec2::Y], [Vec2::Y, Vec2::X], 0.01).is_none());
        assert!(
            a.offset_to_plane((Vec2::ZERO, Vec2::X), (Vec3::ZERO, Vec3::Y), 1.0, 0.1, 0.0)
                .is_none()
        );
    }
}
