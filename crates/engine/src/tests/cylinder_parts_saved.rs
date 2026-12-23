use super::*;

/// The volume and face count of the design's one body.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let got = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(got.0, volume) < 1e-9 && got.1 == 3, "{when}: {got:?} against {volume} and 3 faces");
}

/// solidcore#3780: a join that merges two parts of one round wall across its seam stores the
/// seam's missing part as the exact curve it is, where SolidCraft 0.69.0 saved one fitted to it.
/// The design 0.69.0 saved opens and rebuilds to the same body, with nothing said and nothing
/// unsaved.
///
/// Two cylinders of radius 6 and height 16 on the z axis, the first turned 330 degrees, lack the
/// quarters from 0 to 90 and from 120 to 210 degrees. No part is missing from both, so joined
/// they are the whole cylinder, `pi 6^2 16`, with its wall and two ends.
#[test]
fn cylinder_parts_joined_across_the_seam_by_0_69_0_reopen_as_saved() {
    let want = PI * 36.0 * 16.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cylinder-parts-joined-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", want);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    holds(&mut s, "rebuilt", want);
}
