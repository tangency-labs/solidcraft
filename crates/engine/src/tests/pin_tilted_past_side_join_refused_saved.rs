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

/// #38224: `bowed-block-cut-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is
/// `tests/step-regressions/issue_38224.step` inserted (a 45 x 58.504805 x 41.5471 block whose
/// edges bow 0.0363 off a face each) and cut from a box with a corner at (29.204, 19.425, 20.171)
/// (Combine1). The box's width and height then grew from 20 x 10 to 39.547 x 38.625, so that the
/// block's corner and three of its edges came to lie in it, which 0.69.0 refused to cut.
///
/// The box is `35.603 x 39.547 x 38.625` and the block's corner takes
/// `(45 - 29.204) x (58.504805 - 19.425) x (41.5471 - 20.171)` out of it. The bows move the
/// outlines of the cut's faces by 0.0363 at most along its nine edges in the block, two of each
/// of the corner's three lengths and those three again, `3 x 76.252`: an area under 8.31, times
/// the box's longest side 39.547, 329 mm³. The design opens as saved, the note says the box came
/// out differently, and Undo shows it cut.
#[test]
fn a_cut_by_a_block_with_bowed_edges_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let whole = 35.603 * 39.547 * 38.625;
    let corner = (45.0 - 29.204) * (58.504805 - 19.425) * (41.5471 - 20.171);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bowed-block-cut-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("part", 45.0 * 58.504805 * 41.5471, 6), ("box", whole, 6)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Combine1").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(refusal(&s, "Combine1"), None, "it builds now");
    assert!(said.contains("box came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let cut = volume(&mut s);
    assert!((cut - (whole - corner)).abs() < 329.0, "rebuilt: {cut} against {}", whole - corner);
}
