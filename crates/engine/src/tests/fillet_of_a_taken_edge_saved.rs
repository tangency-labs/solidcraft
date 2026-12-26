use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-7, "{when}: {m}");
}

/// #33887: `fillet-of-a-taken-edge-0.72.0.sc`, saved by SolidCraft 0.72.0, is a 10 x 10 x 3 block with
/// a fillet of radius 3.5 on its top front edge and the front left upright. The top edge's round runs
/// past the 3 mm front face and takes the upright whole; 0.72.0 left the upright's own round out and
/// said so: 273.770982 mm³, the block less 10 times what the top edge's round takes off its side, the
/// integral over 0 < y < 3.5 of min(3, c), c = 3.5 - sqrt(3.5² - (3.5 - y)²).
///
/// The design opens as saved, the note says the body came out differently, and Undo shows both
/// rounds: 269.975402 mm³, the upright's c taken off the length 10 at each y too (the integral
/// of (3 - c) (10 - c) where c < 3, and 195 for y > 3.5). The fillet no longer says that an edge was
/// left out, only that the top edge's round rolls past the front face (#30568).
#[test]
fn a_fillet_0_72_0_left_a_taken_edge_out_of_rounds_both_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-of-a-taken-edge-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (one_round, both_rounds) = (273.770_982, 269.975_402_35);
    holds(&mut s, "shown as saved", one_round, 6);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", one_round, 6);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", both_rounds, 7);
    let said: Vec<&str> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect();
    assert_eq!(said, ["Couldn't keep the edge here, so the round rolls past it."]);
}
