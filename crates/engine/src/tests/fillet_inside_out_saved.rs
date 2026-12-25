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

/// #39115: a 40 x 30 x 20 block with a line across its top and one down its side, both at y = 15, so
/// the edge between them is in two pieces, and a radius on that edge. The two pieces have one round,
/// which was refused as two that run into each other. By hand: 24000 less 30 (1 - π/4) r².
#[test]
fn an_edge_split_on_both_sides_is_rounded_as_one() {
    let with_lines = |side: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20, "operation": "new", "body_name": "Block"}));
        for (face, y) in [([20, 5, 20], 15.0), ([40, 5, 10], side)] {
            run(&mut s, "solid.split_face", json!({"faces": [face], "body": "Block", "plane": {"origin": [0, y, 0], "normal": [0, 1, 0]}}));
        }
        s
    };
    for (side, radius) in [(15.0, 1.0), (15.0, 8.0), (10.0, 1.0)] {
        let mut s = with_lines(side);
        run(&mut s, "solid.fillet", json!({"edges": [[40, 5, 20]], "radius": radius}));
        let want = 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius;
        assert!(rel(volume(&mut s), want) < 1e-9, "line at {side}, radius {radius}: {} vs {want}", volume(&mut s));
    }
}

/// `fillet-edge-split-both-sides-0.70.0.sc` and `-0.71.0.sc`, saved by those versions of SolidCraft:
/// the block above at radius 1. Each opens and is built again with nothing to say.
#[test]
fn an_edge_split_on_both_sides_that_0_70_0_and_0_71_0_rounded_opens_as_saved() {
    let want = 24000.0 - 30.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    for file in ["fillet-edge-split-both-sides-0.70.0.sc", "fillet-edge-split-both-sides-0.71.0.sc"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && !said.contains("can't be rebuilt"), "{file}: {said}");
        assert_eq!(refusal(&s, "Rounds"), None, "{file}");
        assert!(rel(volume(&mut s), want) < 1e-9, "{file}: {} vs {want}", volume(&mut s));
    }
}
