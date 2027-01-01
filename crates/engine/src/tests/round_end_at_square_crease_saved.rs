use super::*;

/// The only body's name, volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "B" && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
}

/// #36015: `round-end-at-square-crease-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 40 x 20 x 10
/// block with a 5 high triangular rib whose corner touches the top edge halfway, all turned 61
/// degrees by the parameter `turn`, and a radius 2 fillet on the half of that edge beside the rib.
/// The round ends at a square crease. Turned by 61 degrees, the crease's off-plane part rounded past
/// 1, its angle was not a number, and 0.69.0 refused the round it builds at 0 and at 62 degrees.
///
/// The design opens as saved, without the round (8000 + 5 * 93 = 8465 mm³), and says it came out
/// differently; Undo takes the round, of the volume 0.69.0 gives the part that isn't turned.
#[test]
fn a_round_ending_at_a_square_crease_that_0_69_0_refused_when_turned_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-end-at-square-crease-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", 8465.0, 10);
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "B");
    holds(&mut s, "Undo: as saved", 8465.0, 10);
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 8448.151420871367, 11);
}

/// #39124: `inside-round-two-end-faces-0.71.0.sc`, saved by SolidCraft 0.71.0, is the part of
/// `a_round_on_an_inside_edge_that_ended_on_one_face_ends_on_both`: a radius 1.418 fillet on an
/// inside edge, one end of which 0.71.0 put on one face continued, 0.003028 mm³ short. It opens and
/// stays as it was saved, and says that it came out differently; Undo shows it rebuilt.
#[test]
fn an_inside_round_0_71_0_ended_on_one_face_opens_as_saved_and_rebuilds_on_both() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/inside-round-two-end-faces-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let measured = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!((saved - 69_372.241_409).abs() < 1e-5, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    let kept = measured(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = measured(&mut s);
    assert!((rebuilt - saved - 0.003_028).abs() < 1e-5, "rebuilt: {rebuilt}");
}

/// #39124: `reduced-inside-round-0.73.0.sc`, saved by SolidCraft 0.73.0, is the part of
/// `a_reduced_round_on_an_inside_edge_that_builds_as_asked_is_not_reduced`: radius 2 with
/// `fit: "reduce"`, which 0.73.0 reduced to 0.008 and then left the block as it was, with no round.
/// It opens and stays as it was saved, and says that it came out differently. A saved design keeps
/// the size its round was reduced to, so Undo shows the block with a round of 0.008, which adds
/// 0.000017 mm³.
#[test]
fn an_inside_round_0_73_0_reduced_to_nothing_opens_as_saved_and_keeps_its_reduced_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/reduced-inside-round-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let measured = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!((saved - 44_140.0).abs() < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    let kept = measured(&mut s);
    assert!((kept - saved).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = measured(&mut s);
    assert!((rebuilt - saved - 0.000_017).abs() < 2e-6, "rebuilt: {rebuilt}");
}
