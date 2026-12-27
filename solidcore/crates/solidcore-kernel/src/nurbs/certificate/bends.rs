//! How a curve in a plane bends, proved on the Bernstein coefficients of its Bézier spans, not
//! read at points: whether it turns on too tight a radius, which side of a line or a circle it
//! leaves to, and whether it keeps off a straight line.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`turns_within`] | (none)  |
//! | [`leaves`]      | (none)   |
//! | [`keeps_off`]   | (none)   |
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
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::{
    cross_bounded, deriv_u3_bounded, dot_bounded, mul3_bounded, sub3_bounded, Bernstein2,
    Binomials, Bounded, Bounded3,
};

/// Most halvings of one Bézier span.
pub(super) const MAX_HALVINGS: usize = 50;
/// Most pieces one span is taken in (a resource bound).
pub(super) const MAX_PIECES: usize = 1 << 14;

/// A span an interval reaches into: `H` and `W` over the whole of it, and the stretch of its
/// parameter, from 0 to 1, that the interval holds.
type SpanReached = (Bounded3, Bounded, [f64; 2]);

/// One span over an interval: `H` and `W`.
pub(super) type SpanOver = (Bounded3, Bounded);

/// `f` over the stretch `[from, to]` of its parameter.
fn over_stretch(f: &Bounded, [from, to]: [f64; 2]) -> Bounded {
    if from > 0.0 || to < 1.0 {
        f.restrict(from, to, 0.0, 1.0)
    } else {
        f.clone()
    }
}

/// The least and the largest value of `f`, by its coefficients and their error.
pub(super) fn range(f: &Bounded) -> [f64; 2] {
    [f.f.min_coefficient() - f.err, f.f.max_coefficient() + f.err]
}

/// `[lo, hi]` with the rounding of the few operations that gave each.
pub(super) fn widened([lo, hi]: [f64; 2]) -> [f64; 2] {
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
    fn within(&self, [t0, t1]: [f64; 2]) -> Vec<SpanReached> {
        let mut out = Vec::new();
        for ([a, b], [x, y, z, w]) in &self.spans {
            let (lo, hi) = (t0.max(*a), t1.min(*b));
            if lo >= hi {
                continue;
            }
            let stretch = [(lo - a) / (b - a), (hi - a) / (b - a)];
            let held = |f: &Bernstein2, err: f64| Bounded { f: f.clone(), err };
            let h = [x, y, z].map(|f| held(f, self.err_xyz));
            out.push((h, held(w, self.err_w), stretch));
        }
        out
    }
}

