use super::*;

/// #30568: `fillet-four-top-edges-past-walls-0.67.1.sc` is a 40 x 30 x 10 box whose four top
/// edges are rounded 12 together, Keep Edges on (what a new fillet gets), saved by SolidCraft
/// 0.67.1, which rolled rounds of several edges past the walls whatever Keep Edges said: the
/// box was 8351.858894072157 mm3, its bottom edges swallowed into the rounds' creases. This
/// build keeps them for several rounds too (the blend family's pending result version,
/// `blend-keep-edges-several-rounds.txt`): each ball tangent to the top and through its wall's
/// bottom edge, the rounds meeting in mitres, 8546.618404 mm3 (the closed form in solidcore's
/// `blend.rs` `keep_edges_of_several_rounds`). Opened, the design is shown as saved, the
/// rebuild says it came out differently and keeps it, and Undo shows it rebuilt.
#[test]
fn four_top_edges_rounded_past_their_walls_saved_by_0_67_1_keep_their_bottom_edges_rebuilt() {
    let (saved, now) = (8351.858894072157, 8546.618404337427);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-four-top-edges-past-walls-0.67.1.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut opened), saved) < 1e-9, "shown as 0.67.1 saved it at first");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut opened), saved) < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    assert!(rel(volume(&mut opened), now) < 1e-9, "rebuilt keeping the bottom edges: {}", volume(&mut opened));
}

/// Two rounds of a box, one along a top edge and one along an upright one, both far bigger than
/// the walls: keeping the edges past them is refused, so they are built rolling past, exactly as
/// a fillet asked to roll past builds them, and the fillet says so, as one of one edge does.
#[test]
fn two_rounds_that_cannot_keep_their_edges_roll_past_and_say_so() {
    let made = |overflow: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 55.056, "width": 21.738, "height": 14.183}));
        let edges = json!([[0, 10.869, 14.183], [55.056, 21.738, 7.0915]]);
        let made = run(&mut s, "solid.fillet", json!({"edges": edges, "radius": 31.327, "overflow": overflow}));
        (made["warning"].clone(), volume(&mut s))
    };
    let (kept, past) = (made("keep_edges"), made("roll_past"));
    assert_eq!(past.0, Value::Null, "asked to roll past, it has nothing to say");
    assert_eq!(kept.0, json!("Couldn't keep the edge here, so the round rolls past it."));
    assert!(rel(kept.1, past.1) < 1e-12, "{} vs {}", kept.1, past.1);
}
