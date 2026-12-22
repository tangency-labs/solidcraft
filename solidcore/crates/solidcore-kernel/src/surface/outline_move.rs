//! A flat outline with its sides moved in their plane, each outward by a distance of its own,
//! which may run from one value at one end of the side to another at its other end. A side moved
//! evenly keeps its direction; one moved unevenly becomes the line through its two ends, each
//! moved square to the side by its own distance, so that every point of the side moves by the
//! distance that runs linearly between the two. The corners are where the lines of neighbouring
//! sides then meet. What a move did, or why it was not made, is [`OutlineMove`].
//!
//! An outline is a polygon of straight sides in one plane, as a list of 3D corners in order
//! (as [`crate::surface::mid_joint`]'s), counter-clockwise about its plane's normal, so that
//! outward is to the right of each side.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::surface::mid_joint::{before, corner_count, crossed, finite, next};

/// [`move_sides`]'s name in its refusals.
pub const MOVE_SIDES: &str = "surface::outline_move::move_sides";

/// The squared sine of the angle between two sides under which their lines are parallel: they
/// meet nowhere this precision can place.
const PARALLEL_SINE_SQUARED: f64 = 1e-24;

/// How far a side moves: `start` at the end of it nearest `from`, `end` at its other end, linear
/// between along the side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SideDistance {
    /// The distance at the end nearest `from`.
    pub start: f64,
    /// The distance at the other end.
    pub end: f64,
    /// The point that says which end `start` is at.
    pub from: Point3,
}

impl SideDistance {
    /// The distance at each end of the side from `a` to `b`: `start` at the one nearest `from`
    /// (`a` where neither is nearer).
    #[must_use]
    pub fn at_ends(&self, a: Point3, b: Point3) -> [f64; 2] {
        if a.distance(self.from) <= b.distance(self.from) {
            [self.start, self.end]
        } else {
            [self.end, self.start]
        }
    }
}

/// What [`move_sides`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum OutlineMove {
    /// The sides moved: the outline's corners after it, as many as before, in the same order.
    Moved(Vec<Point3>),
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
    /// Moved, a side would cross side `side`, one not beside it (a notch closed up). Not moved.
    Crosses {
        /// The side that would be crossed.
        side: usize,
    },
    /// Side `side` has no length, so it has no direction to move square to. Not moved.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
}

