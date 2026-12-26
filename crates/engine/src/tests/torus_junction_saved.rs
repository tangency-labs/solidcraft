use super::*;

/// `torus-touching-box-edge-0.69.0.sc`, saved by 0.69.0: a 30 x 20 x 10 block joined with a torus
/// whose top circle touches the block's top edge at one point, where branches of their
/// intersection meet, and the block's far end moved out by 2. A trace that stops just short of
/// such a junction now ends at it (the boolean, blend, offset and split families' pending result
/// versions, `*-trace-reaches-junction-just-ahead.txt`). Opened, the part is shown as saved and
/// rebuilt once as the same solid, so nothing is said and nothing is unsaved, and the step after
/// the join still finds its face.
#[test]
fn a_torus_touching_a_box_edge_saved_by_0_69_0_reopens_as_the_same_solid() {
    let saved_volume = 6896.340739028525;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/torus-touching-box-edge-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "shown as saved: {}", volume(&mut opened));
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    assert!((volume(&mut opened) - saved_volume).abs() < 1e-7, "rebuilt: {}", volume(&mut opened));
    assert_eq!(run(&mut opened, "inspect.measure", json!({}))["bodies"][0]["faces"], 9);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
