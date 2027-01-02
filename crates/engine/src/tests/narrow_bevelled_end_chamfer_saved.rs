use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #33634: `narrow-bevelled-end-chamfer-0.69.0.sc`, saved by SolidCraft 0.69.0, holds a 20 thick
/// tab: 60 x 20, then two 45 degree bevels 3 long down to a 10 x 14 end, 27820 mm³. Its two long
/// bottom edges have an 8 mm chamfer. Each takes 32 * 60 = 1920 along the edge and, at a depth t
/// into the bevel, a triangle of side 8 - t.
/// 0.69.0 let the bevel's plane run on past the bevel, so t went from 0 to 8, 8³ / 6 on each side:
/// 23809.3333, cutting into the narrow end. The chamfer stops where the bevel does, t from 0 to 3,
/// (8³ - 5³) / 6 = 64.5 on each side: 23851. It opens as saved and says so; Undo takes the right one.
#[test]
fn a_chamfer_past_a_narrow_bevelled_end_saved_by_0_69_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/narrow-bevelled-end-chamfer-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 23980.0 - 512.0 / 3.0, 14)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("P", 23851.0, 14)]);
}

/// #15509: `chamfer-end-at-a-ridge-0.71.0.sc`, saved by SolidCraft 0.71.0, is an L of side 20, its
/// inner edge along z at x = y = 0, under two sloped planes that meet at that edge's top: the lower
/// of 20 + x / 2 + y and 20 + x + 3 y / 4, the second one where y > 2 x. The edge has a 2 mm chamfer.
///
/// The L is 300 mm² by 20, 6000 mm³, less 250 and 500 for x / 2 and y (x and y each come to -500 over
/// the L, what the missing quarter would balance), less the integral of (y - 2 x) / 4 where that is
/// positive: 541 2/3 over the whole square and 20 5/6 over the missing quarter. So 4729 1/6 mm³.
///
/// The chamfer fills the triangle x + y < 2, of area 2 with its centroid at 2/3: 42 mm³ under the
/// first plane, less 1/9 for the part y > 2 x (area 2/3, centroid (2/9, 10/9)): 41 8/9. 0.71.0 closed
/// the end on one plane only and filled 41 2/3. It opens as saved and says so; Undo takes the right
/// one.
#[test]
fn a_chamfer_ending_at_a_ridge_saved_by_0_71_0_opens_as_saved() {
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let whole = 4729.0 + 1.0 / 6.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-end-at-a-ridge-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s) - whole;
    assert!((saved - (41.0 + 2.0 / 3.0)).abs() < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&mut s) - whole;
    assert!((kept - (41.0 + 2.0 / 3.0)).abs() < 1e-6, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s) - whole;
    assert!((rebuilt - (41.0 + 8.0 / 9.0)).abs() < 1e-6, "rebuilt: {rebuilt}");
}

/// `valley-between-sloped-ends-0.79.0.sc`, saved by SolidCraft 0.79.0, is an L of side 20, its inner
/// edge along z at x = y = 0, under the higher of the planes 20 + x / 2 and 20 + y / 2, which cross
/// in a valley at that edge's top: 6000 mm³ and half the integral of max(x, y) over the L, 2000 / 3,
/// 6333 1/3. The edge has a 2 mm chamfer.
///
/// The chamfer fills the triangle x + y < 2 up to the higher plane: 40 mm³ and half the integral of
/// max(x, y), 2, so 41. 0.79.0 closed the end on one plane only, half the integral of x there, 4 / 3:
/// 40 2/3. It opens as saved and says so; Undo takes the right one.
#[test]
fn a_chamfer_ending_in_a_valley_saved_by_0_79_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/valley-between-sloped-ends-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", &[("L", 6374.0, 10)]);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &[("L", 6374.0, 10)]);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("L", 6374.0 + 1.0 / 3.0, 10)]);
}

/// #46081: `curvature-round-between-two-ends-0.79.0.sc`, saved by SolidCraft 0.79.0, is a 20 mm cube
/// with a block 30 mm square joined round its top, the part of it above both planes 16 + x / 2 and
/// 16 + y / 2 up to z = 40. The cube's edge at x = y = 0, which ends where the two planes cross, has
/// a curvature-continuous fillet of 3 mm.
///
/// Without the fillet: 14850 mm³ of block, 21600 less half the integral of max(x, y) over the square
/// from -5 to 25, and 7914 2/3 of cube below it. The fillet takes off its section up to the higher
/// plane, 16 * 9 * (1 - pi / 4) and half of 27 * 0.074557991, the integral of max(x, y) over the
/// section of radius 1, worked out from the section's formula outside the kernel: 22732.75749.
/// 0.79.0 closed the end on one plane only: 22733.12335. It opens as saved and says so; Undo takes
/// the right one.
#[test]
fn a_curvature_round_between_two_sloped_ends_saved_by_0_79_0_opens_as_saved() {
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"].as_array().unwrap().len(), 1, "{m}");
        m["bodies"][0]["volume_mm3"].as_f64().unwrap()
    };
    let right = 14850.0 + 7914.0 + 2.0 / 3.0 - 144.0 * (1.0 - std::f64::consts::FRAC_PI_4) - 13.5 * 0.074_557_991;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-round-between-two-ends-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s) - right;
    assert!((saved - 0.36586).abs() < 1e-4, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&mut s) - right;
    assert!((kept - 0.36586).abs() < 1e-4, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s) - right;
    assert!(rebuilt.abs() < 1e-4, "rebuilt: {rebuilt}");
}

