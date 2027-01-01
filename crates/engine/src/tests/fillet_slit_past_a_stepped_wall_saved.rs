use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-7, "{when}: {m}");
}

/// #38962: `fillet-slit-past-a-stepped-wall-0.69.1.sc`, saved by SolidCraft 0.69.1, is a bar with a
/// 1 mm round on a 24 mm top edge. Past the edge's end the front wall steps back 0.5 mm and the top
/// curves up. 0.69.1 carried the round on past the edge as a slit in the stepped-back wall: it took
/// 5.711603 mm³ of the bar's 2304.410032 mm³.
///
/// The design opens as saved, the note says the body came out differently, and Undo shows the round
/// ending square at its edge's end: 24 (1 - pi / 4) = 5.150444 mm³ taken, and two faces added to the
/// bar's nine, the round and its flat end.
#[test]
fn a_fillet_0_69_1_cut_a_slit_past_a_stepped_wall_ends_at_its_edge_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-slit-past-a-stepped-wall-0.69.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (slit, square) = (2_298.698_429_03, 2_304.410_031_93 - 24.0 * (1.0 - std::f64::consts::FRAC_PI_4));
    holds(&mut s, "shown as saved", slit, 13);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", slit, 13);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", square, 11);
}
