use super::*;

/// A pin of radius 5, 10 high, with a pocket from its top down to z = 5, drafted about its foot so
/// that 1e-11 of its top radius is left: nothing, so it closes to its tip. The pocket is wider than the
/// 2.5 the cone's radius is at its floor, so its wall lies wholly in what the draft takes off, and
/// is no wall the draft lost. The frustum below the floor is left, of the volume
/// `π 5 (5² + 5 2.5 + 2.5²) / 3`, with its side, its foot and the floor.
#[test]
fn a_pocket_a_draft_to_a_point_takes_off_is_no_lost_wall() {
    for wide in [3.0, 3.5, 4.5] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": 10, "axis": [0, 0, 1], "operation": "new", "body_name": "P"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 5], "radius": wide, "height": 6, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}),
        );
        let angle = ((5.0 - 1e-11) / 10.0_f64).det_atan().to_degrees();
        run(
            &mut s,
            "solid.draft",
            json!({"body": "P", "faces": [[0, -5, 2]], "neutral": {"origin": [0, 0, 0], "normal": [0, 0, 1]}, "angle": format!("{angle} deg")}),
        );
        let want = PI * 5.0 * (25.0 + 12.5 + 6.25) / 3.0;
        let m = run(&mut s, "inspect.measure", json!({}));
        let (got, faces) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64());
        assert!(rel(got, want) < 1e-9 && faces == Some(3), "{wide}: {got} against {want}, {faces:?} faces");
    }
}
