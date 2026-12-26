//! Cage point weights changed : the
//! picked points' weights scaled by one factor or set, the hidden frame points taking their share
//! so the sheet's edge follows its edge points ([`TSpline::weighted_by`]), and the exact safe range
//! of the factor ([`TSpline::weight_range`]).
//!
//! **The frame share.** The edge's weighted point is linear in the weighted points `B = (w P, w)`,
//! so the frame rule of [`TSpline::edge_shares`] applies to them: a weight change of a point keeps
//! its place, `ΔB = (Δw P, Δw)`, and each frame point's weighted point moves by `a ΔB_e + b ΔB_i`.
//! A frame point's weight changes with it, and so its place: both are given back. Raising a point
//! one row in from the edge lowers the frame weight beyond it (`b < 0`), and as a frame weight
//! nears 0 its place, `B_xyz / w`, runs off far from the cage.
//!
//! **The weights' range** ([`MIN_WEIGHT`] to [`MAX_WEIGHT`], 1/8 to 8). Every
//! weight a change gives, the picked points' and the frame points' after their share, must lie in
//! it; one that would not is refused, naming the point (a frame point by the edge point whose share
//! moved it, the user never seeing frame points). Weights the change leaves alone are not checked.
//! **The back-toward rule:** a weight already outside the range (an imported one, or one at its
//! bound to rounding) may move back toward it, and is refused only further out than it was.
//!
//! **The factors' range.** Scaling the picked weights by `f` gives every weight of the cage as
//! `w + (f − 1) v` in exact arithmetic: `v` the picked weights and their frame shares. Every star
//! face's weight coefficient is a linear map `L` of the cage weights (the `star` module notes,
//! Rational cages), so it is `L w + (f − 1) L v`, affine in `f` too. The safe factors are where
//! every changing weight stays in the weights' range (`w + (f − 1) v − 1/8 ≥ 0` and
//! `8 − w − (f − 1) v ≥ 0`, both affine) and every star coefficient above 0: an interval round 1,
//! each end the root of one affine constraint. A constraint not provably kept at `f = 1` (a weight
//! at its bound, to rounding, or past it) stops only the moves that take it further out: by the
//! back-toward rule the factors that certainly bring it back (its slope's sign beyond the slope's
//! rounding bound) are free of it, so it bounds the range on one side only, at 1, and every other
//! constraint keeps its exact end. What the build and the check compare are
//! computed numbers, so each constraint is kept above its rounding bound, not above 0 (Higham,
//! *Accuracy and Stability of Numerical
//! Algorithms*, 2002, §3.1): the computed `L w` and `L v` lie within `γ_K` of their magnitudes
//! `|L| |w|` and `|L| V` (the construction's own count `K`, [`super::star::Size`]; `V` the
//! magnitudes of `v` through the frame shares, read by the rule's magnitudes), the new weights within `γ_8`
//! of `|w| + (f + 1) V` (a product, a difference and the frame rule's two levels of sums), and the
//! build's own coefficients within `γ_K` of `|L|` of those. With `g = 4 γ_(K+12) (1 + γ_(2K+27))`,
//! which bounds the sum of these and the roundings of the bound's own evaluation, a constraint is
//! safe up from 1 while `L w − g (|L||w| + 2 |L|V) + t (L v − 2 g |L|V) > 0` (`t = f − 1`) and down
//! from 1 while `L w − g (|L||w| + 2 |L|V) − s L v > 0` (`s = 1 − f`). Each end is the root, taken
//! `γ_4` towards 1. So every factor of the range builds, and a factor past an end by more than
//! these bounds is refused: the range is the exact interval to rounding.
//!
//! Not upstream. Deviations: none (no upstream counterpart).

use std::collections::BTreeSet;

use super::cage::Share;
use super::star::{weight_sizes, weight_values};
use super::{SplineError, SplineResult, TSpline};
use cad_geom::bezier::HPoint;
use cad_geom::interval::gamma;
use cad_values::Vec3;

