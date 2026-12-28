//! How a curve in a plane bends, proved on the Bernstein coefficients of its Bézier spans, not
//! read at points: whether it turns on too tight a radius, and which side of a line or a circle it
//! leaves to.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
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
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::{
    cross_bounded, deriv_u3_bounded, dot_bounded, mul3_bounded, rounded_up, sub3_bounded,
    Bernstein2, Binomials, Bounded, Bounded3,
};

/// Most halvings of one Bézier span.
const MAX_HALVINGS: usize = 50;
/// Most pieces one span is taken in (a resource bound).
const MAX_PIECES: usize = 1 << 14;

/// A span an interval reaches into: `H` and `W` over the whole of it, and the stretch of its
/// parameter, from 0 to 1, that the interval holds.
type SpanOver = (Bounded3, Bounded, [f64; 2]);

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

/// `|g|^2 - r^2`, a constant, formed as `(|g| - r) (|g| + r)`. The length is within `gamma(4)` of
/// `|g|` (`g` a rounded difference, its squares, their sum, the root), which the difference carries
/// whole however small it is; the two sums and the product round by `gamma(3)` of the result.
fn past_circle(g: Vec3, r: f64) -> Bounded {
    let length = g.length();
    let sum = length + r;
    let off = (length - r) * sum;
    Bounded {
        f: Bernstein2::constant(off),
        err: rounded_up(2.0 * gamma(4) * length * sum + gamma(3) * off.abs()),
    }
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
                Some(
                    gone.add_scaled(&bow, -2.0, &bi)?
                        .add(&ww.mul(&past_circle(g, r), &bi)?, &bi)?,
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

    /// The circle about `g` = (107412366240, 54098201538) of radius 120266503362 passes through the
    /// point: `|g|^2 - r^2` is 0 in whole numbers, and 3670242 with a rounded `|g|`, 1.5e-5 along the
    /// radius. A curve that ends 1e-5 out of the line and the circle is not read as leaving inward.
    #[test]
    fn a_circle_lost_in_the_rounding_is_refused() {
        let (gx, gy, r) = (107_412_366_240.0, 54_098_201_538.0, 120_266_503_362.0);
        let g = Vec3::new(gx, gy, 0.0);
        let off = past_circle(g, r);
        assert!(off.f.max_abs_coefficient() <= off.err, "{off:?}");
        let (x, y) = (gx / r, gy / r);
        let rise = 1e-5;
        let curve = bezier(&[
            ([0.0, 0.0], 1.0),
            ([-0.5 * y, 0.5 * x], 1.0),
            ([-y + rise * x, x + rise * y], 1.0),
        ]);
        let beside = Beside {
            at: Point3::ZERO,
            out: Vec3::new(x, y, 0.0),
            circle: Some((g, r)),
            reach: 1.0,
            flat: 0.008,
        };
        let left = leaves(&Kernel::default(), &curve, WHOLE, false, &beside, 1e-6);
        assert!(
            matches!(left, Err(SolidError::Unsupported { .. })),
            "{left:?}"
        );
    }
}
