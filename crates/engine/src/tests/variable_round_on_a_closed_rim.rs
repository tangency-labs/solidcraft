use super::*;
use solidcraft_derive::json;

/// #40024: a round along the whole rim of a cylinder, its radius changing from `r` to `mid` half
/// way round and back. Both are built only on the second try.
///
/// The volumes are worked out apart from the kernel: over each point of the top, the round takes
/// off the height down to the lowest of the balls that roll along the rim, integrated from the wall
/// to the balls' line of contact with the top. The same sum on a round of one radius gives Pappus's
/// volume to 13 digits.
#[test]
fn a_variable_round_along_a_whole_cylinder_rim_builds() {
    for (radius, height, r, mid, want) in [(5.24, 19.71, 0.712, 0.471, 1_697.755_2), (11.52, 30.39, 1.494, 1.239, 12_641.945_9)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": radius, "height": height, "operation": "new", "body_name": "B"}));
        run(
            &mut s,
            "solid.fillet",
            json!({
                "edges": [[radius * cad_geom::det::cos(1.1), radius * cad_geom::det::sin(1.1), height]], "body": "B", "type": "variable",
                "radius": r, "radius2": r, "start": [radius, 0, height], "mid": [[0.5, mid]],
            }),
        );
        let measured = run(&mut s, "inspect.measure", json!({}));
        let got = measured["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 2e-3, "radius {radius}: {got} not {want}");
        assert!(measured["bodies"][0]["closed"].as_bool().unwrap(), "{measured:?}");
    }
}
