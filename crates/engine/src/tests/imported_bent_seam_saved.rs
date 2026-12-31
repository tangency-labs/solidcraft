use super::*;

/// #37938: `imported-bent-seam-drilled-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported STEP file:
/// a cylinder of radius 10 and height 40 whose seam goes up to z = 5, 2 rad round, then straight up. A
/// hole of radius 3 is cut right across it at z = 20. 0.69.0 read the wall as a spline surface, and
/// took off about twice the hole: it saved 11438.6150 mm³.
///
/// The design is first shown as saved. The rebuild then says W came out differently and shows the
/// cylinder less the hole. The hole is where two cylinders cross at right angles:
/// `8 ∫₀³ √(9 - t²) √(100 - t²) dt` = 559.0512870 mm³, so `4000 pi` less that, 12007.3193273 mm³.
#[test]
fn a_hole_0_69_0_cut_twice_from_an_imported_wall_with_a_bent_seam_comes_out_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/imported-bent-seam-drilled-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let w = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && w["name"] == "W" && w["closed"] == true, "shown as saved: {m}");
    assert!(rel(w["volume_mm3"].as_f64().unwrap(), 11438.6150) < 1e-7, "shown as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("W came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let w = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && w["closed"] == true && w["faces"] == 4, "{m}");
    assert!(rel(w["volume_mm3"].as_f64().unwrap(), 4000.0 * PI - 559.051_287_0) < 1e-9, "{m}");
}
