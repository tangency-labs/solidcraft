use super::*;

/// `round-beside-chamfer-drafted-0.69.0.sc`, saved by the SolidCraft 0.69.0 release CLI, is #38700's plate
/// `T`, 100 x 70 x 8 with a draft of -0.25 degrees: its uprights rounded 5, its top rim chamfered 0.8 and the
/// edge between the chamfer and the wall rounded 0.36. 0.70.0 refused that round. Rebuilt, it is the same
/// solid with the same 26 faces, so nothing is said about it.
///
/// The volume is 0.69.0's own; what the round takes off is derived at the kernel's test
/// `a_small_round_beside_a_chamfer_on_a_slightly_drafted_prism_builds`.
#[test]
fn a_round_beside_a_chamfer_on_a_drafted_plate_saved_by_0_69_0_rebuilds_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-beside-chamfer-drafted-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1, "{when}: {m}");
        let (volume, faces) = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
        assert!(rel(volume, 55_674.540_318_236) < 1e-9 && faces == 26, "{when}: {volume}, {faces} faces");
    };
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "after the recheck");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}
