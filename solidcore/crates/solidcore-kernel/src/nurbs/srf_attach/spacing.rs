//! Where the cage beside an attached side takes its points along an edge: the edge's own spacing,
//! smoothed onto the cage's lines.
//!
//! Not upstream.
//!
//! The cage's locked rows are fitted to the targets at one station per function of the side
//! (`solidcore_nurbs::tspline::attach`, The fit). The strip's rows hold the edge exactly, whatever
//! the cage does; the rows behind them are the cage's, one cubic per span and `C2` at the lines. Read
//! at the station's own parameter, the edge asks those rows to copy how fast it runs as well as its
//! shape. Where the speed changes much inside one span (a short handle at an edge's end, a joint
//! placed where the speed is continuous, [`super::chain`]) the cubic through the stations overshoots:
//! a row turns back on itself, and the sheet with it.
//!
//! Along the edge the points may slide: the strip meets the edge in its own parametrisation and the
//! cage in another, both on one curve. So each station takes its point at another place of the
//! edge, one the cage can follow. With `l(u)` the edge's length from its start to the side's
//! parameter `u`, `t` the cage's clamped knots between the edge's vertices, `N_a` their B-splines of
//! the cage's degree `p` and `ξ_a = (t_(a+1) + .. + t_(a+p)) / p` their Greville abscissae,
//!
//! ```text
//! λ(u) = Σ_a l(ξ_a) N_a(u),      the place of u:  l⁻¹(λ(u)).
//! ```
//!
//! `λ` is Schoenberg's variation diminishing approximation of `l` (de Boor, *A Practical Guide to
//! Splines*, ch. XI): its coefficients increase as `l` does, so `λ` does too, and the places run
//! forward whatever the edge's speed. It reproduces a straight `l`, so an edge of constant speed
//! keeps its places, and strays from any other by `O(h²)` of the span: as little as the lines allow,
//! which matters since a strip whose two sides slide apart bends more tightly where the edge is
//! curved. On a straight edge `λ` is in the cage's own space, so the fit there is `λ` itself. `λ(u)`
//! is `l(u)` at the edge's two vertices, so a corner stays on its line. A cage of degree 1 has its
//! stations at its abscissae and keeps every place. The lengths scale with the part, so a part and
//! its scaled copy have the same places.
//!
//! The places need only be close for the sheet to meet the edge, but the cage is saved and shown, and
//! the two halves of a mirrored part should be mirrored. So the lengths are integrated to rounding
//! ([`LENGTH_TOL`]) and not to a tolerance as [`Curve::arc_length`]'s are: that one halves until the
//! polygon is as short as the chord, which on a curve of degree 2 or a rational one leaves its
//! tolerance as its error, and takes ten times the work for each two digits more.
//!
//! Deviations: none (no upstream counterpart).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;

const OP: &str = "nurbs::srf_attach::spacing";

/// The 8-point Gauss-Legendre rule on `[-1, 1]`, one of each pair `±x` of nodes with its weight.
const GAUSS: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
];

/// How near a stretch's Gauss sum and its halves' lie, as a part of the span's length, before it is
/// halved no more: the halves' sum is then off by about `2^-16` of that, below rounding.
const LENGTH_TOL: f64 = 1e-12;

/// The most times a stretch is halved: past an `f64`'s 53 bits. Only a stretch where the edge stands
/// still is halved more than a few times, and only the half beside that place.
const HALVINGS: usize = 53;

/// How short one of Newton's steps is, as a part of its stretch, when it is the last: it squares the
/// error, which leaves the lengths' own. Where the edge stands still at an end of the stretch it takes
/// away a part of the error only, and leaves about as much as the step.
const CLOSE: f64 = 1e-9;

/// The most steps the search for one place takes ([`Lengths::at`]): it halves its interval at least
/// every other step, so this is past an `f64`'s 53 bits.
const STEPS: usize = 120;

/// A stretch of an edge, inside one knot span of one of its pieces: from `ends[0]` to `ends[1]` in the
/// side's parameter, where the edge's length from its start is `lengths[0]` and `lengths[1]`.
struct Stretch<'a> {
    curve: &'a Curve,
    ends: [f64; 2],
    lengths: [f64; 2],
}

/// One edge's stretches in order, none empty.
struct Lengths<'a>(Vec<Stretch<'a>>);

