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

/// #34146: `shelled-disc-two-pockets-0.69.0.sc`, saved by SolidCraft 0.69.0, holds a disc of radius
/// 24, 20 high, with a slot [0, 16] x [2, 13] and holes of radius 5 at (-11, 7) and 6 at (18, 6)
/// through it, shelled 4 mm with its top open. The cavity is 16 deep and its section is the disc
/// of radius 20 less the slot and the holes, each grown by 4: two pockets, 8963.3422
/// and 915.8545 mm³ by integrating that section over x (the disc is 29548.2003). 0.69.0 cut only the lower one. The upper has a floor and four
/// walls. The design opens as saved and says so; Undo shows both pockets.
#[test]
fn a_shell_that_lost_a_pocket_in_0_69_0_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shelled-disc-two-pockets-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Part", 29548.200327852363 - 8963.342218006928, 16)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Part", saved[0].1 - 915.8545248540673, 21)]);
}