/// The least weight a change may give a cage point, the hidden frame points included (module
/// notes).
pub const MIN_WEIGHT: f64 = 0.125;
/// The greatest weight a change may give a cage point, the hidden frame points included (module
/// notes).
pub const MAX_WEIGHT: f64 = 8.0;

/// A change of the picked points' weights ([`TSpline::weighted_by`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WeightChange<'a> {
    /// Every picked point's weight times this factor (positive, finite).
    By(f64),
    /// Each picked point's new weight, one per pick in order (positive, finite).
    To(&'a [f64]),
}

/// The cage's weights after a change ([`TSpline::weighted_by`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Reweighted {
    /// Every point's weight, in point order: the picked points' new ones, the frame points' after
    /// their share, every other bit for bit as it was.
    pub weights: Vec<f64>,
    /// The frame points that took a share other than 0, each with its new place: its weighted
    /// point moved by the share, so its place moves too. Every other point keeps its place (a
    /// picked point's weight changes, its place does not).
    pub moved: Vec<(usize, Vec3)>,
}

/// The factors the picked weights may be scaled by ([`TSpline::weight_range`]): every factor `f`
/// with `min ≤ f ≤ max` keeps every weight the change gives in [`MIN_WEIGHT`] to [`MAX_WEIGHT`]
/// and every star face's weight coefficient above 0. `0 < min ≤ 1 ≤ max < ∞`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeightRange {
    /// The smallest safe factor.
    pub min: f64,
    /// The largest safe factor.
    pub max: f64,
}

/// One affine constraint of the range (module notes): `a + t b > 0` in exact arithmetic for
/// `t = f − 1`, with the magnitudes `ma` (of `a`) and `mb` (of `b`'s inputs) and the counted
/// roundings `k` that bound what is computed about it.
struct Line {
    a: f64,
    b: f64,
    ma: f64,
    mb: f64,
    k: usize,
}

impl Line {
    /// How far `t` may go up from 0 and `s = −t` down from 0 with the constraint certainly kept
    /// (module notes), infinite where it does not bound. Where it is not certain even at 0 (at its
    /// bound to rounding, or past it), the back-toward rule: a direction that certainly brings it
    /// back is free, the other stopped at 0.
    fn room(&self) -> (f64, f64) {
        let k = self.k;
        let g = 4.0
            * gamma(k.saturating_add(12))
            * (1.0 + gamma(k.saturating_mul(2).saturating_add(27)));
        let alpha = self.a - g * (self.ma + 2.0 * self.mb);
        if !(alpha > 0.0) {
            if self.b == 0.0 && self.mb == 0.0 {
                return (f64::INFINITY, f64::INFINITY);
            }
            let slope = 2.0 * g * self.mb;
            let free = |x: f64| if x > slope { f64::INFINITY } else { 0.0 };
            return (free(self.b), free(-self.b));
        }
        let beta = self.b - 2.0 * g * self.mb;
        let up = if beta >= 0.0 {
            f64::INFINITY
        } else {
            alpha / -beta
        };
        let down = if self.b <= 0.0 {
            f64::INFINITY
        } else {
            alpha / self.b
        };
        (up, down)
    }
}

impl TSpline {
    /// The picks checked: at least one, each a cage point the user sees (not a frame point), none
    /// twice.
    fn check_picks(&self, picks: &[usize]) -> SplineResult<()> {
        if picks.is_empty() {
            return Err(SplineError::Invalid("no point to weight".into()));
        }
        let hidden = self.frame_vertices();
        let mut seen = BTreeSet::new();
        for &k in picks {
            match hidden.get(k) {
                None => return Err(SplineError::Invalid(format!("no cage point {k}"))),
                Some(true) => {
                    return Err(SplineError::Invalid(format!(
                        "the point {k} is a hidden frame point: its weight follows the edge"
                    )))
                }
                Some(false) => {}
            }
            if !seen.insert(k) {
                return Err(SplineError::Invalid(format!(
                    "the point {k} is picked twice"
                )));
            }
        }
        Ok(())
    }

