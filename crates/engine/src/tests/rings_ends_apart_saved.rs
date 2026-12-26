//! Designs SolidCraft 0.70.0 saved with STEP rings and tubes whose spline ends lie a little apart (#38635).
use super::*;

/// The design `{name}-0.70.0.sc`, opened as a window does.
fn opened(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-0.70.0.sc"));
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The design's one body is closed, with this volume and this many faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["closed"] == true && b["faces"] == faces, "{when}: {m}");
    assert!(rel(b["volume_mm3"].as_f64().unwrap(), volume) < 1e-6, "{when}: {b} against {volume}");
}

/// A ring 0.70.0 read with part of it missing, 696.486 of 769.870 mm³ (Pappus' 2π · M · π · a · b,
/// times its stretch along each axis). It opens as saved, then is shown whole, and says so: the
/// saved surface lies within the tolerance of the one read now, between the same edges.
#[test]
fn a_ring_saved_by_0_70_0_with_part_of_it_missing_says_it_came_out_differently() {
    let mut s = opened("ring-ends-apart-part-missing");
    holds(&mut s, "as saved", 696.485_937_8, 1);
    let said = s.settle_recheck(true);
    assert!(matches!(said.as_slice(), [one] if one.contains("came out differently")), "{said:?}");
    holds(&mut s, "rebuilt", 769.870_018_6, 1);
}

/// A tube closed one way and a ring in two faces that 0.70.0 read whole. With their ends made one
/// and their seams put there the solid is refused, so they are read as before: nothing is said.
#[test]
fn a_tube_and_a_ring_saved_whole_by_0_70_0_open_as_saved() {
    for (name, volume, faces) in [("tube-ends-apart", 957.479_425_2, 3), ("ring-ends-apart-two-faces", 5_777.243_846_3, 1)] {
        let mut s = opened(name);
        holds(&mut s, &format!("{name}, as saved"), volume, faces);
        let said = s.settle_recheck(true);
        assert!(said.is_empty() && !s.is_dirty(), "{name}: {said:?}");
        run(&mut s, "timeline.compute_all", json!({}));
        holds(&mut s, &format!("{name}, computed anew"), volume, faces);
    }
}
