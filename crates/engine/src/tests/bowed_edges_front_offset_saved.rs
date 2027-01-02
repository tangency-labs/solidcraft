use super::*;

/// #46418: `bowed-edges-front-offset-0.80.0.sc`, saved by SolidCraft 0.80.0, is an imported STEP
/// file: a 10 mm block whose upright edge at x = y = 0 bows 0.02 into the block in the front's
/// plane, y = 0, and whose top edge at x = 10 bows 0.02 out in the top's plane (their tolerance,
/// as the import gives it, 0.08), with a step 4 long and 6 high cut off the bottom edge at x = 0,
/// and the front moved out 0.5 by Offset Face. 0.80.0 refused the move, as the edges found again
/// where the moved front meets its neighbours were raised to twice their tolerance, past what the
/// check accepts for the body. The front was extruded out 0.5 and added instead: the design holds
/// 797.98 mm³ in 10 faces.
///
/// The design is first shown as saved. Rebuilt, the front moves: the block less the step,
/// 1000 - 4 * 10 * 6 = 760, and the front's 100 - 4 * 6 = 76 moved out 0.5, 798 mm³ in 8 faces.
#[test]
fn a_front_0_80_0_extruded_beside_bowed_edges_is_rebuilt_as_its_move() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/bowed-edges-front-offset-0.80.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let part = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "A" && bodies[0]["closed"] == true, "{m}");
        (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap())
    };
    let (saved, faces) = part(&mut s);
    assert!(rel(saved, 797.98132589725) < 1e-6 && faces == 10, "shown as saved: {saved}, {faces} faces");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (rebuilt, faces) = part(&mut s);
    assert!(rel(rebuilt, 1000.0 - 4.0 * 10.0 * 6.0 + 76.0 * 0.5) < 1e-9 && faces == 8, "{rebuilt}, {faces} faces");
}
