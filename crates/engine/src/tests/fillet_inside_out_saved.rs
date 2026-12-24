use super::*;

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #33882: `fillet-inside-out-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 40 x 30 x 20 block with a
/// fillet of radius 50 (Rounds) on two upright edges that share no face, (40, 0) and (0, 30). 0.69.0
/// made it without a word, and the body it saved is turned inside out: it has no positive volume, so
/// it can't be measured.
///
/// The design opens as saved, the note says Block came out differently, and Undo shows the plain block,
/// `40 * 30 * 20` with 6 faces, and the fillet refused as too large.
#[test]
fn a_fillet_0_69_0_turned_inside_out_is_refused_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-inside-out-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let inside_out = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let why = m["bodies"][0]["error"].as_str().unwrap_or_default();
        assert!(m["bodies"][0]["name"] == "Block" && why.contains("nonpositive mass or volume"), "{when}: {m}");
    };
    inside_out(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    inside_out(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let why = refusal(&s, "Rounds").unwrap_or_default();
    assert!(why.contains("the rounds are too large for the body: they would turn it inside out"), "{why}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "Block" && block["faces"] == 6, "{m}");
    assert!(rel(block["volume_mm3"].as_f64().unwrap(), 40.0 * 30.0 * 20.0) < 1e-12, "{m}");
}

/// #36665: `fillet-rounds-run-together-0.69.0.sc`, saved by SolidCraft 0.69.0, is the same block and
/// edges at radius 58. Past (55 + √525) / 2 = 38.956 the two rounds run into each other, and 0.69.0
/// saved a body of 1576.71 mm³ that is not what they leave.
///
/// The design opens as saved, the note says Block came out differently, and Undo shows the plain
/// block and the fillet refused as too large.
#[test]
fn a_fillet_0_69_0_ran_through_itself_is_refused_when_its_design_is_opened() {
    let saved_volume = 1576.7138665500725;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-rounds-run-together-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6, "shown as 0.69.0 saved it at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!((volume(&mut s) - saved_volume).abs() < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let why = refusal(&s, "Rounds").unwrap_or_default();
    assert!(why.contains("they would run into each other"), "{why}");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 20.0) < 1e-12, "{}", volume(&mut s));
}
