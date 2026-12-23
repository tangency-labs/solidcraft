//! A Stitch refused at a trimmed corner by 0.70.0 builds when its design is opened (#37170).
use super::*;

/// `stitch-squeezed-corner-0.70.0.sc`, saved by SolidCraft 0.70.0, is #37170's part: two curved
/// upright sheets, both extended by 40 mm, trimmed against each other, and stitched. It was built
/// with `h` = 120 mm, where the Stitch works, and `h` was then changed to 90 mm. There the trim
/// leaves an edge of about 0.0001 mm at the corner, and 0.70.0 refused the Stitch ("Bad Gap"), so
/// the design holds the two loose sheets.
///
/// Opened, both are shown as saved, the rebuild says they came out differently, and Undo shows the
/// one sheet of two faces. A stitch only joins them, so its area is that of the two loose sheets,
/// less at most the sliver along the edge squeezed out (under 0.02 mm² of 22260).
#[test]
fn two_trimmed_sheets_left_loose_by_0_70_0_are_stitched() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-squeezed-corner-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let loose = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(2), Some(2)), "{when}: {m}");
        m["total"]["area_mm2"].as_f64().unwrap()
    };
    let area = loose(&mut opened, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    loose(&mut opened, "kept as saved");

    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let m = run(&mut opened, "inspect.measure", json!({}));
    let kernel = &m["bodies"][0]["kernel"];
    assert_eq!((m["body_count"].as_u64(), kernel["faces"].as_u64(), kernel["shells"].as_u64()), (Some(1), Some(2), Some(1)), "rebuilt: {m}");
    let stitched = m["total"]["area_mm2"].as_f64().unwrap();
    assert!((stitched - area).abs() < 0.02, "{stitched} against {area}");
}
