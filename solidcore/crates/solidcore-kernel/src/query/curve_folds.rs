//! Where a curve, seen along a direction, turns back on itself (not upstream): the parameters
//! where a curve projected along that direction onto a surface crosses the surface's outline. And
//! where it stops running up or down a direction, which bounds how far it reaches that way.
//!
//! | Rust            | Upstream |
//! |-----------------|----------|
//! | [`folds_along`] | (none)   |
//! | [`turns_along`] | (none)   |
//!
//! A spline's turns are isolated on Bernstein coefficients with
//! [`super::tangent_edge::bernstein_roots`], which is why this is a query and not part of
//! [`crate::eval`]: the evaluator sits below the B-rep queries. No recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use super::tangent_edge::{bernstein_roots, MAX_DEPTH, MAX_SUBDIVISIONS};
use crate::eval::spline::EvalCurve;
use crate::eval::vec::VecExt;
use crate::eval::CurveEval;
use crate::math::det;
use crate::math::Vec3;

/// How small, against the speed, the part of the derivative across the direction is at a turn
/// of [`folds_along`].
const FOLD_TOL: f64 = 1e-6;
/// How small, against the size of the products it is computed from, a Bernstein coefficient of
/// one part across is for that part to be taken as none on a piece: rounding, many times over.
/// The size is the part's own, never another part's, so a part across that is small beside the
/// part along the direction (a curve that turns while it runs almost along it) keeps its roots.
const ROUNDING: f64 = 1e-12;
/// The most half turns of a conic's parameter [`folds_along`] looks through.
const FOLD_HALF_TURNS: f64 = 64.0;

