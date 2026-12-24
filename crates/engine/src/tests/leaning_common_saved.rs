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

/// #38675: `leaning-block-hairpin.step` is the issue's block, 355.7738, and the cylinder of radius
/// 4.5 and length 8 just leaves its two leaning sides. Sliced square to the cylinder's axis, the
/// two share 248.4818 (the kernel's test of the same bodies,
/// `a_cylinder_leaving_a_side_in_a_hairpin_too_shallow_to_read_is_cut_to_the_block`, sums them),
/// and Intersect gave the whole cylinder, `162 pi`. The cuts and the join follow from the three.
#[test]
fn an_imported_block_and_a_cylinder_just_leaving_its_leaning_sides_combine_to_their_volumes() {
    let (block, cylinder, common) = (355.7738, 162.0 * PI, 248.4818);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-block-hairpin.step");
    for (target, tool, operation, want) in [
        ("CY", "BL", "intersect", common),
        ("BL", "CY", "intersect", common),
        ("BL", "CY", "cut", block - common),
        ("CY", "BL", "cut", cylinder - common),
        ("BL", "CY", "join", block + cylinder - common),
    ] {
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path}));
        run(
            &mut s,
            "solid.cylinder",
            json!({
                "base": [-15.14244403096965, -3.673666595327912, -7.04314300802443],
                "radius": 4.5, "height": 8, "axis": [0, 0, 1], "operation": "new", "body_name": "CY",
            }),
        );
        run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": operation}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{target} {operation}: {:?}", s.model.results);
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-3, "{target} {operation} {tool}: {got} against {want}");
    }
}

/// #38675: `intersect-leaning-block-whole-cylinder-0.70.0.sc`, saved by the SolidCraft 0.70.0
/// release, is the block and cylinder above, intersected. 0.70.0 kept the whole cylinder. It opens
/// as saved, the note says the block came out differently, and Undo shows the common part.
#[test]
fn a_whole_cylinder_saved_by_0_70_0_where_a_side_is_left_in_a_hairpin_is_rebuilt_as_the_common_part() {
    let (whole, common) = (162.0 * PI, 248.4818);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/intersect-leaning-block-whole-cylinder-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, whole) < 1e-9, "shown as saved: {saved} against {whole}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("BL came out differently"), "{said}");
    let kept = volume(&mut s);
    assert!(rel(kept, whole) < 1e-9, "kept as saved: {kept} against {whole}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - common).abs() < 1e-3, "rebuilt: {rebuilt} against {common}");
}
