use super::*;

/// #38174: `leaning-block-cylinder-common-0.69.0.sc`, saved by SolidCraft 0.69.0, is an imported
/// block with two leaning sides and a cylinder of radius 4.5 and length 8, intersected. The
/// cylinder's wall leaves the block through a hair-thin sliver of each leaning side, and 0.69.0
/// kept the whole cylinder, `162 pi`.
///
/// Sliced square to the cylinder's axis, the block is a convex polygon and the cylinder a disc;
/// the areas the two share, summed over the 8, are 239.26466 (the kernel's test of the same bodies,
/// `a_cylinder_leaving_two_leaning_sides_in_slivers_meets_the_block_in_their_common_part`, sums
/// them). The design opens as saved, the note says the block came out differently, and Undo shows
/// the common part.
#[test]
fn a_whole_cylinder_saved_by_0_69_0_as_a_common_part_is_rebuilt_as_the_common_part() {
    let (whole, common) = (162.0 * PI, 239.26466);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-block-cylinder-common-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, whole) < 1e-9, "shown as saved: {saved} against {whole}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("block came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, whole) < 1e-9, "kept as saved: {kept} against {whole}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - common).abs() < 1e-3, "rebuilt: {rebuilt} against {common}");
}