    /// A cage point named by its index and place, as a refusal names it.
    fn named_point(&self, k: usize) -> String {
        match self.ctrl.get(k).and_then(|h| h.project()) {
            Some(x) => format!("the point {k} at ({}, {}, {})", x.x, x.y, x.z),
            None => format!("the point {k}"),
        }
    }

    /// The picked cage points' weights changed by `change`, each keeping its place, and the hidden
    /// frame points' weighted points moved by their share so the sheet's edge follows its edge
    /// points (module notes, [`TSpline::edge_shares`]). Gives the weights and the frame points'
    /// new places; the caller builds the cage from them (which refuses star faces whose weights
    /// are not provably positive, as any cage).
    ///
    /// Refused: no pick, a pick that is no cage point or a frame point, a point picked twice, a
    /// factor that is not a positive number, a weight count other than the picks', and a new weight
    /// outside [`MIN_WEIGHT`] to [`MAX_WEIGHT`] that is not back toward it from the weight before
    /// (the back-toward rule, module notes): a picked point's naming it, a frame point's naming the
    /// edge point whose share moved it.
    pub fn weighted_by(
        &self,
        picks: &[usize],
        change: WeightChange<'_>,
    ) -> SplineResult<Reweighted> {
        self.check_picks(picks)?;
        let positive = |x: f64| x.is_finite() && x > 0.0;
        // the back-toward rule (module notes): in the range, or outside it no further than before
        let allowed = |new: f64, old: f64| {
            (MIN_WEIGHT..=MAX_WEIGHT).contains(&new)
                || (new.is_finite()
                    && new > 0.0
                    && ((new < MIN_WEIGHT && new >= old) || (new > MAX_WEIGHT && new <= old)))
        };
        let olds = picks
            .iter()
            .map(|&k| {
                self.ctrl
                    .get(k)
                    .copied()
                    .ok_or_else(|| SplineError::Invalid(format!("no cage point {k}")))
            })
            .collect::<SplineResult<Vec<HPoint>>>()?;
        let news: Vec<f64> = match change {
            WeightChange::By(f) => {
                if !positive(f) {
                    return Err(SplineError::Invalid(
                        "a weight factor must be a positive number".into(),
                    ));
                }
                olds.iter().map(|b| b.w * f).collect()
            }
            WeightChange::To(values) => {
                if values.len() != picks.len() {
                    return Err(SplineError::Invalid("one weight per picked point".into()));
                }
                values.to_vec()
            }
        };
        let mut weights = self.weights();
        let mut delta = vec![HPoint::ZERO; self.ctrl.len()];
        for ((&k, b), &w) in picks.iter().zip(&olds).zip(&news) {
            if !allowed(w, b.w) {
                return Err(SplineError::Invalid(format!(
                    "{}'s weight would be {w}, outside 1/8 to 8: keep weights within that range",
                    self.named_point(k)
                )));
            }
            let p = b
                .project()
                .ok_or_else(|| SplineError::Invalid(format!("the point {k} has no place")))?;
            if let (Some(d), Some(slot)) = (delta.get_mut(k), weights.get_mut(k)) {
                *d = HPoint::weighted(p, w) - *b;
                *slot = w;
            }
        }
        let touched = self.shares(&mut delta, Share::Rule);
        let hidden = self.frame_vertices();
        // the edge point a frame point's share came from, through a side's frame line at a corner
        let source = |k: usize| {
            let mut e = k;
            for _ in 0..touched.len() {
                let (Some(true), Some(&Some(s))) = (hidden.get(e), touched.get(e)) else {
                    break;
                };
                e = s;
            }
            e
        };
        let mut moved = Vec::new();
        for (k, (t, d)) in touched.iter().zip(&delta).enumerate() {
            // a frame point on a line whose edge and inner points kept their weights took a share
            // of 0: it keeps its weight and place bit for bit
            if t.is_none() || (d.x == 0.0 && d.y == 0.0 && d.z == 0.0 && d.w == 0.0) {
                continue;
            }
            let Some(&b) = self.ctrl.get(k) else {
                continue;
            };
            let after = b + *d;
            let place = after
                .project()
                .filter(|_| allowed(after.w, b.w) && after.is_finite());
            let (Some(p), Some(slot)) = (place, weights.get_mut(k)) else {
                return Err(SplineError::Invalid(format!(
                    "the hidden point beyond {} on the edge would get a weight of {}, outside 1/8 to 8: change that edge point's weight with it, or keep the change smaller",
                    self.named_point(source(k)),
                    after.w
                )));
            };
            *slot = after.w;
            moved.push((k, p));
        }
        Ok(Reweighted { weights, moved })
    }

