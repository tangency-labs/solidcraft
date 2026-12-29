//! Rigid motions of the plane, applied exactly to every kind of profile segment, and of space.
//!
//! Not upstream (SolidCraft's sheet development, moved here from SolidCraft's `crates/math`).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::vec_geom::{Vec2Geom, Vec3Geom};
use crate::{Aabb2, affine, det, vector};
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

    /// The four corners of `b` moved, counterclockwise from its low corner. A box's corners are
    /// the outline of the box turned with this motion, which an axis-aligned box cannot hold.
    #[must_use]
    pub fn box_corners(&self, b: &Aabb2) -> [Vec2; 4] {
        [
            b.min,
            Vec2::new(b.max.x, b.min.y),
            b.max,
            Vec2::new(b.min.x, b.max.y),
        ]
        .map(|corner| self.point(corner))
    }
}

/// A segment shorter than this is a point.
const POINT_LEN: f64 = 1e-9;

/// Whether the convex outlines `a` and `b` (corners in order) reach more than `tol` into each
/// other across every one of their sides' lines: seen from each side, laid along the x axis by
/// [`Rigid2::onto`], the two outlines' spans across it overlap by more than `tol`. Touching
/// outlines, two points and an empty outline never do at a `tol` of zero or more. A negative `tol`
/// also takes outlines that stay less than `-tol` apart across every side's line; a segment is an
/// outline of its two ends.
#[must_use]
pub fn convex_overlap(a: &[Vec2], b: &[Vec2], tol: f64) -> bool {
    // Each side's line as the x axis, its start at the origin.
    let frames = |p: &[Vec2]| -> Vec<Rigid2> {
        (0..p.len())
            .filter_map(|i| {
                let (from, to) = (*p.get(i)?, *p.get((i + 1) % p.len())?);
                Rigid2::onto(from, to - from, Vec2::ZERO, Vec2::new(1.0, 0.0))
            })
            .collect()
    };
    let across = |p: &[Vec2], frame: &Rigid2| {
        p.iter()
            .map(|q| frame.point(*q).y)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), y| {
                (lo.min(y), hi.max(y))
            })
    };
    let lines: Vec<Rigid2> = frames(a).into_iter().chain(frames(b)).collect();
    !lines.is_empty()
        && lines.iter().all(|frame| {
            let ((a_lo, a_hi), (b_lo, b_hi)) = (across(a, frame), across(b, frame));
            (a_hi - b_lo).min(b_hi - a_lo) > tol
        })
}

