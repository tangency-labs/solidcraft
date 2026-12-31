use super::*;

/// #36157: `imported-band-rims-wind-alike-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported STEP file:
/// a cylinder of radius 3 and height 2 whose side is one closed spline surface, with both of its rims
/// written in the same direction. 0.69.0 couldn't read that side and left it out, so the design holds
/// only the two discs, `2 * 9 pi` of area and no volume.
///
/// The design is first shown as saved. The rebuild then says tube came out differently and shows the
/// solid, `9 pi * 2` with 3 faces: the part is a component linked to its STEP file, so its saved
/// discs aren't kept in front of it.
#[test]
fn an_import_0_69_0_left_open_for_its_rims_direction_becomes_a_solid() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-band-rims-wind-alike-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let tube = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && tube["name"] == "tube", "shown as saved: {m}");
    assert!(tube["closed"] == false && tube["faces"] == 2 && tube["volume_mm3"].is_null(), "shown as saved: {m}");
    assert!(rel(tube["area_mm2"].as_f64().unwrap(), 2.0 * 9.0 * PI) < 1e-6, "shown as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("tube came out differently") && said.contains("it is shown as rebuilt, not kept as saved"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let tube = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && tube["closed"] == true && tube["faces"] == 3, "{m}");
    assert!(rel(tube["volume_mm3"].as_f64().unwrap(), 9.0 * PI * 2.0) < 1e-9, "{m}");
}
