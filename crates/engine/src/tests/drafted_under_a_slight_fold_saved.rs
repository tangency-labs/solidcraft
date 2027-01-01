use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: [(&str, f64, u64); 2]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == 2 && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-8));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #46116: `drafted-under-a-slight-fold-0.79.0.sc`, saved by SolidCraft 0.79.0, holds two parts 40 x 30
/// whose front wall turns outward at x = 20, drafted 10 degrees from z = 4 to the left of there.
/// Their tops fold on the same line:
/// - Slight: 3 down over 26, then 2.8 down over 26, 0.4 degrees less steep. 0.79.0 left a step in
///   front of the drafted wall, with one more face.
/// - Sharp: 3 down over 26, then 2 down over 26, 2.2 degrees less steep. 0.79.0 built it right.
///
/// The right volumes are integrated apart from the kernel: at each height the part begins at the
/// wall that is farther in.
///
/// The design opens as saved, the note names Slight and not Sharp, and Undo shows Slight without
/// the step and Sharp as it was.
#[test]
fn a_wall_drafted_under_a_slight_fold_saved_by_0_79_0_loses_its_step_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-under-a-slight-fold-0.79.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let sharp = ("Sharp", 35_177.875_554, 8);
    let saved = [("Slight", 35_024.599_821, 9), sharp];
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Slight came out differently") && !said.contains("Sharp"), "{said}");
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", [("Slight", 35_022.478_130, 8), sharp]);
}