/// Whether `nurb` over `interval`, a curve in a plane, anywhere turns counter-clockwise about
/// `axis` (the plane's unit normal) on a radius of `radius` or less: its offset by `radius` to its
/// left folds there. `false` is proved. `true` is proved but where rounding, or [`MAX_PIECES`] and
/// [`MAX_HALVINGS`], do not tell the two apart: where the curve's tightest radius is `radius` to
/// within rounding, where the curve stands still (its curvature has no bound beside such a point,
/// or none that these show), and where it is so far out that its bends are lost in the rounding.
///
/// With `N = H' W - H W'`, `C' = N / W^2` and `C' x C'' = N x N' / W^4`, so the curvature about
/// `axis` is `axis . (N x N') W^2 / |N|^3`. Formed over each whole span, then taken over the
/// interval's stretch of it: a sliver of a span would leave nothing of `N` but its rounding.
///
/// # Errors
///
/// Those of [`RailSpans::about`], of a product of too high a degree, and a stop, asked for at every
/// span and piece.
pub fn turns_within(
    k: &Kernel,
    nurb: &NurbCurve,
    interval: [f64; 2],
    axis: Vec3,
    radius: f64,
) -> Result<bool> {
    let bi = Binomials::new();
    let near = nurb
        .cpts()
        .first()
        .map_or(Point3::ZERO, |c| Point3::new(c.x, c.y, c.z));
    for (h, w, stretch) in RailSpans::about(nurb, near)?.within(interval) {
        k.check_cancelled(OP)?;
        let n = sub3_bounded(
            &mul3_bounded(&deriv_u3_bounded(&h), &w, &bi)?,
            &mul3_bounded(&h, &w.deriv_u(), &bi)?,
            &bi,
        )?;
        let turn = along(&cross_bounded(&n, &deriv_u3_bounded(&n), &bi)?, axis, &bi)?;
        let speed = dot_bounded(&n, &n, &bi)?;
        if !(turn.is_finite() && speed.is_finite()) {
            return Err(failed("a curve's bending that is not finite"));
        }
        let [turn, speed, w] = [turn, speed, w].map(|f| over_stretch(&f, stretch));
        let mut pieces = vec![(turn, speed, w, 0)];
        let mut taken = 0;
        while let Some((turn, speed, w, depth)) = pieces.pop() {
            k.check_cancelled(OP)?;
            taken += 1;
            let ([t0, t1], [s0, s1], [w0, w1]) = (range(&turn), range(&speed), range(&w));
            // `radius` times the curvature is at most 1 where `radius turn W^2 <= speed^(3/2)`
            let least = widened([s0.max(0.0) * s0.max(0.0).sqrt(), 0.0])[0];
            if t1 <= 0.0 || (s0 > 0.0 && widened([0.0, radius * t1 * w1 * w1])[1] < least) {
                continue;
            }
            let most = widened([0.0, s1 * s1.max(0.0).sqrt()])[1];
            if t0 > 0.0 && w0 > 0.0 && widened([radius * t0 * w0 * w0, 0.0])[0] >= most {
                return Ok(true);
            }
            if taken >= MAX_PIECES || depth >= MAX_HALVINGS {
                return Ok(true);
            }
            let ((ta, tb), (sa, sb), (wa, wb)) =
                (turn.halves(true), speed.halves(true), w.halves(true));
            pieces.push((tb, sb, wb, depth + 1));
            pieces.push((ta, sa, wa, depth + 1));
        }
    }
    Ok(false)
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
    for (h, w, stretch) in spans {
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

/// A piece [`keeps_off`] has still to settle: its lengths along the line and in the two directions
/// square to it, times its weight, and that weight; how fast the last two change, for the piece that
/// holds the end at `to`; and how often it was halved.
type PieceLeft = ([Bounded; 4], Option<[Bounded; 2]>, usize);

/// Whether `nurb` over `interval` is proved to stay more than `tol` off the straight line `from` to
/// `to`. With `ending`, the curve ends at `to`, at the upper end of `interval` where it is `true`:
/// the piece there is held only not to meet the line before its end. `false` where the curve does
/// come so near, and where [`MAX_PIECES`] and [`MAX_HALVINGS`] do not show that it does not.
///
/// A piece is off the line where it lies past either end of it, or on one side of it in one of two
/// directions square to it. The piece that ends at `to` meets the line there, and nowhere else where
/// it goes one way all along in one of those directions: `C' = (H' W - H W') / W^2` has one sign in it.
///
/// # Errors
///
/// Those of [`RailSpans::about`], of a product of too high a degree, and a stop, asked for at every
/// piece.
pub fn keeps_off(
    k: &Kernel,
    nurb: &NurbCurve,
    interval: [f64; 2],
    [from, to]: [Point3; 2],
    ending: Option<bool>,
    tol: f64,
) -> Result<bool> {
    let bi = Binomials::new();
    let length = (to - from).length();
    let Ok(on) = (to - from).unitize() else {
        return Ok(false);
    };
    // the axis the line runs along least, so that the product has a length
    let (x, y, z) = (on.x.abs(), on.y.abs(), on.z.abs());
    let axis = if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let Ok(side) = on.cross(axis).unitize() else {
        return Ok(false);
    };
    let other = on.cross(side);
    let mut spans = RailSpans::about(nurb, from)?.within(interval);
    if ending == Some(false) {
        spans.reverse();
    }
    // (taken from the end at `to`)
    let mut pieces: Vec<PieceLeft> = Vec::new();
    let last = spans.len();
    for (i, (h, w, stretch)) in spans.into_iter().enumerate() {
        let rates = if ending.is_some() && i + 1 == last {
            let n = sub3_bounded(
                &mul3_bounded(&deriv_u3_bounded(&h), &w, &bi)?,
                &mul3_bounded(&h, &w.deriv_u(), &bi)?,
                &bi,
            )?;
            let rates = [along(&n, side, &bi)?, along(&n, other, &bi)?];
            Some(rates.map(|f| over_stretch(&f, stretch)))
        } else {
            None
        };
        let forms = [
            along(&h, on, &bi)?,
            along(&h, side, &bi)?,
            along(&h, other, &bi)?,
            w,
        ];
        pieces.push((forms.map(|f| over_stretch(&f, stretch)), rates, 0));
    }
    // (an interval that reaches into no span proves nothing)
    if pieces.is_empty() {
        return Ok(false);
    }
    let mut taken = 0;
    while let Some((forms, rates, depth)) = pieces.pop() {
        k.check_cancelled(OP)?;
        taken += 1;
        let [far, side, other, w] = &forms;
        let w = range(w);
        if w[0] > 0.0 {
            let off = |f: &Bounded, [lo, hi]: [f64; 2]| {
                let at = over(range(f), w);
                at[1] < lo || at[0] > hi
            };
            let one_way = |f: &Bounded| {
                let rate = range(f);
                rate[0] > 0.0 || rate[1] < 0.0
            };
            if off(far, [-tol, length + tol])
                || off(side, [-tol, tol])
                || off(other, [-tol, tol])
                || rates.as_ref().is_some_and(|r| r.iter().any(one_way))
            {
                continue;
            }
        }
        if depth >= MAX_HALVINGS || taken >= MAX_PIECES {
            return Ok(false);
        }
        let halves = forms.each_ref().map(|f| f.halves(true));
        let (low, high) = (halves.clone().map(|(a, _)| a), halves.map(|(_, b)| b));
        // (only the half at `to` still holds the end)
        let (rates_low, rates_high) = match (rates, ending) {
            (Some(r), Some(true)) => (None, Some(r.map(|f| f.halves(true).1))),
            (Some(r), _) => (Some(r.map(|f| f.halves(true).0)), None),
            (None, _) => (None, None),
        };
        pieces.push((high, rates_high, depth + 1));
        pieces.push((low, rates_low, depth + 1));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;
    use crate::kernel::CancelToken;
    use crate::nurbs::math::CPoint;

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

    /// The quarter circle of radius 5 from (5, 0) to (0, 5) and straight lines about it: one across it,
    /// one that ends 5 - 3 sqrt 2 = 0.757 short of it, one up to its end, square to it, which meets it
    /// there unless it is said to end there, one past that end, one beside it, and one that starts
    /// past it.
    #[test]
    fn an_arc_keeps_off_the_lines_that_do_not_reach_it() {
        let w = 0.5_f64.sqrt();
        let arc = bezier(&[([5.0, 0.0], 1.0), ([5.0, 5.0], w), ([0.0, 5.0], 1.0)]);
        for (from, to, ending, off) in [
            ([1.0, 1.0], [6.0, 6.0], None, false),
            ([1.0, 1.0], [3.0, 3.0], None, true),
            ([1.0, 0.0], [5.0, 0.0], Some(false), true),
            ([1.0, 0.0], [5.0, 0.0], None, false),
            ([0.0, 1.0], [0.0, 5.0], Some(true), true),
            ([1.0, 0.0], [7.0, 0.0], None, false),
            ([-3.0, 1.0], [-3.0, 5.0], None, true),
            ([4.0, 4.0], [6.0, 6.0], None, true),
        ] {
            let line = [from, to].map(|[x, y]| Point3::new(x, y, 0.0));
            let got = keeps_off(&Kernel::default(), &arc, WHOLE, line, ending, 1e-6);
            assert_eq!(got.expect("read"), off, "{from:?} {to:?} {ending:?}");
        }
    }

    /// Lines five tolerances long: one along the radius through (3, 4), from 3e-6 within the quarter
    /// circle of radius 5 to 2e-6 past it, crosses it; the same 1e-3 farther in doesn't.
    #[test]
    fn a_line_a_few_tolerances_long_is_not_off_what_it_crosses() {
        let w = 0.5_f64.sqrt();
        let arc = bezier(&[([5.0, 0.0], 1.0), ([5.0, 5.0], w), ([0.0, 5.0], 1.0)]);
        let at = |r: f64| Point3::new(0.6 * r, 0.8 * r, 0.0);
        for (within, off) in [(0.0, false), (1e-3, true)] {
            let line = [at(5.0 - within - 3e-6), at(5.0 - within + 2e-6)];
            let got = keeps_off(&Kernel::default(), &arc, WHOLE, line, None, 1e-6);
            assert_eq!(got.expect("read"), off, "{within}");
        }
    }

    /// `(-1e-5 t, 1e-4 t (1 - 2 t))` ends at the origin and crosses y = 0 at `t` = 1/2 too, five
    /// tolerances before it: the line along y = 0 up to the origin meets it there first. Without its
    /// other half, up to `t` = 1/4, where its height still rises, it meets the line only at its end.
    /// Both run either way.
    #[test]
    fn a_curve_that_ends_on_the_line_meets_it_only_there() {
        let line = [Point3::new(-2e-5, 0.0, 0.0), Point3::ZERO];
        let net = [
            ([0.0, 0.0], 1.0),
            ([-5e-6, 5e-5], 1.0),
            ([-1e-5, -1e-4], 1.0),
        ];
        let mut back = net;
        back.reverse();
        let k = Kernel::default();
        for (to, off) in [(1.0, false), (0.25, true)] {
            for (net, over, ending) in [(net, [0.0, to], false), (back, [1.0 - to, 1.0], true)] {
                let got = keeps_off(&k, &bezier(&net), over, line, Some(ending), 1e-6);
                assert_eq!(got.expect("read"), off, "{to} {ending}");
            }
        }
    }

    /// `(10 t, a t (1 - t)^2 - 1e-6)` comes nearest the line y = 0 at `t` = 1/3, `1e-6 - 4 a / 27`
    /// under it: with the line `tol` = 1e-7 wide, `a` = 6.0e-6 stays off it (1.11e-7 under) and
    /// 6.2e-6 (8.1e-8) does not.
    #[test]
    fn a_curve_that_comes_within_the_tolerance_does_not_keep_off() {
        let line = [Point3::new(-1.0, 0.0, 0.0), Point3::new(11.0, 0.0, 0.0)];
        for (a, off) in [(6.0e-6, true), (6.2e-6, false)] {
            let net = [
                ([0.0, -1e-6], 1.0),
                ([10.0 / 3.0, a / 3.0 - 1e-6], 1.0),
                ([20.0 / 3.0, -1e-6], 1.0),
                ([10.0, -1e-6], 1.0),
            ];
            let got = keeps_off(&Kernel::default(), &bezier(&net), WHOLE, line, None, 1e-7);
            assert_eq!(got.expect("read"), off, "{a}");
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
        let off = keeps_off(&k, &curve, WHOLE, [Point3::ZERO, Vec3::Y], None, 1e-6);
        assert!(matches!(off, Err(SolidError::Cancelled { .. })), "{off:?}");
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
