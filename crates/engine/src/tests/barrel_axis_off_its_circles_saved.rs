use super::*;

/// #40001: `barrel-axis-off-its-circles-0.73.0.sc`, a STEP file inserted and saved by SolidCraft 0.73.0. The part is a
/// barrel from z = -15 to 15 between two flats of radius 9, its side on a torus (major radius 5, minor radius √241)
/// whose axis leans by 1e-7 rad against its two circles. 0.73.0 left the side out, so the saved body is open. The file's
/// text in the design is whole: opened here, the part comes in closed, and the recheck says that it came out differently.
///
/// The side stands `5 + √(241 - z²)` from the axis, so the volume is `π ∫ (266 - z² + 10 √(241 - z²)) dz` over -15..15,
/// with `∫ √(241 - z²) dz = 60 + 241 asin(15 / √241)`: 29806.0720 mm³. The lean moves the side by less than 2e-6 mm.
#[test]
fn an_import_with_its_barrel_side_left_out_saved_by_0_73_0_comes_in_closed() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/barrel-axis-off-its-circles-0.73.0.sc");
    solidcraft_kernel::forget_recent_step_imports();
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("part came out differently") && said.contains("it is shown as rebuilt"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1);
    let exact = 29_806.071_992;
    let got = volume(&mut s);
    assert!((got - exact).abs() < 1e-6 * exact, "{got} against {exact}");
}
