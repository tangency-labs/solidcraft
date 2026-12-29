//! Whether a curve runs along another, proved on the Bernstein coefficients of their Bézier spans,
//! not read at points.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust           | Upstream |
//! |----------------|----------|
//! | [`runs_along`] | (none)   |
//!
//! A tube round chords ([`crate::curve::proximity`]) takes pieces as short as the curves' sagitta
//! against the tolerance, thousands on an ordinary arc. Here two pieces of the curves are set
//! against each other parameter for parameter, each first given the parameter that weighs its two
//! ends alike ([`evened`]), in which a conic's piece has one form whatever it was cut from: two
//! curves of one shape are proved in one piece a span, however long they are, and others as fast as
//! their parameters part.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pieces wait on a list.

use super::bends::{range, widened, SpanOver, MAX_HALVINGS, MAX_PIECES};
use super::{failed, RailSpans, OP};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::{
    dot_bounded, mul3_bounded, sub3_bounded, Bernstein2, Binomials, Bounded,
};

impl RailSpans {
    /// The first end of a span strictly between `lo` and `hi`.
    fn break_in(&self, lo: f64, hi: f64) -> Option<f64> {
        let ends = self.spans.iter().map(|([_, end], _)| *end);
        ends.into_iter().find(|t| lo < *t && *t < hi)
    }

    /// The part from `from` to `to`, either way round, of the span that holds them both; of no
    /// length, the point there.
    fn part(&self, [from, to]: [f64; 2]) -> Result<SpanOver> {
        let middle = 0.5 * (from + to);
        let held = self.spans.iter().find(|([_, end], _)| middle <= *end);
        let ([a, b], [x, y, z, w]) = held
            .or_else(|| self.spans.last())
            .ok_or_else(|| failed("a curve without spans"))?;
        let at = |t: f64| ((t - a) / (b - a)).clamp(0.0, 1.0);
        let (low, high) = (at(from.min(to)), at(from.max(to)));
        // (false where one is not finite)
        let in_order = low <= high;
        if !in_order {
            return Err(failed("a piece of a curve out of its span"));
        }
        let piece = |f, err: f64| {
            let f = Bounded { f, err }.restrict(low, high, 0.0, 1.0);
            if from <= to {
                f
            } else {
                // (the other way round)
                f.transpose_uv().flip_v().transpose_uv()
            }
        };
        let h = [x, y, z].map(|f| piece(f.clone(), self.err_xyz));
        Ok((h, piece(w.clone(), self.err_w)))
    }
}

/// The piece `h / w` by the parameter `x` with `u = x / (rho + (1 - rho) x)` in place of its own
/// `u`, `rho` such that the weights at its two ends are one: the coefficients of a polynomial of
/// degree `p` times `rho^(p - i)`, the same factor in each of the four and so none in the curve. `u`
/// runs over [0, 1] as `x` does.
fn evened((h, w): SpanOver) -> Result<SpanOver> {
    let c = w.f.coefficients();
    let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
        return Err(failed("a curve's weight without coefficients"));
    };
    if first == last || c.len() < 2 || !(first > 0.0 && last > 0.0) {
        return Ok((h, w));
    }
    let p = c.len() - 1;
    let rho = det::powf(last / first, 1.0 / p as f64);
    let mut by = vec![1.0; p + 1];
    for i in (0..p).rev() {
        let next = by.get(i + 1).copied().unwrap_or(1.0);
        if let Some(x) = by.get_mut(i) {
            *x = next * rho;
        }
    }
    let most = by.iter().copied().fold(1.0, f64::max);
    let scaled = |f: &Bounded| -> Result<Bounded> {
        let (du, dv) = f.f.degrees();
        if (du, dv) != (p, 0) {
            return Err(failed("a curve's coordinates of unlike degrees"));
        }
        let c = f.f.coefficients().iter().zip(&by).map(|(c, x)| c * x);
        let g = Bernstein2::new(du, dv, c.collect())?;
        let size = g.max_abs_coefficient();
        // `p` products in a factor and one with it, the powers of one `rho` for all four; and the
        // few roundings of the bound itself
        let err = (f.err * most + gamma(p + 1) * size) * (1.0 + gamma(p + 8));
        Ok(Bounded { f: g, err })
    };
    let [x, y, z] = &h;
    Ok(([scaled(x)?, scaled(y)?, scaled(z)?], scaled(&w)?))
}

