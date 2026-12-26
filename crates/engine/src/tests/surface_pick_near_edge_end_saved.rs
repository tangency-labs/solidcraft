//! A design saved with a surface pick near the end of an edge, which 0.70.0 gave to the edge sharing
//! that corner, opens as saved and says what came out differently (#37541).
use super::*;

/// `surface-extend-pick-near-edge-end-0.70.0.sc`, saved by SolidCraft 0.70.0: a flat sheet 20 wide along x and 40
/// high along z, extended by 5 at (20, 0, 0.5), a point on its side edge at x = 20, half a millimetre above the
/// bottom corner. 0.70.0 took the bottom edge: 20 × 45 = 900 mm². The point's own edge is the side: 25 × 40 =
/// 1000 mm².
#[test]
fn a_pick_near_an_edge_end_saved_by_0_70_0_opens_as_saved() {
    let area = |s: &mut Session| -> f64 {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "A").unwrap();
        body["area_mm2"].as_f64().unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-pick-near-edge-end-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let got = area(&mut s);
    assert!(rel(got, 900.0) < 1e-9, "shown as saved: {got}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let got = area(&mut s);
    assert!(rel(got, 900.0) < 1e-9, "kept as saved: {got}");

    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let got = area(&mut s);
    assert!(rel(got, 1000.0) < 1e-9, "rebuilt: {got}");
}