impl<'a> Lengths<'a> {
    /// The edge of `pieces` cut at their ends and knots, and at `places` (on the pieces).
    fn new(pieces: &[&'a Curve], places: &[f64]) -> Result<Self> {
        let mut out: Vec<Stretch<'a>> = Vec::new();
        let mut sum = 0.0;
        for &curve in pieces {
            let (a, b) = curve.param_bounds();
            let mut from = a;
            let mut cuts: Vec<f64> = places
                .iter()
                .chain(curve.knots())
                .copied()
                .filter(|&u| a < u && u < b)
                .collect();
            cuts.sort_by(f64::total_cmp);
            for to in cuts.into_iter().chain([b]) {
                if to > from {
                    let before = sum;
                    sum += length(curve, from, to)?;
                    out.push(Stretch {
                        curve,
                        ends: [from, to],
                        lengths: [before, sum],
                    });
                    from = to;
                }
            }
        }
        if !(sum > 0.0 && sum.is_finite()) {
            return Err(invalid("an edge of no length"));
        }
        Ok(Lengths(out))
    }

    /// The length to `u`, an end of a stretch.
    fn to(&self, u: f64) -> f64 {
        let i = self.0.partition_point(|x| x.ends[1] < u);
        self.0.get(i).or_else(|| self.0.last()).map_or(0.0, |x| {
            let [before, after] = x.lengths;
            if x.ends[0] < u {
                after
            } else {
                before
            }
        })
    }

    /// The place at the length `l`: Newton's steps on the length from its stretch's start, kept inside
    /// an interval that holds the place and halved where they do not halve it, until one is shorter than
    /// [`CLOSE`] of the stretch. The step says so and not the length: where the edge almost stands still
    /// a place far off has almost the length sought. That a short step means a place nearby needs one
    /// polynomial over the stretch: past a knot the speed may be any part of what it was.
    fn at(&self, l: f64) -> Result<f64> {
        let i = self.0.partition_point(|x| x.lengths[1] < l);
        let x = self
            .0
            .get(i)
            .or_else(|| self.0.last())
            .ok_or_else(|| invalid("an edge with no piece"))?;
        let ([from, to], [before, after]) = (x.ends, x.lengths);
        let (mut lo, mut hi) = (from, to);
        let mut u = from + (to - from) * ((l - before) / (after - before));
        let mut halve = false;
        for _ in 0..STEPS {
            if !(lo < u && u < hi) {
                u = lo + 0.5 * (hi - lo);
            }
            if !(lo < u && u < hi) {
                break;
            }
            let off = length(x.curve, from, u)? - (l - before);
            if off == 0.0 {
                return Ok(u);
            }
            let next = u - off / speed(x.curve, u)?;
            if (next - u).abs() <= CLOSE * (to - from) {
                // a length at a stretch's end, to rounding, has its place there
                return Ok(next.max(lo).min(hi));
            }
            let was = hi - lo;
            if off < 0.0 {
                lo = u;
            } else {
                hi = u;
            }
            halve = !halve && hi - lo > 0.5 * was;
            u = if halve { f64::NAN } else { next };
        }
        Ok(u.max(lo).min(hi))
    }
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The length of `c` from `a` up to `b`, knot span by knot span (the speed may jump at a knot).
fn length(c: &Curve, a: f64, b: f64) -> Result<f64> {
    let mut sum = 0.0;
    let mut lo = a;
    for hi in c
        .knots()
        .iter()
        .copied()
        .filter(|&k| a < k && k < b)
        .chain([b])
    {
        if hi > lo {
            let whole = gauss(c, lo, hi)?;
            sum += halved(c, [lo, hi], whole, LENGTH_TOL * whole, HALVINGS)?;
            lo = hi;
        }
    }
    Ok(sum)
}

/// The length of `c` over `[lo, hi]`, inside one of its knot spans, whose Gauss sum is `whole`: the
/// two halves' sum where it lies within `tol` of that (its own error is then far below), else each
/// half worked the same way, at most `depth` times.
fn halved(c: &Curve, [lo, hi]: [f64; 2], whole: f64, tol: f64, depth: usize) -> Result<f64> {
    let mid = lo + 0.5 * (hi - lo);
    let (a, b) = (gauss(c, lo, mid)?, gauss(c, mid, hi)?);
    if !((a + b - whole).abs() > tol) || depth == 0 {
        return Ok(a + b);
    }
    Ok(halved(c, [lo, mid], a, tol, depth - 1)? + halved(c, [mid, hi], b, tol, depth - 1)?)
}

/// The integral of the speed of `c` over `[lo, hi]` by the 8-point Gauss-Legendre rule.
fn gauss(c: &Curve, lo: f64, hi: f64) -> Result<f64> {
    let (mid, half) = (lo + 0.5 * (hi - lo), 0.5 * (hi - lo));
    let mut sum = 0.0;
    for (x, w) in GAUSS {
        for at in [mid - x * half, mid + x * half] {
            // on a stretch as short as rounding a node may land past its end
            sum += w * speed(c, at.max(lo).min(hi))?;
        }
    }
    Ok(half * sum)
}

/// The speed of `c` at `u`.
fn speed(c: &Curve, u: f64) -> Result<f64> {
    Ok(c.derivs(u, Side::Left, 1)?
        .get(1)
        .map_or(0.0, |v| v.length()))
}

/// The places of one edge the cage takes for `stations` (increasing, in the side's parameter), as
/// the module notes have it: `pieces` the edge's `T_0` between its two vertices, end to end in the
/// side's parameter, `lines` the cage's lines along the side (increasing) and `degree` its degree
/// there. A station that is not strictly between the vertices keeps its place.
///
/// Refused: no piece, an edge of no length, degree 0, and a curve that cannot be measured.
pub fn cage_places(
    pieces: &[&Curve],
    lines: &[f64],
    degree: usize,
    stations: &[f64],
) -> Result<Vec<f64>> {
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Err(invalid("an edge with no piece"));
    };
    let (lo, hi) = (first.param_bounds().0, last.param_bounds().1);
    let inside = |u: f64| lo < u && u < hi;
    if degree == 0 {
        return Err(invalid("a cage of degree 0 along its side"));
    }
    if !stations.iter().any(|&u| inside(u)) {
        return Ok(stations.to_vec());
    }
    let mut knots = vec![lo; degree + 1];
    knots.extend(lines.iter().copied().filter(|&u| inside(u)));
    knots.extend(std::iter::repeat_n(hi, degree + 1));
    let count = knots.len().saturating_sub(degree + 1);
    let greville: Vec<f64> = (1..=count)
        .map(|i| knots.iter().skip(i).take(degree).sum::<f64>() / degree as f64)
        .map(|u| u.max(lo).min(hi))
        .collect();
    let lengths = Lengths::new(pieces, &greville)?;
    let smoothed = Curve::new(
        greville
            .iter()
            .map(|&u| CPoint::from_point(Vec3::new(lengths.to(u), 0.0, 0.0)))
            .collect(),
        degree,
        knots,
    )?;
    stations
        .iter()
        .map(|&u| {
            if inside(u) {
                lengths.at(smoothed.eval_pt(u, Side::Left)?.x)
            } else {
                Ok(u)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
