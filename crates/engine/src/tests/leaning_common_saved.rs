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

/// #38675: `intersect-leaning-block-whole-cylinder-0.70.0.sc`, saved by the SolidCraft 0.70.0
/// release, is a block and the cylinder of radius 4.5 and length 8 that just leaves its two leaning
/// sides, intersected. 0.70.0 kept the whole cylinder, `162 pi`. Sliced square to the cylinder's
/// axis the two share 248.4818 (the kernel's test of the same bodies,
/// `a_cylinder_leaving_a_side_in_a_hairpin_too_shallow_to_read_is_cut_to_the_block_or_refused`,
/// sums them). It opens as saved and says that the step no longer gives that body, and Undo shows
/// the common part, or the step's refusal: never the whole cylinder without a word.
#[test]
fn a_whole_cylinder_saved_by_0_70_0_where_a_side_is_left_in_a_hairpin_is_not_kept_silently() {
    let (whole, common) = (162.0 * PI, 248.4818);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/intersect-leaning-block-whole-cylinder-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, whole) < 1e-9, "shown as saved: {saved} against {whole}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") || said.contains("no longer builds"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, whole) < 1e-9, "kept as saved: {kept} against {whole}");
    run(&mut s, "edit.undo", json!({}));
    if s.model.results.iter().all(|r| r.error.is_none()) {
        let rebuilt = volume(&mut s);
        assert!((rebuilt - common).abs() < 1e-3, "rebuilt: {rebuilt} against {common}");
    }
}
