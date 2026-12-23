use super::*;

/// The volume and face count of the design's one body.
fn measured(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// The design of `graze-ball-wedge-<operation>-0.69.0.sc`: the wedge with the section (10, 0),
/// (50, 0), (50, -20), (0, -20) in x and z, 0 <= y <= 100, and a ball of radius 10 about
/// (0, 50, 0), combined. The ball touches the wedge's top face z = 0 only at (10, 50, 0), on its
/// side x = 10, from outside, and the wedge's slanted face cuts into the ball there.
fn wedge_touched_by_a_ball(s: &mut Session, operation: &str) {
    run(s, "sketch.create", json!({"plane": "XZ"}));
    let corners = [[10, 0], [50, 0], [50, -20], [0, -20]];
    for (i, from) in corners.iter().enumerate() {
        run(s, "sketch.line", json!({"points": [from, corners[(i + 1) % 4]]}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"distance": 100, "body_name": "B"}));
    run(s, "solid.sphere", json!({"radius": 10, "center": [0, 50, 0], "body_name": "S"}));
    run(s, "solid.combine", json!({"target": "B", "tools": ["S"], "operation": operation}));
}

/// #33610: a section that touches a side of a bounded plane from outside keeps its touch point,
/// and the boolean family's pending result version (`boolean-curve-grazing-plane-side-touch.txt`)
/// rebuilds saved booleans once on open. The combines SolidCraft 0.69.0 saved of
/// [`wedge_touched_by_a_ball`] rebuild to the same bodies, with nothing said and nothing unsaved.
/// By hand: the wedge holds 90000, and its slanted face 2x - z = 20 stands 20 / sqrt 5 from the
/// ball's centre, so it takes a cap of height h = 10 - 20 / sqrt 5 off the ball,
/// `pi h^2 (30 - h) / 3`.
#[test]
fn combines_touching_a_side_from_outside_saved_by_0_69_0_reopen_as_saved() {
    let h = 10.0 - 20.0 / 5f64.sqrt();
    let cap = PI * h * h * (30.0 - h) / 3.0;
    for (operation, want) in [("cut", 90000.0 - cap), ("join", 90000.0 + 4000.0 * PI / 3.0 - cap)] {
        let mut fresh = Session::default();
        wedge_touched_by_a_ball(&mut fresh, operation);
        let built = measured(&mut fresh);
        assert!(rel(built.0, want) < 1e-9, "{operation} built here: {built:?} against {want}");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/graze-ball-wedge-{operation}-0.69.0.sc"));
        let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut opened, "doc.open", json!({"path": path}));
        let saved = measured(&mut opened);
        assert!(rel(saved.0, want) < 1e-9 && saved.1 == built.1, "{operation} as 0.69.0 saved it: {saved:?} against {want}");
        let said = opened.settle_recheck(true);
        assert!(said.is_empty() && !opened.is_dirty(), "{operation}, the same body: {said:?}");
        let rebuilt = measured(&mut opened);
        assert!(rel(rebuilt.0, want) < 1e-9 && rebuilt.1 == built.1, "{operation} rebuilt: {rebuilt:?} against {want}");
    }
}

/// #38047: `shallow-crossing-cut-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 7.116226 high
/// whose lower side is one cubic, cut by a bar whose flat y = 0 touches that side near x = 12.786
/// and crosses it near x = 13.092 at about 1e-5 rad. 0.69.0 saved the plate uncut, at 527.331574.
/// Past the crossing the side lies below the flat: that area, the integral of -y from the crossing
/// to the end, over the bar's height 1.423245 is 0.734690, so the cut leaves 526.596884. The
/// boolean family's pending result version (`boolean-shallow-crossing-past-a-touch.txt`) shows the
/// plate as saved, says that it came out differently, and Undo shows it cut.
#[test]
fn a_cut_lost_past_a_shallow_crossing_saved_by_0_69_0_says_it_came_out_differently() {
    let (saved, cut) = (527.331_574, 526.596_884);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shallow-crossing-cut-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let shown = volume(&mut opened);
    assert!((shown - saved).abs() < 1e-4, "shown as 0.69.0 saved it: {shown}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-4, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - cut).abs() < 1e-4, "rebuilt: {rebuilt} vs {cut}");
}
