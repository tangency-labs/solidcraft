//! How a curve in a plane bends, proved on the Bernstein coefficients of its Bézier spans, not
//! read at points: whether it turns on too tight a radius, and which side of a line or a circle it
//! leaves to.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`turns`]       | (none)   |
//! | [`turns_within`] | (none)  |
//! | [`leaves`]      | (none)   |
//!
//! Each span is `X = p + H / W` ([`RailSpans::about`]), its polynomials with a bound on their
//! coefficients' error ([`Bounded`]). A polynomial lies between its least and its largest
//! coefficient, so a span is settled where those settle it, and halved where they don't (de
//! Casteljau at 1/2). No recursion: the pieces wait on a list.
//!
//! Deviations: none (no upstream counterpart).

use super::{failed, RailSpans, OP};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::{gamma, CPoint};
use crate::offset::construction::bernstein::{
    cross_bounded, deriv_u3_bounded, dot_bounded, mul3_bounded, sub3_bounded, Bernstein2,
    Binomials, Bounded, Bounded3, MAX_DEGREE,
};

/// Most halvings of one Bézier span.
const MAX_HALVINGS: usize = 50;
/// Most pieces one span is taken in (a resource bound).
pub(crate) const MAX_PIECES: usize = 1 << 14;
/// How near a radius a curve is told to turn on it, as a fraction of the radius ([`turns`]).
const TOLD: f64 = 1.0e-8;
/// The longest stretch that may be passed over, as a fraction of the tolerance ([`turns`]).
const SHORT: f64 = 1.0e-3;

/// A span an interval reaches into: `H` and `W` over the whole of it, the stretch of its
/// parameter, from 0 to 1, that the interval holds, and its two knots.
type SpanOver = (Bounded3, Bounded, [f64; 2], [f64; 2]);

/// `f` over the stretch `[from, to]` of its parameter.
fn over_stretch(f: &Bounded, [from, to]: [f64; 2]) -> Bounded {
    if from > 0.0 || to < 1.0 {
        f.restrict(from, to, 0.0, 1.0)
    } else {
        f.clone()
    }
}

/// The least and the largest value of `f`, by its coefficients and their error.
fn range(f: &Bounded) -> [f64; 2] {
    [f.f.min_coefficient() - f.err, f.f.max_coefficient() + f.err]
}

/// `[lo, hi]` with the rounding of the few operations that gave each.
fn widened([lo, hi]: [f64; 2]) -> [f64; 2] {
    [lo - lo.abs() * gamma(8), hi + hi.abs() * gamma(8)]
}

/// `num / den`, `den` positive.
fn over(num: [f64; 2], den: [f64; 2]) -> [f64; 2] {
    let lo = num[0] / if num[0] < 0.0 { den[0] } else { den[1] };
    let hi = num[1] / if num[1] < 0.0 { den[1] } else { den[0] };
    widened([lo, hi])
}

/// `f` along a constant vector.
fn along(h: &Bounded3, v: Vec3, bi: &Binomials) -> Result<Bounded> {
    let c = |x| Bounded::exact(Bernstein2::constant(x));
    dot_bounded(h, &[c(v.x), c(v.y), c(v.z)], bi)
}

impl RailSpans {
    /// The spans that reach into `[t0, t1]`, in order.
    fn within(&self, [t0, t1]: [f64; 2]) -> Vec<SpanOver> {
        let mut out = Vec::new();
        for ([a, b], [x, y, z, w]) in &self.spans {
            let (lo, hi) = (t0.max(*a), t1.min(*b));
            if lo >= hi {
                continue;
            }
            let stretch = [(lo - a) / (b - a), (hi - a) / (b - a)];
            let held = |f: &Bernstein2, err: f64| Bounded { f: f.clone(), err };
            let h = [x, y, z].map(|f| held(f, self.err_xyz));
            out.push((h, held(w, self.err_w), stretch, [*a, *b]));
        }
        out
    }
}

/// How a curve turns against a radius ([`turns`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turns {
    /// Somewhere on that radius, to within [`TOLD`] of it, or on less.
    Within,
    /// Nowhere on that radius or less: proved, but for the stretches [`turns`] passes over.
    Never,
    /// Rounding, or [`MAX_PIECES`] and [`MAX_HALVINGS`], do not tell the two apart.
    Untold,
}

/// A stretch of a span, with `N` and `W` of [`turns`] over it. All stay functions of the whole
/// span's parameter, of which the stretch is `width` long.
#[derive(Clone)]
struct Stretch {
    n: Bounded3,
    /// `N'`, halved with `N`: formed from a short stretch of `N` it would be only its rounding.
    dn: Bounded3,
    w: Bounded,
    width: f64,
    /// How many of `N`'s first coefficients are 0, and of its last, by the curve's own poles
    /// ([`still_at`]), not by their size.
    still: [usize; 2],
    depth: usize,
}

