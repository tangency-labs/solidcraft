use super::*;
use solidcraft_derive::json;

/// #39082: a quarter ring, its outer bottom edge rounded, hollowed out through one end, and a chamfer
/// on the inside edge of that end. 0.70.0 to 0.72.0 build it with this volume; since #37430 it is
/// built on the second try only.
#[test]
fn a_chamfer_on_the_open_end_of_a_shelled_ring_builds() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 0], "p1": [200, 150]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"angle": "90 deg", "axis": "Z"}));
    let half = 200.0 * std::f64::consts::FRAC_1_SQRT_2;
    run(&mut s, "solid.fillet", json!({"edges": [[half, half, -150]], "radius": 20}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 112.5, -75]], "thickness": 10}));
    // the middle of the round between the inner wall and floor, radius 20 - 10
    let inset = 10.0 + 10.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 200.0 - inset, inset - 150.0]], "distance": 20}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let got = measured["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - 1_218_852.32).abs() < 1e-1, "{got}");
    assert!(measured["bodies"][0]["closed"].as_bool().unwrap(), "{measured:?}");
}
