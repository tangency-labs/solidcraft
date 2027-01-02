use super::*;

/// solidcraft#43775: a block with a round hole and a step, cut in two by a slanted plane, both
/// halves taken apart into faces and stitched to one body, then an edge along the cut's rim rounded
/// by 0.507. 0.77.0 rounded the edge of one half and left the other's sharp. The round is too large
/// for that other half, by itself as well, so the rebuild refuses it: the part keeps the body it was
/// saved with, on opening and after Compute All, and the message names the round and says so. Use
/// Rebuilt Body shows the part without the round: 14 faces, as `main` builds it with Fillet1 deleted.
#[test]
fn a_round_0_77_0_made_on_one_of_two_stitched_halves_keeps_its_saved_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-on-one-of-two-stitched-halves-0.77.0.sc");
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!((m["body_count"].as_u64(), m["total"]["faces"].as_u64()), (Some(1), Some(17)), "{when}");
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, 17_880.635_656_413_42) < 1e-9, "{when}: {got}");
    };
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    holds(&mut s, "kept as saved");
    assert!(said.contains("Fillet1 can't be rebuilt") && said.contains("kept as it was saved still has it"), "{said}");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, "after Compute All");
    run(&mut s, "timeline.use_rebuilt", json!({"bodies": ["Sewn"]}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!(m["total"]["faces"].as_u64() == Some(14) && rel(got, 17_881.298_177_843_55) < 1e-9, "without the round: {m}");
}
