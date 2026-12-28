//! A flat outline with its sides moved in their plane, each outward by a distance of its own,
//! which may run from one value at one end of the side to another at its other end. A side moved
//! evenly keeps its direction; one moved unevenly becomes the line through its two ends, each
//! moved square to the side by its own distance, so that every point of the side moves by the
//! distance that runs linearly between the two. The corners are where the lines of neighbouring
//! sides then meet. What a move did, or why it was not made, is [`OutlineMove`].
//!
//! An outline is a polygon of straight sides in one plane, as a list of 3D corners in order,
//! counter-clockwise about its plane's normal, so that outward is to the right of each side.

use cad_values::{Vec2, Vec3};

use crate::prelude::*;
use crate::simple_region::segment_distance;

/// The most corners an outline may have.
pub const MAX_CORNERS: usize = 100_000;

/// The squared sine of the angle between two sides under which their lines are parallel: they
/// meet nowhere this precision can place.
const PARALLEL_SINE_SQUARED: f64 = 1e-24;

/// How far a side moves: a distance at each of two places, its two ends, linear between them along
/// the side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideDistance {
    /// Each place and the distance there, in either order along the side.
    pub places: [(Vec3, f64); 2],
}

/// Why two places are not a side's two ends ([`SideDistance::at_ends`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceMissed {
    /// The place with this index is at neither end of the side.
    NotAnEnd(usize),
    /// Both places are at one end.
    OneEnd,
}

impl SideDistance {
    /// The distance at each end of the side from `a` to `b`. A place is at the end nearest it when
    /// it lies within `reach` of it, and at neither where it is as near to both. Which end is nearer
    /// is read from the side of the middle the place is on, along the side: its distances to the
    /// two ends round to one number where it is far from a short side.
    ///
    /// # Errors
    /// [`PlaceMissed`]: a place at neither end, or both at one.
    pub fn at_ends(&self, a: Vec3, b: Vec3, reach: f64) -> Result<[f64; 2], PlaceMissed> {
        // whether a place is at `b` rather than at `a`
        let at_b = |i: usize, place: Vec3| {
            let past_middle = ((place - a) + (place - b)).dot(b - a);
            if past_middle < 0.0 && place.dist(a) <= reach {
                Ok(false)
            } else if past_middle > 0.0 && place.dist(b) <= reach {
                Ok(true)
            } else {
                Err(PlaceMissed::NotAnEnd(i))
            }
        };
        let [(first, at_first), (second, at_second)] = self.places;
        match (at_b(0, first)?, at_b(1, second)?) {
            (false, true) => Ok([at_first, at_second]),
            (true, false) => Ok([at_second, at_first]),
            _ => Err(PlaceMissed::OneEnd),
        }
    }
}

/// What [`move_sides`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum OutlineMove {
    /// The sides moved: the outline's corners after it, as many as before, in the same order.
    Moved(Vec<Vec3>),
    /// Side `side` (its first corner's index), moved, runs parallel to the side before it and
    /// apart from it: the two never meet. Not moved.
    Parallel {
        /// The side that does not meet the one before it.
        side: usize,
    },
    /// Moved, side `side` would run backwards or have no length: the outline would turn over
    /// itself. Not moved.
    Folds {
        /// The side that would turn round.
        side: usize,
    },
    /// Moved, two sides not beside each other would cross or touch (a notch closed up): the
    /// outline would meet itself. Not moved.
    Meets {
        /// The two sides, the first found, the lower first.
        sides: [usize; 2],
    },
    /// Side `side` has no length, so it has no direction to move square to. Not moved.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
}

/// Why [`move_sides`] has no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveRefused {
    /// Fewer than three corners, or more than [`MAX_CORNERS`].
    Corners,
    /// Not one move for each side.
    Moves,
    /// A corner, axis, distance or the tolerance is not finite, or the tolerance is negative.
    Input,
    /// The axes span no plane.
    NoPlane,
    /// The moved outline is too large for its corners, or the distances between them, to be
    /// computed.
    TooLarge,
    /// The caller cancelled it.
    Cancelled,
}

impl std::fmt::Display for MoveRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Corners => "an outline has three or more corners, and not too many",
            Self::Moves => "one move per side",
            Self::Input => "corners, axes, distances and the tolerance must be finite",
            Self::NoPlane => "the axes span no plane",
            Self::TooLarge => "the moved outline is too large to compute",
            Self::Cancelled => "cancelled",
        })
    }
}

