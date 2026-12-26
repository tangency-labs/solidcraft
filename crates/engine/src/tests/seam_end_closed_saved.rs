use super::*;

/// #36057's seams are closed onto their end points only where the round is refused without. Closed in every
/// round, one that built already got edges up to 5e-4 mm away: a design saved with it opened with the note that
/// its body came out differently, and Shell refused the moved edges.
///
/// `drafted-plate-chamfer-round-0.71.0.sc`, saved by the SolidCraft 0.71.0 release CLI, is such a design: a plate
/// `A`, 37.658 x 26.3606 (half sizes) at the bottom and 6.937 high, drafted 1.721 degrees, its uprights rounded
/// 3.083, its top rim chamfered 0.715 and the edge between the chamfer and the wall rounded 0.353.
///
/// A shell of 0.995, open at the top, builds on it. Its room has walls 0.995 from the plate's, corners of
/// 3.083 - 0.995, and the chamfer's offset cuts 0.715 + (sqrt(2) - 1) 0.995 off its top rim both ways: 22_101 mm³,
/// within 0.5 % for the cut's and the small round's own offsets. The plate's volume is 0.71.0's own.
#[test]
fn a_round_beside_a_chamfer_saved_by_0_71_0_keeps_its_edges_and_takes_its_shell() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/drafted-plate-chamfer-round-0.71.0.sc");
    let plate = 27_609.195_646_199;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!(rel(volume, plate) < 1e-9 && faces == 26, "{when}: {volume}, {faces} faces");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "after the recheck");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
    run(&mut s, "solid.shell", json!({"faces": [[0.0, 0.0, 6.937]], "thickness": 0.995}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let left = m["bodies"][0]["volume_mm3"].as_f64().unwrap();
    assert!(rel(plate - left, 22_101.0) < 0.005, "{m}");
}
