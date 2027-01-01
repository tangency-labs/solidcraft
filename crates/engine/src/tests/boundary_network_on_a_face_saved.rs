use super::*;

/// SolidCraft 0.74.0 saved `boundary-network-on-a-box-top-0.74.0.sc`: a box 40 x 40 x `h` (10), and
/// on a plane at `h` a Boundary Surface through a curve network, the square (5, 5)..(25, 25) of four
/// lines, which lies on the box's top. That build named its face from geometry, after the box's
/// top it lies on (`F1:+z`). The sheet is thickened 2 up, the slab's top edge along y = 25 rounded
/// with radius 0.5 and its bottom edge along y = 5 chamfered 0.4, both picks stored by names that
/// hold `F1:+z`. A network made now names its face `F<feature>:face:0`, by history; one saved
/// before keeps the names it was saved with (`Feature::network_face_history`), so both picks are
/// found again and the design rebuilds as it was saved: the slab is 20 x 20 x 2 = 800 less the
/// round's (1 - pi/4) r^2 L = (1 - pi/4) 0.25 x 20 and the chamfer's d^2/2 L = 0.08 x 20, along
/// edges 20 long between faces at a right angle, which share no corner.
#[test]
fn a_boundary_network_on_a_box_s_top_saved_by_0_74_0_keeps_its_names() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/boundary-network-on-a-box-top-0.74.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = 800.0 - (1.0 - PI / 4.0) * 0.25 * 20.0 - 0.08 * 20.0;
    let slab = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Slab"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let saved = slab(&mut s);
    assert!(rel(saved, want) < 1e-9, "shown as saved: {saved} vs {want}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let faces = run(&mut s, "model.faces", json!({"body": "Sheet"}));
    assert_eq!(faces["faces"][0]["name"], json!("F1:+z"), "{faces}");
    let rebuilt = slab(&mut s);
    assert!(rel(rebuilt, want) < 1e-9, "rebuilt: {rebuilt} vs {want}");
}