    /// The factors the picked points' weights may be scaled by ([`WeightChange::By`]) with every
    /// weight the change gives, the picked points' and the frame points' after their share, kept in
    /// [`MIN_WEIGHT`] to [`MAX_WEIGHT`], and every star face's weight coefficient above 0 (module
    /// notes): exact to the rounding of the constraints, every factor inside accepted by
    /// [`TSpline::weighted_by`] and building.
    ///
    /// Refused: as [`TSpline::weighted_by`]'s picks; a star net the construction refuses.
    pub fn weight_range(&self, picks: &[usize]) -> SplineResult<WeightRange> {
        self.check_picks(picks)?;
        let w = self.weights();
        let n = w.len();
        // the slope `v`: the picked weights and the frame shares they give, with their magnitudes
        let mut slope = vec![HPoint::ZERO; n];
        let mut size = vec![HPoint::ZERO; n];
        for &k in picks {
            let wk = w.get(k).copied().unwrap_or(0.0);
            let h = HPoint {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: wk,
            };
            if let (Some(s), Some(m)) = (slope.get_mut(k), size.get_mut(k)) {
                *s = h;
                *m = h;
            }
        }
        self.shares(&mut slope, Share::Rule);
        self.shares(&mut size, Share::Magnitude);
        let v: Vec<f64> = slope.iter().map(|h| h.w).collect();
        let mag: Vec<f64> = size.iter().map(|h| h.w).collect();
        let mut lines = Vec::new();
        // every weight that changes, the picked points' and the frame points', in the weights'
        // range: `w + t v − 1/8 ≥ 0` and `8 − w − t v ≥ 0`
        for ((&a, &b), &mb) in w.iter().zip(&v).zip(&mag) {
            if mb > 0.0 {
                lines.push(Line {
                    a: a - MIN_WEIGHT,
                    b,
                    ma: a.abs() + MIN_WEIGHT,
                    mb,
                    k: 0,
                });
                lines.push(Line {
                    a: MAX_WEIGHT - a,
                    b: -b,
                    ma: a.abs() + MAX_WEIGHT,
                    mb,
                    k: 0,
                });
            }
        }
        // every star face's weight coefficients
        if let Some(net) = self.fp_net()? {
            let (a, b) = (weight_values(&net, &w)?, weight_values(&net, &v)?);
            let (sa, sb) = (weight_sizes(&net, &w)?, weight_sizes(&net, &mag)?);
            for (((&a, &b), sa), sb) in a.iter().zip(&b).zip(&sa).zip(&sb) {
                lines.push(Line {
                    a,
                    b,
                    ma: sa.mag.w,
                    mb: sb.mag.w,
                    k: sa.ops.max(sb.ops),
                });
            }
        }
        let (mut up, mut down) = (f64::INFINITY, f64::INFINITY);
        for line in &lines {
            let (u, d) = line.room();
            up = up.min(u);
            down = down.min(d);
        }
        let inward = 1.0 - gamma(4);
        let max = if up == f64::INFINITY {
            f64::INFINITY
        } else {
            ((1.0 + up * inward) * inward).max(1.0)
        };
        let min = if down >= 1.0 {
            0.0
        } else {
            ((1.0 - down * inward) * (1.0 + gamma(4))).min(1.0)
        };
        Ok(WeightRange { min, max })
    }
}
