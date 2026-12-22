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

/// #36368: `leftover-wedge-at-hole-exit-0.69.0.sc`, saved by SolidCraft 0.69.0, is a wedge 20 wide and
/// 30 deep, 5 high at one end and 25 at the other, with a hole of diameter 6 drilled up through its
/// middle to where the axis meets the 45 degree top. 0.69.0 ended the hole there, square to its axis,
/// and left a piece of the top across half of the exit.
///
/// The design opens as saved, the note says Wedge came out differently, and Undo shows the hole right
/// through: the block's `20 * 15 * 30` less `9 pi * 15`, as the top is 15 high on average over the hole.
#[test]
fn a_hole_0_69_0_ended_short_at_a_slanted_exit_goes_right_through() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leftover-wedge-at-hole-exit-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Wedge", 8588.258803388375, 8)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Wedge came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Wedge", 20.0 * 15.0 * 30.0 - 9.0 * PI * 15.0, 7)]);
}