impl Stretch {
    fn halves(&self) -> [Self; 2] {
        let halves = |f: &Bounded3| {
            let [x, y, z] = f.each_ref().map(|f| f.halves(true));
            ([x.0, y.0, z.0], [x.1, y.1, z.1])
        };
        let ((n0, n1), (dn0, dn1), (w0, w1)) =
            (halves(&self.n), halves(&self.dn), self.w.halves(true));
        let (width, depth) = (0.5 * self.width, self.depth + 1);
        let [start, end] = self.still;
        [(n0, dn0, w0, [start, 0]), (n1, dn1, w1, [0, end])].map(|(n, dn, w, still)| Self {
            n,
            dn,
            w,
            width,
            still,
            depth,
        })
    }

    /// The most its tangent, along `N`, turns counter-clockwise in all, in radians, `turn` the
    /// largest value of `axis . (N x N')` and `slowest` the least of `|N|^2`; infinite where no
    /// bound shows.
    ///
    /// It turns at `axis . (N x N') / |N|^2` in the span's parameter. Where `N` may come to 0 that
    /// has no bound, and the cone its coefficients lie in is taken: `N` is in it all along. The
    /// first and last coefficients known to be 0 (two poles in one place) point nowhere and are left
    /// out. One that is only within its rounding of 0 may point any way, against the rest too: no
    /// bound shows.
    fn turning(&self, turn: f64, slowest: f64) -> f64 {
        if slowest > 0.0 {
            return widened([0.0, turn.max(0.0) / slowest * self.width])[1];
        }
        let [x, y, z] = &self.n;
        let err = widened([0.0, Vec3::new(x.err, y.err, z.err).length()])[1];
        let all: Vec<Vec3> =
            x.f.coefficients()
                .iter()
                .zip(y.f.coefficients())
                .zip(z.f.coefficients())
                .map(|((x, y), z)| Vec3::new(*x, *y, *z))
                .collect();
        let untold = |c: &Vec3| c.length() <= 2.0 * err;
        let [from, past] = self.still;
        let to = all.len().saturating_sub(past);
        let moving = all.get(from..to).unwrap_or_default();
        let sum = moving.iter().fold(Vec3::ZERO, |sum, c| sum + *c);
        let Some((_, along)) = sum.length_and_unit() else {
            return f64::INFINITY;
        };
        let mut sine = 0.0_f64;
        for c in moving {
            if untold(c) || c.dot(along) <= err {
                return f64::INFINITY;
            }
            sine = sine.max((c.cross(along).length() + err) / (c.length() - err));
        }
        // (twice the cone's half angle, and an angle of sine up to 1/2 is under 1.05 of it)
        if sine <= 0.5 {
            2.2 * sine
        } else {
            f64::INFINITY
        }
    }

    /// What this stretch shows of [`turns`] without halving it.
    fn told(&self, axis: Vec3, radius: f64, tol: f64, bi: &Binomials) -> Result<Turns> {
        let turn = along(&cross_bounded(&self.n, &self.dn, bi)?, axis, bi)?;
        let speed = dot_bounded(&self.n, &self.n, bi)?;
        if !(turn.is_finite() && speed.is_finite()) {
            return Err(failed("a curve's bending that is not finite"));
        }
        let ([t0, t1], [s0, s1], [w0, w1]) = (range(&turn), range(&speed), range(&self.w));
        // `radius` times the curvature is at most 1 where `radius turn W^2 <= speed^(3/2)`
        let least = widened([s0.max(0.0) * s0.max(0.0).sqrt(), 0.0])[0];
        if t1 <= 0.0 || (s0 > 0.0 && widened([0.0, radius * t1 * w1 * w1])[1] < least) {
            return Ok(Turns::Never);
        }
        let most = widened([0.0, s1 * s1.max(0.0).sqrt()])[1];
        if t0 > 0.0 && w0 > 0.0 && widened([radius * t0 * w0 * w0, 0.0])[0] >= most {
            return Ok(Turns::Within);
        }
        // the same squared, `speed^3 - (radius turn W^2)^2 > 0`: one polynomial, whose
        // coefficients close on it as the square of the stretch, where the bounds above close on
        // the three factors as the stretch itself
        if 3 * speed.f.degrees().0 <= MAX_DEGREE {
            let cube = speed.mul(&speed, bi)?.mul(&speed, bi)?;
            let turned = turn.mul(&self.w, bi)?.mul(&self.w, bi)?;
            let square = widened([0.0, radius * radius])[1];
            let gap = cube.add_scaled(&turned.mul(&turned, bi)?, -square, bi)?;
            if gap.is_finite() {
                if range(&gap)[0] > 0.0 {
                    return Ok(Turns::Never);
                }
                // an end coefficient is the value there
                let ends = |f: &Bounded| {
                    let c = f.f.coefficients();
                    [c.first(), c.last()].map(|c| c.copied().unwrap_or(0.0))
                };
                let at_an_end = ends(&turn)
                    .into_iter()
                    .zip(ends(&gap))
                    .zip(ends(&cube))
                    .any(|((t, g), c)| t > turn.err && g <= gap.err && gap.err <= TOLD * c);
                if at_an_end {
                    return Ok(Turns::Within);
                }
            }
        }
        // (its length is at most its width times the largest `|N| / W^2`)
        if w0 > 0.0
            && widened([0.0, s1.max(0.0).sqrt() / w0 / w0 * self.width])[1] <= SHORT * tol
            && radius * self.turning(t1, s0) <= tol
        {
            return Ok(Turns::Never);
        }
        Ok(Turns::Untold)
    }
}

