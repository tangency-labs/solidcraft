//! A ball cut out of a loft from a circle to a slot, where the ball's lowest point is level with
//! the loft's base to within 0.000001 mm. With #40985 in, the first cut here removed nothing and
//! said nothing, and the second was refused; 0.73.0 builds both.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use solidcraft_math::det::DetMath as _;

use crate::Session;

/// A circle of radius `circle` on the ground, lofted to a slot `height` above it, whose two half
/// rounds of radius `round` are centred at `x = -half` and `x = half`.
struct Loft {
    circle: f64,
    height: f64,
    half: f64,
    round: f64,
}

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn volume(s: &mut Session) -> f64 {
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("A").unwrap().body);
    assert!(check.ok(), "{check:?}");
    run(s, "inspect.measure", json!({"bodies": ["A"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// The volume of the loft before and after the ball is cut out of it.
fn cut(loft: &Loft, centre: [f64; 3], radius: f64) -> (f64, f64) {
    let (x, y, tip) = (loft.half, loft.round, loft.half + loft.round);
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S0"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": loft.circle}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S1", "offset": loft.height}));
    run(&mut s, "sketch.line", json!({"points": [[-x, -y], [x, -y]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [x, -y], "through": [tip, 0], "end": [x, y]}));
    run(&mut s, "sketch.line", json!({"points": [[x, y], [-x, y]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [-x, y], "through": [-tip, 0], "end": [-x, -y]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}], "operation": "new", "body_name": "A"}));
    let whole = volume(&mut s);
    run(&mut s, "solid.sphere", json!({"center": centre, "radius": radius, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "cut"}));
    (whole, volume(&mut s))
}

/// The volume the ball and the loft share, by hand: slices across `z` and then across `x`, each the
/// length in `y` that the ball's chord and the loft's section have in common. A section at the
/// height `t` of the loft is made of straight lines from the circle to the slot, which run from
/// corner to corner and evenly in between.
fn shared(loft: &Loft, centre: [f64; 3], radius: f64) -> f64 {
    const N: usize = 400;
    let right = std::f64::consts::FRAC_PI_2;
    let corner = loft.round.det_atan2(loft.half);
    // the wall from the tip of the slot to the middle of its straight side
    let wall: Vec<[[f64; 2]; 2]> = (0..=2 * N)
        .map(|i| {
            let u = (i % N) as f64 / N as f64;
            let (angle, slot) = if i < N {
                let (sin, cos) = (u * right).det_sin_cos();
                (u * corner, [loft.half + loft.round * cos, loft.round * sin])
            } else {
                let u = if i == 2 * N { 1.0 } else { u };
                (corner + u * (right - corner), [loft.half * (1.0 - u), loft.round])
            };
            let (sin, cos) = angle.det_sin_cos();
            [[loft.circle * cos, loft.circle * sin], slot]
        })
        .collect();
    let middle = |i: usize| 2.0 * (i as f64 + 0.5) / N as f64 - 1.0;
    let mut sum = 0.0;
    for i in 0..N {
        let z = radius * middle(i);
        let t = (centre[2] + z) / loft.height;
        if !(0.0..=1.0).contains(&t) {
            continue;
        }
        let section: Vec<[f64; 2]> = wall.iter().map(|[a, b]| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]).collect();
        let disc = (radius * radius - z * z).sqrt();
        for j in 0..N {
            let x = disc * middle(j);
            let half_chord = (disc * disc - x * x).sqrt();
            let at = (centre[0] + x).abs();
            // `x` falls along the wall
            let k = section.partition_point(|p| p[0] > at);
            if k == 0 {
                continue;
            }
            let (a, b) = (section[k - 1], section[k.min(section.len() - 1)]);
            let y = if a[0] > b[0] { a[1] + (b[1] - a[1]) * (a[0] - at) / (a[0] - b[0]) } else { a[1] };
            let common = (centre[1] + half_chord).min(y) - (centre[1] - half_chord).max(-y);
            sum += common.max(0.0) * disc * 2.0 / N as f64;
        }
    }
    sum * radius * 2.0 / N as f64
}

fn removes_what_it_shares(loft: &Loft, centre: [f64; 3], radius: f64, want: f64) {
    let (whole, left) = cut(loft, centre, radius);
    let by_hand = shared(loft, centre, radius);
    // the loft's own lines run not quite evenly between the corners, which moves its wall a little
    assert!((whole - left - by_hand).abs() < 0.005 * by_hand, "{whole} - {left} for {by_hand}");
    assert!((left - want).abs() < 1e-3, "{left} for {want}");
}

#[test]
fn a_ball_over_the_straight_side_is_cut_out() {
    let loft = Loft { circle: 9.78, height: 18.75, half: 5.77, round: 3.33 };
    removes_what_it_shares(&loft, [0.0, 9.78, 5.4999999], 5.5, 3516.404);
}

#[test]
fn a_ball_on_the_slot_s_corner_is_cut_out() {
    let loft = Loft { circle: 12.19, height: 14.53, half: 9.64, round: 6.49 };
    removes_what_it_shares(&loft, [9.64, -6.49, 6.820_001], 7.71, 5189.468);
}
