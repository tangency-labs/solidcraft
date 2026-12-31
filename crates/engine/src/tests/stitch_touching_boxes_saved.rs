use super::*;

/// #45199: `stitch-box-with-two-boxes-on-top-0.76.0.sc`, saved by SolidCraft 0.76.0, is a box
/// 100 x 46.41 x 44.21 with two boxes 25 and 30 long, 20.89 x 36.28, standing on its top flush with
/// its front, all three unstitched and their 18 faces stitched into `part`. 0.76.0 sewed the lower
/// box inside out: the part's volume came out negative, and the part could not be measured.
///
/// The design is first shown as saved, still not measurable, and is rebuilt. A saved body that
/// cannot be measured is not said to differ, so the rebuild is taken with nothing said. Rebuilt,
/// the part is the three boxes that touch: their volumes added, 100 x 46.41 x 44.21 plus
/// (25 + 30) x 20.89 x 36.28, 246862.516 mm³.
#[test]
fn three_touching_boxes_stitched_inside_out_by_0_76_0_are_rebuilt_whole() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-box-with-two-boxes-on-top-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = run(&mut s, "inspect.measure", json!({}));
    assert!(saved["unmeasured_bodies"][0]["body"] == "part", "shown as saved: {saved}");
    assert!(s.rechecking(), "the saved body is compared with a rebuild");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "a body that cannot be measured is not said to differ: {said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "part" && bodies[0]["closed"] == true, "{m}");
    let volume = bodies[0]["volume_mm3"].as_f64().unwrap();
    let want = 100.0 * 46.41 * 44.21 + (25.0 + 30.0) * 20.89 * 36.28;
    assert!(rel(volume, want) < 1e-9, "rebuilt: {volume} against {want}");
}
