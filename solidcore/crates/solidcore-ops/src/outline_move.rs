//! A flat sheet's outline with its sides moved in its plane, each by a distance of its own that
//! may run from one value to another along the side: the kernel's
//! [`solidcore::surface::outline_move`]. Ops converts the arrays; the kernel computes.

use solidcore::surface::mid_joint::corner_count;
use solidcore::surface::outline_move::{
    move_sides as kernel_move_sides, OutlineMove as KernelOutlineMove,
    SideDistance as KernelSideDistance, MOVE_SIDES,
};
use solidcore::Vec3;

use crate::session::{run, Answer};
use crate::Result;

/// How far a side moves: `start` at the end of it nearest `from`, `end` at its other end, linear
/// between along the side ([`solidcore::surface::outline_move::SideDistance`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideDistance {
    /// The distance at the end nearest `from`.
    pub start: f64,
    /// The distance at the other end.
    pub end: f64,
    /// The point that says which end `start` is at.
    pub from: [f64; 3],
}

impl SideDistance {
    /// The distance at each end of the side from `a` to `b`: `start` at the one nearest `from`
    /// (`a` where neither is nearer).
    #[must_use]
    pub fn at_ends(&self, a: [f64; 3], b: [f64; 3]) -> [f64; 2] {
        KernelSideDistance {
            start: self.start,
            end: self.end,
            from: vec(self.from),
        }
        .at_ends(vec(a), vec(b))
    }
}

/// What [`move_sides`] did ([`solidcore::surface::outline_move::OutlineMove`]).
#[derive(Clone, Debug, PartialEq)]
pub enum OutlineMove {
    /// The sides moved: the outline's corners after it, as many as before, in the same order.
    Moved(Vec<[f64; 3]>),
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
    /// Moved, a side would cross side `side`, one not beside it. Not moved.
    Crosses {
        /// The side that would be crossed.
        side: usize,
    },
    /// Side `side` has no length. Not moved.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
}

impl Answer for OutlineMove {}

fn vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

/// Moves the sides of the flat outline `corners`, side `i` (from corner `i` to the one after it)
/// outward by `moves[i]`, its distances at its first and second corner
/// ([`SideDistance::at_ends`]), or not at all (`None`), and meets neighbouring sides again.
/// `axes` are two directions of the plane whose cross is the normal the outline runs
/// counter-clockwise about; `tolerance` is a length below which points are one. A move that
/// leaves no outline says why ([`OutlineMove`]).
///
/// # Errors
/// [`crate::Error::Refused`], the kernel's refusal of fewer than three or too many corners, a
/// number of moves that is not the number of sides, an input that is not finite, or axes that
/// span no plane.
pub fn move_sides(
    corners: &[[f64; 3]],
    axes: [[f64; 3]; 2],
    moves: &[Option<[f64; 2]>],
    tolerance: f64,
) -> Result<OutlineMove> {
    run("outline_move::move_sides", |_| {
        // The count first: nothing too large is copied before the kernel would refuse it.
        corner_count(MOVE_SIDES, corners.len())?;
        let corners: Vec<Vec3> = corners.iter().copied().map(vec).collect();
        Ok(
            match kernel_move_sides(&corners, axes.map(vec), moves, tolerance)? {
                KernelOutlineMove::Moved(moved) => {
                    OutlineMove::Moved(moved.into_iter().map(|p| [p.x, p.y, p.z]).collect())
                }
                KernelOutlineMove::Parallel { side } => OutlineMove::Parallel { side },
                KernelOutlineMove::Folds { side } => OutlineMove::Folds { side },
                KernelOutlineMove::Crosses { side } => OutlineMove::Crosses { side },
                KernelOutlineMove::Collapsed { side } => OutlineMove::Collapsed { side },
            },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unit square's side x = 1 moved from 0 at (1, 0) to 1 at (1, 1): the line through
    /// (1, 0) and (2, 1), so the corners (0, 0), (1, 0), (2, 1), (0, 1); and no corners at all
    /// refused.
    #[test]
    fn a_squares_side_moves_from_nothing_to_its_length_through_ops() {
        let corners = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let ends = SideDistance {
            start: 0.0,
            end: 1.0,
            from: corners[1],
        }
        .at_ends(corners[1], corners[2]);
        let got = move_sides(&corners, axes, &[None, Some(ends), None, None], 1e-6).unwrap();
        let OutlineMove::Moved(got) = got else {
            panic!("{got:?}");
        };
        let want = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ];
        for (g, w) in got.iter().zip(want) {
            assert!(
                g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-12),
                "{got:?}"
            );
        }
        assert!(move_sides(&[], axes, &[], 1e-6).is_err());
    }
}
