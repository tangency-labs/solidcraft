use super::*;
use solidcraft_derive::json;

/// `file` of the fixtures, opened as a window opens it.
fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The `what` and the faces of the design's one body.
fn measured(s: &mut Session, what: &str) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    (m["bodies"][0][what].as_f64().unwrap(), m["bodies"][0]["faces"].as_u64().unwrap())
}

/// `pipes-parting-from-a-circle-far-out-0.70.0.sc`, saved by SolidCraft 0.70.0: what a quarter bend
/// and a straight pipe of one radius have in common, both starting on the same circle, moved 1.4 m
/// from the origin (#38458). The curve they part along now ends otherwise on that circle, and only
/// the last digits of the body change: opened, it is as it was saved with nothing said, and so it
/// is when the steps run again.
///
/// Test change (r45, behaviour decision 97): the end of that curve has moved by more than the comparison allows. So the
/// saved body is kept and that is said, and Undo shows the rebuild. Both have the same volume.
#[test]
fn two_pipes_0_70_0_saved_parting_from_one_circle_far_out_open_the_same() {
    let mut s = opened("pipes-parting-from-a-circle-far-out-0.70.0.sc");
    let same = |(volume, faces): (f64, u64)| rel(volume, 14.565_061_292_665) < 1e-9 && faces == 4;
    let shown = measured(&mut s, "volume_mm3");
    assert!(same(shown), "shown as 0.70.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Bend came out differently") && said.contains("its edge through"), "{said}");
    let kept = measured(&mut s, "volume_mm3");
    assert!(same(kept), "kept as saved: {kept:?}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "timeline.compute_all", json!({}));
    let now = measured(&mut s, "volume_mm3");
    assert!(same(now), "the rebuild: {now:?}");
}
