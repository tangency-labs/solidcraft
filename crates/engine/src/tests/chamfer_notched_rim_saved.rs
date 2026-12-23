use super::*;

/// The one body's name, volume within `within`, and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, within: f64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "Body1" && bodies[0]["faces"] == 10, "{when}: {m}");
    let got = bodies[0]["volume_mm3"].as_f64().unwrap();
    assert!((got - volume).abs() < within, "{when}: {got} against {volume}");
}

/// #37468: `chamfer-on-a-notched-slanted-rim-0.70.0.sc`, saved by SolidCraft 0.70.0, is a post of
/// radius 5 cut off at the slope `z = 12 + y / 4`, a notch 2 wide in the low side of its rim, and a
/// chamfer of 0.4 round the rim. 0.70.0 made the chamfer with one offset for the whole rim: it took
/// 1.617 of the post's 936.913.
///
/// A chamfer whose flat leaves 0.4 on both faces takes, along the rim, half of 0.4 squared times
/// the sine of the angle between the faces, at the section's centroid a third of 0.4 in from the
/// wall. Integrated over the rim without the notch that is 2.295, so the part keeps 934.618.
///
/// The design opens as saved, the note says Body1 came out differently, and Undo shows the chamfer
/// at its size.
#[test]
fn a_chamfer_0_70_0_made_too_small_on_a_notched_rim_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-on-a-notched-slanted-rim-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", 935.2961826483543, 1e-3);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently"), "{said}");
    holds(&mut s, "kept as saved", 935.2961826483543, 1e-3);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", 934.618, 0.02);
}