/// Moves the sides of the flat outline `corners`, side `i` (from corner `i` to the one after it)
/// outward by `moves[i]`, its distances at its first and second corner ([`SideDistance::at_ends`];
/// negative: inward), or not at all (`None`), and meets neighbouring sides again. `axes` are two
/// directions of the plane whose cross is the normal the outline runs counter-clockwise about.
/// A corner between two sides that keep still is kept bit for bit. Neighbouring sides on one line
/// that are moved alike keep their corner on it. `tolerance` is a length below which points are
/// one.
///
/// # Errors
/// [`SolidError::InvalidInput`] for fewer than three or too many corners
/// ([`corner_count`]), a number of moves that is not the number of sides, a corner, axis,
/// distance or tolerance that is not finite, a negative tolerance, or axes that span no plane.
pub fn move_sides(
    corners: &[Point3],
    axes: [Vec3; 2],
    moves: &[Option<[f64; 2]>],
    tolerance: f64,
) -> Result<OutlineMove> {
    let bad = |reason| SolidError::InvalidInput {
        operation: MOVE_SIDES,
        reason,
    };
    let n = corners.len();
    corner_count(MOVE_SIDES, n)?;
    if moves.len() != n {
        return Err(bad("one move per side"));
    }
    let [u, v] = axes;
    if !corners.iter().all(|p| finite(*p))
        || !finite(u)
        || !finite(v)
        || !moves.iter().flatten().flatten().all(|d| d.is_finite())
        || !(tolerance.is_finite() && tolerance >= 0.0)
    {
        return Err(bad(
            "corners, axes, distances and the tolerance must be finite",
        ));
    }
    let normal = u
        .cross(v)
        .unitize()
        .map_err(|_| bad("the axes span no plane"))?;
    let after = |i: usize| corners.get(next(i, n)).copied();
    // Each side's line, moved: a point on it and its unit direction along the outline.
    let mut lines: Vec<(Point3, Vec3)> = Vec::new();
    for (i, (&a, moved)) in corners.iter().zip(moves).enumerate() {
        let Some(b) = after(i) else {
            return Err(bad("a side past the corners"));
        };
        if a.distance(b) <= tolerance {
            return Ok(OutlineMove::Collapsed { side: i });
        }
        let Ok(along) = (b - a).unitize() else {
            return Ok(OutlineMove::Collapsed { side: i });
        };
        let out = along.cross(normal);
        lines.push(match *moved {
            None => (a, along),
            Some([at_a, at_b]) if at_a == at_b => (a + out * at_a, along),
            Some([at_a, at_b]) => {
                let (a, b) = (a + out * at_a, b + out * at_b);
                (a, (b - a).unitize()?)
            }
        });
    }
    let still = |i: usize| moves.get(i).is_some_and(Option::is_none);
    let mut met: Vec<Point3> = Vec::new();
    for (i, (&corner, &(q, e))) in corners.iter().zip(&lines).enumerate() {
        let Some(&(p, d)) = lines.get(before(i, n)) else {
            return Err(bad("a side past the corners"));
        };
        if still(i) && still(before(i, n)) {
            met.push(corner);
            continue;
        }
        let c = d.cross(e);
        let cc = c.length_squared();
        met.push(if cc >= PARALLEL_SINE_SQUARED {
            p + d * ((q - p).cross(e).dot(c) / cc)
        } else if (q - p).cross(d).length() > tolerance {
            return Ok(OutlineMove::Parallel { side: i });
        } else {
            q
        });
    }
    // Every side must still run the way its line does, with length.
    let end_of = |i: usize| met.get(next(i, n)).copied();
    for (i, (&a, &(_, along))) in met.iter().zip(&lines).enumerate() {
        if end_of(i).is_none_or(|b| (b - a).dot(along) <= tolerance) {
            return Ok(OutlineMove::Folds { side: i });
        }
    }
    // The sides whose corners moved must not cross a side not beside them.
    let changed: Vec<usize> = (0..n)
        .filter(|&i| !(still(before(i, n)) && still(i) && still(next(i, n))))
        .collect();
    let (Some(&origin), Some(&(_, x))) = (met.first(), lines.first()) else {
        return Err(bad("a side past the corners"));
    };
    if let Some(side) = crossed(&met, &changed, (origin, x, normal.cross(x)), tolerance) {
        return Ok(OutlineMove::Crosses { side });
    }
    Ok(OutlineMove::Moved(met))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-6;

    fn at(points: &[[f64; 2]]) -> Vec<Point3> {
        points.iter().map(|p| Vec3::new(p[0], p[1], 0.0)).collect()
    }

    fn axes() -> [Vec3; 2] {
        [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]
    }

    fn moved(corners: &[[f64; 2]], moves: &[Option<[f64; 2]>]) -> OutlineMove {
        move_sides(&at(corners), axes(), moves, TOL).unwrap()
    }

    fn assert_corners(got: &OutlineMove, want: &[[f64; 2]]) {
        let OutlineMove::Moved(got) = got else {
            panic!("{got:?} for {want:?}");
        };
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(at(want)) {
            assert!(g.distance(w) < 1e-12, "{got:?} for {want:?}");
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

    /// `start` is at the end nearest `from`, wherever `from` lies, and at the first end where
    /// neither is nearer: the side (20, 0) to (20, 20) from 2 to 7.
    #[test]
    fn a_distance_starts_at_the_end_nearest_its_point() {
        let (a, b) = (Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 0.0));
        for (from, want) in [
            ([20.0, 0.0], [2.0, 7.0]),
            ([50.0, 9.0], [2.0, 7.0]),
            ([20.0, 20.0], [7.0, 2.0]),
            ([-9.0, 11.0], [7.0, 2.0]),
            ([0.0, 10.0], [2.0, 7.0]),
        ] {
            let d = SideDistance {
                start: 2.0,
                end: 7.0,
                from: Vec3::new(from[0], from[1], 0.0),
            };
            assert_eq!(d.at_ends(a, b), want, "{from:?}");
        }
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
    /// (30, 20) it runs down through y = 10 at x = 10 + 10 / 0.75 = 23.33 and crosses side 2,
    /// though no side turns round. Moved 5 all along, it leaves the opening 5 wide.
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
        assert_eq!(lip([0.0, 15.0]), OutlineMove::Crosses { side: 2 });
        let OutlineMove::Moved(got) = lip([5.0, 5.0]) else {
            panic!("moved");
        };
        assert!(got[4].distance(Vec3::new(10.0, 15.0, 0.0)) < 1e-12);
        assert!(got[5].distance(Vec3::new(30.0, 15.0, 0.0)) < 1e-12);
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
        assert!(got[1].distance(Vec3::new(10.0, -3.0, 0.0)) < 1e-12);
        assert_eq!(got[3..], at(&five)[3..]);
        assert_eq!(
            moved(&five, &[by(3.0), by(4.0), None, None, None]),
            OutlineMove::Parallel { side: 1 }
        );
        // the square standing on the plane x = 7: (x, y) at (7, x, y)
        let up = |p: [f64; 2]| Vec3::new(7.0, p[0], p[1]);
        let standing: Vec<Point3> = SQUARE.iter().map(|p| up(*p)).collect();
        let axes = [Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.0, 1.0, 2.0)];
        let got = move_sides(&standing, axes, &[None, by(5.0), None, None], TOL).unwrap();
        let OutlineMove::Moved(got) = got else {
            panic!("{got:?}");
        };
        assert!(got[2].distance(up([25.0, 20.0])) < 1e-12, "{got:?}");
    }

    /// Input that is no outline is refused.
    #[test]
    fn input_that_is_no_outline_is_refused() {
        let square = at(&SQUARE);
        let none = [None; 4];
        let nan = [None, Some([f64::NAN, 1.0]), None, None];
        let flat = [axes()[0]; 2];
        for (corners, axes, moves, tolerance) in [
            (&square[..2], axes(), &none[..2], TOL),
            (&square[..], axes(), &none[..3], TOL),
            (&square[..], axes(), &nan[..], TOL),
            (&square[..], flat, &none[..], TOL),
            (&square[..], axes(), &none[..], -1.0),
        ] {
            let e = move_sides(corners, axes, moves, tolerance).unwrap_err();
            assert!(matches!(e, SolidError::InvalidInput { .. }), "{e:?}");
        }
    }
}
