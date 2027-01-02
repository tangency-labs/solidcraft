use super::*;

/// `split-face-past-a-sharp-corner-0.70.0.sc`, saved by SolidCraft 0.70.0, is a plate 100 x 100 x 10
/// (Plate) with its top split by the triangle (75, 60), (25, 40), (60, 40) and the piece outside it
/// raised by 2 (Raise). The triangle is 35 * 20 / 2 = 350 mm², so the raised piece is 9650 and the plate
/// 100000 + 2 * 9650 = 119300 mm³. Were the triangle raised it would be 100700.
///
/// Raise finds its piece by the name Split gave it, and most of that piece lies past the triangle's
/// sharp corners. The design opens and rebuilds with the same piece raised, and so does an edit before
/// the split: a plate 20 thick is 200000 + 19300.
#[test]
fn a_split_face_saved_by_0_70_0_keeps_its_next_step_on_the_same_piece() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-face-past-a-sharp-corner-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, volume: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        assert!((bodies[0]["volume_mm3"].as_f64().unwrap() - volume).abs() < 1e-3, "{when}, not {volume}: {m}");
    };
    holds(&mut s, "shown as saved", 119_300.0);
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    holds(&mut s, "rebuilt", 119_300.0);
    let plate = json!({"sketch": "F", "distance": "20", "operation": "new_body"});
    run(&mut s, "timeline.redefine", json!({"feature": "Plate", "command": "solid.extrude", "params": plate}));
    holds(&mut s, "edited", 219_300.0);
}
