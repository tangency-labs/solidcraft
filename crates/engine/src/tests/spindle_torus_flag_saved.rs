use super::*;

/// #38483: `spindle-torus-flag-turned-0.70.0.sc`, a STEP file inserted and saved by SolidCraft 0.70.0. The part is a
/// quarter turn of the inner sheet of a spindle torus (major radius 3, minor radius 8) from z = -2 to 2, closed by four
/// flats, and the file has the curved face's `same_sense` flag turned. 0.70.0 took the outside of that face for the
/// part, so the saved body couldn't be measured. The file's text in the design is whole: opened here, the part comes in
/// right, and the recheck says that it came out differently.
///
/// The curved face stands `ρ(z) = √(64 - z²) - 3` from the axis, so the part has a quarter turn of `ρ² / 2` at each
/// height: `π/4 ∫ (73 - z² - 6 √(64 - z²)) dz` over -2..2, with `∫ √(64 - z²) dz = 2 √60 + 64 asin(1/4)`:
/// 75.936888 mm³.
#[test]
fn an_import_with_its_torus_flag_turned_saved_by_0_70_0_comes_in_right() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spindle-torus-flag-turned-0.70.0.sc");
    solidcraft_kernel::forget_recent_step_imports();
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("barrel came out differently") && said.contains("it is shown as rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1);
    let exact = 75.936_888;
    let got = volume(&mut s);
    assert!((got - exact).abs() < 1e-5 * exact, "{got} against {exact}");
}
