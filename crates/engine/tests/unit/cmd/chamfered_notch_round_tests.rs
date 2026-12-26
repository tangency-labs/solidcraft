//! Rounds on the top edges of a spline-sided part, between two notches whose rims are chamfered.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The volume of the one body, which is valid.
fn volume(s: &mut Session) -> f64 {
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("B").unwrap().body);
    assert!(check.ok(), "{check:?}");
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1);
    m["total"]["volume_mm3"].as_f64().unwrap()
}

/// Both top edges between the notches are rounded, as in 0.72.0. The intersections of the round
/// with the chamfers start on the side of a surface; a trace that ran on along that side
/// (tangency-labs/solidcraft#38076) had the round refused.
///
/// What the round takes off, worked out apart from the kernel: at a height `z` below the top it
/// reaches `w(z) = r - sqrt(r^2 - (r - z)^2)` into the part. The curve at the depth `d` inside the
/// outline has the length element `(1 - k d) ds`, with `k` the outline's curvature and `s` its
/// length. A notch of radius 2.6 with a chamfer of 0.9 has taken all within
/// `2.6 + max(0, 0.9 - z)` of its axis already. The integral of `(1 - k d)` over `0 < z < r`,
/// `0 < d < w(z)` and the `s` outside both notches is 71.2662, with the outline the closed cubic
/// spline through the points, its parameter the length of the chords.
#[test]
fn both_sides_between_two_chamfered_notches_are_rounded() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let outline = json!([[-8.4, -20.1], [8.7, -17.2], [17.7, -4.2], [16.8, 12.9], [0.4, 21.4], [-13.8, 11.8], [-22.4, -4.2]]);
    run(&mut s, "sketch.spline.fit_point", json!({"points": outline, "periodic": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 18, "operation": "new", "body_name": "B"}));
    for (x, y) in [(-8.4, -20.1), (17.7, -4.2)] {
        let notch = json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": 2.6, "height": 20, "operation": "cut", "targets": ["B"]});
        run(&mut s, "solid.cylinder", notch);
    }
    let rims = json!([[-7.397458189626236, -17.70106066803421, 18], [15.170244523958624, -3.5997190395834027, 18]]);
    run(&mut s, "solid.chamfer", json!({"edges": rims, "distance": 0.9}));
    let sharp = volume(&mut s);
    let sides = json!([[8.7, -17.2, 18], [-22.4, -4.2, 18]]);
    run(&mut s, "solid.fillet", json!({"edges": sides, "radius": 1.7, "tangent_chain": false}));
    let taken = sharp - volume(&mut s);
    assert!((taken - 71.2662).abs() < 0.002, "the round takes off {taken}");
}
