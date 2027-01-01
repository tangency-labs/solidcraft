//! Rigid motions of the plane, applied exactly to every kind of profile segment, and of space.
//!
//! Not upstream (SolidCraft's sheet development, moved here from SolidCraft's `crates/math`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::vec_geom::{Vec2Geom, Vec3Geom};
use crate::{affine, det, vector};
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

    /// The motion a matrix is, given by its columns (the images of the axes, then the shift). `None`
    /// where it is none: `x` and `y` as for [`Rigid3::frame`], and `z` within `tol` of `x × y`, which
    /// a mirror's is not.
    #[must_use]
    pub fn from_columns(m: &[[f64; 4]; 4], tol: f64) -> Option<Rigid3> {
        let [x, y, z, shift] = m.map(|[x, y, z, _]| Vec3::new(x, y, z));
        Rigid3::frame(shift, x, y).filter(|f| f.z.dist(z) <= tol)
    }

    /// The frame at `origin` that runs along `way` on a surface facing `out`, a unit vector square
    /// to `way`: its axes are `way` made unit length, `out` × `way` and `out`. `None` when `way`
    /// has no length or is not square to `out` (see [`Rigid3::frame`]).
    #[must_use]
    pub fn on_surface(origin: Vec3, way: Vec3, out: Vec3) -> Option<Rigid3> {
        let way = way.normalized()?;
        Rigid3::frame(origin, way, out.cross(way))
    }

    /// How far, at most, this motion puts a point within `reach` of the origin from where `other`
    /// puts it.
    #[must_use]
    pub fn farthest_off(&self, other: &Rigid3, reach: f64) -> f64 {
        let turned = self.x.dist(other.x) + self.y.dist(other.y) + self.z.dist(other.z);
        self.shift.dist(other.shift) + reach * turned
    }

    /// The frame of an axis placement as STEP has it (ISO 10303-42, `axis2_placement_3d`), at
    /// `origin`: its z along `axis`, +Z when none is given, and its x the part of `ref_direction`
    /// square to z. With no `ref_direction`, x is the part of +X, or of +Y where z is along X
    /// (`first_proj_axis`). `None` for numbers that are not finite, a direction of no length, or a
    /// `ref_direction` along the axis.
    #[must_use]
    pub fn axis_placement(
        origin: Vec3,
        axis: Option<Vec3>,
        ref_direction: Option<Vec3>,
    ) -> Option<Rigid3> {
        let (_, z) = vector::length_and_unit(axis.unwrap_or(Vec3::Z).into())?;
        let square = |v: Vec3| affine::frame_axes(z, v.into()).map(|[_, x]| Vec3::from(x));
        let x = match ref_direction {
            Some(given) => square(given)?,
            None => square(Vec3::X).or_else(|| square(Vec3::Y))?,
        };
        let z = Vec3::from(z);
        origin.is_finite().then(|| Rigid3 {
            x,
            y: z.cross(x),
            z,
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

    /// The motion that lays this frame on the frame `to`: what stands somewhere in this frame
    /// stands in the same place of `to` after it.
    #[must_use]
    pub fn onto(&self, to: &Rigid3) -> Rigid3 {
        self.inverse().then(to)
    }

    /// This motion as an affine map.
    #[must_use]
    pub fn matrix(&self) -> affine::Matrix {
        affine::from_axes(
            [self.x.into(), self.y.into(), self.z.into()],
            self.shift.into(),
        )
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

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

    fn axes(axis: Option<Vec3>, ref_direction: Option<Vec3>) -> Option<[Vec3; 3]> {
        Rigid3::axis_placement(Vec3::ZERO, axis, ref_direction).map(|f| [f.x, f.y, f.z])
    }

    /// By hand from y = z × x. With z along X or against it, X has no part square to z, so x is Y:
    /// X × Y = Z and -X × Y = -Z. For z = (0, s, s) X is square already, and z × X = (0, s, -s).
    #[test]
    fn an_axis_placement_without_directions_takes_the_standards() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        assert_eq!(axes(None, None), Some([x, y, z]));
        assert_eq!(axes(Some(x * 5.0), None), Some([y, z, x]));
        assert_eq!(axes(Some(-x * 2.0), None), Some([y, -z, -x]));
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let leaning = axes(Some(Vec3::new(0.0, 3.0, 3.0)), None).unwrap();
        let expected = [x, Vec3::new(0.0, s, -s), Vec3::new(0.0, s, s)];
        assert!(
            leaning.iter().zip(expected).all(|(a, b)| a.dist(b) < 1e-15),
            "{leaning:?}"
        );
    }

    /// A reference direction that leans out of the plane square to z counts by its part in it:
    /// (0, 3, 7) is Y there, and Z × Y = -X.
    #[test]
    fn an_axis_placement_squares_its_reference_direction() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        assert_eq!(axes(None, Some(Vec3::new(0.0, 3.0, 7.0))), Some([y, -x, z]));
        assert_eq!(axes(Some(z), Some(z * -2.0)), None, "along the axis");
        assert_eq!(axes(Some(z), Some(Vec3::ZERO)), None);
        assert_eq!(axes(Some(Vec3::ZERO), None), None);
        assert_eq!(axes(Some(Vec3::new(0.0, f64::NAN, 1.0)), None), None);
        let nowhere = Vec3::new(f64::INFINITY, 0.0, 0.0);
        assert_eq!(Rigid3::axis_placement(nowhere, None, None), None);
    }

    /// The first frame stands at (10, 0, 0) with z along X and x along Y, so its y is Z: the point
    /// (x, y, z) is at (y, z, x - 10) in it. The second stands at (100, 50, 0) unturned, so the
    /// point goes to (100 + y, 50 + z, x - 10).
    #[test]
    fn a_frame_laid_on_another_carries_its_points_there() {
        let from = Rigid3::axis_placement(Vec3::X * 10.0, Some(Vec3::X), Some(Vec3::Y)).unwrap();
        let to = Rigid3::axis_placement(Vec3::new(100.0, 50.0, 0.0), None, None).unwrap();
        let laid = from.onto(&to);
        assert_eq!(
            laid.point(Vec3::new(1.0, 2.0, 3.0)),
            Vec3::new(102.0, 53.0, -9.0)
        );
        assert_eq!(
            laid.matrix(),
            [
                [0.0, 0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [100.0, 50.0, -10.0, 1.0],
            ]
        );
        assert_eq!(
            affine::apply_point(&laid.matrix(), [1.0, 2.0, 3.0]),
            [102.0, 53.0, -9.0]
        );
    }
}