/// Whether `curve` over `over` is proved to run along `line` between its parameters `between`
/// (those at the ends of `over`, in that order), each point of either within `tol` of the other.
/// `feet` say at which parameter of `line` a parameter of `curve` lies, and at which of `curve` one
/// of `line` does, `None` where that is farther than `tol`: only where to look, never part of the
/// proof. `false` where they part, and where [`MAX_PIECES`] pieces do not show that they don't.
///
/// The two are cut at the parameters `feet` pair, and each two pieces set against each other from
/// end to end ([`evened`]): they are proved where `|H W' - H' W|^2 <= (tol W W')^2`, `H / W` and
/// `H' / W'` the curves over them, about one point.
///
/// # Errors
///
/// Those of [`RailSpans::about`], of a product of too high a degree and of `feet`, and a stop, asked
/// for at every piece.
#[allow(clippy::too_many_arguments)]
pub fn runs_along(
    k: &Kernel,
    curve: &NurbCurve,
    over: [f64; 2],
    line: &NurbCurve,
    between: [f64; 2],
    feet: [&dyn Fn(f64) -> Result<Option<f64>>; 2],
    tol: f64,
) -> Result<bool> {
    let bi = Binomials::new();
    let [to_line, to_curve] = feet;
    let near = curve
        .cpts()
        .first()
        .map_or(Point3::ZERO, |c| Point3::new(c.x, c.y, c.z));
    let (curve, line) = (
        RailSpans::about(curve, near)?,
        RailSpans::about(line, near)?,
    );
    let mut pieces = vec![(over, between, 0)];
    let mut taken = 0;
    while let Some((t, s, depth)) = pieces.pop() {
        k.check_cancelled(OP)?;
        taken += 1;
        if taken > MAX_PIECES {
            return Ok(false);
        }
        // each piece within one span of either curve
        let breaks = [
            curve.break_in(t[0], t[1]),
            line.break_in(s[0].min(s[1]), s[0].max(s[1])),
        ];
        let cut = match breaks {
            [Some(at), _] => to_line(at)?.map(|on| (at, on)),
            [None, Some(on)] => to_curve(on)?.map(|at| (at, on)),
            [None, None] => None,
        };
        if breaks != [None, None] {
            let Some((at, on)) = cut else {
                return Ok(false);
            };
            // (one a rounding from an end of the piece stands at it)
            let at = at.max(t[0]).min(t[1]);
            let on = on.max(s[0].min(s[1])).min(s[0].max(s[1]));
            for (t, s) in [([at, t[1]], [on, s[1]]), ([t[0], at], [s[0], on])] {
                // (a piece of one that lies at one point of the other is held to that point)
                if t[0] < t[1] || s[0] != s[1] {
                    pieces.push((t, s, depth));
                }
            }
            continue;
        }
        let ((h, w), (g, v)) = (evened(curve.part(t)?)?, evened(line.part(s)?)?);
        let apart = sub3_bounded(
            &mul3_bounded(&h, &v, &bi)?,
            &mul3_bounded(&g, &w, &bi)?,
            &bi,
        )?;
        let off = range(&dot_bounded(&apart, &apart, &bi)?)[1];
        let scale = tol * range(&w.mul(&v, &bi)?)[0].max(0.0);
        // (a value that is not finite proves nothing)
        if widened([0.0, off])[1] <= widened([scale * scale, 0.0])[0] {
            continue;
        }
        let middle = 0.5 * (t[0] + t[1]);
        if depth >= MAX_HALVINGS || !(t[0] < middle && middle < t[1]) {
            return Ok(false);
        }
        let Some(on) = to_line(middle)? else {
            return Ok(false);
        };
        let on = if s[0].min(s[1]) < on && on < s[0].max(s[1]) {
            on
        } else {
            0.5 * (s[0] + s[1])
        };
        pieces.push(([middle, t[1]], [on, s[1]], depth + 1));
        pieces.push(([t[0], middle], [s[0], on], depth + 1));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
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

    const TOL: f64 = 1e-6;

    /// `(10 t, a t (1 - t)^2)`, whose height is greatest at `t` = 1/3, `4 a / 27`. With `a` = 6.752e-6
    /// that is 1.0003e-6, but no more than 0.9996e-6 at any of 33 even steps; with 6.74e-6 it is
    /// 0.9985e-6 there.
    #[test]
    fn a_bump_between_two_steps_leaves_the_line() {
        let line = bezier(&[([0.0, 0.0], 1.0), ([10.0, 0.0], 1.0)]);
        for (a, along) in [(6.752e-6, false), (6.74e-6, true)] {
            let steps = (0..=32).map(|i| f64::from(i) / 32.0);
            assert!(steps
                .map(|t| a * t * (1.0 - t) * (1.0 - t))
                .all(|h| h <= TOL));
            let net = [
                ([0.0, 0.0], 1.0),
                ([10.0 / 3.0, a / 3.0], 1.0),
                ([20.0 / 3.0, 0.0], 1.0),
                ([10.0, 0.0], 1.0),
            ];
            let foot = |t: f64| Ok(Some(t));
            let got = runs_along(
                &Kernel::default(),
                &bezier(&net),
                [0.0, 1.0],
                &line,
                [0.0, 1.0],
                [&foot, &foot],
                TOL,
            );
            assert_eq!(got.expect("read"), along, "{a}");
        }
    }

    /// A quarter circle of radius 500, a rational quadratic, against the same quarter cut out of the
    /// half circle of two spans that runs the other way, and against the quarter of a circle 2e-6
    /// larger; as it is, `s = 5 - 2 t` on the half, and with its weights 1, c m, m^2, the same arc by a
    /// parameter `x` with `t = m x / (1 - x + m x)`. A part of either too, whose ends weigh unlike.
    #[test]
    fn an_arc_runs_along_its_circle_either_way() {
        let c = 0.5_f64.sqrt();
        let half = |r: f64| {
            let at = |x: f64, y: f64, w: f64| CPoint::new(x * w, y * w, 0.0, w);
            let points = vec![
                at(-r, 0.0, 1.0),
                at(-r, r, c),
                at(0.0, r, 1.0),
                at(r, r, c),
                at(r, 0.0, 1.0),
            ];
            let knots = vec![0.0, 0.0, 0.0, 3.0, 3.0, 5.0, 5.0, 5.0];
            NurbCurve::new(points, 2, knots).expect("a curve")
        };
        let r = 500.0;
        for m in [1.0, 1.2] {
            let quarter = bezier(&[([r, 0.0], 1.0), ([r, r], c * m), ([0.0, r], m * m)]);
            let to_line = |x: f64| Ok(Some(5.0 - 2.0 * m * x / (1.0 - x + m * x)));
            let to_curve = |s: f64| {
                let t = 0.5 * (5.0 - s);
                Ok(Some(t / (m + (1.0 - m) * t)))
            };
            for over in [[0.0, 1.0], [0.25, 0.75]] {
                let between = over.map(|x| to_line(x).expect("read").expect("a foot"));
                for (line, along) in [(half(r), true), (half(r + 2e-6), false)] {
                    let feet: [&dyn Fn(f64) -> Result<Option<f64>>; 2] = [&to_line, &to_curve];
                    let got = runs_along(
                        &Kernel::default(),
                        &quarter,
                        over,
                        &line,
                        between,
                        feet,
                        TOL,
                    );
                    assert_eq!(got.expect("read"), along, "{m} {over:?}");
                }
            }
        }
    }

    /// A curve that loops back to where the line starts before it runs along it: the whole loop lies
    /// at one point of the line, the foot of both its ends. It is held to that point: a loop 0.4 out
    /// does not run along the line, one of 4e-8 does.
    #[test]
    fn a_piece_that_lies_at_one_point_of_the_line_is_held_to_it() {
        let y = 0.5 * TOL;
        for (size, along) in [(1.0, false), (1e-7, true)] {
            let net = [
                [0.0, 0.0],
                [-size, size],
                [-size, size],
                [0.0, y],
                [10.0 / 3.0, y],
                [20.0 / 3.0, y],
                [10.0, y],
            ];
            let points = net.map(|[x, y]| CPoint::new(x, y, 0.0, 1.0)).to_vec();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
            let curve = NurbCurve::new(points, 3, knots).expect("a curve");
            let line = bezier(&[([0.0, y], 1.0), ([10.0, y], 1.0)]);
            let to_line = |t: f64| Ok(Some((t - 1.0).max(0.0)));
            let to_curve = |s: f64| Ok(Some(1.0 + s));
            let feet: [&dyn Fn(f64) -> Result<Option<f64>>; 2] = [&to_line, &to_curve];
            let k = Kernel::default();
            let got = runs_along(&k, &curve, [0.0, 2.0], &line, [0.0, 1.0], feet, TOL);
            assert_eq!(got.expect("read"), along, "{size}");
        }
    }

    /// Two lines' worth of a polyline against one line, its knot at another place: each is cut at the
    /// other's, on the parameter the feet give.
    #[test]
    fn curves_are_cut_at_each_other_s_knots() {
        let at = |x: f64| CPoint::new(x, 0.0, 0.0, 1.0);
        let poly = |xs: [f64; 3]| {
            NurbCurve::new(
                vec![at(xs[0]), at(xs[1]), at(xs[2])],
                1,
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
            )
            .expect("a curve")
        };
        // x = 3 t to 3, then 3 + 7 (t - 1); and x = 6 s to 6, then 6 + 4 (s - 1)
        let to_line = |t: f64| {
            let x = if t < 1.0 {
                3.0 * t
            } else {
                3.0 + 7.0 * (t - 1.0)
            };
            Ok(Some(if x < 6.0 {
                x / 6.0
            } else {
                1.0 + (x - 6.0) / 4.0
            }))
        };
        let to_curve = |s: f64| {
            let x = if s < 1.0 {
                6.0 * s
            } else {
                6.0 + 4.0 * (s - 1.0)
            };
            Ok(Some(if x < 3.0 {
                x / 3.0
            } else {
                1.0 + (x - 3.0) / 7.0
            }))
        };
        let (a, b) = (poly([0.0, 3.0, 10.0]), poly([0.0, 6.0, 10.0]));
        let feet: [&dyn Fn(f64) -> Result<Option<f64>>; 2] = [&to_line, &to_curve];
        assert!(runs_along(
            &Kernel::default(),
            &a,
            [0.0, 2.0],
            &b,
            [0.0, 2.0],
            feet,
            TOL
        )
        .expect("read"));
    }
}
