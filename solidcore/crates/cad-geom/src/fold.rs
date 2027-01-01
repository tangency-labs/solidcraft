//! Two surfaces that meet along a seam, seen end on, and turn there: a pipe's and a cone's. Where a strip or
//! a crowned bead laid over the seam lies on them.
//!
//! The section has `y` out of the parts; the left surface runs off the seam to lower `x`, the right one to
//! higher `x`.

use cad_values::Vec2;

use crate::prelude::*;

/// Surfaces whose unit ways differ from level, or from one straight line, by no more than this do not turn.
const STRAIGHT: f64 = 1e-9;
/// The least a half width along `x` is of its way along a steep surface: the cosine of 60 degrees.
const STEEPEST: f64 = 0.5;

/// The unit way along a surface with direction `along`, off a seam to the `right` or to the left. Level
/// where it has none, or runs straight up.
#[must_use]
pub fn way_off(along: Vec2, right: bool) -> Vec2 {
    let level = if right { Vec2::X } else { Vec2::X * -1.0 };
    match along.normalized() {
        Some(way) if way.x.abs() > STRAIGHT => {
            if (way.x > 0.0) == right {
                way
            } else {
                way * -1.0
            }
        }
        _ => level,
    }
}

/// The seam between two surfaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    /// Where it lies.
    pub at: Vec2,
    /// The unit ways the left and the right surface leave it ([`way_off`]).
    pub ways: [Vec2; 2],
}

impl Fold {
    /// Whether both surfaces are level.
    #[must_use]
    pub fn is_level(&self) -> bool {
        self.ways.iter().all(|way| way.y.abs() <= STRAIGHT)
    }

    /// The unit way out of the parts, halfway between the two surfaces' normals.
    #[must_use]
    pub fn out(&self) -> Vec2 {
        let [left, right] = self.ways;
        (right.perp() - left.perp()).normalized().unwrap_or(Vec2::Y)
    }

    /// The points `half` along `x` to each side of the seam, on the surfaces; on one steeper than 60 degrees,
    /// twice `half` along it.
    #[must_use]
    pub fn toes(&self, half: f64) -> [Vec2; 2] {
        self.ways
            .map(|way| self.at + way * (half / way.x.abs().max(STEEPEST)))
    }

    /// From the left toe to the right one along the surfaces, over the seam where they turn there.
    #[must_use]
    pub fn base(&self, half: f64) -> Vec<Vec2> {
        let ([a, b], [left, right]) = (self.toes(half), self.ways);
        if left.cross(right).abs() <= STRAIGHT {
            vec![a, b]
        } else {
            vec![a, self.at, b]
        }
    }

    /// How far the seam stands out past the line between the toes, along [`Fold::out`]: negative in a hollow.
    #[must_use]
    pub fn past(&self, half: f64) -> f64 {
        let [a, b] = self.toes(half);
        (self.at - a).cross(b - a) / self.out().cross(b - a)
    }

    /// The crest of a bead with those toes, `height` out from the seam, or in a hollow from the line between
    /// the toes.
    #[must_use]
    pub fn crest(&self, half: f64, height: f64) -> Vec2 {
        self.at + self.out() * (height - self.past(half).min(0.0))
    }

    /// The corners, counter-clockwise, of a strip `height` high on the surfaces from toe to toe.
    #[must_use]
    pub fn strip(&self, half: f64, height: f64) -> Vec<Vec2> {
        let (mut corners, up) = (self.base(half), self.out() * height);
        let over: Vec<Vec2> = corners.iter().rev().map(|&p| p + up).collect();
        corners.extend(over);
        corners
    }

