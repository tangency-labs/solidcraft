use super::*;

/// `thin-lens-union-0.69.0.sc`, saved by the 0.69.0 release CLI: a ball of radius 5 at the
/// origin (`Sphere1`) and a second one (`Second`) joined to it at (9.99999, 0, 0), so the two
/// overlap by 1e-5, less than the Boolean's tolerance. 0.69.0 refused the union ("SMLib's result
/// is not a closed solid") and saved the design with `Second` failing and `Ball` the first ball
/// alone. This build pairs the two caps of the lens (`boolean-thin-lens-caps-paired.txt`): opened,
/// the saved ball is shown, the rebuild says it came out differently and keeps it, and after Undo
/// `Second` builds and `Ball` is the two balls joined at the rim, one solid of 2 (4/3) pi r^3 less
/// the lens pi (4r + d) h^2 / 12 (d = 2r - h).
#[test]
fn a_thin_lens_union_refused_by_0_69_0_builds_on_open() {
    let (r, h) = (5.0_f64, 1e-5_f64);
    let ball = 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
    let lens = std::f64::consts::PI * (4.0 * r + (2.0 * r - h)) * h * h / 12.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-lens-union-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let second = opened.doc.features.iter().find(|f| f.name == "Second").unwrap().id;
    let error = |s: &Session| s.model.result(second).and_then(|r| r.error.clone());
    assert!((volume(&mut opened) - ball).abs() < 1e-9 * ball, "shown as 0.69.0 saved it: {}", volume(&mut opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Ball came out differently"), "{said}");
    assert!((volume(&mut opened) - ball).abs() < 1e-9 * ball, "kept as saved: {}", volume(&mut opened));
    run(&mut opened, "edit.undo", json!({}));
    assert_eq!(error(&opened), None, "Second builds: {said}");
    assert_eq!(opened.model.state().bodies.len(), 1, "one body");
    let now = volume(&mut opened);
    assert!((now - (2.0 * ball - lens)).abs() < 1e-9 * ball, "{now} vs {}", 2.0 * ball - lens);
    let state = opened.model.state();
    let b = state.body("Ball").unwrap();
    assert!(b.body.is_manifold_solid().unwrap_or(false), "one closed solid");
}

/// The one body's faces, edges, vertices and area.
fn notch(s: &mut Session) -> ([Value; 3], f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    ([b["faces"].clone(), b["edges"].clone(), b["vertices"].clone()], b["area_mm2"].as_f64().unwrap())
}

/// `hair-edge-cut-far-turned-0.69.0.sc`, saved by the 0.69.0 release CLI: two cubes of side 20
/// overlapping by 1.5e-5 along an edge, `B` at (-19.999985, -19.999985, 0) from `A`, both turned
/// 45 degrees about x and moved so `A` has a corner at (1000, -2000, 500), then `B` cut from `A`.
/// 0.69.0 left the thin notch out: its saved body is a box of 6 faces whose area it measured as
/// 2399.9998875. This build keeps the overlap's corners apart this far from the origin
/// (`boolean-far-corner-feet.txt`): opened, the saved body is shown, the rebuild says it came out
/// differently and keeps it, and Undo shows the notched cube.
///
/// By hand, for side s and overlap e: each end face loses a square e by e and each of the two side
/// faces a strip e by s, and the notch adds two strips e by s, so the area is 6 s^2 - 2 e^2. The
/// notch adds 2 faces, 6 edges and 4 vertices to the box's 6, 12 and 8.
#[test]
fn a_hair_edge_cut_saved_by_0_69_0_far_from_the_origin_says_it_came_out_differently() {
    let (s, e) = (20.0_f64, 1.5e-5_f64);
    let area = 6.0 * s * s - 2.0 * e * e;
    let saved = 2_399.999_887_5;
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hair-edge-cut-far-turned-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let (counts, got) = notch(&mut opened);
    assert_eq!(counts, [json!(6), json!(12), json!(8)], "shown as 0.69.0 saved it");
    assert!(near(got, saved), "shown as 0.69.0 saved it: {got}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let (counts, got) = notch(&mut opened);
    assert_eq!(counts, [json!(6), json!(12), json!(8)], "kept as saved: {said}");
    assert!(near(got, saved), "kept as saved: {got}");
    run(&mut opened, "edit.undo", json!({}));
    let (counts, got) = notch(&mut opened);
    assert_eq!(counts, [json!(8), json!(18), json!(12)], "notched: {said}");
    assert!(near(got, area), "{got} vs {area}");
}
