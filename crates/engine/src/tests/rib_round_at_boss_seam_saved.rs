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

/// #36240: `rib-top-round-boss-seam-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli
/// run --save --allow-errors`), is a rib 12 wide and 12 high running into a round boss of radius 10,
/// with one top edge of the rib rounded 0.2 and that radius then changed to 1. The boss's seam lies
/// on the arc where the rib's top meets it, and 0.69.0 refused the round there, so the file keeps the
/// rib with its edge sharp.
///
/// Neither volume is read from a build. The boss is `2000 pi`, and the rib outside it is the integral
/// of `12 (35 - sqrt(100 - y^2))` over y from -6 to 6: 9974.983977 together. The round lowers the top
/// by `1 - sqrt(1 - (y - 5)^2)` for y from 5 to 6; that height times `35 - sqrt(100 - y^2)`,
/// integrated, takes off 5.760006.
///
/// The design opens as saved, the note says Rib came out differently, and Undo shows the round.
#[test]
fn a_rib_s_top_round_refused_by_0_69_0_at_a_boss_seam_builds_when_opened() {
    let error = |s: &Session| s.model.results.iter().find_map(|r| r.error.clone());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/rib-top-round-boss-seam-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let refused = error(&s);
    assert!(refused.as_deref().is_some_and(|e| e.contains("the blend runs off a face into the material")), "{refused:?}");
    let saved = [("Rib", 9974.983976627647, 7)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Rib came out differently"), "{said}");
    assert_eq!(error(&s), None, "the round builds now");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error(&s), None);
    holds(&mut s, "rebuilt", &[("Rib", 9969.223970741414, 8)]);
}