/// Whether segments `a` and `b` lie along each other: `b` seen with `a` laid along the x axis from
/// the origin by [`Rigid2::onto`] has both ends within `axis_tol` of that axis and overlaps `a`'s
/// span on it by more than `share_tol`. A segment that is a point never does.
#[must_use]
pub fn segments_along(
    [a0, a1]: [Vec2; 2],
    [b0, b1]: [Vec2; 2],
    axis_tol: f64,
    share_tol: f64,
) -> bool {
    let Some(frame) = Rigid2::onto(a0, a1 - a0, Vec2::ZERO, Vec2::new(1.0, 0.0)) else {
        return false;
    };
    let (end, p, q) = (frame.point(a1).x, frame.point(b0), frame.point(b1));
    if (b1 - b0).len() <= POINT_LEN || p.y.abs() > axis_tol || q.y.abs() > axis_tol {
        return false;
    }
    let (from, to) = (p.x.min(q.x).max(0.0), p.x.max(q.x).min(end));
    to - from > share_tol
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
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, side: f64) -> [Vec2; 4] {
        [
            Vec2::new(x, y),
            Vec2::new(x + side, y),
            Vec2::new(x + side, y + side),
            Vec2::new(x, y + side),
        ]
    }

    #[test]
    fn box_corners_follow_the_motion() {
        let b = Aabb2 {
            min: Vec2::new(1.0, 2.0),
            max: Vec2::new(4.0, 3.0),
        };
        let turned = Rigid2::turn(std::f64::consts::FRAC_PI_2).then_shift(Vec2::new(10.0, 0.0));
        let corners = turned.box_corners(&b);
        let want = [(8.0, 1.0), (8.0, 4.0), (7.0, 4.0), (7.0, 1.0)];
        for (c, (x, y)) in corners.iter().zip(want) {
            assert!((c.x - x).abs() < 1e-9 && (c.y - y).abs() < 1e-9, "{c:?}");
        }
        // The identity gives the box's own corners, low corner first.
        assert_eq!(Rigid2::IDENTITY.box_corners(&b)[2], b.max);
    }

    #[test]
    fn convex_outlines_overlap_by_more_than_the_tolerance() {
        let a = square(0.0, 0.0, 2.0);
        assert!(convex_overlap(&a, &square(1.0, 1.0, 2.0), 1e-3));
        // Sharing only an edge or a corner, or a gap, is not overlap.
        assert!(!convex_overlap(&a, &square(2.0, 0.0, 2.0), 1e-3));
        assert!(!convex_overlap(&a, &square(2.0, 2.0, 2.0), 1e-3));
        assert!(!convex_overlap(&a, &square(3.0, 0.0, 2.0), 1e-3));
        // Reaching in by less than the tolerance is contact.
        assert!(!convex_overlap(&a, &square(2.0 - 5e-4, 0.0, 2.0), 1e-3));
        assert!(convex_overlap(&a, &square(2.0 - 2e-3, 0.0, 2.0), 1e-3));
        // Nested outlines overlap.
        assert!(convex_overlap(&a, &square(0.5, 0.5, 1.0), 1e-3));
    }

    #[test]
    fn turned_convex_outlines_are_separated_along_their_own_sides() {
        // Two thin boxes turned 45 degrees: end to end along the slant, 0.5 mm apart, they do not
        // overlap, although their axis-aligned bounds overlap by about 0.36 mm in x and in y.
        let turn = Rigid2::turn(std::f64::consts::FRAC_PI_4);
        let thin = |x: f64| {
            turn.box_corners(&Aabb2 {
                min: Vec2::new(x, 0.0),
                max: Vec2::new(x + 4.0, 1.0),
            })
        };
        let (a, b) = (thin(0.0), thin(4.5));
        assert!(!convex_overlap(&a, &b, 1e-3));
        assert!(convex_overlap(&a, &thin(3.0), 1e-3));
    }

    #[test]
    fn a_negative_tolerance_takes_a_segment_near_an_outline() {
        let (text, foot) = (square(0.0, 0.0, 2.0), seg(-1.0, 0.0, 3.0, 0.0));
        assert!(!convex_overlap(&foot, &text, 1e-3));
        assert!(convex_overlap(&foot, &text, -0.25));
        assert!(convex_overlap(&seg(-1.0, -0.2, 3.0, -0.2), &text, -0.25));
        assert!(!convex_overlap(&seg(-1.0, -0.3, 3.0, -0.3), &text, -0.25));
        assert!(!convex_overlap(&seg(2.5, -1.0, 2.5, 3.0), &text, -0.25));
    }

    #[test]
    fn degenerate_outlines_never_overlap() {
        let a = square(0.0, 0.0, 2.0);
        assert!(!convex_overlap(&a, &[], 1e-3));
        assert!(!convex_overlap(&[], &[], 1e-3));
        let p = [Vec2::new(1.0, 1.0)];
        assert!(!convex_overlap(&p, &p, 1e-3));
    }

    fn seg(x0: f64, y0: f64, x1: f64, y1: f64) -> [Vec2; 2] {
        [Vec2::new(x0, y0), Vec2::new(x1, y1)]
    }

    #[test]
    fn parallel_segments_sharing_a_span_lie_along_each_other() {
        let a = seg(0.0, 0.0, 10.0, 0.0);
        assert!(segments_along(a, seg(4.0, 0.0, 14.0, 0.0), 0.05, 1e-3));
        // Within the axis tolerance still counts; beyond it does not.
        assert!(segments_along(a, seg(4.0, 0.04, 14.0, 0.04), 0.05, 1e-3));
        assert!(!segments_along(a, seg(4.0, 0.06, 14.0, 0.06), 0.05, 1e-3));
        // Direction of the second does not matter.
        assert!(segments_along(a, seg(14.0, 0.0, 4.0, 0.0), 0.05, 1e-3));
        // Only touching at an end, or no shared span, is not along.
        assert!(!segments_along(a, seg(10.0, 0.0, 20.0, 0.0), 0.05, 1e-3));
        assert!(!segments_along(a, seg(11.0, 0.0, 20.0, 0.0), 0.05, 1e-3));
    }

    #[test]
    fn only_the_span_of_the_first_segment_counts_as_shared() {
        let a = seg(0.0, 0.0, 10.0, 0.0);
        // Behind the first segment's start: no shared span, though the second is long and on the line.
        assert!(!segments_along(a, seg(-10.0, 0.0, 0.0, 0.0), 0.05, 1e-3));
        // Reaching back past the start shares only the part from the start on.
        assert!(segments_along(a, seg(-10.0, 0.0, 0.5, 0.0), 0.05, 1e-3));
        assert!(!segments_along(a, seg(-10.0, 0.0, 0.0005, 0.0), 0.05, 1e-3));
    }

    #[test]
    fn crossing_and_degenerate_segments_are_not_along() {
        let a = seg(0.0, 0.0, 10.0, 0.0);
        assert!(!segments_along(a, seg(5.0, -3.0, 5.0, 3.0), 0.05, 1e-3));
        assert!(!segments_along(a, seg(0.0, 0.0, 10.0, 1.0), 0.05, 1e-3));
        assert!(!segments_along(a, seg(5.0, 0.0, 5.0, 0.0), 0.05, 1e-3));
        assert!(!segments_along(seg(2.0, 2.0, 2.0, 2.0), a, 0.05, 1e-3));
        // Slanted segments are compared along their own line.
        let slant = seg(0.0, 0.0, 6.0, 8.0);
        assert!(segments_along(slant, seg(3.0, 4.0, 12.0, 16.0), 0.05, 1e-3));
        assert!(!segments_along(
            slant,
            seg(3.0, 4.5, 12.0, 16.5),
            0.05,
            1e-3
        ));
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