    /// The control points of two cubics over the seam, from the right toe to the [`Fold::crest`] and on to the
    /// left toe: level at the crest, and at each toe `lift` (radians) off the surface.
    #[must_use]
    pub fn run_outs(&self, half: f64, height: f64, lift: f64) -> [[Vec2; 4]; 2] {
        let ([a, b], [left, right]) = (self.toes(half), self.ways);
        let (crest, level) = (self.crest(half, height), self.out().perp() * -1.0);
        let reach = |toe: Vec2| toe.dist(self.at) / 2.5;
        let off = |way: Vec2, lift: f64| Vec2::from_angle((way * -1.0).angle() + lift);
        [
            [
                b,
                b + off(right, -lift) * reach(b),
                crest + level * reach(b),
                crest,
            ],
            [
                crest,
                crest - level * reach(a),
                a + off(left, lift) * reach(a),
                a,
            ],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: Vec2, want: [f64; 2]) {
        assert!(got.dist(want.into()) < 1e-4, "{got:?}, not {want:?}");
    }

    /// Level to the left; to the right down by 30 degrees (`down` 1) or up by them (-1).
    fn fold(down: f64) -> Fold {
        let along = Vec2::new(-(0.75_f64.sqrt()), 0.5 * down);
        Fold {
            at: Vec2::new(0.0, 50.0),
            ways: [way_off(Vec2::X, false), way_off(along, true)],
        }
    }

    /// 2 along x at 30 degrees is 2 tan 30 = 1.1547 down. The way out leans 15 degrees over: (0.258819,
    /// 0.965926). It meets the line between the toes 0.554803 behind the seam (or before it in the hollow):
    /// the crest 1 out from the seam, or 1.554803.
    #[test]
    fn a_bead_over_a_fold_lies_on_both_surfaces() {
        let ridge = fold(1.0);
        assert!(!ridge.is_level());
        let [a, b] = ridge.toes(2.0);
        near(a, [-2.0, 50.0]);
        near(b, [2.0, 48.8453]);
        near(ridge.out(), [0.258819, 0.965926]);
        assert!((ridge.past(2.0) - 0.554803).abs() < 1e-6);
        near(ridge.crest(2.0, 1.0), [0.258819, 50.965926]);
        let hollow = fold(-1.0);
        near(hollow.toes(2.0)[1], [2.0, 51.1547]);
        assert!((hollow.past(2.0) + 0.554803).abs() < 1e-6);
        near(
            hollow.crest(2.0, 1.0),
            [-0.258819 * 1.554803, 50.0 + 0.965926 * 1.554803],
        );
    }

    /// Over level surfaces a strip has four corners, over a fold six, those above each 0.2 out along the way
    /// out. Two surfaces that go on in one line, however they lean, have no corner between them.
    #[test]
    fn a_strip_has_a_corner_at_the_seam_only_where_the_surfaces_turn() {
        let level = Fold {
            at: Vec2::new(1.0, 5.0),
            ways: [way_off(Vec2::X, false), way_off(Vec2::X, true)],
        };
        assert!(level.is_level());
        let want = [[-1.5, 5.0], [3.5, 5.0], [3.5, 5.2], [-1.5, 5.2]].map(Vec2::from);
        assert_eq!(level.strip(2.5, 0.2), want);
        let strip = fold(1.0).strip(2.5, 0.2);
        assert_eq!(strip.len(), 6);
        near(strip[4], [0.0517638, 50.1931852]);
        let slope = Vec2::new(0.6, -0.8);
        let on = Fold {
            at: Vec2::ZERO,
            ways: [way_off(slope, false), way_off(slope, true)],
        };
        assert!(!on.is_level() && on.base(1.0).len() == 2 && on.past(1.0).abs() < 1e-12);
    }

    /// Level surfaces, toes 4 out, 1 high: the inner control points 4 / 2.5 = 1.6 on, level at the crest and 5
    /// degrees up at the toes, 1.593912 on and 0.139449 up.
    #[test]
    fn run_outs_leave_the_surfaces_at_their_lift() {
        let level = Fold {
            at: Vec2::ZERO,
            ways: [way_off(Vec2::X, false), way_off(Vec2::X, true)],
        };
        let [[b, p, q, crest], [_, r, s, a]] = level.run_outs(4.0, 1.0, 5.0_f64.to_radians());
        near(b, [4.0, 0.0]);
        near(p, [4.0 - 1.593912, 0.139449]);
        near(q, [1.6, 1.0]);
        near(crest, [0.0, 1.0]);
        near(r, [-1.6, 1.0]);
        near(s, [-4.0 + 1.593912, 0.139449]);
        near(a, [-4.0, 0.0]);
    }

    /// A surface that runs straight up names no side, and one steeper than 60 degrees is followed twice the
    /// half width, not farther.
    #[test]
    fn a_steep_surface_is_not_followed_without_end() {
        assert_eq!(way_off(Vec2::Y, true), Vec2::X);
        let steep = way_off(Vec2::new(0.28, -0.96), true);
        let on = Fold {
            at: Vec2::ZERO,
            ways: [way_off(Vec2::X, false), steep],
        };
        near(on.toes(2.0)[1], [4.0 * 0.28, -4.0 * 0.96]);
    }
}
