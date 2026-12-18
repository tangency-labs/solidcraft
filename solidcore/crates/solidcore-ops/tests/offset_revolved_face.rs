//! A face of a revolved profile moved in, so far that it runs on past the target surface's
//! own extent to meet the caps (tangency-labs/solidcraft#34110, SCX's truth catalogue
//! entry 73): the move is made, not refused as having done nothing.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods // the closed form's oracle, not ops geometry
)]

use std::f64::consts::PI;

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{revolve, Curve};
use solidcore_ops::{make_box, offset_faces, Body, BooleanOp, CheckLevel};

/// The profile: the quadratic Bezier (2,0) (4,2) (2,4), closed by lines through (1,4) and
/// (1,0), turned a full turn about y.
fn turned() -> Body {
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let profile = vec![
        Curve::Nurbs {
            degree: 2,
            points: vec![
                [2.0, 0.0, 0.0, 1.0],
                [4.0, 2.0, 0.0, 1.0],
                [2.0, 4.0, 0.0, 1.0],
            ],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        },
        line([2.0, 4.0, 0.0], [1.0, 4.0, 0.0]),
        line([1.0, 4.0, 0.0], [1.0, 0.0, 0.0]),
        line([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
    ];
    revolve(&profile, [0.0; 3], [0.0, 1.0, 0.0], 2.0 * PI, true).unwrap()
}

/// The volume with the curved face moved by `d` (out for `d > 0`): the profile's curve is
/// `B(t) = (2 + 4t(1 - t), 4t)`, run on as the same polynomial past its ends, its offset
/// `O(t) = B(t) + d n(t)` (`n` the outward unit normal `(4, 8t - 4) / L`, `L = |B'(t)|`),
/// between where `O` meets y = 0 and y = 4, and the volume `pi * integral (Ox^2 - 1) dOy`
/// (Pappus over the strip x >= 1), with `dOy/dt = 4 + 128 d / L^3`, by Simpson's rule.
fn truth(d: f64) -> f64 {
    truth_between(d, 0.0, 4.0)
}

/// [`truth`] over the heights `y0..y1` only.
fn truth_between(d: f64, y0: f64, y1: f64) -> f64 {
    let len = |t: f64| ((4.0 - 8.0 * t).powi(2) + 16.0).sqrt();
    let o = |t: f64| {
        let l = len(t);
        (
            2.0 + 4.0 * t * (1.0 - t) + d * 4.0 / l,
            4.0 * t + d * (8.0 * t - 4.0) / l,
        )
    };
    let at = |y: f64| {
        let (mut lo, mut hi) = (-1.0, 2.0);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if o(mid).1 < y {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let (a, b) = (at(y0), at(y1));
    let n = 20_000;
    let h = (b - a) / f64::from(n);
    let f = |t: f64| {
        let x = o(t).0;
        PI * (x * x - 1.0) * (4.0 + 128.0 * d / len(t).powi(3))
    };
    let mut sum = f(a) + f(b);
    for i in 1..n {
        let w = if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += w * f(a + f64::from(i) * h);
    }
    sum * h / 3.0
}

#[test]
fn a_turned_face_moved_in_past_its_extent_is_moved() {
    // SCX's truths: 59.769971152334 (in) and 97.737589613253 (out)
    assert!((truth(-0.25) - 59.769971152334).abs() < 1e-9);
    assert!((truth(0.25) - 97.737589613253).abs() < 1e-9);
    for d in [-0.25, -0.1, 0.25] {
        let b = turned();
        let order = b.own_order();
        let f = solidcore_ops::pick::faces(&b, &[[3.0, 2.0, 0.0]], 1e-3)
            .unwrap()
            .unwrap()[0];
        offset_faces(&b, &order, &[f], d).unwrap_or_else(|e| panic!("by {d}: {e}"));
        let report = b.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{}", report.text);
        // Where the face lies over its old profile (the heights 0.5..3.5, which the offset
        // curve covers with t inside [0, 1]), it is the exact offset: the body cut to those
        // heights has the closed form's volume.
        let band = make_box([-10.0, 0.5, -10.0], [20.0, 3.0, 20.0]).unwrap();
        let cut = boolean(b.copy().unwrap(), band, BooleanOp::Intersect)
            .unwrap()
            .unwrap();
        let (got, want) = (cut.volume(1e-10).unwrap(), truth_between(d, 0.5, 3.5));
        assert!(
            (got - want).abs() < 1e-7 * want,
            "by {d}, band: {got} against {want}"
        );
        // Moved in, the face runs on past its profile's ends to the caps (t below 0 and past
        // 1). The kernel runs the profile on by its own extension, not as the polynomial, so
        // there the whole volume is the closed form's to within that run-on: 2e-4 of it.
        let (got, want) = (b.volume(1e-10).unwrap(), truth(d));
        let slack = if d < 0.0 { 2e-4 } else { 1e-7 };
        assert!(
            (got - want).abs() < slack * want,
            "by {d}: {got} against {want}"
        );
    }
}
