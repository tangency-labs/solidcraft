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

/// `joined-loft-foot-0.69.0.sc`, saved by SolidCraft 0.69.0, is a boss lofted between two equal slots on a
/// plate, with a round of 2 along its smooth foot. The plate's top was then raised by 1 with Offset
/// Face, which makes the round again. 0.69.0 built both, and the rounds that follow a loft's foot across
/// creases must not change them.
///
/// The slot is 20 between its centres with ends of radius 5: `200 + 25 pi`. The plate is 60 x 40 and now 7
/// thick, with 9 of the boss above it. The round fills `4 (1 - pi/4)` along the foot's `40 + 10 pi`,
/// and `2 pi 8 (5/6 - pi/4)` more around the ends: 19370.571787490 in all.
#[test]
fn a_round_at_a_lofts_foot_saved_by_0_69_0_opens_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joined-loft-foot-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 19370.571787490317, 15)];
    holds(&mut s, "shown as saved", &saved);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(!s.is_dirty());
    holds(&mut s, "after the check", &saved);
}
