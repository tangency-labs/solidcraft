//! (not upstream) The parameter a given arc length from a start, enclosed: the exact parameter
//! lies between two parameters proved from [`Curve::length_bound`]'s brackets, and the curve
//! between them is proved no longer than the bound returned.
//!
//! Upstream: none. [`Curve::find_parameter_at_arc_length`] inverts an estimate of the length
//! (a Romberg integration whose steps are accepted on an estimate) by Newton's method; a
//! caller that must know how far along the curve its parameter may be from the exact one
//! (the datum's point a fraction along an edge, `docs/definitions-and-certificates.md` §7.6:
//! a bound is enclosed, never estimated) uses this instead.
//!
//! | Rust                                  | Kind                                           |
//! |---------------------------------------|------------------------------------------------|
//! | [`Curve::enclose_parameter_at_length`] | the enclosure behind `find_parameter_at_arc_length_within` |
//!
//! **Construction.** The length `L(t)` from the start to `t` increases with `t`, and
//! [`Curve::length_bound`] gives a bracket `[l(t), u(t)]` of it for any `t` (its pieces
//! bound a span's length between the chord, the shortest path between the ends, and the
//! chord over the cosine of the widest angle between the chord and the tangent cone, the
//! construction Gravesen gives for Bezier curves, *Adaptive subdivision and the length and
//! energy of Bezier curves*, 1997). For the length `s` asked:
//!
//! - `t_a`, the greatest `t` found with `u(t) <= s`, is at most the exact parameter `t*`:
//!   `L(t_a) <= u(t_a) <= s = L(t*)`, and `L` increases;
//! - `t_b`, the least `t` found with `l(t) >= s`, is at least `t*`: `L(t_b) >= l(t_b) >= s`.
//!
//! Each is found by bisecting the parameter, keeping a parameter that satisfies its test and
//! one that does not, until the brackets' values at the two differ by at most `eps`, the
//! share of the accuracy asked ([`SHARES`]). Then `L(t*) - L(t_a) <= (u(t_a) - l(t_a)) + eps`
//! (the bracket's width and the gap), and likewise for `t_b`, so `t_b - t_a` spans at most
//! `4 eps` of curve. The parameter returned is the middle of `t_a` and `t_b`; its bound is the
//! larger of the two halves' upper length brackets (each asked to `eps`) plus the rounding of
//! evaluating the curve there ([`Curve::ends_with_rounding`]). The brackets are taken as narrow as the
//! coordinates' rounding lets them be ([`Curve::length_reached`]), none refused for its width:
//! the caller judges the bound against its accuracy. When the bisection reaches the parameter
//! resolution (a parameter whose neighbours are its ends) before the gap closes, the result is
//! not converged.
//!
//! A length provably past the curve's end (`s` above the upper bracket of the whole span)
//! returns the end with `past_end` and the evaluation's rounding as its bound; the caller adds the overshoot's bound.
//!
//! Deviations: no upstream counterpart. No recursion: two bisections, each ending when the
//! parameter's interval has no midpoint left, at most one halving per bit of the parameter.

use crate::curve::curve::{ArcLengthParameter, Curve};
use crate::error::curve::CurveFailure;
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::surface::side::Bracket;

const OP: &str = "curve::arc_length_enclosure";

/// The share of the accuracy that one bracket's width, or one bisection's gap, may use. The
/// parameter's enclosure spans at most four of them (the construction above), and its halves'
/// brackets one more; a share of an eighth leaves a margin for the rounding of the evaluation.
const SHARES: f64 = 8.0;

impl Curve {
    /// How far the evaluated point at `t` can be from the exact one.
    fn point_rounding(&self, k: &Kernel, t: f64) -> Result<f64> {
        self.ends_with_rounding(k, &Extent1d::from_min_max(t, t))?
            .map(|(_, _, e)| e)
            .ok_or_else(|| {
                Failure::new(
                    OP,
                    CurveFailure::LengthNotEnclosed {
                        why: "no rounding bound for the evaluation of this curve",
                    },
                )
                .into_error()
            })
    }

