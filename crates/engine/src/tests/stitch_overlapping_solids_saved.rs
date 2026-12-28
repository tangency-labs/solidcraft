use super::*;

/// Each body's name, volume and number of shells, by name.
fn bodies(s: &mut Session) -> Vec<(String, f64, u64)> {
    let m = run(s, "inspect.measure", json!({}));
    let mut all: Vec<_> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap(), b["kernel"]["shells"].as_u64().unwrap()))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// #38986: `stitch-overlapping-solids-0.70.0.sc`, saved by SolidCraft 0.70.0, is a 30 x 20 x 10 block and
/// a 30 x 10 x 6 bar that sticks out of it by 20, sewn by Stitch (Sew). 0.70.0 made one body of both
/// skins, 6000 + 1800 = 7800 mm³, the 10 x 10 x 6 they share counted twice.
///
/// Stitch refuses solids that overlap now. The design still opens as saved: the note says Block came out
/// differently, the saved body is kept, and Bar, which the Stitch had used up, stays out. Undo shows
/// the two solids apart, with the refusal on the Stitch.
#[test]
fn a_stitch_of_overlapping_solids_saved_by_0_70_0_keeps_its_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-overlapping-solids-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session, when: &str| {
        let got = bodies(s);
        assert!(got.len() == 1 && got[0].0 == "Block" && got[0].2 == 2 && rel(got[0].1, 7800.0) < 1e-9, "{when}: {got:?}");
    };
    as_saved(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Bar is left out"), "{said}");
    as_saved(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let refused = s.model.results.iter().find(|r| r.name == "Sew").and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(refused.contains("`Block` and `Bar` are solids that overlap"), "{refused}");
    let got = bodies(&mut s);
    assert!(got.len() == 2 && got[0].0 == "Bar" && rel(got[0].1, 1800.0) < 1e-9 && rel(got[1].1, 6000.0) < 1e-9, "rebuilt: {got:?}");
}

/// `stitch-crossing-shells-0.75.0.sc`, saved by the 0.75.0 release CLI: a 30 x 20 x 10 block and a
/// 30 x 10 x 6 bar that sticks out of it by 20, both taken apart into faces and sewn by Stitch (Sew)
/// into `Sewn`. In the order they are picked 0.75.0 took the block for a void of the bar and sewed
/// them without a word.
///
/// The design opens as saved and stays so when it is checked: one body of 12 faces in 2 shells. Built
/// from the design alone, the Stitch refuses, and the 12 faces are there.
#[test]
fn a_stitch_of_crossing_shells_saved_by_0_75_0_keeps_its_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-crossing-shells-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let alone = s.doc.to_json();
    let as_saved = |s: &Session, when: &str| {
        let state = s.world_state().unwrap();
        let got: Vec<_> = state.bodies.iter().map(|b| (b.name.as_str(), b.body.face_count(), b.body.shell_count())).collect();
        assert_eq!(got, [("Sewn", 12, 2)], "{when}");
    };
    as_saved(&s, "opened");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("shown as rebuilt"), "{said}");
    as_saved(&s, "checked");
    let cold = Session::new(solidcraft_doc::Document::from_json(&alone).unwrap());
    let refused = cold.model.results.iter().find(|r| r.name == "Sew").and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(refused.contains("the surfaces close into solids that overlap"), "{refused}");
    assert_eq!(cold.model.state().bodies.len(), 12);
}
