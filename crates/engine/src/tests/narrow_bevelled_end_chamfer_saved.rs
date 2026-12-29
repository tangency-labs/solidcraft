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
/// The design opens as saved, the note says Body came out differently, and Undo shows the chamfer.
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
    assert!(said.contains("Body came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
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
