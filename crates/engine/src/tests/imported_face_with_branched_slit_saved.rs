use super::*;

/// #37222: `imported-face-with-branched-slit-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported
/// STEP file: a 20 x 20 x 10 block whose top has one more bound, three lines that meet in a point, each
/// walked out and back. 0.69.0 couldn't read that bound and left the top out, so the design holds the
/// other five faces, `20 * 20 + 4 * 20 * 10` of area and no volume.
///
/// The design is first shown as saved. The rebuild then says P came out differently and shows the
/// block, `20 * 20 * 10` with 6 faces: the bound has no area, so it takes nothing from the top. The part
/// is a component linked to its STEP file, so its saved faces aren't kept in front of it.
#[test]
fn an_import_0_69_0_left_open_for_a_branched_slit_becomes_a_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-face-with-branched-slit-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "P", "shown as saved: {m}");
    assert!(block["closed"] == false && block["faces"] == 5 && block["volume_mm3"].is_null(), "shown as saved: {m}");
    assert!(rel(block["area_mm2"].as_f64().unwrap(), 1200.0) < 1e-9, "shown as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["closed"] == true && block["faces"] == 6, "{m}");
    assert!(rel(block["volume_mm3"].as_f64().unwrap(), 4000.0) < 1e-9, "{m}");
}
