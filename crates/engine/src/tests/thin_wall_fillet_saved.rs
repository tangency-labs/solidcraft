use super::*;

/// A wall that leans 2 over the floor, 3.5 high, ends in a wedge of about 8 degrees, and has a fillet of
/// 3 at its foot, too large for it (#41855). 0.78.0 cut the fillet off square past the wall's top. The
/// ball rests on the top edge: its centre is 2 + sqrt(9 - 0.25) from the foot, and what it adds over
/// the 20 long wall is the outline foot, floor contact, centre, top edge, less the ball's sector.
#[test]
fn a_fillet_past_a_thin_walls_top_saved_by_0_78_0_opens_as_saved() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["volume_mm3"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin_wall_fillet_0_78_0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 12230.271872109712;
    measured(&mut s, saved, 1e-6, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 12215.701596409426, 1e-4, "rebuilt");
}
