use super::*;

/// A plate 40 x 20 x 8 with a pin that widens downward by 4 degrees, 1 from the edge a chamfer of 2 takes
/// off. 0.79.0 went on below the old top with a straight column, 0.1 mm³ too little. By hand, with the slope
/// q of the pin's side and r its radius at the old top: the plate less the chamfer, 6400 - 80, and the cone
/// over the chamfer's plane, pi / (3 q) ((r + q)³ / (1 - q²)^1.5 - t³), t the radius of the pin's top.
#[test]
fn a_tapered_pin_beside_a_chamfer_saved_by_0_79_0_stays_as_saved_and_rebuilds_tapered() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tapered-pin-chamfer-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 6321.406360406787;
    measured(&mut s, saved, 1e-6, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(
        &mut s,
        {
            let (t, q) = (0.0804391_f64, (0.5 - 0.0804391) / 6.0);
            let r = 0.5 - 1.5 * q;
            let (tip, scale): (f64, f64) = (r + q, 1.0 - q * q);
            let over_plane = tip * tip * tip / (scale * scale.sqrt());
            6320.0 + std::f64::consts::PI / (3.0 * q) * (over_plane - t * t * t)
        },
        1e-4,
        "rebuilt",
    );
}
