use super::*;

/// #37043: `extend-split-side-slanted-0.76.0.sc`, saved by the 0.76.0 release CLI. The lower side of a
/// flat sheet of 20 x 10 mm is two lines in a row, split at (10, 0), and the left one is extended by
/// 3 mm. 0.76.0 moved only its outer end, so the new side ran slanted back to the split: 200 mm² and
/// a triangle of 15 mm².
///
/// The design opens as saved, the rebuild says that it came out differently, and Undo shows the
/// rebuilt one: the half moved 3 mm along its whole length, 200 + 10 * 3 = 230 mm².
#[test]
fn a_split_side_0_76_0_saved_slanted_rebuilds_moved_along_its_whole_length() {
    let measured = |s: &mut Session, want: f64, tolerance: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let found = bodies[0]["area_mm2"].as_f64().unwrap();
        assert!((found - want).abs() < tolerance, "{when}: {found}, {want}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-split-side-slanted-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 215.0;
    measured(&mut s, saved, 1e-9, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    measured(&mut s, saved, 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    measured(&mut s, 230.0, 1e-9, "rebuilt");
}
