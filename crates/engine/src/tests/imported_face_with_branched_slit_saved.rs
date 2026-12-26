use super::*;

/// The one body P is as 0.69.0 read it: the block without its top, `20 * 20 + 4 * 20 * 10` of area in
/// 5 faces, and no volume.
#[track_caller]
fn has_no_top(s: &mut Session, when: &str) {
    let m = run(s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "P", "{when}: {m}");
    assert!(block["closed"] == false && block["faces"] == 5 && block["volume_mm3"].is_null(), "{when}: {m}");
    assert!(rel(block["area_mm2"].as_f64().unwrap(), 1200.0) < 1e-9, "{when}: {m}");
}

/// #37222: `imported-face-with-branched-slit-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported
/// STEP file: a 20 x 20 x 10 block whose top has one more bound, three lines that meet in a point, each
/// walked out and back. 0.69.0 couldn't read that bound and left the top out.
///
/// The design opens as saved, the note says P came out differently, and Undo shows the block,
/// `20 * 20 * 10` with 6 faces: the bound has no area, so it takes nothing from the top.
#[test]
fn an_import_0_69_0_left_open_for_a_branched_slit_becomes_a_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-face-with-branched-slit-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    has_no_top(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("5 faces saved, 6 rebuilt"), "{said}");
    has_no_top(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["closed"] == true && block["faces"] == 6, "{m}");
    assert!(rel(block["volume_mm3"].as_f64().unwrap(), 4000.0) < 1e-9, "{m}");
}