/// #46081: `curvature-round-in-a-valley-then-moved-0.80.0.sc`, saved by SolidCraft 0.80.0, is a block
/// cut off above the higher of two sloped planes that cross at the top of its inner edge at
/// x = y = 0. That edge has a curvature-continuous fillet of 0.3 mm, and Offset Face then moves one
/// of the two sloped ends out by 0.4 mm. 0.80.0 closed the fillet on one plane only, and the move
/// built on it. The fillet now ends on both planes, on an edge shorter than the move, which Offset
/// Face refuses.
///
/// The design opens with the body it was saved with, and the open names the step that can't be
/// rebuilt. The body stays through Compute All and a change of the fillet. Undo shows the part
/// without the move, its step marked as failed.
#[test]
fn a_moved_end_of_a_curvature_round_saved_by_0_80_0_keeps_its_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-round-in-a-valley-then-moved-0.80.0.sc");
    let open = || {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s
    };
    let failed = |s: &Session| -> Vec<String> { s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect() };
    let saved = [("P", 18_194.176_566_268, 10)];

    let mut s = open();
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("OffsetFace1 can't be rebuilt in this version") && said.contains("P came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, "computed again", &saved);
    assert_eq!(failed(&s), ["OffsetFace1"], "the step that can't be rebuilt is marked");
    run(&mut s, "timeline.edit", json!({"feature": "Fillet1", "set": {"radius": "0.31"}}));
    holds(&mut s, "the fillet changed", &saved);

    let mut s = open();
    s.settle_recheck(true);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(failed(&s), ["OffsetFace1"], "shown as rebuilt, the step is marked");
    let rebuilt = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    assert!(rebuilt < saved[0].1 - 100.0, "without the move: {rebuilt}");
}

/// #15082: `chamfer-under-round-wall-refused-0.69.0.sc`, saved by SolidCraft 0.69.0: a plate 4 thick,
/// x 0 to 30 and y 5 to 40, its corner at (0, 5) rounded 8, and on it a wall 8 high from y = 10, its
/// corner rounded 5. The plate's top edge is chamfered 1 from x = 30 round the 8 to (0, 15), where
/// the wall's round touches it, past the 2 mm straight edge that ends there. 0.69.0 refused that and
/// saved the part without the chamfer: `4 (1050 - 64 (1 - pi/4)) + 8 (900 - 25 (1 - pi/4))`.
///
/// The chamfer takes `1 - s` off at the distance s in from the edge, over the floor only. The curve s
/// in from the edge is 22 long along y = 5, then `r (pi/2 - f)` round the corner, `r = 8 - s`, then
/// what the wall leaves of the straight, `2 - sqrt(10 s - s²)`. Up to `s = 5 - sqrt(21)` f is 0; past
/// it no straight is left and the wall's round cuts the arc at f, `6 r cos f - 4 r sin f = r² - 12`.
/// The integral of `1 - s` times that length over s from 0 to 1 is 17.1918757449.
///
/// The design opens as saved, then shows the chamfer, the note naming it, and Undo shows it as saved.
#[test]
fn a_chamfer_under_a_round_wall_refused_by_0_69_0_builds_when_opened() {
    let corner = 1.0 - PI / 4.0;
    let saved = 4.0 * (1050.0 - 64.0 * corner) + 8.0 * (900.0 - 25.0 * corner);
    let rebuilt = saved - 17.191_875_744_9;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-under-round-wall-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Body");
    assert!(rel(volume(&mut s), saved) < 1e-9, "Undo: as saved: {}", volume(&mut s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - rebuilt).abs() < 1e-6, "rebuilt: {} against {rebuilt}", volume(&mut s));
}

/// #43468: `round-at-a-mitre-of-cylinders-0.76.0.sc`, saved by SolidCraft 0.76.0: a stem 20 x 11 x 11
/// from (-25, 2, 2) inside the cylinders of radius 18 about the Z and the Y axis, joined to a 19 cube
/// from (-28, 9, 9), 8006.3558471323 mm³ in all, and a 2 mm round on the cube's edge along X at
/// y = z = 9, which ends where the two cylinders meet. With y = 9 + u and z = 9 + v in the round's
/// section, it takes material from x = -28 to the stem, which starts at
/// `-sqrt(18² - (9 + max(u, v))²)`: 11.0317107497 mm³ over the section. 0.76.0 closed it on one
/// cylinder run on over the whole end, `-sqrt(18² - (9 + u)²)`: 10.8885437863.
/// The design opens as saved, the note says P came out differently, and Undo shows the right round.
#[test]
fn a_round_at_a_mitre_of_two_cylinders_saved_by_0_76_0_opens_as_saved() {
    let sharp = 8_006.355_847_132_3;
    let (saved, rebuilt) = (sharp - 10.888_543_786_3, sharp - 11.031_710_749_7);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-at-a-mitre-of-cylinders-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - rebuilt).abs() < 1e-3, "rebuilt: {} against {rebuilt}", volume(&mut s));
}
