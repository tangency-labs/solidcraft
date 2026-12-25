use super::*;
use solidcraft_derive::json;

/// #40024: a post of radius 10 with a boss of radius 5.8 on its side, the boss's foot rounded by 4
/// and both rims of the post rounded, hollowed through the boss's end. 0.70.0 and 0.71.0 build
/// both sizes with these volumes; after #35734 a curve of the shell bent too sharply for the
/// body's check, and both were refused.
#[test]
fn a_post_with_a_side_boss_and_rounded_rims_is_shelled() {
    for (rim, wall, want) in [(1.7, 1.0, 1901.648), (3.3, 1.5, 2619.999)] {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 10, "height": 20, "operation": "new", "body_name": "A"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 10], "axis": [0, -1, 0], "radius": 5.8, "height": 20, "operation": "join", "targets": ["A"]}),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[0, -10, 15.8]], "radius": 4}));
        run(&mut s, "solid.fillet", json!({"edges": [[-8, 6, 20], [-8, 6, 0]], "radius": rim}));
        run(&mut s, "solid.shell", json!({"faces": [[0, -20, 10]], "thickness": wall}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let got = measured["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-3, "rims {rim}, wall {wall}: {got} not {want}");
        assert!(measured["bodies"][0]["closed"].as_bool().unwrap(), "{measured:?}");
    }
}
