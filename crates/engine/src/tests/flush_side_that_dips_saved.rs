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

/// #36862: `flush-side-that-dips-cut-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate 15 long and
/// 2 thick between `y = 3` and a spline side, cut by a box whose top is `y = 0`. The side starts
/// flush with the box's top, rises 0.05 at one control point, dips through it to -1 at the next and
/// comes back flush. 0.69.0 missed where it dips through, and the cut left the plate whole.
///
/// Both volumes are integrated exactly from the side's control points: twice the area between the
/// side and `y = 3` is 91.85751125257201, and without what hangs below `y = 0`, 89.99971718138183.
/// What the cut takes, 1.8578, is 2e7 times what the volume may be off.
///
/// The design opens as saved, the note says Plate came out differently, and Undo shows the cut.
#[test]
fn a_side_that_dips_through_a_box_0_69_0_left_uncut_is_cut() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flush-side-that-dips-cut-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 91.85751125257201, 6)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one plate");
    let rebuilt = sound_volume(&s, "Plate");
    assert!(rel(rebuilt, 89.99971718138183) < 1e-9, "rebuilt: {rebuilt}");
}
