use super::*;

/// #43244: `extend-cut-the-other-leg-off-0.76.0.sc`, saved by SolidCraft 0.76.0 (`solidcraft-cli run --save`):
/// the L (0, 0) (12, 0) (12, 5) (4, 5) (4, 12) (0, 12), 88, its edge from (12, 5) to (4, 5) extended up to the
/// plane y = 6. 0.76.0 made it 12 × 6 = 72: the plane had cut the end of the long leg off. This
/// build refuses that Extend. Opened, the design is shown as saved; the rebuild says it came out
/// differently and keeps it, and Undo shows the L as it was before the step, with the reason.
#[test]
fn an_extend_saved_with_the_other_leg_cut_off_says_it_came_out_differently() {
    let area = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["area_mm2"].as_f64().unwrap();
    let why = "the target also cuts through another part of the surface, which would be cut off with the extension";
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/extend-cut-the-other-leg-off-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(area(&mut s), 72.0) < 1e-9, "shown as saved at first");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(area(&mut s), 72.0) < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(area(&mut s), 88.0) < 1e-9, "the L before the step");
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains(why)), "{refused:?}");
}
