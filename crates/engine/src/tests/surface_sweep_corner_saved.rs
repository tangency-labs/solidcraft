use super::*;
use std::f64::consts::FRAC_PI_4;

/// The area of the body `name`.
fn area(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let body = bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("no {name}: {m}"));
    body["area_mm2"].as_f64().unwrap()
}

/// The design saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`) as `name`, opened.
fn opened(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// #42844: `surface-sweep-wall-round-arc-0.75.0.sc` is a wall 1 high standing 1 in from the path
/// (on XZ, from (-1, 0) to (-1, -1)) swept along 20 up y, a right-angle corner and a half turn of
/// radius 4 about (0, 16) bending on to the left. Before the corner the wall is cut 1 tan 45°
/// short of it: 19. Round the arc it runs on a circle of radius 3 about (0, 16), which stands
/// 4 sin 45° behind the plane halving the corner: it comes past that plane
/// a = asin(4 sin 45° / 3) - π/4 = 0.44556 round the arc, and goes back behind it at
/// b = π - π/4 - asin(4 sin 45° / 3) = 1.12524, far from the corner. 0.75.0 cut it away from
/// there on too: 19 + 3 (b - a) = 21.039.
/// Opened, it is shown as saved and said to come out differently; Undo shows the rebuild, which
/// keeps the wall round the rest of the arc: 19 + 3 (π - a).
#[test]
fn a_surface_sweep_0_75_0_cut_away_round_its_arc_is_rebuilt_with_the_whole_arc() {
    let mut s = opened("surface-sweep-wall-round-arc-0.75.0.sc");
    let k = (4.0 * FRAC_PI_4.det_sin() / 3.0).det_asin();
    let (a, b) = (k - FRAC_PI_4, PI - FRAC_PI_4 - k);
    let saved = area(&mut s, "Wall");
    assert!(rel(saved, 19.0 + 3.0 * (b - a)) < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Wall came out differently"), "{said}");
    assert!(rel(area(&mut s, "Wall"), saved) < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = area(&mut s, "Wall");
    assert!(rel(rebuilt, 19.0 + 3.0 * (PI - a)) < 1e-6, "{rebuilt}");
}

/// #42844: `surface-sweep-tight-arc-0.75.0.sc` is a circle of radius 1 swept along 20 up y, a
/// right-angle corner and a half turn of radius 3 about (0, 17) bending on to the left. The arc
/// comes at most 3 - 3 sin 45° = 0.8787 past the plane halving the corner, less than the circle
/// reaches in, so the circle's inside stays behind that plane round the whole arc: 0.75.0 cut away
/// every wall behind it, 153.2295 where the tube is 2π (20 + 3π) = 184.881. Opened, it is shown
/// as saved and said not to rebuild, the sweep refused where the path turns back, the tube kept
/// as saved; Undo shows the rebuild, with no tube.
#[test]
fn a_surface_sweep_0_75_0_into_a_tight_arc_says_it_no_longer_builds() {
    let mut s = opened("surface-sweep-tight-arc-0.75.0.sc");
    let saved = area(&mut s, "Tube");
    assert!((saved - 153.2295).abs() < 1e-3, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("SurfaceSweep1 can't be rebuilt") && said.contains("the path turns back"), "{said}");
    assert!(said.contains("Tube came out differently"), "{said}");
    assert!(rel(area(&mut s, "Tube"), saved) < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 0, "{m}");
    assert!(s.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.contains("the path turns back"))), "{:?}", s.model.results);
}
