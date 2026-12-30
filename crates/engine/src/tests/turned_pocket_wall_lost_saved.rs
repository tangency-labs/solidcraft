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

/// `turned-pocket-wall-lost-0.69.0.sc`, saved by SolidCraft 0.69.0 (#27209): a 0.86 x 0.62 x 0.43
/// block turned 0.3 rad, with a pocket 0.086 long and 0.1376 deep cut in its top from 0.155 off a
/// side to 0.00002, the bodies' tolerance, off it. 0.69.0 ran the pocket out through that side: a
/// body of 10 faces without the wall. Opened, the design is shown and kept as it was saved, and
/// says that it came out differently; Undo takes the rebuild, with the wall.
#[test]
fn turned_pocket_wall_lost_saved_by_0_69_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/turned-pocket-wall-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 0.22744179200000003, 10)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("A", 0.86 * 0.62 * 0.43 - 0.086 * (0.155 - 0.00002) * 0.1376, 11)]);
}
