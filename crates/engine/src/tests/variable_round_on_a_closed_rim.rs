use super::*;
use solidcraft_derive::json;

/// The volume and whether the one body is closed after rounding the edge at `at` of what `s` holds:
/// `r` at `start`, `mid` half way round, and `r` again.
fn rounded(s: &mut Session, at: [f64; 3], start: [f64; 3], r: f64, mid: f64) -> (f64, bool) {
    run(s, "solid.fillet", json!({"edges": [at], "body": "B", "type": "variable", "radius": r, "radius2": r, "start": start, "mid": [[0.5, mid]]}));
    let measured = run(s, "inspect.measure", json!({}));
    (measured["total"]["volume_mm3"].as_f64().unwrap(), measured["bodies"][0]["closed"].as_bool().unwrap())
}

/// #40024: a round along the whole rim of a cylinder, its radius changing from `r` to `mid` half
/// way round and back. The first two build at once by now, the other two only on the second try.
///
/// The volumes are worked out apart from the kernel: over each point of the top, the round takes
/// off the height down to the lowest of the balls that roll along the rim, integrated from the wall
/// to the balls' line of contact with the top. The same sum on a round of one radius gives Pappus's
/// volume to 13 digits.
#[test]
fn a_variable_round_along_a_whole_cylinder_rim_builds() {
    for (radius, height, r, mid, want) in [
        (5.24, 19.71, 0.712, 0.471, 1_697.755_2),
        (11.52, 30.39, 1.494, 1.239, 12_641.945_9),
        (80.0, 44.535891, 14.845297, 12.729011, 875_697.235_9),
        (150.0, 67.644912, 22.548304, 19.70121, 4_693_996.718_1),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": radius, "height": height, "operation": "new", "body_name": "B"}));
        let at = [radius * cad_geom::det::cos(1.1), radius * cad_geom::det::sin(1.1), height];
        let (got, closed) = rounded(&mut s, at, [radius, 0.0, height], r, mid);
        // 2e-7 of what is left: the measured volume's own error on the large ones
        assert!((got - want).abs() < f64::max(2e-3, 2e-7 * want), "radius {radius}: {got} not {want}");
        assert!(closed, "radius {radius}");
    }
}