    /// The parameter `arc_length` (negative: backwards) from `start`, enclosed: the parameter
    /// returned and a bound, at most `accuracy` when the enclosure converged, on how far along
    /// the curve it may be from the exact one (module docs).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a start outside the curve; those of [`Curve::length_bound`] (a kind
    /// it does not enclose, a width below its floor) and of the evaluation.
    pub(crate) fn enclose_parameter_at_length(
        &self,
        k: &Kernel,
        start: f64,
        arc_length: f64,
        accuracy: f64,
    ) -> Result<(ArcLengthParameter, f64)> {
        let eps = accuracy / SHARES;
        let domain = self.natural_interval();
        if !(domain.min() <= start && start <= domain.max()) {
            return Err(SolidError::invalid_input(
                OP,
                "the start parameter is outside the curve",
            ));
        }
        let forward = arc_length >= 0.0;
        let s = arc_length.abs();
        let end = if forward { domain.max() } else { domain.min() };
        // The bracket of the length between `start` and `t`, on either side of the start.
        let between = |t: f64, width: f64| -> Result<Bracket> {
            let (a, b) = if t < start { (t, start) } else { (start, t) };
            self.length_reached(k, &Extent1d::from_min_max(a, b), width)
                .map(|reached| reached.bracket)
        };
        let whole = between(end, eps)?;
        if s > whole.upper {
            let past = ArcLengthParameter {
                end_param: end,
                past_end: true,
                converged: true,
            };
            let rounding = self.point_rounding(k, end)?;
            return Ok((past, rounding));
        }

        // `t_a`: the greatest parameter found whose length's upper bracket is at most `s`.
        let (mut a, mut upper_a) = (start, 0.0);
        let (mut b, mut upper_b) = (end, whole.upper);
        if upper_b <= s {
            a = b;
            upper_a = upper_b;
        }
        let mut resolved = true;
        while upper_b - upper_a > eps {
            let m = 0.5 * (a + b);
            if m == a || m == b {
                resolved = false;
                break;
            }
            let bracket = between(m, eps)?;
            if bracket.upper <= s {
                (a, upper_a) = (m, bracket.upper);
            } else {
                (b, upper_b) = (m, bracket.upper);
            }
        }

        // `t_b`: the least parameter found whose length's lower bracket is at least `s`; the
        // end is taken to be one (the exact parameter is on the curve).
        let (mut c, mut lower_c) = (start, 0.0);
        let (mut d, mut lower_d) = (end, whole.lower);
        if s <= 0.0 {
            d = c;
            lower_d = lower_c;
        }
        while lower_d - lower_c > eps {
            let m = 0.5 * (c + d);
            if m == c || m == d {
                resolved = false;
                break;
            }
            let bracket = between(m, eps)?;
            if bracket.lower >= s {
                (d, lower_d) = (m, bracket.lower);
            } else {
                (c, lower_c) = (m, bracket.lower);
            }
        }

        // The enclosure is `[a, d]` in the direction of travel; `t_a <= t* <= t_b`, so a pair
        // out of order can only be rounding of equal parameters: take the one parameter.
        let (near, far) = if forward == (a <= d) { (a, d) } else { (d, a) };
        let middle = 0.5 * (near + far);
        let half = |from: f64, to: f64| -> Result<f64> {
            let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
            self.length_reached(k, &Extent1d::from_min_max(lo, hi), eps)
                .map(|reached| reached.bracket.upper)
        };
        let rounding = self.point_rounding(k, middle)?;
        let bound = half(near, middle)?.max(half(middle, far)?) + rounding;
        let found = ArcLengthParameter {
            end_param: middle,
            past_end: false,
            converged: resolved,
        };
        Ok((found, bound))
    }
}
