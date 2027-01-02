use super::*;

/// #44398: `variable-round-pocket-floor-0.76.0.sc`, saved by SolidCraft 0.76.0, rounds the floor
/// of a pocket 20 x 14 x 8 cut into the top of a 40 x 30 x 20 block with a variable radius: 2 at
/// the floor's corner (10, 8, 12), 3 half way round and 2 back there. Its four edges are picked
/// by their middles in the order (20, 22, 12), (20, 8, 12), (10, 15, 12), (30, 15, 12). 0.76.0
/// rounded them one after another, each with the whole law over what the rounds before it had
/// left of it, so the design holds 21844.065 mm³, and the same edges picked round the floor
/// from the corner held 21844.163 mm³.
///
/// This build runs the law once round the loop (the blend family's pending result version,
/// `blend-variable-law-along-joined-edges.txt`), so the saved round is not this build's result:
/// opened, it is shown as saved, the rebuild says the part came out differently and keeps it,
/// and Undo shows it rebuilt, as the same round makes it picked round the floor from the corner
/// in a new design, to the bit.
#[test]
fn a_pocket_floor_round_saved_by_0_76_0_in_another_pick_order_keeps_its_saved_result() {
    let part = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "P" && bodies[0]["closed"] == true, "{m}");
        bodies[0]["volume_mm3"].as_f64().unwrap()
    };
    let mut fresh = Session::default();
    run(&mut fresh, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "P"}));
    run(&mut fresh, "solid.box", json!({"length": 20, "width": 14, "height": 8, "corner": [10, 8, 12], "operation": "cut", "targets": ["P"]}));
    let picks = json!([[20, 8, 12], [30, 15, 12], [20, 22, 12], [10, 15, 12]]);
    let law = json!({"edges": picks, "type": "variable", "radius": 2, "radius2": 2, "mid": [[0.5, 3]], "start": [10, 8, 12]});
    run(&mut fresh, "solid.fillet", law);
    let now = part(&mut fresh);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/variable-round-pocket-floor-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = part(&mut s);
    assert!(rel(saved, 21844.065371) < 1e-8, "shown as saved: {saved}");
    assert!(rel(now, saved) > 1e-6, "the law run once round the loop is another round: {now} against {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(part(&mut s).to_bits(), saved.to_bits(), "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = part(&mut s);
    assert_eq!(rebuilt.to_bits(), now.to_bits(), "rebuilt as built here: {rebuilt} against {now}");
}