/// The parameters inside `[a, b]` where `curve`, seen along `direction`, turns back on itself:
/// where the part of its derivative square to `direction` passes through zero and reverses. A
/// curve projected along `direction` onto a surface does this where it crosses the surface's
/// outline seen that way (a line across a cylinder, at the cylinder's sides): between two of
/// them the curve lies on one side of the surface, the near or the far.
///
/// Each of two directions square to `direction` and to each other gives a part of the
/// derivative across. A turn reverses the whole part across, so one of the two changes sign
/// there. A conic's part is `A sin t + B cos t`, zero at `atan2(-B, A) + kπ`. A spline's is
/// found on each knot span's Bézier piece: the numerator `A'W - AW'` of the part's derivative
/// (`A` the homogeneous part, `W` the weight) in Bernstein form, its sign changes isolated by
/// subdivision ([`bernstein_roots`]). Neither is sampled, so two turns as close as rounding
/// allows are both found. A root is a turn when the whole part across vanishes there (within
/// 1e-6 of the speed), so a bend that does not run along `direction` is none. A line's
/// derivative is fixed and a polyline's fixed on each segment: no turn. Ascending; empty for an
/// interval or a direction that is not finite and nonzero, or a traced intersection (its
/// tangent is not held). `None` when a spline's roots could not all be isolated (a part across
/// that touches zero without crossing, or roots closer than the subdivision resolves), when a
/// conic's interval spans more than 64 half turns, or a piece has no Bézier form: the turns are
/// then not known.
pub fn folds_along(curve: &CurveEval, [a, b]: [f64; 2], direction: Vec3) -> Option<Vec<f64>> {
    let Some(d) = direction.normalized() else {
        return Some(Vec::new());
    };
    if !(a.is_finite() && b.is_finite() && a < b) {
        return Some(Vec::new());
    }
    // Two unit directions square to `d` and to each other: `d` crossed with the world axis it
    // is least along, then `d` crossed with that.
    let least = if d.x.abs() <= d.y.abs() && d.x.abs() <= d.z.abs() {
        Vec3::new(1.0, 0.0, 0.0)
    } else if d.y.abs() <= d.z.abs() {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let u = d.cross(least).normalized()?;
    let v = d.cross(u);
    let mut roots = Vec::new();
    match curve {
        CurveEval::Line { .. } | CurveEval::Polyline(_) | CurveEval::Intersection(_) => {
            return Some(Vec::new());
        }
        CurveEval::Conic { axes, radii } => {
            if (b - a) / std::f64::consts::PI > FOLD_HALF_TURNS {
                return None;
            }
            for e in [u, v] {
                // The part along `e`: -rx (x·e) sin t + ry (y·e) cos t.
                let (sin, cos) = (-radii[0] * axes.x.dot(e), radii[1] * axes.y.dot(e));
                conic_turn_roots([sin, cos], [a, b], &mut roots);
            }
        }
        CurveEval::Spline(spline) => spline_turn_roots(spline, [a, b], [u, v], &mut roots)?,
    }
    // The part of the derivative square to `d`, and the speed.
    let across = |t: f64| -> Option<(Vec3, f64)> {
        let (_, w) = curve.derivs(t)?;
        Some((w - d * w.dot(d), w.len()))
    };
    let mut out: Vec<f64> = roots
        .into_iter()
        .filter(|t| *t > a && *t < b)
        .filter(|t| across(*t).is_some_and(|(side, speed)| side.len() <= FOLD_TOL * speed))
        .collect();
    out.sort_by(f64::total_cmp);
    // A turn both parts change sign at, or that ends one piece and starts the next, once.
    out.dedup_by(|x, y| (*x - *y).abs() <= 1e-9 * (b - a));
    Some(out)
}

/// Parameters inside `[a, b]` that hold every place where `curve` stops running up `direction`
/// and starts running down it, or the other way: with the two ends, the curve's least and
/// greatest reach along `direction` over the interval are among its points there.
///
/// A conic's derivative along the direction is `A sin t + B cos t`, zero at `atan2(-B, A) + kπ`. A
/// spline's is isolated on each knot span's Bézier piece as [`folds_along`] does it, and the knots
/// between the pieces are given too, where the curve may have a corner, as a polyline's corners
/// are. A piece that stays level within rounding has none. Ascending. `None` when they are not
/// known: an interval or a direction that is not finite and nonzero, a traced intersection (its
/// tangent is not held), a conic over more than 64 half turns, or a spline whose roots could not
/// all be isolated.
pub fn turns_along(curve: &CurveEval, [a, b]: [f64; 2], direction: Vec3) -> Option<Vec<f64>> {
    let d = direction.normalized()?;
    if !(a.is_finite() && b.is_finite() && a <= b) {
        return None;
    }
    let mut out = Vec::new();
    match curve {
        CurveEval::Line { .. } => {}
        CurveEval::Polyline(points) => out.extend((0..points.len()).map(|i| i as f64)),
        CurveEval::Conic { axes, radii } => {
            if (b - a) / std::f64::consts::PI > FOLD_HALF_TURNS {
                return None;
            }
            conic_turn_roots(
                [-radii[0] * axes.x.dot(d), radii[1] * axes.y.dot(d)],
                [a, b],
                &mut out,
            );
        }
        CurveEval::Spline(spline) => {
            let cuts = knot_cuts(spline, [a, b])?;
            for w in cuts.windows(2) {
                let &[s0, s1] = w else { continue };
                let poles = spline.bezier(s0, s1)?;
                let weights: Vec<f64> = poles.iter().map(|(p, _)| p[3]).collect();
                let along: Vec<f64> = poles
                    .iter()
                    .map(|(p, _)| p[0] * d.x + p[1] * d.y + p[2] * d.z)
                    .collect();
                let (part, size) = turn_numerator(&along, &weights);
                // Against the size of the reach itself: a piece that lies level has only rounding.
                let largest = |c: &[f64]| c.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                let size = size.max(largest(&along) * largest(&weights));
                if !size.is_finite() || part.iter().any(|c| !c.is_finite()) {
                    return None;
                }
                let mut work = MAX_SUBDIVISIONS;
                if part.iter().any(|c| c.abs() > ROUNDING * size)
                    && !bernstein_roots(&part, s0, s1, MAX_DEPTH, &mut work, &mut out)
                {
                    return None;
                }
            }
            out.extend(cuts);
        }
        CurveEval::Intersection(_) => return None,
    }
    out.retain(|t| *t > a && *t < b);
    out.sort_by(f64::total_cmp);
    out.dedup();
    Some(out)
}

/// The roots of `sin · sin t + cos · cos t` from the last one at or before `a` up to `b`; none
/// where both are zero.
fn conic_turn_roots([sin, cos]: [f64; 2], [a, b]: [f64; 2], out: &mut Vec<f64>) {
    if sin == 0.0 && cos == 0.0 {
        return;
    }
    let first = det::atan2(-cos, sin);
    let pi = std::f64::consts::PI;
    let mut t = first + pi * ((a - first) / pi).floor();
    while t < b {
        out.push(t);
        t += pi;
    }
}

/// `[a, b]` within the knots of `spline`, cut at every knot between: rising, of two at least, or
/// empty where the interval has no length there. `None` for a spline without its knots.
fn knot_cuts(spline: &EvalCurve, [a, b]: [f64; 2]) -> Option<Vec<f64>> {
    let knots = spline.knots();
    let (lo, hi) = (
        *knots.get(spline.degree())?,
        *knots.get(spline.ctrl().len())?,
    );
    let (a, b) = (a.max(lo), b.min(hi));
    if !(a < b) {
        return Some(Vec::new());
    }
    let mut cuts = vec![a];
    cuts.extend(knots.iter().copied().filter(|k| *k > a && *k < b));
    cuts.push(b);
    cuts.dedup();
    Some(cuts)
}

/// The roots, on each knot span of `spline` inside `[a, b]`, of the part of its derivative
/// along `dirs[0]` and along `dirs[1]` ([`folds_along`]): where each changes sign, isolated on
/// the Bernstein coefficients of the span's Bézier piece. A part whose coefficients all lie
/// within rounding of the products they are computed from ([`ROUNDING`]) is taken as none on
/// that piece. Each knot span has its own subdivision budget ([`MAX_SUBDIVISIONS`], shared by
/// its two parts), so a long fitted curve of many spans is not refused for its length. `None`
/// when a piece has no Bézier form or its roots could not all be isolated.
fn spline_turn_roots(
    spline: &EvalCurve,
    [a, b]: [f64; 2],
    dirs: [Vec3; 2],
    out: &mut Vec<f64>,
) -> Option<()> {
    for w in knot_cuts(spline, [a, b])?.windows(2) {
        let &[s0, s1] = w else { continue };
        let mut work = MAX_SUBDIVISIONS;
        let poles = spline.bezier(s0, s1)?;
        let weights: Vec<f64> = poles.iter().map(|(p, _)| p[3]).collect();
        for e in dirs {
            let along: Vec<f64> = poles
                .iter()
                .map(|(p, _)| p[0] * e.x + p[1] * e.y + p[2] * e.z)
                .collect();
            let (part, size) = turn_numerator(&along, &weights);
            if !size.is_finite() || part.iter().any(|c| !c.is_finite()) {
                return None;
            }
            if part.iter().all(|c| c.abs() <= ROUNDING * size) {
                continue;
            }
            if !bernstein_roots(&part, s0, s1, MAX_DEPTH, &mut work, out) {
                return None;
            }
        }
    }
    Some(())
}

/// The Bernstein coefficients of `A'W - AW'` on a Bézier piece, `A` and `W` given by theirs
/// (`along` and `weights`, one degree): the numerator of the derivative of `A / W`, whose sign
/// it has where `W` is positive, of degree `2p - 1` (the derivative's own factor `p` and the
/// piece's width, both positive, left out). With it, the size its rounding is measured
/// against: the largest `|A'| |W| + |A| |W'|` over the coefficients. A constant piece gives a
/// zero of size zero.
fn turn_numerator(along: &[f64], weights: &[f64]) -> (Vec<f64>, f64) {
    let diff = |c: &[f64]| -> Vec<f64> {
        c.windows(2)
            .map(|w| if let [x, y] = w { y - x } else { 0.0 })
            .collect()
    };
    let largest = |c: &[f64]| c.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    if along.len() < 2 || along.len() != weights.len() {
        return (vec![0.0], 0.0);
    }
    let (da, dw) = (diff(along), diff(weights));
    let (left, right) = (
        bernstein_product(&da, weights),
        bernstein_product(along, &dw),
    );
    let size = largest(&da) * largest(weights) + largest(along) * largest(&dw);
    (left.iter().zip(&right).map(|(l, r)| l - r).collect(), size)
}

/// The Bernstein coefficients of the product of two polynomials given by theirs, of degrees
/// `m` and `n`: `c_k = Σ_{i+j=k} C(m,i) C(n,j) / C(m+n,k) a_i b_j`.
pub(crate) fn bernstein_product(x: &[f64], y: &[f64]) -> Vec<f64> {
    let (Some(m), Some(n)) = (x.len().checked_sub(1), y.len().checked_sub(1)) else {
        return Vec::new();
    };
    let binomial = |top: usize, k: usize| -> f64 {
        (0..k).fold(1.0, |acc, i| acc * (top - i) as f64 / (i + 1) as f64)
    };
    let mut out = vec![0.0; m + n + 1];
    for (i, xi) in x.iter().enumerate() {
        for (j, yj) in y.iter().enumerate() {
            if let Some(c) = out.get_mut(i + j) {
                *c += binomial(m, i) * binomial(n, j) / binomial(m + n, i + j) * xi * yj;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{Curve, Frame};
    use std::f64::consts::{FRAC_PI_2, TAU};

    fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
        a.dist(b) <= tol
    }

    /// Where a curve turns back seen along a direction: a circle of radius 20 about the origin
    /// in z = 0, seen along y, turns at x = ±20 (t = 0 and π), and on [-π/2, 3π/2] both are
    /// inside; on [0, 2π] only π is (the ends are not turns). The rational quadratic quarter
    /// from (2, 0) to (0, 2) runs along y only at its start, which is no turn inside it, and
    /// along (-1, 1) at its middle, (√2, √2), where it turns. A line never turns; a direction of
    /// no length gives nothing.
    #[test]
    fn a_curve_turns_back_where_it_runs_along_the_direction() {
        let circle = CurveEval::new(&Curve::Circle {
            frame: Frame {
                origin: [0.; 3],
                x_axis: [1., 0., 0.],
                y_axis: [0., 1., 0.],
            },
            radius: 20.,
        })
        .unwrap();
        let y = Vec3::new(0., 3., 0.);
        let pi = std::f64::consts::PI;
        let turns = folds_along(&circle, [-FRAC_PI_2, 3. * FRAC_PI_2], y).unwrap();
        assert_eq!(turns.len(), 2, "{turns:?}");
        assert!(
            turns[0].abs() < 1e-12 && (turns[1] - pi).abs() < 1e-12,
            "{turns:?}"
        );
        let turns = folds_along(&circle, [0., TAU], y).unwrap();
        assert_eq!(turns.len(), 1, "{turns:?}");
        assert!((turns[0] - pi).abs() < 1e-12, "{turns:?}");
        // Seen along z, square to its plane, it never runs along the direction.
        assert!(folds_along(&circle, [0., TAU], Vec3::new(0., 0., 1.))
            .unwrap()
            .is_empty());
        assert!(folds_along(&circle, [0., TAU], Vec3::ZERO)
            .unwrap()
            .is_empty());

        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = CurveEval::new(&Curve::RationalSpline {
            knots: vec![0., 0., 0., 1., 1., 1.],
            homogeneous: vec![[2., 0., 0., 1.], [2. * w, 2. * w, 0., w], [0., 2., 0., 1.]],
        })
        .unwrap();
        assert!(folds_along(&quarter, [0., 1.], y).unwrap().is_empty());
        let turns = folds_along(&quarter, [0., 1.], Vec3::new(-1., 1., 0.)).unwrap();
        assert_eq!(turns.len(), 1, "{turns:?}");
        let p = quarter.point(turns[0]).unwrap();
        assert!(
            close(
                p,
                Vec3::new(std::f64::consts::SQRT_2, std::f64::consts::SQRT_2, 0.),
                1e-9
            ),
            "{p:?}"
        );

        let line = CurveEval::new(&Curve::Line {
            start: [0.; 3],
            end: [1., 2., 3.],
        })
        .unwrap();
        assert!(folds_along(&line, [0., 1.], Vec3::new(1., 0., 0.))
            .unwrap()
            .is_empty());
    }

    /// How far a curve reaches along a direction: a circle of radius 20 stops running along y at
    /// (0, ±20). The rational quarter circle from (√2, √2) through (2, 0) to (√2, -√2) is furthest
    /// along x at (2, 0), and stops nowhere along y. A quarter circle leaned over by 45° about y
    /// lies level along the way square to its plane, though its coordinates there are rounded. The
    /// corners of a polyline are given.
    #[test]
    fn a_curve_reaches_furthest_at_its_turns_or_ends() {
        let circle = CurveEval::new(&Curve::Circle {
            frame: Frame {
                origin: [0.; 3],
                x_axis: [1., 0., 0.],
                y_axis: [0., 1., 0.],
            },
            radius: 20.,
        })
        .unwrap();
        let y = Vec3::new(0., 3., 0.);
        let turns = turns_along(&circle, [0., TAU], y).unwrap();
        assert_eq!(turns.len(), 2, "{turns:?}");
        for (t, at) in turns.iter().zip([20., -20.]) {
            let p = circle.point(*t).unwrap();
            assert!(close(p, Vec3::new(0., at, 0.), 1e-12), "{p:?}");
        }
        let (w, r) = (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::SQRT_2);
        let knots = vec![0., 0., 0., 1., 1., 1.];
        // The tangents at the two ends meet at (2√2, 0).
        let quarter = CurveEval::new(&Curve::RationalSpline {
            knots: knots.clone(),
            homogeneous: vec![[r, r, 0., 1.], [2. * r * w, 0., 0., w], [r, -r, 0., 1.]],
        })
        .unwrap();
        let turns = turns_along(&quarter, [0., 1.], Vec3::new(1., 0., 0.)).unwrap();
        assert_eq!(turns.len(), 1, "{turns:?}");
        let p = quarter.point(turns[0]).unwrap();
        assert!(close(p, Vec3::new(2., 0., 0.), 1e-9), "{p:?}");
        assert!(turns_along(&quarter, [0., 1.], y).unwrap().is_empty());
        let lean = |[x, y, z, w]: [f64; 4]| [x * r / 2. + z, y, x * r / 2. + 7. * w - z, w];
        let leaned = CurveEval::new(&Curve::RationalSpline {
            knots,
            homogeneous: [[r, r, 0., 1.], [2. * r * w, 0., 0., w], [r, -r, 0., 1.]]
                .map(lean)
                .to_vec(),
        })
        .unwrap();
        let level = turns_along(&leaned, [0., 1.], Vec3::new(1., 0., -1.)).unwrap();
        assert!(level.is_empty(), "{level:?}");
        let corners = CurveEval::new(&Curve::Polyline {
            points: vec![[0.; 3], [1., 5., 0.], [2., 0., 0.]],
        })
        .unwrap();
        assert_eq!(turns_along(&corners, [0., 2.], y).unwrap(), [1.]);
        assert!(turns_along(&circle, [0., TAU], Vec3::ZERO).is_none());
    }

    /// Two turns closer than any sampling would part: the cubic
    /// `x = s · 4 (t³/3 - (p+q) t²/2 + p q t)`, `y = t` on `[0, 1]`, with `p = 513/1024` and
    /// `q = 515/1024`, seen along y. Its part across is `x' = s · 4 (t - p)(t - q)`, which
    /// reverses at `p` and at `q`, both between `128/256` and `129/256`. Both are found, each to
    /// rounding: at full size (`s = 1`), and scaled by `s = 1e-7`, where the part across is far
    /// smaller than the part along y but still turns.
    #[test]
    fn two_turns_between_close_parameters_are_both_found() {
        let (p, q) = (513. / 1024., 515. / 1024.);
        for s in [1., 1e-7] {
            // The power form a0 + a1 t + a2 t² + a3 t³ of x, and its Bernstein coefficients.
            let (a1, a2, a3) = (s * 4. * p * q, -s * 2. * (p + q), s * 4. / 3.);
            let x = [0., a1 / 3., (2. * a1 + a2) / 3., a1 + a2 + a3];
            let cubic = CurveEval::new(&Curve::RationalSpline {
                knots: vec![0., 0., 0., 0., 1., 1., 1., 1.],
                homogeneous: vec![
                    [x[0], 0., 0., 1.],
                    [x[1], 1. / 3., 0., 1.],
                    [x[2], 2. / 3., 0., 1.],
                    [x[3], 1., 0., 1.],
                ],
            })
            .unwrap();
            let turns = folds_along(&cubic, [0., 1.], Vec3::new(0., 1., 0.)).unwrap();
            assert_eq!(turns.len(), 2, "s = {s}: {turns:?}");
            assert!(
                (turns[0] - p).abs() < 1e-12 && (turns[1] - q).abs() < 1e-12,
                "s = {s}: {turns:?}"
            );
        }
    }
}
