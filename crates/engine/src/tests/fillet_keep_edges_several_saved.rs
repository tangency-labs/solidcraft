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
