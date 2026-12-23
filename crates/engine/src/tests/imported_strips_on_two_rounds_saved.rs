use super::*;

/// #28748: `imported-strips-on-two-rounds-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported
/// STEP file: the block of `a_block_with_a_sliver_on_each_of_two_rounds_reads_as_a_solid` in
/// `solidcore-step`, 10 x 20 x 30 mm, its profile with two corners rounded with a radius of
/// 0.01 mm. The file writes each round as a face of 85 degrees and a strip of 5 degrees, 0.87 um
/// wide, and states a tolerance of 0.01 mm. 0.69.0 couldn't read either strip and left both out,
/// so the design holds the other 8 faces as surfaces and no volume.
///
/// The design is first shown as saved. The rebuild then says block came out differently and shows
/// the solid, its import warning naming the 2 strips left out: the part is a component linked to its
/// STEP file, so its saved surfaces aren't kept in front of it.
///
/// By hand, with `r = 0.01`: the profile is the 10 x 20 rectangle less, at each round, the corner
/// outside its quarter circle, `A = 200 - 2 (r^2 - pi r^2 / 4)`, and its length is
/// `L = 2 (10 - r) + 2 (20 - r) + pi r`. Saved: both ends and the sides less the two strips,
/// `2 A + 30 L - 2 x 30 r (5 pi / 180)`. Rebuilt: `30 A`, 5999.99871 mm3.
#[test]
fn an_import_0_69_0_left_open_for_a_strip_on_each_of_two_rounds_becomes_a_solid() {
    let r = 0.01;
    let area = 200.0 - 2.0 * (r * r - PI * r * r / 4.0);
    let length = 2.0 * (10.0 - r) + 2.0 * (20.0 - r) + PI * r;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-strips-on-two-rounds-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["name"] == "block", "shown as saved: {m}");
    assert!(block["closed"] == false && block["faces"] == 8 && block["volume_mm3"].is_null(), "shown as saved: {m}");
    let saved = 2.0 * area + 30.0 * length - 2.0 * 30.0 * r * (5.0 * PI / 180.0);
    assert!(rel(block["area_mm2"].as_f64().unwrap(), saved) < 1e-9, "shown as saved: {m} against {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("block came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let warning = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect::<Vec<_>>().join(" ");
    assert!(warning.contains("2 faces narrower than") && !warning.contains("imported as surfaces"), "{warning}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let block = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && block["closed"] == true && block["faces"] == 8, "{m}");
    assert!(rel(block["volume_mm3"].as_f64().unwrap(), 30.0 * area) < 1e-9, "{m}");
    assert!((30.0 * area - 5999.99871).abs() < 1e-5, "{}", 30.0 * area);
}
