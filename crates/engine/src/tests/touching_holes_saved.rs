use super::*;

/// SolidCraft 0.69.0 saved `touching-holes-0.69.0.sc`: a 60 x 30 plate `H` = 5 thick, sketched
/// with three holes of radius 5, two of which touch the third, and a 0.5 chamfer on two edges of
/// its top. That build left two walls too many on the touched hole, so the plate stays as it was
/// saved until the rebuilt one is asked for. In that one the chamfers find their edges, and `H`
/// goes to 7. The plate is `H (1800 - 75 pi)`, less two prisms of section
/// 0.5^2 / 2 along 60 and 30, which share a pyramid of 0.5^3 / 3.
#[test]
fn a_plate_with_touching_holes_saved_by_0_69_0_follows_its_parameter() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-holes-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let want = |h: f64| h * (1800.0 - 75.0 * std::f64::consts::PI) - 0.125 * 90.0 + 0.125 / 3.0;
    let opened = volume(&mut s);
    assert!(rel(opened, want(5.0)) < 1e-9, "{opened}");
    run(&mut s, "timeline.use_rebuilt", json!({"bodies": ["P"]}));
    let rebuilt = volume(&mut s);
    assert!(rel(rebuilt, want(5.0)) < 1e-9, "{rebuilt}");
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "7 mm"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let now = volume(&mut s);
    assert!(rel(now, want(7.0)) < 1e-9, "{now}");
}
