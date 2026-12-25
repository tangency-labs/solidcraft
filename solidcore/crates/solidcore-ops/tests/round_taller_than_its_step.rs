//! A round taller than the step it sits on keeps the step's foot: the ball stays tangent to the
//! step's top and passes through the concave edge at the foot of its side, as it does through the
//! convex far edge of a plate thinner than the round (#30466). It was refused as running off the
//! side into the material.

#![allow(clippy::unwrap_used, clippy::panic, clippy::disallowed_methods)] // test: the closed forms use pi

mod common;

use common::{all_fixes, edge_at, volume};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, blend_with, make_box, make_cylinder, Blend, BlendOptions, Body, BooleanOp, CheckLevel,
    Corners, EdgeOverflow,
};
use std::f64::consts::PI;

/// The step's height.
const H: f64 = 5.0;

fn union(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Union).unwrap().unwrap()
}

/// A 60 x 60 x 20 block with a step 5 high over its half y < 30.
fn step() -> Body {
    let base = make_box([0.0, 0.0, 0.0], [60.0, 60.0, 20.0]).unwrap();
    let top = make_box([0.0, 0.0, 20.0], [60.0, 30.0, H]).unwrap();
    union(base, top)
}

/// A disc r 40, 10 high, with a boss r 20, 5 high on it.
fn boss() -> Body {
    let disc = make_cylinder([0.0, 0.0, 0.0], 40.0, 10.0).unwrap();
    let top = make_cylinder([0.0, 0.0, 10.0], 20.0, H).unwrap();
    union(disc, top)
}

/// `int_0^u sqrt(r^2 - t^2) dt`.
fn under(r: f64, u: f64) -> f64 {
    0.5 * (u * (r * r - u * u).max(0.0).sqrt() + r * r * (u / r).asin())
}

/// The distance from the step's side to the ball's contact on its top: its centre is `r` under
/// the top and `r` from the foot, `r - h` over the foot's height.
fn reach(r: f64, h: f64) -> f64 {
    (r * r - (r - h) * (r - h)).sqrt()
}

/// The section the round takes: the rectangle `reach` wide and `h` deep less what lies under
/// the arc, `int_0^reach (sqrt(r^2 - t^2) - (r - h)) dt`.
fn section(r: f64, h: f64) -> f64 {
    let w = reach(r, h);
    w * h - (under(r, w) - (r - h) * w)
}

/// The same section turned about the boss's axis, the arc's centre `R - reach` from it:
/// `2 pi int_0^reach (R - reach + t) (r - sqrt(r^2 - t^2)) dt`.
fn turned(r: f64, big_r: f64, h: f64) -> f64 {
    let w = reach(r, h);
    let first_moment = r * w * w / 2.0 - (r.powi(3) - (r * r - w * w).powf(1.5)) / 3.0;
    2.0 * PI * ((big_r - w) * section(r, h) + first_moment)
}

fn rounded(b: &Body, at: [f64; 3], r: f64) {
    blend(
        b,
        Blend::Round,
        &[edge_at(b, at)],
        &[r],
        &[],
        Corners::Filled,
    )
    .unwrap_or_else(|e| panic!("r {r}: {e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "r {r}: {report}");
}

/// Along a straight step: the side goes and the round takes its place, so the body keeps its 8
/// faces, and the floor keeps its 30 x 60.
#[test]
fn a_round_taller_than_a_straight_step_keeps_its_foot() {
    all_fixes();
    for r in [5.5, 7.0, 10.0, 20.0] {
        let b = step();
        let before = volume(&b);
        rounded(&b, [30.0, 30.0, 25.0], r);
        let (v, want) = (volume(&b), before - 60.0 * section(r, H));
        assert!((v - want).abs() <= 1e-9 * want, "r {r}: {v} against {want}");
        assert_eq!(b.counts().unwrap()[0], 8, "r {r}: faces");
        // the foot is still the edge it was
        edge_at(&b, [30.0, 30.0, 20.0]);
    }
}

/// Round a boss lower than the round: 5 faces (the disc's bottom, side and top, the round and
/// the boss's top).
#[test]
fn a_round_taller_than_a_round_boss_keeps_its_foot() {
    all_fixes();
    for r in [5.5, 7.0, 10.0] {
        let b = boss();
        let before = volume(&b);
        rounded(&b, [0.0, 20.0, 15.0], r);
        let (v, want) = (volume(&b), before - turned(r, 20.0, H));
        assert!((v - want).abs() <= 1e-9 * want, "r {r}: {v} against {want}");
        assert_eq!(b.counts().unwrap()[0], 5, "r {r}: faces");
    }
}

/// A boss so thin that the ball reaches past its axis, R 3.25 and 2 high, down to a flat of
/// radius 0.25 left on its top; on a disc, and the boss on its own (5 faces and 3).
#[test]
fn a_round_on_a_thin_boss_keeps_its_foot() {
    all_fixes();
    let (big_r, h) = (3.25, 2.0);
    for r in [2.1, 2.5, 3.0, 3.25] {
        let top = || make_cylinder([0.0, 0.0, 10.0], big_r, h).unwrap();
        let on_disc = union(make_cylinder([0.0, 0.0, 0.0], 40.0, 10.0).unwrap(), top());
        for (b, faces) in [(on_disc, 5), (top(), 3)] {
            let before = volume(&b);
            rounded(&b, [0.0, big_r, 12.0], r);
            let (v, want) = (volume(&b), before - turned(r, big_r, h));
            assert!((v - want).abs() <= 1e-9 * want, "r {r}: {v} against {want}");
            assert_eq!(b.counts().unwrap()[0], faces, "r {r}: faces");
        }
    }
}

/// A round that fits the step is built as before.
#[test]
fn a_round_that_fits_its_step_is_tangent_to_both_faces() {
    all_fixes();
    for r in [2.0, 4.0, 5.0] {
        let b = step();
        let before = volume(&b);
        rounded(&b, [30.0, 30.0, 25.0], r);
        let want = before - 60.0 * (1.0 - PI / 4.0) * r * r;
        let v = volume(&b);
        assert!((v - want).abs() <= 1e-9 * want, "r {r}: {v} against {want}");
    }
}

/// Asked to roll past, as fillets saved before #30466 are, it is built as main builds it since
/// #34863: tangent to the top and to the side carried on, trimmed by the floor carried on under
/// the step, not kept at the foot. The section it takes is the keep-the-foot corner,
/// [`section`] (`r s - S(s)` with `s` = [`reach`]), and the strip `(r - s) h` between the floor's
/// plane and the top from there to the side carried on: `step_round_taken(r, h, false)` in
/// `blend_room.rs`, along the step's 60. The side is swallowed, so the body keeps its 8 faces.
#[test]
fn rolling_past_the_foot_of_a_step_builds_as_main_does() {
    all_fixes();
    let b = step();
    let before = volume(&b);
    let rolling = BlendOptions {
        edge_overflow: EdgeOverflow::RollPast,
        ..BlendOptions::default()
    };
    let r = 7.0;
    let e = edge_at(&b, [30.0, 30.0, 25.0]);
    blend_with(&b, Blend::Round, &[e], &[r], &[], Corners::Filled, rolling)
        .unwrap_or_else(|e| panic!("a round of 7 rolling past a step 5 high: {e}"));
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{report}");
    let want = before - 60.0 * (section(r, H) + (r - reach(r, H)) * H);
    let v = volume(&b);
    assert!((v - want).abs() <= 1e-9 * want, "{v} against {want}");
    assert_eq!(b.counts().unwrap()[0], 8, "faces");
}
