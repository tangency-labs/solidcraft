use super::*;

/// #44850: `square-side-past-its-corner-0.76.0.sc`, saved by SolidCraft 0.76.0, extrudes by 5 a
/// square of side 10 whose top side ends on its left side, 0.00003 short of the left side's end.
/// SolidCraft 0.76.0 joined the two ends and put the corner between them, at (0, 10.000015): the
/// design holds a block of (100 + 10 × 0.000015 / 2) × 5 = 500.000375 mm³.
///
/// The corner now is where the top side ends on the left one, and the block is the square's,
/// 10 × 10 × 5 = 500 mm³. That is within the saved block's tolerance of it: the design is first
/// shown as saved, then the rebuild takes its place and nothing is said. Extruded 6 deep, the
/// block is 10 × 10 × 6 = 600 mm³.
#[test]
fn a_square_0_76_0_whose_side_runs_past_its_corner_is_rebuilt_as_the_square() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/square-side-past-its-corner-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let block = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "Block" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let saved = block(&mut s);
    assert!(rel(saved, 500.000375) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = block(&mut s);
    assert!(rel(rebuilt, 500.0) < 1e-9, "{rebuilt}");
    run(&mut s, "timeline.edit", json!({"feature": "Extrude1", "set": {"extent.distance": "6"}}));
    let deeper = block(&mut s);
    assert!(rel(deeper, 600.0) < 1e-9, "{deeper}");
}
