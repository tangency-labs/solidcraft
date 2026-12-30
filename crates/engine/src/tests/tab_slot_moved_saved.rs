use super::*;

/// The plates' volumes, Body1 (the floor, with 2 slots) and Body2 (the wall, with 2 tabs).
fn plates(s: &Session) -> [f64; 2] {
    let st = s.model.state();
    ["Body1", "Body2"].map(|n| st.body(n).and_then(|b| solidcraft_kernel::measure(&b.body).ok()).map_or(f64::NAN, |m| m.volume))
}

/// #33756 review: SolidCraft 0.69.0's CLI saved `tab-slot-plate-moved-after-0.69.0.sc` from a
/// floor 100 x 100 x 30 and a wall 30 x 80 x 120 standing on it at (12, 10, 30), each made a part
/// where it stands, joined by Tab and Slot (2 tabs), and then the wall's part moved 300 mm along x
/// and its position captured. 0.69.0 measured 263397.6 and 324000 mm³. This build judges the
/// plates where the assembly shows them, so the saved Tab and Slot rebuilds once on open; the
/// plates no longer meet there, the joint is found in the parts' own frames as before, and the
/// open says nothing, leaves nothing unsaved and keeps both volumes.
#[test]
fn a_tab_slot_whose_wall_was_moved_aside_saved_by_0_69_0_keeps_its_tabs() {
    let near = |[floor, wall]: [f64; 2], what: &str| {
        assert!(rel(floor, 263_397.6) < 1e-9 && rel(wall, 324_000.0) < 1e-9, "{what}: {floor} and {wall}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tab-slot-plate-moved-after-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    near(plates(&opened), "shown as 0.69.0 saved it");
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "the same plates: {said:?}");
    near(plates(&opened), "rebuilt");
    let errors: Vec<(&str, &str)> = opened.model.results.iter().filter_map(|r| Some((r.name.as_str(), r.error.as_deref()?))).collect();
    assert!(errors.is_empty(), "{errors:?}");
}
