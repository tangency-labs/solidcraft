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

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #33617: `pin-tilted-past-side-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// 31 x 29 x 10 block and a pin of radius 3 and length 12 joined to it (Join pin). The pin stands 1
/// out of the top and the bottom, and its side reaches 1e-7 past the block's side at y = 29. Its tilt
/// was then changed from 0 to 8.7e-7 rad, which 0.69.0 refused to join, and it saved the two apart.
///
/// Joined, the block gains the pin's two ends, `2 * 9 pi`: the strip past the side is under 1e-6 mm³.
/// The design opens as saved, the note says it came out differently, and Undo shows it joined.
#[test]
fn a_join_of_a_tilted_pin_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/pin-tilted-past-side-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Block", 31.0 * 29.0 * 10.0, 6), ("Pin", 9.0 * PI * 12.0, 3)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Join pin").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Join pin"), None, "it builds now");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Block", 31.0 * 29.0 * 10.0 + 2.0 * 9.0 * PI, 11)]);
}

/// #31189: `wedge-shallow-corner-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 5
/// thick below z = 0 and a wedge 7 high standing on it (Join wedge). One side of the wedge runs along
/// the plate's slanted wall, 3.5e-6 lower, and the other leaves the corner the two share at 9 degrees.
/// The parameter Lift moved the wedge there from 1 below, and 0.69.0 then refused the join and saved
/// the two apart.
///
/// With `c = 4 cos 9` and `s = 4 sin 9` the wedge's section is the triangle `c s / 2`. The plate's is
/// 15.5 x 14 above y = 0 less the triangle `3.5² / 2` under its other slant, and below it a strip `s`
/// high, 12 - c long, with the triangle `c s / 2` beside it. The two bodies meet in z = 0 only, so
/// joined they hold the sum. Walls 4 long and at most 12 high taken for one within 3.5e-6 are under
/// 2e-4 mm³. The design opens as saved, the note says the plate came out differently, and Undo shows
/// it joined.
#[test]
fn a_join_of_a_wedge_at_a_shared_corner_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let turn = 9.0_f64.to_radians();
    let (c, s4) = (4.0 * turn.det_cos(), 4.0 * turn.det_sin());
    let wedge = 7.0 * c * s4 / 2.0;
    let plate = 5.0 * (15.5 * 14.0 - 3.5 * 3.5 / 2.0 + (12.0 - c) * s4 + c * s4 / 2.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/wedge-shallow-corner-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", plate, 8), ("Wedge", wedge, 5)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Join wedge").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Join wedge"), None, "it builds now");
    assert!(said.contains("Plate came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let joined = volume(&mut s);
    assert!((joined - plate - wedge).abs() < 2e-4, "rebuilt: {joined} against {}", plate + wedge);
}

/// #38144: `intersect-turned-box-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 0.6117 mm cube `P`
/// intersected with a box `T` turned about 6e-5 rad (Combine1). 0.69.0 reported success and saved
/// the whole cube; the two share only 0.0195786.
///
/// Combine1 is refused now, which leaves `P` as it was before it: the whole cube, the same shape as
/// the saved body. So no body came out differently, and the design opens with the cube as saved. The
/// note says that Combine1 no longer builds and that `T`, which it had used up, is left out. Undo
/// shows `T` again.
#[test]
fn a_whole_cube_saved_by_0_69_0_as_an_intersection_opens_as_saved_with_a_note() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/intersect-turned-box-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("P", 0.611_659_366_588_436_9_f64.det_powi(3), 6)];
    holds(&mut s, "shown as saved", &saved);
    assert_eq!(refusal(&s, "Combine1"), None, "0.69.0 built it");
    let said = s.settle_recheck(true).join(" ");
    assert!(refusal(&s, "Combine1").is_some(), "it is refused now");
    assert!(said.contains("Combine1 built when this design was saved and no longer builds"), "{said}");
    assert!(said.contains("T is left out") && !said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    let mut names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    names.sort();
    assert_eq!(names, ["P", "T"], "both operands, as the refused step leaves them");
}
