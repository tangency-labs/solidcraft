//! A modelled Thread and a Shaft Spline move the shaft's face to their own size first. A fillet at
//! the shaft's foot that rests on the edge of a collar doesn't follow that move (scx PF11200): it
//! was left where it was, with nothing said (#42589 is the same fault of Offset Face).

use super::*;
use solidcraft_derive::json;
use std::f64::consts::PI;

/// The collar's radius; it is 10 high, and the shaft on it 30.
const COLLAR: f64 = 12.0;

/// A shaft of radius `shaft` on the collar, its foot rounded by `foot`.
fn shaft_on_a_collar(shaft: f64, foot: Option<f64>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": COLLAR, "height": 10, "body_name": "A"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, 10], "axis": [0, 0, 1], "radius": shaft, "height": 30, "operation": "join", "targets": ["A"]}),
    );
    if let Some(foot) = foot {
        run(&mut s, "solid.fillet", json!({"edges": [[shaft, 0, 10]], "radius": foot}));
    }
    s
}

/// An M20 thread, 10 long from the shaft's free end.
fn thread(shaft: f64) -> serde_json::Value {
    json!({"face": [shaft, 0, 30], "designation": "M20", "length": 10, "modeled": true, "from": [shaft, 0, 40]})
}

/// The ring a round of `foot` fills at the foot of a shaft of radius 10, all on the collar's top: the
/// integral of `pi (x^2 - 100)` with `x = 10 + foot - sqrt(foot^2 - (foot - z)^2)`.
fn ring(foot: f64) -> f64 {
    let c = 10.0 + foot;
    PI * foot * (c * c - c * PI * foot / 2.0 + 2.0 / 3.0 * foot * foot - 100.0)
}

/// The thread sets the shaft to 20 mm across, so what the shaft was drawn at doesn't show in the
/// volume. A round of 1.5, all on the collar's top, follows the shaft and adds its ring.
#[test]
fn a_thread_sets_the_shaft_s_size_and_a_round_on_the_collar_follows() {
    let threaded = |shaft: f64, foot: Option<f64>| {
        let mut s = shaft_on_a_collar(shaft, foot);
        run(&mut s, "solid.thread", thread(shaft));
        volume(&mut s)
    };
    let plain = threaded(10.0, None);
    assert!(plain < 144.0 * PI * 10.0 + 100.0 * PI * 30.0, "no groove: {plain}");
    for shaft in [9.7, 9.9] {
        let made = threaded(shaft, None);
        assert!(rel(made, plain) < 1e-8, "{shaft}: {made}, want {plain}");
        let (made, want) = (threaded(shaft, Some(1.5)), plain + ring(1.5));
        assert!(rel(made, want) < 1e-8, "{shaft}, a round of 1.5: {made}, want {want}");
    }
}

/// A round of 4 is wider than the collar's ledge and rests on its rim. The thread is refused, says
/// why, and the part stays as it was; so it is with a spline of the same size. A shaft that has the
/// size already isn't moved, and takes both.
#[test]
fn a_thread_and_a_spline_beside_a_round_on_the_collar_s_rim_are_refused() {
    let splined = |shaft: f64| {
        json!({"shaft_face": [shaft, 0, 30], "shaft_start": [0, 0, 40], "type": "straight", "teeth": 6, "length": 10,
            "major_diameter": 20, "minor_diameter": 17, "tooth_width": 5, "side_clearance": 0, "major_clearance": 0,
            "minor_clearance": 0})
    };
    for (command, params) in [("solid.thread", &thread as &dyn Fn(f64) -> serde_json::Value), ("shaft_spline.insert", &splined)] {
        for shaft in [9.7, 9.9] {
            run(&mut shaft_on_a_collar(shaft, None), command, params(shaft));
            let mut s = shaft_on_a_collar(shaft, Some(4.0));
            let before = volume(&mut s);
            let refused = s.execute(command, &params(shaft)).unwrap_err().to_string();
            assert!(refused.contains("is a round that can't follow this change"), "{command}, {shaft}: {refused}");
            if command == "solid.thread" {
                let size = format!("this {} mm shaft can't be set to 20 mm, the M20 thread's major diameter: ", 2.0 * shaft);
                assert!(refused.contains(&size), "{shaft}: {refused}");
            }
            assert!(rel(volume(&mut s), before) < 1e-12, "{command}, {shaft}: the part is as it was");
        }
        run(&mut shaft_on_a_collar(10.0, Some(4.0)), command, params(10.0));
    }
}

/// `thread-beside-round-on-edge-0.76.0-scx.sc`, saved by a prerelease of this port before the
/// refusal: the shaft drawn at 9.7 with the round of 4, threaded, the round left behind
/// (13601.221988802425 mm3). It opens as it was saved, with a note, and Undo shows the thread refused.
#[test]
fn a_thread_that_left_a_round_behind_is_kept_as_saved_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thread-beside-round-on-edge-0.76.0-scx.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 13_601.221_988_802_425;
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    assert!(matches!(errors.as_slice(), [one] if one.contains("can't follow this change")), "{errors:?}");
}
