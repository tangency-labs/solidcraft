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

/// #38085: `groove-touching-top-past-hole-refused-0.70.0.sc`, saved by SolidCraft 0.70.0: a
/// 40 x 30 x 20 block with a hole of radius 5.55 down through it at (23.68, 17.825), and `Groove`, a
/// cut by a cylinder of radius 2.875989 along y at x = 27.528, made with its top line on the block's
/// top face and then raised 5e-6 past it by the parameter `axis_height`. 0.70.0 refused that (0.69.0
/// builds it) and saved the block with the hole alone, `24000 - 20 pi 5.55²`.
///
/// 5e-6 is a touch along the line. The groove takes `30 pi 2.875989²` less what it shares with the
/// hole, `4 sqrt(2.875989² - (x - a)²) sqrt(5.55² - x²)` over x from `a - 2.875989` to 5.55 with
/// `a = 27.528 - 23.68`. With `x = m + w sin p` over that range the integrand is smooth and periodic
/// and the midpoint rule sums it to rounding. The sliver above the top face is under 1e-6 mm³.
///
/// The design opens as saved, the rebuild shows it with the groove and says so, and Undo shows it as
/// it was saved.
#[test]
fn a_groove_a_hair_past_the_top_refused_by_0_70_0_builds_when_opened() {
    use cad_geom::det::DetMath;
    let (big, r, a) = (5.55_f64, 2.875989_f64, 27.528 - 23.68);
    let (m, w) = ((big + a - r) / 2.0, (big - a + r) / 2.0);
    let step = PI / 400.0;
    let slice = |i: i32| {
        let p = (f64::from(i) + 0.5) * step - PI / 2.0;
        let (x, c) = (m + w * p.det_sin(), w * p.det_cos());
        4.0 * c * c * ((a + r - x) * (big + x)).sqrt() * step
    };
    let shared = (0..400).map(slice).sum::<f64>();
    let saved = 24000.0 - 20.0 * PI * big * big;
    let rebuilt = saved - (30.0 * PI * r * r - shared);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/groove-touching-top-past-hole-refused-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = measured(&mut s);
    assert!(rel(shown.0, saved) < 1e-9 && shown.1 == 7, "shown as saved: {shown:?} against {saved}");
    assert_eq!(s.model.results.iter().filter(|r| r.error.is_some()).count(), 1, "0.70.0 refused the groove: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains(" failed when this design was saved") && said.contains(" is shown as rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = measured(&mut s);
    assert!(rel(now.0, rebuilt) < 1e-9 && now.1 == 9, "rebuilt: {now:?} against {rebuilt}");
    run(&mut s, "edit.undo", json!({}));
    let kept = measured(&mut s);
    assert!(rel(kept.0, saved) < 1e-9, "as it was saved: {kept:?} against {saved}");
}
