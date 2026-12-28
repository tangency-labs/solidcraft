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
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #9267: `copied-hole-wall-piece-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate of 60 by 20 by 10 with a
/// hole of radius 5, a pattern that makes a second one, and a chamfer of 1 on the second hole's lower rim.
/// The chamfer's edge name was changed to the one an older kernel gave it, with the hole's wall split at a
/// blend that is gone (`F2:side@F3.1#[F9:blend(...)]`), as in the reporter's design. 0.69.0 didn't find that
/// edge, so the design holds the plate without the chamfer: `60 * 20 * 10 - 2 * 250 pi`.
///
/// Rebuilt, the chamfer is there. It takes a ring of `pi ((6 - z)^2 - 5^2)` at each height `z` up to 1,
/// `16 pi / 3` in all.
#[test]
fn a_chamfer_0_69_0_lost_on_a_copied_holes_rim_is_made() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/copied-hole-wall-piece-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 12000.0 - 500.0 * PI, 8)];
    holds(&mut s, "shown as saved", &saved);
    let error = |s: &Session| s.model.results.iter().find(|r| r.name == "Chamfer1").unwrap().error.clone();
    assert!(error(&s).is_some(), "0.69.0 refused Chamfer1: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Plate", 12000.0 - 500.0 * PI - 16.0 / 3.0 * PI, 9)]);
}
