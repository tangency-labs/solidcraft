//! Fillet with "reduce" where the radius asked for fails without being refused as too large.

use super::*;
use solidcraft_derive::json;

/// A 40 x 30 x 20 block with a 40 x 10 x 10 step on it and a boss of radius 0.5 and height 2 beside
/// the step's foot, its far side 2.5 from the foot; 28000 plus the boss's `pi / 2`.
fn step_and_boss() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 40, "width": 10, "height": 10, "operation": "join", "targets": ["A"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [20, 12, 20], "axis": [0, 0, 1], "radius": 0.5, "height": 2, "operation": "join", "targets": ["A"]}),
    );
    s
}

/// A round of 3 along the step's foot would swallow the boss, which fails the round but is no refusal
/// as too large. With "reduce" it was refused all the same; it is now the largest that
/// the boss still stands out of, just under 2.5. A round of `r` along the foot adds
/// `(1 - pi / 4) r^2 * 40`, less the sliver of it (under 0.1) inside the boss.
///
/// Test change (r45, behaviour decision 170): what stands out of a round stays standing. At `d` from the foot the
/// round of 3 is `3 - sqrt(9 - (3 - d)^2)` high, 0.41 at most over the boss, which is 2 high. So the
/// round builds at 3, asked for with "reduce" or not, and adds its own volume less what lies inside the boss.
#[test]
fn a_round_that_would_swallow_a_boss_is_reduced() {
    // The boss's middle is 2 from the foot; at the angle `t` from it a chord of the boss is `cos t` long.
    let steps = 20_000;
    let step = PI / f64::from(steps);
    let inside: f64 = (0..steps)
        .map(|i| {
            let (sin, cos) = solidcraft_math::det::DetMath::det_sin_cos((f64::from(i) + 0.5) * step - PI / 2.0);
            let far = 1.0 - 0.5 * sin;
            cos * (3.0 - (9.0 - far * far).sqrt()) * 0.5 * cos * step
        })
        .sum();
    for fit in ["exact", "reduce"] {
        let mut s = step_and_boss();
        let plain = volume(&mut s);
        assert!((plain - 28_000.0 - PI / 2.0).abs() < 1e-6, "{plain}");
        run(&mut s, "solid.fillet", json!({"edges": [[5, 10, 20]], "radius": 3, "fit": fit}));
        let (got, want) = (volume(&mut s), plain + (1.0 - PI / 4.0) * 360.0 - inside);
        assert!((got - want).abs() < 1e-6, "{fit}: {got} against {want}");
    }
}
