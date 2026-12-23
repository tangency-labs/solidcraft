use super::*;

/// The design of `spoke-pattern-split-wheel-0.69.0.sc`: a rim (Wheel, radius 66 less radius 63,
/// 3 thick along Y), a 24 x 24 square hub joined to it (Box1, which touches nothing, so the join
/// separates it as its own piece), a 52 x 2 x 2.5 spoke from the hub's corner into the rim
/// (Box2, joined to Wheel), and Box2 patterned 4 times round Y.
fn split_wheel_with_patterned_spoke(s: &mut Session) {
    run(s, "solid.cylinder", json!({"radius": 66, "height": 3, "axis": "Y", "body_name": "Wheel"}));
    run(s, "solid.cylinder", json!({"radius": 63, "height": 3, "axis": "Y", "operation": "cut", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [-12, 0, -12], "length": 24, "width": 3, "height": 24, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.box", json!({"corner": [12, 0.5, 12], "length": 52, "width": 2, "height": 2.5, "operation": "join", "targets": ["Wheel"]}));
    run(s, "solid.pattern.circular", json!({"features": ["Box2"], "axis": "Y", "count": 4, "angle": "360 deg"}));
}

/// Each body's volume, smallest first.
fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    let mut v: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// #33040: SolidCraft 0.69.0 saved `spoke-pattern-split-wheel-0.69.0.sc` from the design above.
/// The hub's join separated it from the rim, and 0.69.0's pattern did not join the copied
/// spokes to the rim it split off: five bodies, the hub `24 * 24 * 3 = 1728`, the rim with the
/// first spoke `1161 pi + 260 - o`, and three loose copies of `52 * 2 * 2.5 = 260`, where the
/// annulus is `pi (66^2 - 63^2) 3 = 1161 pi` and each spoke overlaps the rim by
/// `o = 2 * integral[12, 14.5] (64 - sqrt(63^2 - z^2)) dz`. This build follows the join's split
/// to the rim for every copy (the revised fingerprints of separate joins and of feature
/// patterns), so the saved bodies are not this build's result: opened, the design is shown as
/// saved, the rebuild says it came out differently and keeps it, and Undo shows it rebuilt as
/// built fresh here: two bodies, the hub and the rim with all four spokes, `1161 pi + 4 (260 - o)`.
#[test]
fn a_spoke_pattern_on_a_split_wheel_saved_by_0_69_0_says_it_came_out_differently() {
    let wall = |z: f64| {
        let r: f64 = 63.0;
        (z * (r * r - z * z).sqrt() + r * r * (z / r).det_asin()) / 2.0
    };
    let overlap = 2.0 * (64.0 * 2.5 - (wall(14.5) - wall(12.0)));
    let annulus = 1161.0 * PI;
    let saved = [260.0, 260.0, 260.0, 1728.0, annulus + 260.0 - overlap];
    let rebuilt = [1728.0, annulus + 4.0 * (260.0 - overlap)];
    let near = |got: Vec<f64>, want: &[f64], what: &str| {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(g, w)| rel(*g, *w) < 1e-9), "{what}: {got:?} against {want:?}");
    };

    let mut fresh = Session::default();
    split_wheel_with_patterned_spoke(&mut fresh);
    near(volumes(&mut fresh), &rebuilt, "built here");

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spoke-pattern-split-wheel-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(volumes(&mut opened), &saved, "shown as 0.69.0 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    near(volumes(&mut opened), &saved, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    near(volumes(&mut opened), &rebuilt, "rebuilt as built here");
}

/// `ring-bored-shell-0.69.0.sc`, saved by SolidCraft 0.69.0: a ring of one full turn (radius 10 to
/// 20, 5 high) with a bore of radius 1 through its side, shelled 0.5 with the bottom open. It
/// rebuilds as it was saved. With a wall of 1, which 0.69.0 refused, the tube round the bore runs
/// out through the cavity's roof and the shell builds (#36844): the volume the same ring made of
/// two halves has.
#[test]
fn a_bored_ring_shelled_by_0_69_0_takes_a_thicker_wall() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ring-bored-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 927.623_349_815_4) < 1e-9, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), 927.623_349_815_4) < 1e-9, "rebuilt: {}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Shell1", "set": {"thickness": 1.0}}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 1_758.538_541_355) < 1e-9, "thicker: {}", volume(&mut s));
}

/// #37901: `patterned-combine-skip-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run --save --allow-errors`): a 40 x 50 x 3 plate (6000 mm³), a 30 x 2 x 12 wall (720 mm³) joined
/// to it by a Combine that does not keep its tools, and both patterned four times with the second
/// copy skipped. 0.69.0 refused the pattern, as the Combine had taken the wall it looked for, so
/// the file keeps the plate with its own wall: 6720 mm³. Opened, it is shown as saved, the rebuild
/// says the plate came out differently and keeps it, and Undo shows the pattern: the plate with its
/// wall and copies 3 and 4 joined, 6000 + 3 x 720 = 8160 mm³, and those two copies of the wall,
/// 720 mm³ each, as bodies of their own.
#[test]
fn a_patterned_combine_with_a_skipped_copy_refused_by_0_69_0_builds_when_opened() {
    let error = |s: &Session| s.model.results.iter().find_map(|r| r.error.clone());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-combine-skip-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("a tool of K")), "0.69.0 refused it: {refused:?}");
    let plate = |s: &mut Session| volumes(s).last().copied().unwrap();
    assert!(rel(plate(&mut s), 6720.0) < 1e-9, "shown as saved: {}", plate(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Base came out differently"), "{said}");
    assert_eq!(error(&s), None, "the pattern builds now");
    assert!(rel(plate(&mut s), 6720.0) < 1e-9, "kept as saved: {}", plate(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error(&s), None);
    let rebuilt = volumes(&mut s);
    let want = [720.0, 720.0, 8160.0];
    assert!(rebuilt.len() == 3 && rebuilt.iter().zip(want).all(|(got, want)| rel(*got, want) < 1e-9), "{rebuilt:?} against {want:?}");
}
