//! A round that narrows to a point, in a design saved by 0.69.0.

use super::*;

/// The one body is the part 0.69.0 saved, 18902.39452221726 mm³ in 8 faces, to a millionth of its
/// size, and no feature failed.
#[track_caller]
fn as_saved(s: &mut Session, when: &str) {
    for r in &s.model.results {
        assert!(r.error.is_none() && !r.skipped, "{when}: {:?}", r.error);
    }
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{when}: {m}");
    let (volume, faces) = (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap());
    assert!(rel(volume, 18902.39452221726) < 1e-6 && faces == 8, "{when}: {volume}, {faces} faces");
}

/// A 30 mm square lofted to a circle of radius 14 at z = 25. A round of 0.8 on one side edge, tangent
/// chain off, narrows to a point where the edge runs out on the circle. A round of 0.3 on a foot edge
/// follows it. This build makes the sections near the point differently (the blend family's pending
/// result versions, `blend-point-end*.txt`), so both rounds are built again on open. They come out as
/// they were saved, and the open says nothing.
#[test]
fn a_round_to_a_point_saved_by_0_69_0_rebuilds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-round-to-a-point-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    as_saved(&mut s, "when opened");
    let said = s.settle_recheck(true);
    as_saved(&mut s, "after the recheck");
    assert!(said.is_empty() && !s.is_dirty(), "nothing came out differently: {said:?}");
    // Built from the design alone, with none of the saved bodies to keep.
    as_saved(&mut Session::new((*s.doc).clone()), "built again");
}
