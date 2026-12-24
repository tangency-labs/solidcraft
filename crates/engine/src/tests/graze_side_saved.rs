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

/// The volume the post of radius 2 and height 5 about the z axis shares with the ball of radius 3
/// about (0, -2, 4), by Simpson's rule over z from the ball's pole at 1 to the post's top at 5. At each
/// height the post's circle and the ball's, of radius `q` with `q² = 9 - (z - 4)²`, stand 2 apart and
/// share a lens: with `v` the ball's half angle to the crossings and `u` the post's,
/// `4 (u - sin u cos u) + q² (v - sin v cos v)`.
fn post_and_ball_shared() -> f64 {
    let lens = |z: f64| {
        let q2 = 9.0 - (z - 4.0) * (z - 4.0);
        if q2 <= 0.0 {
            return 0.0;
        }
        let (u, v) = (((8.0 - q2) / 8.0).det_acos(), (q2.sqrt() / 4.0).det_acos());
        4.0 * (u - u.det_sin() * u.det_cos()) + q2 * (v - v.det_sin() * v.det_cos())
    };
    let step = 4.0 / 4000.0;
    let weight = |i: u32| if i == 0 || i == 4000 { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
    (0..=4000).map(|i| weight(i) * lens(1.0 + f64::from(i) * step)).sum::<f64>() * step / 3.0
}

/// #32499: `ball-pole-on-post-wall-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a post of radius 2
/// and height 5 (`Post`) and a ball of radius 3 joined to it (`Ball`), its pole on the post's wall. The
/// parameter Side moved the ball from the +Y wall, where it joined, to the -Y wall, where 0.69.0 refused
/// it, and it saved the post alone, `20 pi`.
///
/// Joined, the two hold `20 pi + 36 pi` less what they share ([`post_and_ball_shared`]), 146.9853. The
/// design opens as saved, the note says the post came out differently, and Undo shows it joined.
#[test]
fn a_ball_on_a_posts_wall_refused_by_0_69_0_joins_when_its_design_is_opened() {
    let (post, joined) = (20.0 * PI, 56.0 * PI - post_and_ball_shared());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-pole-on-post-wall-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Ball").unwrap().error.is_some();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = measured(&mut s);
    assert!(rel(saved.0, post) < 1e-9 && saved.1 == 3, "shown as saved: {saved:?}");
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    assert!(said.contains("Post came out differently"), "{said}");
    let kept = measured(&mut s);
    assert!(rel(kept.0, post) < 1e-9 && kept.1 == 3, "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = measured(&mut s);
    assert!(rel(rebuilt.0, joined) < 1e-6, "rebuilt: {rebuilt:?} against {joined}");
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
