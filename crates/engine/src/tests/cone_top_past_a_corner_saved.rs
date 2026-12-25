use super::*;

/// The volume and the face count of the design's one body.
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// #38686: `cone-top-past-a-corner-0.71.0.sc`, saved by SolidCraft 0.71.0, is a cone of radius 16.22
/// to 8.88, 11.94 high, with three flats in its side at 7.939, 5.925 and 5.16 from its axis, its top
/// raised 9.332 by Offset Face. The corner of two of the flats leaves the cone on the way. 0.71.0
/// walled that corner round with flat faces: 7 faces and 168.42 mm³ too much.
///
/// Right is the cone drawn 21.272 high, cut by the same three flats. The design opens with the body as
/// it was saved, which the note says, and Undo shows the right part.
#[test]
fn a_cones_top_raised_past_a_corner_by_0_71_0_is_kept_and_said() {
    let (r, slope, height) = (16.22, (8.88 - 16.22) / 11.94, 11.94 + 9.332);
    let mut drawn = Session::default();
    run(
        &mut drawn,
        "solid.cone",
        json!({"radius": r, "top_radius": r + slope * height, "base": [0, 0, 0], "axis": [0, 0, 1], "height": height, "body_name": "P"}),
    );
    for (i, (at, turn)) in [(7.939, 286.33), (5.925, 376.33), (5.16, 646.33)].into_iter().enumerate() {
        let tool = format!("T{i}");
        run(
            &mut drawn,
            "solid.box",
            json!({"corner": [at, -60, -50], "length": 60, "width": 120, "height": 200, "operation": "new", "body_name": tool}),
        );
        run(&mut drawn, "solid.move", json!({"bodies": [tool], "axis": [0, 0, 1], "origin": [0, 0, 0], "angle": format!("{turn} deg")}));
        run(&mut drawn, "solid.combine", json!({"target": "P", "tools": [tool], "operation": "cut"}));
    }
    let right = part(&mut drawn);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-top-past-a-corner-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = part(&mut s);
    assert!((saved.0 - right.0 - 168.42).abs() < 0.01 && saved.1 == 7, "shown as saved: {saved:?}, right {right:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert_eq!(part(&mut s), saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = part(&mut s);
    assert!(rel(rebuilt.0, right.0) < 1e-9 && rebuilt.1 == 5, "rebuilt: {rebuilt:?}, right {right:?}");
}
