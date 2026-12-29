//! A radius law that levels off past its edge (not upstream, tangency-labs/solidcraft#43473).
//!
//! A law is read past its edge's ends, where the round's trace runs on, by continuing its last
//! line or cubic. Two edge lengths out that is harmless. On planes stored far larger than their
//! faces the trace runs tens of edge lengths out, and there a cubic's radius is thousands of times
//! the round's own, or below 0, and no surface is made. No part of the round is out there: the end
//! faces trim it all away. So such a law stops changing a little past the last place the round
//! needs it.

use super::{FilletLaw, FilletLawKind};
use crate::error::Result;

/// Where a law levels off, in its edge's parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelOff {
    /// Where the law starts to level off before the edge's start: as far out as the round is
    /// needed. `None`: it does not level off there.
    pub before: Option<f64>,
    /// The same past the edge's end.
    pub after: Option<f64>,
    /// How much further out the law's own parameter still moves, over twice that distance, before
    /// the radius stays what it is.
    pub over: f64,
}

impl LevelOff {
    /// The parameter the law is read at for `parameter`, and that place's first two derivatives
    /// with respect to `parameter`. Between the two ends it is `parameter`.
    ///
    /// Past an end by `d` it is `2 w (s - s^3 + s^4 / 2)` past that end, with `w` = `over` and
    /// `s = d / (2 w)`, at most 1. The derivative by `d` is `1 - 3 s^2 + 2 s^3`, which runs from 1
    /// to 0 with no slope at either end, so the levelled law is as smooth as the law, up to its
    /// second derivative. Just past an end it differs from the law only by the cube of `s`.
    #[must_use]
    pub fn place(&self, parameter: f64) -> [f64; 3] {
        let (end, past, out) = match (self.before, self.after) {
            (Some(end), _) if parameter < end => (end, end - parameter, -1.0),
            (_, Some(end)) if parameter > end => (end, parameter - end, 1.0),
            _ => return [parameter, 1.0, 0.0],
        };
        let reach = 2.0 * self.over;
        let s = (past / reach).min(1.0);
        [
            end + out * reach * s * (1.0 - s * s * (1.0 - 0.5 * s)),
            1.0 - s * s * (3.0 - 2.0 * s),
            -out * 6.0 * s * (1.0 - s) / reach,
        ]
    }
}

impl FilletLaw {
    /// This law allowed to level off past its edge ([`Self::may_level`]).
    #[must_use]
    pub const fn levelling_off(mut self) -> Self {
        self.may_level = true;
        self
    }

    /// Whether the law can be read any distance past its edge: it is straight there, or levels off
    /// past both ends. A curved law continued without end runs off to radii no round has, so it is
    /// read no further out than it always was.
    ///
    /// # Errors
    ///
    /// Those of the law curve's degree.
    pub fn holds_far_out(&self) -> Result<bool> {
        if self
            .level
            .is_some_and(|l| l.before.is_some() && l.after.is_some())
        {
            return Ok(true);
        }
        match &self.kind {
            FilletLawKind::BSpline { law_curve, .. } => Ok(law_curve.degree()? <= 1),
            FilletLawKind::Linear { .. } | FilletLawKind::Base => Ok(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent1d::Extent1d;

    /// #43473: a cubic law is itself over the exact stretch, joins its levelled part with the
    /// same value, slope and second derivative, and has one radius from there on: the law's,
    /// `over` past the stretch. The derivatives are those of the values.
    #[test]
    fn a_levelled_law_leaves_the_law_smoothly_and_then_holds_one_radius() {
        // radii 1, 1, 2, 2 on [0, 1]: r(t) = 1 + 3 t^2 - 2 t^3
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let law = |reversed| FilletLaw::of_radii(3, &knots, &[1.0, 1.0, 2.0, 2.0], reversed);
        let edge = Extent1d::from_min_max(0.0, 1.0);
        let level = LevelOff {
            before: Some(-0.5),
            after: Some(1.25),
            over: 0.25,
        };
        for reversed in [false, true] {
            let mut plain = law(reversed).unwrap();
            let mut levelled = law(reversed).unwrap();
            levelled.level = Some(level);
            let mut at = |t: f64| levelled.evaluate(t, &edge, false).unwrap();
            let mut own = |t: f64| plain.evaluate(t, &edge, false).unwrap();
            for t in [-0.5, -0.2, 0.0, 0.3, 1.0, 1.25] {
                assert_eq!(at(t), own(t), "{t}");
            }
            for (end, out) in [(-0.5, -1.0), (1.25, 1.0)] {
                let (near, there) = (at(end + out * 1.0e-9), own(end));
                for (n, o) in near.iter().zip(there) {
                    // the second derivative of the place changes by 6 / (2 w)^2 = 24 a unit
                    assert!((n - o).abs() < 1.0e-6, "{end}: {near:?} {there:?}");
                }
                let [held, _, _] = own(end + out * 0.25);
                for past in [0.5, 3.0, 400.0] {
                    let [r, r1, r2] = at(end + out * past);
                    assert!((r - held).abs() < 1.0e-12, "{past}: {r} {held}");
                    assert!(r1 == 0.0 && r2 == 0.0, "{past}: {r1} {r2}");
                }
                let (t, h) = (end + out * 0.2, 1.0e-4);
                let ([lo, lo1, _], [_, r1, r2], [hi, hi1, _]) = (at(t - h), at(t), at(t + h));
                // central differences, off by h^2 / 6 of a derivative of a few hundred
                assert!(((hi - lo) / (2.0 * h) - r1).abs() < 1.0e-5, "{t}: {r1}");
                assert!(((hi1 - lo1) / (2.0 * h) - r2).abs() < 1.0e-4, "{t}: {r2}");
            }
            // levelled past one end only, it goes on as it was past the other, and is not one to
            // read far out
            assert!(levelled.holds_far_out().unwrap() && !plain.holds_far_out().unwrap());
            levelled.level = Some(LevelOff {
                before: None,
                ..level
            });
            assert!(!levelled.holds_far_out().unwrap());
            let (l, p) = (
                levelled.evaluate(-3.0, &edge, false).unwrap(),
                plain.evaluate(-3.0, &edge, false).unwrap(),
            );
            assert_eq!(l, p);
        }
    }
}
