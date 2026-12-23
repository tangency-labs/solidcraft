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

/// #7039: `cylinder-at-disc-rim-0.70.0.sc`, saved by the 0.70.0 release CLI: a cylinder of radius
/// 13 (`Part`) that reaches 9.3781e-11 past the rim of a turned disc of radius 25 at (0, -25, 0),
/// intersected with that disc (`Revolve1`). 0.70.0 refused the intersection ("SMLib's check refuses
/// the result") and saved the design with `Revolve1` failing and `Part` the cylinder alone. The
/// curves the two surfaces cross in now end on that point
/// (`boolean-intersection-ends-at-near-node-on-domain-side.txt`): opened, the saved cylinder is
/// shown, the rebuild says it came out differently and keeps it, and after Undo `Revolve1` builds.
///
/// By hand: the disc is 2 z(r) high at radius r, and the cylinder holds the angle
/// `2 acos((r^2 + 12^2 - 13^2) / (24 r))` of the circle of radius r (all of it up to r = 1), so the
/// two share the integral of `2 z(r) r` times that angle, 2855.430935.
#[test]
fn a_cylinder_a_hair_past_a_turned_rim_refused_by_0_70_0_builds_on_open() {
    let (cylinder, shared) = (PI * 169.0 * 6.0, 2855.430935);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-at-disc-rim-0.70.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let revolve = opened.doc.features.iter().find(|f| f.name == "Revolve1").unwrap().id;
    let error = |s: &Session| s.model.result(revolve).and_then(|r| r.error.clone());
    assert!(error(&opened).is_some(), "0.70.0 refused Revolve1");
    let saved = measured(&mut opened);
    assert!(rel(saved.0, cylinder) < 1e-9 && saved.1 == 3, "shown as 0.70.0 saved it: {saved:?} against {cylinder}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    let kept = measured(&mut opened);
    assert!(rel(kept.0, cylinder) < 1e-9 && kept.1 == 3, "kept as saved: {kept:?} against {cylinder}");
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(error(&opened), None, "Revolve1 builds: {said}");
    let built = measured(&mut opened);
    assert!(rel(built.0, shared) < 1e-8, "{built:?} against {shared}");
    let state = opened.model.state();
    assert!(state.body("Part").unwrap().body.is_manifold_solid().unwrap_or(false), "one closed solid");
}
