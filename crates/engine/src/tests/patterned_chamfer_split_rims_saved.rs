use super::*;

/// A 1 mm chamfer with its tangent chain on, on the rim of the first of three bores of radius 10,
/// patterned onto the other two, whose rims are split into two half circles (#34783). A whole
/// rim's chamfer removes pi (10 + 1/3) mm^3. 0.69.0 chamfered one half of each copy's rim, two
/// rims' worth in all, and saved that; rebuilt, all three rims are chamfered.
#[test]
fn patterned_chamfer_split_rims_saved_by_0_69_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-chamfer-split-rims-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        solidcraft_kernel::measure(&bodies[0].body).unwrap().volume
    };
    let plate = 90.0 * 30.0 * 10.0 - 3.0 * std::f64::consts::PI * 100.0 * 10.0;
    let rim = std::f64::consts::PI * (10.0 + 1.0 / 3.0);
    let (saved, whole) = (plate - 2.0 * rim, plate - 3.0 * rim);
    assert!(rel(volume(&s), saved) < 1e-9, "shown as saved: {}", volume(&s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&s), saved) < 1e-9, "kept as saved: {}", volume(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&s), whole) < 1e-9, "rebuilt: {}", volume(&s));
}

/// The same with both long sides of a slot under two copies of a 1 mm chamfer picked on a pocket's
/// 20 mm side. 0.76.0 cut one side per copy, 10 mm^3 each, and saved that; rebuilt, the first copy
/// goes round the slot's whole rim, two sides of 20 and two half circles of radius 5:
/// (40 + 2 pi (5 + 1/3)) / 2 mm^3.
#[test]
fn patterned_chamfer_on_a_slot_saved_by_0_76_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/patterned-chamfer-slot-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let volume = |s: &Session| {
        let bodies = &s.model.state().bodies;
        assert_eq!(bodies.len(), 1);
        solidcraft_kernel::measure(&bodies[0].body).unwrap().volume
    };
    // the plate, less the pocket, the slot and the pocket's own chamfer
    let plate = 80.0 * 90.0 * 10.0 - 20.0 * 10.0 * 5.0 - (200.0 + 25.0 * std::f64::consts::PI) * 10.0 - 10.0;
    let (saved, whole) = (plate - 20.0, plate - (40.0 + 2.0 * std::f64::consts::PI * (5.0 + 1.0 / 3.0)) / 2.0);
    assert!(rel(volume(&s), saved) < 1e-9, "shown as saved: {}", volume(&s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&s), saved) < 1e-9, "kept as saved: {}", volume(&s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&s), whole) < 1e-9, "rebuilt: {}", volume(&s));
}