/// How many of the first coefficients of `N` ([`turns`]) are 0 over the span of `nurb` that starts
/// at the knot `at`, or (`end`) of the last over the one that ends there, by poles of the curve in
/// one place, the same numbers: `j` of them where the span's `j + 1` first Bézier poles are one
/// point, for `H'` and `W'` start with `j` zeros then, and with them `N = H' W - H W'`.
///
/// The curve's point at a knot `m`-fold is a combination of `p + 1 - m` poles of its own (`p` the
/// degree), and the Bézier poles that follow it of those and one more each. So a run of `r` poles
/// in one place that starts at the first of them gives `r - 1` zeros, where that is at least
/// `p - m`, and none else.
fn still_at(nurb: &NurbCurve, at: f64, end: bool) -> usize {
    let (p, knots, poles) = (nurb.degree(), nurb.knots(), nurb.cpts());
    // (the knots are in order, and there may be thousands: two searches, not a walk along them)
    let first = knots.partition_point(|u| *u < at);
    let rest = knots.get(first..).unwrap_or_default();
    let fold = rest.partition_point(|u| *u <= at);
    if fold == 0 {
        return 0;
    }
    // the pole the run is counted from: the last before the knot, or the first after it
    let from = if end {
        first.checked_sub(1)
    } else {
        (first + fold).checked_sub(p + 1)
    };
    let Some((from, pole)) = from.and_then(|i| Some((i, poles.get(i)?))) else {
        return 0;
    };
    let same = |c: &&CPoint| c.x == pole.x && c.y == pole.y && c.z == pole.z && c.w == pole.w;
    // (no more than `p + 1` of them are the span's)
    let run = if end {
        let before = poles.iter().take(from + 1).rev();
        before.take(p + 1).take_while(same).count()
    } else {
        let after = poles.iter().skip(from);
        after.take(p + 1).take_while(same).count()
    };
    let zeros = run.saturating_sub(1);
    if zeros >= p.saturating_sub(fold) {
        zeros.min(p)
    } else {
        0
    }
}

/// Whether `nurb` over `interval`, a curve in a plane, anywhere turns counter-clockwise about
/// `axis` (the plane's unit normal) on a radius of `radius` or less: its offset by `radius` to its
/// left folds there.
///
/// A stretch still not told is passed over where it is no longer than [`SHORT`] of `tol` and turns
/// so little that the offset runs back in it by no more than `tol` (`radius` times the angle its
/// tangent turns counter-clockwise at most): the curve stands still in it without turning about,
/// as at two poles in one place, the same numbers, at its end. A corner rounded however small turns by its whole
/// angle, and is not. With a `tol` of 0 none is passed over.
///
/// With `N = H' W - H W'`, `C' = N / W^2` and `C' x C'' = N x N' / W^4`, so the curvature about
/// `axis` is `axis . (N x N') W^2 / |N|^3`. `N` and `N'` are formed over each whole span, then
/// taken over the interval's stretch of it: a sliver of a span would leave nothing of `N` but its
/// rounding. The products are formed anew over each halved stretch, so their rounding is a part of
/// the curve's pace there, not of its fastest: `|N|^6` is 10^11 times smaller where a curve goes
/// round a tight bend at a sixty-fourth of its pace elsewhere.
///
/// Not told: where the curve stands still (its curvature has no bound beside such a point, or none
/// that these show; beside one known to stand still, where its rounding may turn it by more than
/// `tol` over `radius`), and where it is so far out that its bends are lost in the rounding. A
/// rational curve of degree 12 or more has only the bounds on the factors apart ([`MAX_DEGREE`]),
/// which don't tell a radius within about a part in 10^4 of a long bend's.
///
/// # Errors
///
/// Those of [`RailSpans::about`], of a product of too high a degree, and a stop, asked for at every
/// span and piece.
pub(crate) fn turns(
    k: &Kernel,
    nurb: &NurbCurve,
    interval: [f64; 2],
    axis: Vec3,
    radius: f64,
    tol: f64,
) -> Result<Turns> {
    let bi = Binomials::new();
    let near = nurb
        .cpts()
        .first()
        .map_or(Point3::ZERO, |c| Point3::new(c.x, c.y, c.z));
    for (h, w, stretch, knots) in RailSpans::about(nurb, near)?.within(interval) {
        let [at, end] = knots;
        k.check_cancelled(OP)?;
        let dh = deriv_u3_bounded(&h);
        // (a polynomial's `W` is 1, and `N` its hodograph)
        let (n, w) = if w.err == 0.0 && w.f.coefficients().iter().all(|w| *w == 1.0) {
            (dh, Bounded::exact(Bernstein2::constant(1.0)))
        } else {
            let n = sub3_bounded(
                &mul3_bounded(&dh, &w, &bi)?,
                &mul3_bounded(&h, &w.deriv_u(), &bi)?,
                &bi,
            )?;
            (n, w)
        };
        let dn = deriv_u3_bounded(&n);
        let [from, to] = stretch;
        let mut pieces = vec![Stretch {
            n: n.map(|f| over_stretch(&f, stretch)),
            dn: dn.map(|f| over_stretch(&f, stretch)),
            w: over_stretch(&w, stretch),
            width: to - from,
            // (a stretch that starts or ends inside the span starts or ends at no knot)
            still: [
                if from > 0.0 {
                    0
                } else {
                    still_at(nurb, at, false)
                },
                if to < 1.0 {
                    0
                } else {
                    still_at(nurb, end, true)
                },
            ],
            depth: 0,
        }];
        let mut taken = 0;
        while let Some(piece) = pieces.pop() {
            k.check_cancelled(OP)?;
            taken += 1;
            match piece.told(axis, radius, tol, &bi)? {
                Turns::Never => {}
                Turns::Within => return Ok(Turns::Within),
                Turns::Untold if taken >= MAX_PIECES || piece.depth >= MAX_HALVINGS => {
                    return Ok(Turns::Untold);
                }
                Turns::Untold => {
                    let [low, high] = piece.halves();
                    pieces.extend([high, low]);
                }
            }
        }
    }
    Ok(Turns::Never)
}

