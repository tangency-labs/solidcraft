//! Fillet fitting around a boss in the requested radius's band.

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

/// A round of 3 along the step's foot keeps the boss. With either fit choice the requested
/// radius builds: `40 (1 - pi/4) 3^2` added, less its overlap with the pin. At distance
/// `d = 2 - 0.5 cos(a)` the round is `3 - sqrt(9 - (3-d)^2)` high; the disc's chord times
/// dd is `0.5 sin(a)^2 da`. The pin is 2 high, above the round over its entire footprint.
#[test]
fn a_round_keeps_a_boss_at_the_requested_radius_with_either_fit() {
    let steps = 20_000;
    let step = PI / f64::from(steps);
    let overlap: f64 = (0..steps)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let u = 1.0 + 0.5 * a.det_cos();
            0.5 * a.det_sin() * a.det_sin() * (3.0 - (9.0 - u * u).sqrt()) * step
        })
        .sum();
    let want = 28_000.0 + PI / 2.0 + 40.0 * (1.0 - PI / 4.0) * 9.0 - overlap;
    for fit in ["exact", "reduce"] {
        let mut s = step_and_boss();
        let plain = volume(&mut s);
        assert!((plain - 28_000.0 - PI / 2.0).abs() < 1e-6, "{plain}");
        run(&mut s, "solid.fillet", json!({"edges": [[5, 10, 20]], "radius": 3, "fit": fit}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-5, "{fit}: {got} against {want}");
    }
}