impl std::error::Error for MoveRefused {}

/// The index after `i` among `n`, going round.
fn next(i: usize, n: usize) -> usize {
    if i + 1 >= n { 0 } else { i + 1 }
}

/// The index before `i` among `n`, going round.
fn before(i: usize, n: usize) -> usize {
    if i == 0 { n.saturating_sub(1) } else { i - 1 }
}

/// Moves the sides of the flat outline `corners`, side `i` (from corner `i` to the one after it)
/// outward by `moves[i]`, its distances at its first and second corner ([`SideDistance::at_ends`];
/// negative: inward), or not at all (`None`), and meets neighbouring sides again. `axes` are two
/// directions of the plane whose cross is the normal the outline runs counter-clockwise about.
/// A corner between two sides that keep still is kept bit for bit. Neighbouring sides on one line
/// that are moved alike keep their corner on it. `tolerance` is a length up to which points are
/// one. `cancelled` is asked now and then whether to stop.
///
/// Whether the outline meets itself is read only of the sides a move changed, each against the
/// sides not beside it: where two sides that keep still already touch, that is the outline given.
///
/// # Errors
/// [`MoveRefused`]: input that is no outline and its moves, a result too large to compute, or a
/// cancelled call.
pub fn move_sides(
    corners: &[Vec3],
    axes: [Vec3; 2],
    moves: &[Option<[f64; 2]>],
    tolerance: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<OutlineMove, MoveRefused> {
    let n = corners.len();
    if !(3..=MAX_CORNERS).contains(&n) {
        return Err(MoveRefused::Corners);
    }
    if moves.len() != n {
        return Err(MoveRefused::Moves);
    }
    let [u, v] = axes;
    if !(corners.iter().all(|p| p.is_finite())
        && u.is_finite()
        && v.is_finite()
        && moves.iter().flatten().flatten().all(|d| d.is_finite())
        && tolerance.is_finite()
        && tolerance >= 0.0)
    {
        return Err(MoveRefused::Input);
    }
    // `normalized` answers only for a finite length, so no direction here is NaN.
    let normal = u.cross(v).normalized().ok_or(MoveRefused::NoPlane)?;
    // Each side's line, moved: a point on it and its unit direction along the outline.
    let mut lines: Vec<(Vec3, Vec3)> = Vec::new();
    for (i, (&a, moved)) in corners.iter().zip(moves).enumerate() {
        let b = corners.get(next(i, n)).copied().unwrap_or(a);
        let length = a.dist(b);
        if length <= tolerance {
            return Ok(OutlineMove::Collapsed { side: i });
        }
        if !length.is_finite() {
            return Err(MoveRefused::TooLarge);
        }
        let Some(along) = (b - a).normalized() else {
            return Ok(OutlineMove::Collapsed { side: i });
        };
        let out = along.cross(normal);
        lines.push(match *moved {
            None => (a, along),
            Some([at_a, at_b]) if at_a == at_b => (a + out * at_a, along),
            Some([at_a, at_b]) => {
                let (a, b) = (a + out * at_a, b + out * at_b);
                (a, (b - a).normalized().ok_or(MoveRefused::TooLarge)?)
            }
        });
    }
    let still = |i: usize| moves.get(i).is_some_and(Option::is_none);
    let mut met: Vec<Vec3> = Vec::new();
    for (i, (&corner, &(q, e))) in corners.iter().zip(&lines).enumerate() {
        let (p, d) = lines.get(before(i, n)).copied().unwrap_or((q, e));
        if still(i) && still(before(i, n)) {
            met.push(corner);
            continue;
        }
        let c = d.cross(e);
        let cc = c.len2();
        let corner = if cc >= PARALLEL_SINE_SQUARED {
            p + d * ((q - p).cross(e).dot(c) / cc)
        } else if (q - p).cross(d).len() > tolerance {
            return Ok(OutlineMove::Parallel { side: i });
        } else {
            q
        };
        if !corner.is_finite() {
            return Err(MoveRefused::TooLarge);
        }
        met.push(corner);
    }
    // In the plane, from the first corner: two unit directions at right angles.
    let (Some(&origin), Some(&(_, x))) = (met.first(), lines.first()) else {
        return Err(MoveRefused::Corners);
    };
    let y = normal.cross(x);
    let flat: Vec<Vec2> = met
        .iter()
        .map(|p| Vec2::new((*p - origin).dot(x), (*p - origin).dot(y)))
        .collect();
    let sides: Vec<(Vec2, Vec2)> = flat
        .iter()
        .enumerate()
        .map(|(i, a)| (*a, flat.get(next(i, n)).copied().unwrap_or(*a)))
        .collect();
    // The measures below multiply up to four lengths of the outline: none may overflow.
    let reach = flat.iter().fold(0.0_f64, |r, p| r + p.x.abs() + p.y.abs());
    if !(reach * reach * reach * reach).is_finite() {
        return Err(MoveRefused::TooLarge);
    }
    // Every side must still run the way its line does, with length.
    for (i, (&a, &(_, along))) in met.iter().zip(&lines).enumerate() {
        let runs = |b: &Vec3| (*b - a).dot(along) > tolerance;
        if !met.get(next(i, n)).is_some_and(runs) {
            return Ok(OutlineMove::Folds { side: i });
        }
    }
    let changed = |i: usize| !(still(before(i, n)) && still(i) && still(next(i, n)));
    Ok(
        match first_meeting(&sides, &changed, tolerance, cancelled)? {
            Some(sides) => OutlineMove::Meets { sides },
            None => OutlineMove::Moved(met),
        },
    )
}

/// How many pairs of sides are read between two looks at whether to stop.
const PAIRS_PER_LOOK: usize = 4096;

/// Two of a closed outline's `sides`, at least one of them `changed` and neither beside the
/// other, that come within `tolerance` of each other (crossing, touching or overlapping), the
/// lower first; `None` where there are none. Coordinates must be finite.
///
/// Only sides whose spans along one axis overlap are compared, found from the sides in the order
/// of where they start along it; the axis is the one along which the sides cover the outline's
/// extent fewer times over. An outline whose sides are short beside it takes about as many
/// comparisons as it has sides; none takes more than its changed sides times all.
fn first_meeting(
    sides: &[(Vec2, Vec2)],
    changed: &dyn Fn(usize) -> bool,
    tolerance: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<[usize; 2]>, MoveRefused> {
    let n = sides.len();
    // Along each axis, the sides' lengths together and the outline's extent.
    let (mut run, mut low, mut high) = (Vec2::ZERO, Vec2::ZERO, Vec2::ZERO);
    for (a, b) in sides {
        run += Vec2::new((b.x - a.x).abs(), (b.y - a.y).abs());
        low = Vec2::new(low.x.min(a.x), low.y.min(a.y));
        high = Vec2::new(high.x.max(a.x), high.y.max(a.y));
    }
    let extent = high - low;
    let by_x = run.x * extent.y <= run.y * extent.x;
    let span = |i: usize, along_x: bool| {
        sides.get(i).map_or((0.0, 0.0), |(a, b)| {
            let (p, q) = if along_x { (a.x, b.x) } else { (a.y, b.y) };
            (p.min(q), p.max(q))
        })
    };
    // (where it starts along the axis, the side)
    let mut all: Vec<(f64, usize)> = (0..n).map(|i| (span(i, by_x).0, i)).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let moved: Vec<(f64, usize)> = all.iter().copied().filter(|s| changed(s.1)).collect();
    let mut pairs = 0_usize;
    for &(start, i) in &all {
        // Of two spans that overlap one starts within the other. A side that changed looks at
        // every side that starts within it; one that did not, at the changed ones.
        let others = if changed(i) { &all } else { &moved };
        let end = span(i, by_x).1 + tolerance;
        let across = span(i, !by_x);
        let from = others.partition_point(|s| s.0 < start);
        for &(_, j) in others.iter().skip(from).take_while(|s| s.0 <= end) {
            pairs += 1;
            if pairs >= PAIRS_PER_LOOK {
                pairs = 0;
                if cancelled() {
                    return Err(MoveRefused::Cancelled);
                }
            }
            let beside = j == i || j == before(i, n) || j == next(i, n);
            let other = span(j, !by_x);
            if beside || other.0 > across.1 + tolerance || across.0 > other.1 + tolerance {
                continue;
            }
            let (Some(&(a, b)), Some(&(c, d))) = (sides.get(i), sides.get(j)) else {
                continue;
            };
            if segment_distance(a, b, c, d) > tolerance {
                continue;
            }
            return Ok(Some([i.min(j), i.max(j)]));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-6;

    fn at(points: &[[f64; 2]]) -> Vec<Vec3> {
        points.iter().map(|p| Vec3::new(p[0], p[1], 0.0)).collect()
    }

    fn axes() -> [Vec3; 2] {
        [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]
    }

    fn moved(corners: &[[f64; 2]], moves: &[Option<[f64; 2]>]) -> OutlineMove {
        move_sides(&at(corners), axes(), moves, TOL, &|| false).unwrap()
    }

    fn assert_corners(got: &OutlineMove, want: &[[f64; 2]]) {
        let OutlineMove::Moved(got) = got else {
            panic!("{got:?} for {want:?}");
        };
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(at(want)) {
            assert!(g.dist(w) < 1e-12, "{got:?} for {want:?}");
        }
    }

    const SQUARE: [[f64; 2]; 4] = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];

    /// The 20 x 20 square, its side x = 20 (from (20, 0) up) moved 5 and y = 20 moved 10: the
    /// lines x = 25 and y = 30. Its side x = 20 alone from 0 at (20, 0) to 10 at (20, 20): the
    /// line through (20, 0) and (30, 20), x = 20 + y / 2, meeting y = 0 at (20, 0) and y = 20 at
    /// (30, 20). With y = 20 moved 5 too, it meets y = 25 at x = 32.5. Moved inward by 5, x = 15.
    #[test]
    fn a_squares_sides_move_each_by_its_own_distance() {
        let by = |d: f64| Some([d, d]);
        assert_corners(
            &moved(&SQUARE, &[None, by(5.0), by(10.0), None]),
            &[[0.0, 0.0], [25.0, 0.0], [25.0, 30.0], [0.0, 30.0]],
        );
        let taper = Some([0.0, 10.0]);
        assert_corners(
            &moved(&SQUARE, &[None, taper, None, None]),
            &[[0.0, 0.0], [20.0, 0.0], [30.0, 20.0], [0.0, 20.0]],
        );
        assert_corners(
            &moved(&SQUARE, &[None, taper, by(5.0), None]),
            &[[0.0, 0.0], [20.0, 0.0], [32.5, 25.0], [0.0, 25.0]],
        );
        assert_corners(
            &moved(&SQUARE, &[None, by(-5.0), None, None]),
            &[[0.0, 0.0], [15.0, 0.0], [15.0, 20.0], [0.0, 20.0]],
        );
    }

    /// The side (20, 0) to (20, 20), 2 at one place and 7 at the other: the places are its two
    /// ends in either order, each within the reach of 0.1 (measured in space, so off the side's
    /// plane too), and nothing else is. Just past the reach, at the middle, along the side past
    /// its end or too far off to measure, a place is at neither end; two within reach of one end
    /// are both at it.
    #[test]
    fn a_distance_is_given_at_the_sides_two_ends() {
        let (a, b) = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 0.0));
        let ends = |p: Vec3, q: Vec3| {
            SideDistance {
                places: [(p, 2.0), (q, 7.0)],
            }
            .at_ends(a, b, 0.1)
        };
        assert_eq!(ends(a, b), Ok([2.0, 7.0]));
        assert_eq!(ends(b, a), Ok([7.0, 2.0]));
        let off = |p: Vec3, y: f64, z: f64| p + Vec3::new(0.0, y, z);
        assert_eq!(ends(off(a, 0.09, 0.0), off(b, 0.0, 0.09)), Ok([2.0, 7.0]));
        assert_eq!(ends(off(a, 0.11, 0.0), b), Err(PlaceMissed::NotAnEnd(0)));
        for missed in [
            off(a, 10.0, 0.0),
            off(a, 9.0, 0.0),
            off(b, 5.0, 0.0),
            Vec3::new(1e200, 0.0, 0.0),
        ] {
            assert_eq!(ends(a, missed), Err(PlaceMissed::NotAnEnd(1)), "{missed}");
        }
        assert_eq!(ends(a, off(a, 0.05, 0.0)), Err(PlaceMissed::OneEnd));
    }

    /// A side no longer than the reach still has two ends, each place at the one it is nearer:
    /// the side (0, 0) to (0.1, 0) with a reach of 1.
    #[test]
    fn a_short_side_has_two_ends_too() {
        let (a, b) = (Vec3::ZERO, Vec3::new(0.1, 0.0, 0.0));
        let ends = |p: Vec3, q: Vec3| {
            SideDistance {
                places: [(p, 2.0), (q, 7.0)],
            }
            .at_ends(a, b, 1.0)
        };
        assert_eq!(ends(b, a), Ok([7.0, 2.0]));
        assert_eq!(
            ends(a, Vec3::new(0.05, 0.0, 0.0)),
            Err(PlaceMissed::NotAnEnd(1))
        );
        assert_eq!(ends(a, Vec3::new(0.04, 0.0, 0.0)), Err(PlaceMissed::OneEnd));
    }

    /// A place so far from a short side that its distances to the two ends round to one number
    /// still has a nearer end: 20,000 off the side (0, 0) to (0.0001, 0), the squared distances
    /// differ by 1e-8 in 4e8. The same off the side (1, 0) to (1, 1) at x = 2^27 + 1, where both
    /// squared distances round to 2^54. Level with the middle there is none, and past the reach
    /// the place is at neither.
    #[test]
    fn a_far_place_still_has_a_nearer_end() {
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let ends = |(a, b): (Vec3, Vec3), p: Vec3, q: Vec3, reach: f64| {
            SideDistance {
                places: [(p, 2.0), (q, 7.0)],
            }
            .at_ends(a, b, reach)
        };
        let short = (v(0.0, 0.0), v(1e-4, 0.0));
        let far = v(0.0, 2e4);
        assert_eq!(ends(short, far, short.1, 2e4), Ok([2.0, 7.0]));
        assert_eq!(ends(short, v(1e-4, 2e4), short.0, 2e4), Ok([7.0, 2.0]));
        assert_eq!(
            ends(short, far, short.1, 1e4),
            Err(PlaceMissed::NotAnEnd(0))
        );
        let (side, x) = ((v(1.0, 0.0), v(1.0, 1.0)), 134_217_729.0);
        assert_eq!(ends(side, v(x, 1.0), v(x, 0.0), 2e8), Ok([7.0, 2.0]));
        assert_eq!(ends(side, v(-x, 0.0), v(x, 1.0), 2e8), Ok([2.0, 7.0]));
        assert_eq!(
            ends(side, v(x, 0.5), v(x, 1.0), 2e8),
            Err(PlaceMissed::NotAnEnd(0))
        );
    }

    /// Moves that leave no outline say why:
    /// - the triangle (0, 0), (10, 0), (0, 10), its bottom from 1 to 11: through (0, -1) and
    ///   (10, -11), parallel to the diagonal x + y = 10 (side 1), which it never meets; from 1 to
    ///   6 it is y = -1 - x / 2, meeting the diagonal at (22, -12);
    /// - the trapezoid (0, 0), (20, 0), (12, 10), (8, 10), whose slanted sides meet at
    ///   (10, 12.5): its top (side 2) moved 20 is past that point, and turns round;
    /// - the U 30 wide and 20 high with a slot 10 wide from its top down to y = 5: the slot's
    ///   floor (side 4, from (20, 5) to (10, 5); outward is up) moved 20 ends above the U's top,
    ///   which turns the slot's walls round, side 3 the first;
    /// - a side with no length.
    #[test]
    fn a_move_that_leaves_no_outline_says_why() {
        let triangle = [[0.0, 0.0], [10.0, 0.0], [0.0, 10.0]];
        assert_eq!(
            moved(&triangle, &[Some([1.0, 11.0]), None, None]),
            OutlineMove::Parallel { side: 1 }
        );
        assert_corners(
            &moved(&triangle, &[Some([1.0, 6.0]), None, None]),
            &[[0.0, -1.0], [22.0, -12.0], [0.0, 10.0]],
        );
        let trapezoid = [[0.0, 0.0], [20.0, 0.0], [12.0, 10.0], [8.0, 10.0]];
        assert_eq!(
            moved(&trapezoid, &[None, None, Some([20.0, 20.0]), None]),
            OutlineMove::Folds { side: 2 }
        );
        let slot = [
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 20.0],
            [20.0, 20.0],
            [20.0, 5.0],
            [10.0, 5.0],
            [10.0, 20.0],
            [0.0, 20.0],
        ];
        let mut moves = [None; 8];
        moves[4] = Some([20.0, 20.0]);
        assert_eq!(moved(&slot, &moves), OutlineMove::Folds { side: 3 });
        let flat = [[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [0.0, 10.0]];
        assert_eq!(
            moved(&flat, &[Some([1.0, 1.0]), None, None, None]),
            OutlineMove::Collapsed { side: 1 }
        );
    }

    /// A side moved through one it is not beside: the C 30 wide and 30 high whose opening on the
    /// right runs from y = 10 (side 2) to y = 20 (side 4, outward is down), its back at x = 10
    /// (side 3). Side 4 moved 15, to y = 5, turns the back round. From 0 at (10, 20) to 15 at
    /// (30, 20) it runs down through y = 10 at x = 10 + 10 / 0.75 = 23.33 and crosses side 2 (and
    /// ends on side 1), though no side turns round. Moved 5 all along, it leaves the opening 5 wide.
    #[test]
    fn a_side_moved_across_another_is_refused() {
        let c = [
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 10.0],
            [10.0, 10.0],
            [10.0, 20.0],
            [30.0, 20.0],
            [30.0, 30.0],
            [0.0, 30.0],
        ];
        let lip = |d: [f64; 2]| {
            let mut moves = [None; 8];
            moves[4] = Some(d);
            moved(&c, &moves)
        };
        assert_eq!(lip([15.0, 15.0]), OutlineMove::Folds { side: 3 });
        assert!(matches!(lip([0.0, 15.0]), OutlineMove::Meets { .. }));
        let OutlineMove::Moved(got) = lip([5.0, 5.0]) else {
            panic!("moved");
        };
        assert!(got[4].dist(Vec3::new(10.0, 15.0, 0.0)) < 1e-12);
        assert!(got[5].dist(Vec3::new(30.0, 15.0, 0.0)) < 1e-12);
    }

    /// Two sides on one line (the square's bottom in two) moved alike keep their corner on the
    /// moved line; moved by different distances they never meet. A corner no move touches is
    /// kept bit for bit, and a flat outline in a turned plane moves within it.
    #[test]
    fn sides_on_one_line_and_corners_out_of_reach() {
        let five = [
            [0.0, 0.0],
            [10.0, 0.0],
            [20.0, 0.0],
            [20.0, 20.0],
            [0.1, 20.3],
        ];
        let by = |d: f64| Some([d, d]);
        let OutlineMove::Moved(got) = moved(&five, &[by(3.0), by(3.0), None, None, None]) else {
            panic!("moved");
        };
        assert!(got[1].dist(Vec3::new(10.0, -3.0, 0.0)) < 1e-12);
        assert_eq!(got[3..], at(&five)[3..]);
        assert_eq!(
            moved(&five, &[by(3.0), by(4.0), None, None, None]),
            OutlineMove::Parallel { side: 1 }
        );
        // the square standing on the plane x = 7: (x, y) at (7, x, y)
        let up = |p: [f64; 2]| Vec3::new(7.0, p[0], p[1]);
        let standing: Vec<Vec3> = SQUARE.iter().map(|p| up(*p)).collect();
        let axes = [Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 1.0, 2.0)];
        let got = move_sides(&standing, axes, &[None, by(5.0), None, None], TOL, &|| {
            false
        })
        .unwrap();
        let OutlineMove::Moved(got) = got else {
            panic!("{got:?}");
        };
        assert!(got[2].dist(up([25.0, 20.0])) < 1e-12, "{got:?}");
    }

    /// A side moved onto one it is not beside: the same C, its side 4 from 0 at (10, 20) to 10 at
    /// (30, 20) ends at (30, 10), side 2's own corner, with no side turned round and none
    /// crossing another. Just short of that, or with its side 6 (the top, y = 30) moved instead,
    /// the opening stays open.
    #[test]
    fn a_side_moved_onto_another_is_refused() {
        let c = [
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 10.0],
            [10.0, 10.0],
            [10.0, 20.0],
            [30.0, 20.0],
            [30.0, 30.0],
            [0.0, 30.0],
        ];
        let with = |side: usize, d: [f64; 2]| {
            let mut moves = [None; 8];
            moves[side] = Some(d);
            moved(&c, &moves)
        };
        let OutlineMove::Meets { sides: [a, b] } = with(4, [0.0, 10.0]) else {
            panic!("the lip ends on the other");
        };
        // the sides that end at (30, 10): 1 and 2 before the move, 4 and 5 after it
        assert!([1, 2].contains(&a) && [4, 5].contains(&b), "{a} {b}");
        // short of it by a thousand tolerances
        assert!(matches!(
            with(4, [0.0, 10.0 - 1e3 * TOL]),
            OutlineMove::Moved(_)
        ));
        assert!(matches!(with(6, [5.0, 5.0]), OutlineMove::Moved(_)));
    }

    /// A comb of 2,500 teeth 1 wide and 10 high, 1 apart, on a bar (10,002 sides), every side
    /// moved out by 0.1: teeth 1.2 wide, 0.8 apart. Every pair of sides would be 50 million
    /// comparisons, over 12,000 looks at whether to stop; the sides near each other take a few
    /// each. Turned a quarter, so that the teeth lie along the other axis, the same. A call that
    /// is cancelled stops.
    #[test]
    fn a_long_outline_is_read_without_every_pair() {
        const TEETH: u32 = 2_500;
        let mut comb = vec![[0.0, 0.0], [2.0 * f64::from(TEETH), 0.0]];
        for k in (0..TEETH).rev() {
            let x = 2.0 * f64::from(k);
            comb.extend([[x + 1.0, 1.0], [x + 1.0, 11.0], [x, 11.0], [x, 1.0]]);
        }
        // the bar's right end is square: (2 * TEETH, 0), (2 * TEETH, 1), then the first tooth
        comb.insert(2, [2.0 * f64::from(TEETH), 1.0]);
        // the last tooth's left wall runs on down to (0, 0): one side, not two
        comb.pop();
        let turned: Vec<[f64; 2]> = comb.iter().map(|[x, y]| [-y, *x]).collect();
        let moves = vec![Some([0.1, 0.1]); comb.len()];
        for outline in [&comb, &turned] {
            let looks = std::cell::Cell::new(0);
            let look = || {
                looks.set(looks.get() + 1);
                false
            };
            let got = move_sides(&at(outline), axes(), &moves, TOL, &look).unwrap();
            let OutlineMove::Moved(got) = got else {
                panic!("{got:?}");
            };
            assert_eq!(got.len(), comb.len());
            assert!((1..100).contains(&looks.get()), "{}", looks.get());
            let stopped = move_sides(&at(outline), axes(), &moves, TOL, &|| true);
            assert_eq!(stopped, Err(MoveRefused::Cancelled));
        }
    }

    /// Finite input whose moved outline is not, or whose measures are not: refused, never an
    /// outline of NaN. Axes 1e200 long overflow their cross; a side of the square moved 1e308
    /// from 0 at one end is 1e308 long, its squared length past the largest number; every side
    /// moved 1e100 has finite corners, but the fourth power of their distances is not.
    #[test]
    fn a_move_past_what_can_be_computed_is_refused() {
        let square = at(&SQUARE);
        let far = [Vec3::new(1e200, 0.0, 0.0), Vec3::new(0.0, 1e200, 0.0)];
        let side = |d: [f64; 2]| [None, Some(d), None, None];
        for (axes, moves, want) in [
            (far, side([5.0, 5.0]), MoveRefused::NoPlane),
            (axes(), side([0.0, 1e308]), MoveRefused::TooLarge),
            (axes(), [Some([1e100, 1e100]); 4], MoveRefused::TooLarge),
        ] {
            let got = move_sides(&square, axes, &moves, TOL, &|| false);
            assert_eq!(got, Err(want), "{moves:?}");
        }
        let huge: Vec<Vec3> = square.iter().map(|p| *p * 1e300).collect();
        let got = move_sides(&huge, axes(), &side([5.0, 5.0]), TOL, &|| false);
        assert_eq!(got, Err(MoveRefused::TooLarge));
    }

    /// Input that is no outline is refused.
    #[test]
    fn input_that_is_no_outline_is_refused() {
        let square = at(&SQUARE);
        let none = [None; 4];
        let nan = [None, Some([f64::NAN, 1.0]), None, None];
        let flat = [axes()[0]; 2];
        for (corners, axes, moves, tolerance, want) in [
            (&square[..2], axes(), &none[..2], TOL, MoveRefused::Corners),
            (&square[..], axes(), &none[..3], TOL, MoveRefused::Moves),
            (&square[..], axes(), &nan[..], TOL, MoveRefused::Input),
            (&square[..], flat, &none[..], TOL, MoveRefused::NoPlane),
            (&square[..], axes(), &none[..], -1.0, MoveRefused::Input),
            (&square[..], axes(), &none[..], f64::NAN, MoveRefused::Input),
        ] {
            let got = move_sides(corners, axes, moves, tolerance, &|| false);
            assert_eq!(got, Err(want));
        }
    }
}
