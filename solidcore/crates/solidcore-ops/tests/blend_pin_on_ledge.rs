//! Blends wider than the ledge beside their edge, a step rising behind it: what stands on the ledge
//! keeps its material and stays joined (tangency-labs/solidcraft#46313), and a blend that fits the
//! ledge builds round a pin on it as it does without the step (tangency-labs/solidcraft#46323).
#![allow(clippy::unwrap_used, clippy::panic)] // test helpers

mod common;

use common::*;
use solidcore::math::det;
use solidcore_ops::boolean::boolean;
use solidcore_ops::*;

const PIN_AT: f64 = 3.5;
const PIN: f64 = 1.5;
const LEDGE: f64 = 6.0;

/// A plate 20 x 20 x 10, a step 10 high on it from x = `at`, and a pin of radius 1.5 on the ledge.
fn ledge_with_pin(at: f64) -> Body {
    let join = |a, b| boolean(a, b, BooleanOp::Union).unwrap().unwrap();
    let plate = make_box([0.0; 3], [20.0, 20.0, 10.0]).unwrap();
    let step = make_box([at, 0.0, 10.0], [20.0 - at, 20.0, 10.0]).unwrap();
    let pin = make_cylinder([PIN_AT, 10.0, 10.0], PIN, 10.0).unwrap();
    join(join(plate, step), pin)
}

/// What a cut `depth` deep at each x takes off the ledge, all but what is under the pin.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn taken(ledge: f64, depth: impl Fn(f64) -> f64) -> f64 {
    let n = 200_000;
    let over = |to: f64, at: &dyn Fn(f64) -> f64| {
        let h = to / f64::from(n);
        (0..n).map(|i| at((f64::from(i) + 0.5) * h)).sum::<f64>() * h
    };
    let strip = over(ledge, &|x| 20.0 * depth(x));
    // the pin's chords, by the angle about its axis
    strip
        - over(std::f64::consts::PI, &|t| {
            let s = PIN * det::sin(t);
            depth(PIN_AT - PIN * det::cos(t)) * 2.0 * s * s
        })
}

#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_pin_on_the_ledge_stays_on_the_part() {
    all_fixes();
    for size in [6.5, 7.0, 8.0, 9.0] {
        // the round's depth under the ledge: its arc's lowest point `low` down
        let round =
            |low: f64| move |x: f64| low - (size * size - (size - x) * (size - x)).max(0.0).sqrt();
        let kept = (size * size - (size - LEDGE) * (size - LEDGE)).sqrt();
        for (kind, overflow, want) in [
            (
                Blend::Round,
                EdgeOverflow::KeepEdges,
                taken(LEDGE, round(kept)),
            ),
            (
                Blend::Round,
                EdgeOverflow::RollPast,
                taken(LEDGE, round(size)),
            ),
            (
                Blend::Chamfer,
                EdgeOverflow::KeepEdges,
                taken(LEDGE, |x| size * (1.0 - x / LEDGE)),
            ),
        ] {
            let what = format!("{kind:?} {size}, {overflow:?}");
            let part = ledge_with_pin(LEDGE);
            let before = volume(&part);
            let edge = edge_at(&part, [0.0, 3.0, 10.0]);
            let options = BlendOptions {
                edge_overflow: overflow,
                ..BlendOptions::default()
            };
            blend_with(&part, kind, &[edge], &[size], &[], Corners::Filled, options)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_eq!(part.solid_count().unwrap(), 1, "{what}");
            let off = before - volume(&part);
            assert!((off - want).abs() < 1e-4, "{what}: {off}, not {want}");
        }
    }
}

/// Sizes that fit the ledge and reach into the pin: refused once, for the foot of the step behind
/// it, which ends on the plate's sides.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_step_behind_the_pin_does_not_stop_the_blend() {
    all_fixes();
    for (at, size) in [(12.0, 3.0), (6.0, 2.5), (6.0, 3.0), (6.0, 5.5), (12.0, 7.0)] {
        for kind in [Blend::Round, Blend::Chamfer] {
            let what = format!("{kind:?} {size}, a step from {at}");
            let part = ledge_with_pin(at);
            let before = volume(&part);
            let edge = edge_at(&part, [0.0, 3.0, 10.0]);
            blend(&part, kind, &[edge], &[size], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert_eq!(part.solid_count().unwrap(), 1, "{what}");
            let off = before - volume(&part);
            let depth = |x: f64| match kind {
                Blend::Chamfer => (size - x).max(0.0),
                _ if x < size => size - (size * size - (size - x) * (size - x)).sqrt(),
                _ => 0.0,
            };
            let want = taken(at, depth);
            assert!((off - want).abs() < 1e-3, "{what}: {off}, not {want}");
        }
    }
}
