use super::*;

/// A bar 50 x 20 x 10 with rounded ends and an R6 post at (10, 4), which reaches the side y = 10,
/// so that long top rim touches its foot and runs on past it; the rims and the foot rounded 1
/// with the default tangent chain, then the post's top rim rounded 1.
fn bar_with_a_post_at_its_side(s: &mut Session) {
    run(s, "solid.box", json!({"corner": [-25, -10, 0], "length": 50, "width": 20, "height": 10, "body_name": "Part"}));
    run(s, "solid.cylinder", json!({"base": [-25, 0, 0], "radius": 10, "height": 10, "body_name": "CL"}));
    run(s, "solid.cylinder", json!({"base": [25, 0, 0], "radius": 10, "height": 10, "body_name": "CR"}));
    run(s, "solid.combine", json!({"target": "Part", "tools": ["CL", "CR"]}));
    run(s, "solid.cylinder", json!({"base": [10, 4, 0], "radius": 6, "height": 20, "body_name": "Post"}));
    run(s, "solid.combine", json!({"target": "Part", "tools": ["Post"]}));
    run(s, "solid.fillet", json!({"body": "Part", "edges": [[-15, 10, 10], [4, 4, 10]], "radius": 1}));
    run(s, "solid.fillet", json!({"body": "Part", "edges": [[4, 4, 20]], "radius": 1}));
}

/// The volume and how far the body reaches along y.
fn measured(s: &mut Session) -> (f64, f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["bbox"]["max"][1].as_f64().unwrap())
}

/// `fillet-rim-touching-a-foot-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI
/// (`solidcraft-cli run --save`) from the design above. 0.70.0 joined the four rounds where a rim
/// touches the foot by one patch that stood out 0.125 past the bar's side: 14238.5047 mm³. The
/// ball rolling on the bar with its rims rounded gives 14245.4400 (`solidcore-ops`'
/// `rim_touching_a_foot` integrates it), and the post's top rim takes off the ring of the
/// section `1 - pi/4` about its centroid. Opened, the design is shown as saved; the rebuild says
/// it came out differently and keeps it, and Undo shows it rebuilt as built fresh here.
#[test]
fn a_rim_round_touching_a_posts_foot_saved_by_0_70_0_says_it_came_out_differently() {
    let area = 1.0 - PI / 4.0;
    let want = 14245.4400 - 2.0 * PI * (6.0 - (5.0 / 6.0 - PI / 4.0) / area) * area;
    let right = |s: &mut Session, when: &str| {
        let (volume, reach) = measured(s);
        assert!((volume - want).abs() < 2e-3, "{when}: {volume} against {want}");
        // (the round meets the side within the body's tolerance of 2e-5, as two rounds made one by one do)
        assert!((reach - 10.0).abs() < 2e-5, "{when}: reaches y = {reach}");
    };
    let mut fresh = Session::default();
    bar_with_a_post_at_its_side(&mut fresh);
    right(&mut fresh, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-rim-touching-a-foot-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = measured(&mut opened);
    assert!((saved.0 - 14238.5047).abs() < 1e-4 && saved.1 > 10.12, "shown as 0.70.0 saved it at first: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert_eq!(measured(&mut opened), saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    right(&mut opened, "rebuilt");
    run(&mut opened, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": "2 mm"}}));
    run(&mut opened, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": "1 mm"}}));
    right(&mut opened, "after an edit and back");
}