/// Whether `nurb` over `interval` turns about `axis` on a radius of `radius` or less, or is not
/// told not to ([`turns`]). `false` is proved.
///
/// # Errors
///
/// Those of [`turns`].
pub fn turns_within(
    k: &Kernel,
    nurb: &NurbCurve,
    interval: [f64; 2],
    axis: Vec3,
    radius: f64,
) -> Result<bool> {
    Ok(turns(k, nurb, interval, axis, radius, 0.0)? != Turns::Never)
}

/// The line, or the line and the circle, a curve is followed along from a point they pass
/// through ([`leaves`]).
#[derive(Clone, Copy, Debug)]
pub struct Beside {
    /// The point.
    pub at: Point3,
    /// The unit direction square to the line that counts as outward.
    pub out: Vec3,
    /// The circle's centre and radius, tangent to the line at `at`.
    pub circle: Option<(Point3, f64)>,
    /// How far out it has left them for good.
    pub reach: f64,
    /// The sine of the angle at `at` within which it still runs along them.
    pub flat: f64,
}

/// Which side of `beside` the curve `nurb` leaves to over `interval`, followed from its end
/// there (the interval's upper end with `from_max`): `true` outward, `false` inward or not at all.
///
/// Its height is how far outward it lies of the line, and of the circle with one: the lesser.
/// It has left inward once that is under `-tol`, and outward once it is `beside.reach`, or more
/// than `tol` and the angle `beside.flat` allow at its distance from the point; and outward too
/// if it ends more than `tol` out. A curve that rises and falls again within all of that runs
/// along the line there. Each limit is proved to within a quarter of `tol`.
///
/// Outward of the circle is `r - |X - c|` where its centre is on the outward side, else the
/// negative of that. Here `|X - c| - r = f / (sqrt(f + r^2) + r)` with `f = |X - c|^2 - r^2`,
/// formed as `(H . H - 2 (H . g) W + (|g|^2 - r^2) W^2) / W^2` with `g = c - at`, so that it
/// loses nothing near the point.
///
/// # Errors
///
/// `Unsupported` where rounding hides a quarter of `tol`; those of [`RailSpans::about`], of a
/// product of too high a degree, and a stop, asked for at every span and piece.
pub fn leaves(
    k: &Kernel,
    nurb: &NurbCurve,
    interval: [f64; 2],
    from_max: bool,
    beside: &Beside,
    tol: f64,
) -> Result<bool> {
    let bi = Binomials::new();
    let ring = beside.circle.map(|(center, radius)| {
        let g = center - beside.at;
        (g, radius, if g.dot(beside.out) > 0.0 { -1.0 } else { 1.0 })
    });
    let mut spans = RailSpans::about(nurb, beside.at)?.within(interval);
    if !from_max {
        spans.reverse();
    }
    // (taken from the end, the one at the point last)
    let mut pieces = Vec::new();
    for (h, w, stretch, _) in spans {
        k.check_cancelled(OP)?;
        let h = h.map(|f| over_stretch(&f, stretch));
        let w = over_stretch(&w, stretch);
        let up = along(&h, beside.out, &bi)?;
        let gone = dot_bounded(&h, &h, &bi)?;
        let ww = w.mul(&w, &bi)?;
        let round = match ring {
            None => None,
            Some((g, r, _)) => {
                let bow = along(&h, g, &bi)?.mul(&w, &bi)?;
                let off = (g.length() - r) * (g.length() + r);
                Some(
                    gone.add_scaled(&bow, -2.0, &bi)?
                        .add_scaled(&ww, off, &bi)?,
                )
            }
        };
        let finite =
            up.is_finite() && gone.is_finite() && round.as_ref().is_none_or(Bounded::is_finite);
        if !finite {
            return Err(failed("a curve's height that is not finite"));
        }
        pieces.push(([up, gone, w, ww], round, 0));
    }
    let slack = 0.25 * tol;
    let mut taken = 0;
    let mut end = [0.0, 0.0];
    while let Some((forms, round, depth)) = pieces.pop() {
        k.check_cancelled(OP)?;
        taken += 1;
        let [up, gone, w, ww] = &forms;
        let (w, ww) = (range(w), range(ww));
        if w[0] > 0.0 && ww[0] > 0.0 {
            let mut height = over(range(up), w);
            if let (Some((_, r, sense)), Some(round)) = (ring, &round) {
                let past = over(range(round), ww).map(|f| f / ((f + r * r).max(0.0).sqrt() + r));
                let past = widened(past);
                let past = if sense > 0.0 {
                    past
                } else {
                    [-past[1], -past[0]]
                };
                height = [height[0].min(past[0]), height[1].min(past[1])];
            }
            let away = over(range(gone), ww).map(|d| d.max(0.0).sqrt());
            let limit = away.map(|d| beside.reach.max(tol).min(tol + beside.flat * d));
            if height[1] < -tol {
                return Ok(false);
            }
            if height[0] > limit[1] - slack {
                return Ok(true);
            }
            if height[0] > -tol - slack && height[1] < limit[0] {
                end = height;
                // only how high the last one ends is still to be told
                if !pieces.is_empty() || height[1] <= tol || height[0] > tol - slack {
                    continue;
                }
            }
        }
        if depth >= MAX_HALVINGS || taken >= MAX_PIECES {
            return Err(failed("a curve that rounding does not tell from a line"));
        }
        let halves = forms.each_ref().map(|f| f.halves(true));
        let (low, high) = (halves.clone().map(|(a, _)| a), halves.map(|(_, b)| b));
        let (round_low, round_high) = round.map(|f| f.halves(true)).unzip();
        let mut parts = [(high, round_high, depth + 1), (low, round_low, depth + 1)];
        if from_max {
            parts.reverse();
        }
        pieces.extend(parts);
    }
    Ok(end[0] > tol - slack)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;
    use crate::kernel::CancelToken;

    /// The Bézier curve on `net` over [0, 1], each point with its weight.
    fn bezier(net: &[([f64; 2], f64)]) -> NurbCurve {
        let points = net
            .iter()
            .map(|&([x, y], w)| CPoint::new(x * w, y * w, 0.0, w))
            .collect();
        let p = net.len() - 1;
        let knots = [vec![0.0; p + 1], vec![1.0; p + 1]].concat();
        NurbCurve::new(points, p, knots).expect("a curve")
    }

    const WHOLE: [f64; 2] = [0.0, 1.0];

    /// `C(t) = (100 s^2, s)` with `s = t - 1/64` turns on a radius of 1/200 at `s = 0`, clockwise as
    /// it runs, between two points 1/32 apart: at `s = 1/64` the radius is already
    /// (1 + 3.125^2)^(3/2) / 200 = 0.177. Its Bézier points are those of 100 t^2 - 100 t / 32 + 100 / 4096.
    #[test]
    fn a_bend_between_two_steps_is_found() {
        let (c, half) = (100.0 / 4096.0, 100.0 / 64.0);
        let s = 1.0 / 64.0;
        let net = [
            ([c, -s], 1.0),
            ([c - half, 0.5 - s], 1.0),
            ([c - 2.0 * half + 100.0, 1.0 - s], 1.0),
        ];
        let curve = bezier(&net);
        for (radius, within) in [(0.01, true), (0.005_001, true), (0.004_999, false)] {
            let got =
                turns_within(&Kernel::default(), &curve, WHOLE, -Vec3::Z, radius).expect("read");
            assert_eq!(got, within, "{radius}");
            let other =
                turns_within(&Kernel::default(), &curve, WHOLE, Vec3::Z, radius).expect("read");
            assert!(!other, "{radius}");
        }
        // the bend is not in the rest of it
        let rest = turns_within(
            &Kernel::default(),
            &curve,
            [1.0 / 32.0, 1.0],
            -Vec3::Z,
            0.01,
        )
        .expect("read");
        assert!(!rest);
    }

    /// A quarter circle of radius 5, a rational quadratic, turns on 5 all along.
    #[test]
    fn an_arc_turns_on_its_radius() {
        let w = 0.5_f64.sqrt();
        let arc = bezier(&[([5.0, 0.0], 1.0), ([5.0, 5.0], w), ([0.0, 5.0], 1.0)]);
        for (radius, within) in [(5.001, true), (4.999, false)] {
            let got = turns_within(&Kernel::default(), &arc, WHOLE, Vec3::Z, radius).expect("read");
            assert_eq!(got, within, "{radius}");
        }
    }

    /// How [`bezier`]'s curve on `net`, its weights 1, turns about z on `radius`.
    fn told(net: &[[f64; 2]], axis: Vec3, radius: f64) -> Turns {
        let net: Vec<_> = net.iter().map(|&p| (p, 1.0)).collect();
        turns(&Kernel::default(), &bezier(&net), WHOLE, axis, radius, 1e-6).expect("read")
    }

    /// `x = 10 t`, `y = 25000 t^4 - 7000 t^3 + 595 t^2 - 9.9 t` over [0, 1]. At t = 0.01 y' is 0.1 -
    /// 2.1 + 11.9 - 9.9 = 0 and y'' is 30 - 420 + 1190 = 800, so it turns to the left on a radius
    /// of 10^2 / 800 = 0.125 there. It has a second, gentler bend in the same quarter of its span,
    /// which a search for one bend closes on.
    #[test]
    fn a_bend_beside_a_gentler_one_is_found() {
        // its poles: b_k = the sum over i of C(k, i) / C(4, i) times the power coefficient i
        let net = [
            [0.0, 0.0],
            [2.5, -2.475],
            [5.0, -4.95 + 595.0 / 6.0],
            [7.5, -7.425 + 297.5 - 1750.0],
            [10.0, -9.9 + 595.0 - 7000.0 + 25000.0],
        ];
        for radius in [0.2, 0.125_001] {
            assert_eq!(told(&net, Vec3::Z, radius), Turns::Within, "{radius}");
        }
    }

    /// The curve of degree 5 with y at 7, 9, -4, 4, 7, -7 and x = t. Its slope is 5 times
    /// (2, -13, 8, 3, -14) in Bernstein form, up to 70, and passes 0 at the bend near t = 0.53,
    /// where |C'|^6 is 10^-11 of its largest. Its least radius there is 0.041934922137, by a golden
    /// section search on (1 + y'^2)^(3/2) / y'' in other code: told a ten millionth part to
    /// either side.
    #[test]
    fn a_bend_far_slower_than_the_rest_is_told_to_a_ten_millionth() {
        let net = [
            [0.0, 7.0],
            [0.2, 9.0],
            [0.4, -4.0],
            [0.6, 4.0],
            [0.8, 7.0],
            [1.0, -7.0],
        ];
        let least = 0.041_934_922_137;
        for (radius, want) in [
            (least * (1.0 - 1e-7), Turns::Never),
            (least * (1.0 + 1e-7), Turns::Within),
            (0.075, Turns::Within),
        ] {
            assert_eq!(told(&net, Vec3::Z, radius), want, "{radius}");
        }
    }

    /// The parabola `y = x^2 / 2` over [-4, 4] turns to its left, tightest at its vertex, on a
    /// radius of 1; to its right nowhere.
    #[test]
    fn a_parabola_turns_on_one_at_its_vertex() {
        let net = [[-4.0, 8.0], [0.0, -8.0], [4.0, 8.0]];
        for (radius, want) in [
            (1.0 - 1e-7, Turns::Never),
            (1.0 + 1e-7, Turns::Within),
            (50.0, Turns::Within),
        ] {
            assert_eq!(told(&net, Vec3::Z, radius), want, "{radius}");
        }
        assert_eq!(told(&net, -Vec3::Z, 1e6), Turns::Never);
    }

    /// A quarter circle of radius 10 turns on it all along: a ten millionth part less is told
    /// apart from it without taking the arc in pieces that short.
    #[test]
    fn an_arc_is_told_to_a_ten_millionth_of_its_radius() {
        let w = 0.5_f64.sqrt();
        let arc = bezier(&[([10.0, 0.0], 1.0), ([10.0, 10.0], w), ([0.0, 10.0], 1.0)]);
        for (axis, radius, want) in [
            (Vec3::Z, 10.0 * (1.0 - 1e-7), Turns::Never),
            (Vec3::Z, 10.0, Turns::Within),
            (-Vec3::Z, 1e6, Turns::Never),
        ] {
            let got = turns(&Kernel::default(), &arc, WHOLE, axis, radius, 1e-6);
            assert_eq!(got.expect("read"), want, "{radius}");
        }
    }

    /// A straight cubic with two of its poles in one place turns nowhere: the stretch where it
    /// stands still is passed over.
    #[test]
    fn a_straight_run_with_two_poles_in_one_place_turns_nowhere() {
        let net = [[0.0, 0.0], [0.0, 0.0], [3.0, 4.0], [6.0, 8.0]];
        for axis in [Vec3::Z, -Vec3::Z] {
            assert_eq!(told(&net, axis, 100.0), Turns::Never);
        }
    }

    /// Two poles in one place at the start of a smooth curve, `N` there 0 and along x beside it:
    /// `y = 4 t^4`, `x = 30 t^2 - 20 t^3 + 5 t^4`, which bends to its left on a radius over 1 and
    /// to its right nowhere.
    #[test]
    fn a_smooth_start_with_two_poles_in_one_place_is_passed_over() {
        let net = [[0.0, 0.0], [0.0, 0.0], [5.0, 0.0], [10.0, 0.0], [15.0, 4.0]];
        assert_eq!(told(&net, Vec3::Z, 1.0), Turns::Never);
        assert_eq!(told(&net, -Vec3::Z, 100.0), Turns::Never);
    }

    /// The first step, of 5e-16, runs against the rest: the tangent of the curve turns about by
    /// nearly half a turn, clockwise, where it is within its rounding of 0. That it is not 0 is all
    /// that is known, so the curve is not proved to turn nowhere, nor run the other way. With the
    /// step 0 it is straight.
    #[test]
    fn a_step_lost_in_the_rounding_is_not_taken_for_none() {
        for (step, never) in [(-5e-16, false), (0.0, true)] {
            let net = [[0.0, 0.0], [step, 0.0], [0.5, 5e-9]];
            let mut back = net;
            back.reverse();
            for (net, axis) in [(net, -Vec3::Z), (back, Vec3::Z)] {
                assert_eq!(told(&net, axis, 1.0) == Turns::Never, never, "{step}");
            }
        }
    }

    /// The zeros known at the knots of cubics: at the ends of the curve one fewer than the poles in
    /// one place there; at a twofold knot, whose point lies between two poles in one place, one on
    /// either side; at a threefold one, itself a pole, one on the side with another there; at a
    /// onefold one, a point of three poles, none for two in one place.
    #[test]
    fn poles_in_one_place_stand_still_at_their_knot() {
        let cubic = |xs: &[f64], fold: usize| {
            let points = xs.iter().map(|x| CPoint::new(*x, 0.0, 0.0, 1.0)).collect();
            let knots = [vec![0.0; 4], vec![0.3; fold], vec![1.0; 4]].concat();
            NurbCurve::new(points, 3, knots).expect("a curve")
        };
        let ends = cubic(&[0.0, 0.0, 0.0, 2.0, 4.0, 4.0], 2);
        assert_eq!(
            (still_at(&ends, 0.0, false), still_at(&ends, 1.0, true)),
            (2, 1)
        );
        assert_eq!(
            (still_at(&ends, 0.3, true), still_at(&ends, 0.3, false)),
            (0, 0)
        );
        let twofold = cubic(&[0.0, 0.7, 2.1, 2.1, 3.3, 4.0], 2);
        let threefold = cubic(&[0.0, 0.7, 2.1, 2.1, 2.7, 3.3, 4.0], 3);
        for (c, before, after) in [(&twofold, 1, 1), (&threefold, 1, 0)] {
            assert_eq!(still_at(c, 0.3, true), before);
            assert_eq!(still_at(c, 0.3, false), after);
            assert_eq!((still_at(c, 0.0, false), still_at(c, 1.0, true)), (0, 0));
        }
        let onefold = cubic(&[0.0, 0.7, 0.7, 3.3, 4.0], 1);
        assert_eq!(
            (
                still_at(&onefold, 0.3, true),
                still_at(&onefold, 0.3, false)
            ),
            (0, 0)
        );
        // the straight line that stands still halfway turns nowhere, on a radius of 1: beside that
        // point the rounding of the extraction, about 1e-13 in `N`, may turn it by some 1e-8, which
        // on a radius of 100 comes to the tolerance and is not told
        for axis in [Vec3::Z, -Vec3::Z] {
            let got = turns(&Kernel::default(), &twofold, WHOLE, axis, 1.0, 1e-6);
            assert_eq!(got.expect("read"), Turns::Never);
        }
    }

    /// A corner of a quarter turn to the left, rounded within 4e-10: a stretch shorter than a
    /// thousandth of the tolerance, whose offset to the left by 2 runs back on itself by 3.
    #[test]
    fn a_corner_rounded_far_under_the_tolerance_is_a_bend() {
        let l = 1e-10;
        let net = [
            [-2.0 * l, 0.0],
            [-l, 0.0],
            [0.0, 0.0],
            [0.0, l],
            [0.0, 2.0 * l],
        ];
        assert_eq!(told(&net, Vec3::Z, 2.0), Turns::Within);
        assert_eq!(told(&net, -Vec3::Z, 2.0), Turns::Never);
    }

    /// A cusp turns about in a point halfway along: `N` is 0 there, inside the span. Its poles
    /// cross over, (0, 0), (10, 10), (0, 10), (10, 0).
    #[test]
    fn a_cusp_is_not_passed_over() {
        let net = [[0.0, 0.0], [10.0, 10.0], [0.0, 10.0], [10.0, 0.0]];
        for axis in [Vec3::Z, -Vec3::Z] {
            assert_ne!(told(&net, axis, 1.0), Turns::Never);
        }
    }

    /// `(t^2 (3 - t), -t^3)` stands still at its start, where `C' x C'' = -18 t^2` and `|C'|` is near
    /// `6 t`: it bends clockwise on a radius of about `12 t`, so any offset to that side folds. The
    /// other way it doesn't bend, but no coefficient shows that beside the start: it counts as folding.
    #[test]
    fn a_curve_that_stands_still_is_not_proved_free_of_folds() {
        let still = bezier(&[[0.0, 0.0], [0.0, 0.0], [1.0, 0.0], [2.0, -1.0]].map(|p| (p, 1.0)));
        for axis in [Vec3::Z, -Vec3::Z] {
            assert!(turns_within(&Kernel::default(), &still, WHOLE, axis, 1.0).expect("read"));
        }
        // (at 1/4 its radius is |(21/16, -3/16)|^3 / (18/16) = 2.07, and grows from there)
        let rest = turns_within(&Kernel::default(), &still, [0.25, 1.0], -Vec3::Z, 1.0);
        assert!(!rest.expect("read"));
    }

    /// `(F + t, t^2)` turns counter-clockwise on a radius of 1/2 at its start. With `F` = 2^51 the
    /// error bound of its coefficients is past all of its bend: not proved to stay off a radius of 1.
    #[test]
    fn a_bend_lost_in_the_rounding_is_not_proved_absent() {
        let f = 2_251_799_813_685_248.0;
        let far = bezier(&[
            ([f, 0.0], 1.0),
            ([f + 0.5, 0.0], 1.0),
            ([f + 1.0, 1.0], 1.0),
        ]);
        assert!(turns_within(&Kernel::default(), &far, WHOLE, Vec3::Z, 1.0).expect("read"));
    }

    /// The parabola `(t, t^2)` in two spans, over a stretch that ends 2^-52 into the second: its
    /// radius is 1/2 at the start and larger after, so the offset by 0.49 doesn't fold.
    #[test]
    fn a_sliver_of_a_span_bends_as_its_span_does() {
        let net = [[0.0, 0.0], [0.25, 0.0], [0.75, 0.5], [1.0, 1.0]];
        let points = net.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0)).to_vec();
        let knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let curve = NurbCurve::new(points, 2, knots).expect("a curve");
        let sliver = [0.0, 0.5 + f64::EPSILON];
        for (radius, within) in [(0.49, false), (0.51, true)] {
            let got = turns_within(&Kernel::default(), &curve, sliver, Vec3::Z, radius);
            assert_eq!(got.expect("read"), within, "{radius}");
        }
    }

    /// A stop is seen before a piece is taken.
    #[test]
    fn a_stop_is_passed_on() {
        let mut k = Kernel::default();
        let stop = CancelToken::new();
        stop.cancel();
        k.set_cancel_token(stop);
        let curve = bezier(&[([0.0, 0.0], 1.0), ([-2.5, 0.0], 1.0), ([-5.0, 1.0], 1.0)]);
        let turned = turns_within(&k, &curve, WHOLE, Vec3::Z, 1.0);
        assert!(
            matches!(turned, Err(SolidError::Cancelled { .. })),
            "{turned:?}"
        );
        let left = leaves(&k, &curve, WHOLE, false, &line(1.0), 1e-6);
        assert!(
            matches!(left, Err(SolidError::Cancelled { .. })),
            "{left:?}"
        );
    }

    fn line(reach: f64) -> Beside {
        Beside {
            at: Point3::ZERO,
            out: Vec3::Y,
            circle: None,
            reach,
            flat: 0.008,
        }
    }

    /// `(-5 t, 1000 t^2 (1/64 - t))` rises to 1000 (1/96)^2 / 192 = 5.65e-4 at `t` = 1/96 and is
    /// 0.0153 down at 1/32: it leaves outward as far as an edge moved 2e-4, not as far as an edge
    /// moved by 1. Its slope stays under 1000 / (5 * 4 * 64^2) = 0.0122, which is past an angle of
    /// 0.008 but not of 0.02. Run the other way it is the same curve.
    #[test]
    fn a_rise_between_two_steps_is_found() {
        let a = 1000.0 / 64.0;
        let net = [
            [0.0, 0.0],
            [-5.0 / 3.0, 0.0],
            [-10.0 / 3.0, a / 3.0],
            [-5.0, a - 1000.0],
        ]
        .map(|p| (p, 1.0));
        let mut back = net;
        back.reverse();
        let k = Kernel::default();
        for (reach, flat, outward) in [(2e-4, 0.02, true), (1.0, 0.02, false), (1.0, 0.008, true)] {
            let beside = Beside {
                flat,
                ..line(reach)
            };
            for (net, from_max) in [(net, false), (back, true)] {
                let got = leaves(&k, &bezier(&net), WHOLE, from_max, &beside, 1e-6).expect("read");
                assert_eq!(got, outward, "{reach} {flat} {from_max}");
            }
        }
    }

    /// The quarter circle of radius 5 from (0, 0) up to (-5, 5) leaves the line outward, the one down
    /// to (-5, -5) inward; beside its own circle neither leaves, and one of radius 4 beside the circle
    /// of radius 5 leaves on its own side. A rise of 1e-3 over 5 stays in the angle but ends out.
    #[test]
    fn an_arc_leaves_a_line_but_not_its_own_circle() {
        let w = 0.5_f64.sqrt();
        let quarter =
            |r: f64, up: f64| bezier(&[([0.0, 0.0], 1.0), ([-r, 0.0], w), ([-r, up * r], 1.0)]);
        let ring = |up: f64| Beside {
            circle: Some((Point3::new(0.0, 5.0 * up, 0.0), 5.0)),
            ..line(1.0)
        };
        let k = Kernel::default();
        let read = |c: &NurbCurve, b: &Beside| leaves(&k, c, WHOLE, false, b, 1e-6).expect("read");
        assert!(read(&quarter(5.0, 1.0), &line(1.0)));
        assert!(!read(&quarter(5.0, -1.0), &line(1.0)));
        for up in [1.0, -1.0] {
            assert!(!read(&quarter(5.0, up), &ring(up)), "{up}");
        }
        assert!(read(&quarter(4.0, 1.0), &ring(1.0)));
        assert!(!read(&quarter(4.0, -1.0), &ring(-1.0)));
        let gentle = bezier(&[([0.0, 0.0], 1.0), ([-2.5, 0.0], 1.0), ([-5.0, 1e-3], 1.0)]);
        assert!(read(&gentle, &line(1.0)));
    }
}
