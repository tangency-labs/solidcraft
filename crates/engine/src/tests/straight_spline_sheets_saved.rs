use super::*;

/// SolidCraft 0.75.0 saved `straight-spline-sheets-0.75.0.sc`: two fit splines through three points
/// on a line, (0, 0) (10, 0) (20, 0) and (40, 0) (50, 0) (60, 0), each the straight segment between
/// its ends, extruded 10 as surfaces. The first lies on the +y face of a block 20 x 4 x 10, the
/// second on no body. That build named a wall swept from a spline from geometry: the first after
/// the block's face (`F1:+y`), the second by its place (`F4:face:0`). Each sheet is thickened 4 to
/// +y as a new body, a slab 20 x 4 x 10. On each slab the top edge along y = 4 is rounded with
/// radius 0.5, the bottom edge along y = 0 chamfered 0.4, and the end face at x = 20 (60) offset
/// 1, all picks stored by names that hold the sheet's.
///
/// A Surface Extrude made now names such a wall after its spline (`F<feature>:side:<curve>`); one
/// saved before keeps the names it was saved with (`Feature::free_form_side_history`), so every
/// pick is found again and the design rebuilds as it was saved. Each slab is its cross-section,
/// 4 x 10 less the round's (1 - pi/4) r^2 and the chamfer's d^2/2 (the two edges share no face),
/// times its length 20 + 1.
#[test]
fn spline_sheets_saved_by_0_75_0_keep_their_names_and_picks() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/straight-spline-sheets-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let want = (40.0 - (1.0 - PI / 4.0) * 0.25 - 0.4 * 0.4 / 2.0) * 21.0;
    let slabs = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["SlabOn", "SlabAlone"]}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect::<Vec<_>>()
    };
    for volume in slabs(&mut s) {
        assert!(rel(volume, want) < 1e-9, "shown as saved: {volume} vs {want}");
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    for (body, name) in [("OnBlock", "F1:+y"), ("Alone", "F4:face:0"), ("SlabOn", "F1:+y"), ("SlabAlone", "F4:face:0")] {
        let faces = run(&mut s, "model.faces", json!({"body": body}));
        let names: Vec<&str> = faces["faces"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str()).collect();
        assert!(names.contains(&name), "{body}: {faces}");
    }
    let rebuilt = slabs(&mut s);
    assert_eq!(rebuilt.len(), 2);
    for volume in rebuilt {
        assert!(rel(volume, want) < 1e-9, "rebuilt: {volume} vs {want}");
    }
}
